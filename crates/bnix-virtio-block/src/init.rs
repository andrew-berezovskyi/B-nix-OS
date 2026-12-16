//! Modern single-queue initialization and explicit FLUSH negotiation.

use core::num::NonZeroU16;

use super::{BlockConfig, Error as BlockError, Flush};

const ACKNOWLEDGE: u8 = 1;
const DRIVER: u8 = 2;
const DRIVER_OK: u8 = 4;
const FEATURES_OK: u8 = 8;
const NEEDS_RESET: u8 = 64;
const FAILED: u8 = 128;
const STATUS_FLAGS: u8 = ACKNOWLEDGE | DRIVER | FEATURES_OK | DRIVER_OK | NEEDS_RESET | FAILED;

const F_SIZE_MAX: u64 = 1 << 1;
const F_SEG_MAX: u64 = 1 << 2;
const F_RO: u64 = 1 << 5;
const F_BLK_SIZE: u64 = 1 << 6;
// VirtIO 1.2 section 5.2.3 assigns bit 9 to VIRTIO_BLK_F_FLUSH.
const F_FLUSH: u64 = 1 << 9;
const F_VERSION_1: u64 = 1 << 32;
const SUPPORTED: u64 = F_VERSION_1 | F_SIZE_MAX | F_SEG_MAX | F_RO | F_BLK_SIZE;

/// The transport owns register access, synchronization and device exclusivity.
/// A future PCI adapter handles byte order and feature page selection here.
pub trait ConfigurationIo {
    type Error;

    fn read_status(&mut self) -> Result<u8, Self::Error>;

    fn write_status(&mut self, status: u8) -> Result<(), Self::Error>;

    fn read_device_features(&mut self, page: u32) -> Result<u32, Self::Error>;

    fn write_driver_features(&mut self, page: u32, bits: u32) -> Result<(), Self::Error>;

    /// Read a consistent snapshot, with transport-defined retry bounds, and
    /// touch optional registers only when their feature was negotiated.
    fn read_block_snapshot(&mut self, features: Features) -> Result<BlockSnapshot, Self::Error>;
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Features(u64);

impl Features {
    pub fn bits(self) -> u64 {
        self.0
    }

    pub fn has_segment_size(self) -> bool {
        self.0 & F_SIZE_MAX != 0
    }

    pub fn has_segment_count(self) -> bool {
        self.0 & F_SEG_MAX != 0
    }

    pub fn has_block_size(self) -> bool {
        self.0 & F_BLK_SIZE != 0
    }

    pub fn device_read_only(self) -> bool {
        self.0 & F_RO != 0
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BlockSnapshot {
    pub capacity_sectors: u64,
    pub segment_size: Option<u32>,
    pub segment_count: Option<u32>,
    pub block_size: Option<u32>,
}

#[derive(Debug, Eq, PartialEq)]
pub enum Error<E, S> {
    Transport(E),
    Setup(S),
    ResetTimeout,
    UnexpectedStatus { expected: u8, actual: u8 },
    MissingVersion1,
    MissingFlush,
    ReadOnlyDevice,
    MissingConfig,
    NoDataSegment,
    Block(BlockError),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Ready {
    pub features: Features,
    pub block: BlockConfig,
}

/// Run the complete ordered initialization. Setup is invoked only after
/// feature acceptance and config validation. It must install queue zero
/// and preserve the negotiated features. No notifications may be sent from
/// setup. A failed setup must retain DMA storage until reset is acknowledged.
pub fn initialize<T: ConfigurationIo, S>(
    io: &mut T,
    reset_polls: NonZeroU16,
    setup: impl FnOnce(&mut T, Ready) -> Result<(), S>,
) -> Result<Ready, Error<T::Error, S>> {
    initialize_policy(io, reset_polls, false, setup)
}

/// Require the cache-flush feature on a write-capable device. The returned
/// request capability belongs to this initialization and must only be used
/// with its transport until the device resets.
pub fn initialize_with_flush<T: ConfigurationIo, S>(
    io: &mut T,
    reset_polls: NonZeroU16,
    setup: impl FnOnce(&mut T, Ready) -> Result<(), S>,
) -> Result<(Ready, Flush), Error<T::Error, S>> {
    let ready = initialize_policy(io, reset_polls, true, setup)?;
    Ok((ready, Flush(())))
}

fn initialize_policy<T: ConfigurationIo, S>(
    io: &mut T,
    reset_polls: NonZeroU16,
    require_flush: bool,
    setup: impl FnOnce(&mut T, Ready) -> Result<(), S>,
) -> Result<Ready, Error<T::Error, S>> {
    io.write_status(0).map_err(Error::Transport)?;
    for _ in 0..reset_polls.get() {
        if io.read_status().map_err(Error::Transport)? != 0 {
            continue;
        }
        let result = negotiate(io, require_flush, setup);
        if result.is_err()
            && let Ok(status) = io.read_status()
            && status != 0
            && status & FAILED == 0
        {
            // Failure reporting is best effort. A transport failure here
            // must not erase the original cause or permit continued setup.
            let _ = io.write_status(status | FAILED);
        }
        return result;
    }
    // No new status writes until the device acknowledges reset with zero.
    Err(Error::ResetTimeout)
}

fn negotiate<T: ConfigurationIo, S>(
    io: &mut T,
    require_flush: bool,
    setup: impl FnOnce(&mut T, Ready) -> Result<(), S>,
) -> Result<Ready, Error<T::Error, S>> {
    io.write_status(ACKNOWLEDGE).map_err(Error::Transport)?;
    check_status(io, ACKNOWLEDGE)?;
    let driver = ACKNOWLEDGE | DRIVER;
    io.write_status(driver).map_err(Error::Transport)?;
    check_status(io, driver)?;

    let low = io.read_device_features(0).map_err(Error::Transport)?;
    let high = io.read_device_features(1).map_err(Error::Transport)?;
    let offered = u64::from(low) | (u64::from(high) << 32);
    if offered & F_VERSION_1 == 0 {
        return Err(Error::MissingVersion1);
    }
    let supported = if require_flush {
        if offered & F_RO != 0 {
            return Err(Error::ReadOnlyDevice);
        }
        if offered & F_FLUSH == 0 {
            return Err(Error::MissingFlush);
        }
        SUPPORTED | F_FLUSH
    } else {
        SUPPORTED
    };
    let features = Features(offered & supported);
    io.write_driver_features(0, features.0 as u32)
        .map_err(Error::Transport)?;
    io.write_driver_features(1, (features.0 >> 32) as u32)
        .map_err(Error::Transport)?;
    check_status(io, driver)?;

    let accepted = driver | FEATURES_OK;
    io.write_status(accepted).map_err(Error::Transport)?;
    check_status(io, accepted)?;
    let snapshot = io.read_block_snapshot(features).map_err(Error::Transport)?;
    let block_size = if features.has_block_size() {
        snapshot.block_size.ok_or(Error::MissingConfig)?
    } else {
        512
    };
    let segment_size = if features.has_segment_size() {
        Some(snapshot.segment_size.ok_or(Error::MissingConfig)?)
    } else {
        None
    };
    if features.has_segment_count() && snapshot.segment_count.ok_or(Error::MissingConfig)? == 0 {
        return Err(Error::NoDataSegment);
    }
    let block = BlockConfig::new(snapshot.capacity_sectors, block_size, segment_size)
        .map_err(Error::Block)?;
    let ready = Ready { features, block };
    check_status(io, accepted)?;
    setup(io, ready).map_err(Error::Setup)?;
    check_status(io, accepted)?;
    io.write_status(accepted | DRIVER_OK)
        .map_err(Error::Transport)?;
    check_status(io, accepted | DRIVER_OK)?;
    Ok(ready)
}

fn check_status<T: ConfigurationIo, S>(io: &mut T, expected: u8) -> Result<(), Error<T::Error, S>> {
    let actual = io.read_status().map_err(Error::Transport)?;
    if actual & STATUS_FLAGS != expected {
        return Err(Error::UnexpectedStatus { expected, actual });
    }
    Ok(())
}
