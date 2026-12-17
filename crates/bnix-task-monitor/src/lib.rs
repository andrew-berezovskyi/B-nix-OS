#![no_std]
#![forbid(unsafe_code)]

//! Internal sample format for portable Task Monitor tests and consumers.
//! No native telemetry ABI is defined here.
//!
//! The 24-byte header contains `BNXM`, u16 version 1, u16 record length,
//! u16 count, six zero reserved bytes, and a u64 monotonic timestamp in
//! nanoseconds. Each 32-byte record contains a nonzero u32 PID, one flags
//! byte, three zero reserved bytes, a nonzero u64 process generation, a
//! u64 aggregate CPU runtime in nanoseconds and a u64 resident byte count.
//! Flag bits 0 and 1 indicate runtime and residency respectively. Absent
//! metrics have a zero payload. Records sort by strictly increasing PID.
//! All fields wider than a byte use little endian.

use core::num::{NonZeroU32, NonZeroU64};

pub mod termination;
pub mod view;

const MAGIC: [u8; 4] = *b"BNXM";
const VERSION: u16 = 1;
const HEADER_BYTES: usize = 24;
const RECORD_BYTES: usize = 32;
pub const MAX_PROCESSES: usize = 256;
const RUNTIME_PRESENT: u8 = 1;
const RESIDENT_PRESENT: u8 = 2;
const BASIS_POINTS: u128 = 10_000;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Length,
    Magic,
    Version,
    Limit,
    Reserved,
    Identity,
    PidOrder,
    AbsentPayload,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Process {
    pub pid: NonZeroU32,
    pub generation: NonZeroU64,
    pub runtime_ns: Option<u64>,
    pub resident_bytes: Option<u64>,
}

pub struct Snapshot<'a> {
    timestamp_ns: u64,
    records: &'a [u8],
}

impl<'a> Snapshot<'a> {
    /// Validate the whole snapshot before making any records available.
    pub fn decode(bytes: &'a [u8]) -> Result<Self, Error> {
        let (header, records) = bytes.split_at_checked(HEADER_BYTES).ok_or(Error::Length)?;
        if header[..4] != MAGIC {
            return Err(Error::Magic);
        }
        if u16::from_le_bytes(header[4..6].try_into().unwrap()) != VERSION {
            return Err(Error::Version);
        }
        let stride = u16::from_le_bytes(header[6..8].try_into().unwrap());
        let count = usize::from(u16::from_le_bytes(header[8..10].try_into().unwrap()));
        if count > MAX_PROCESSES {
            return Err(Error::Limit);
        }
        if usize::from(stride) != RECORD_BYTES || records.len() != count * RECORD_BYTES {
            return Err(Error::Length);
        }
        if header[10..16] != [0; 6] {
            return Err(Error::Reserved);
        }
        let mut previous_pid = 0;
        for record in records.chunks_exact(RECORD_BYTES) {
            let process = decode_process(record)?;
            if process.pid.get() <= previous_pid {
                return Err(Error::PidOrder);
            }
            previous_pid = process.pid.get();
        }
        Ok(Self {
            timestamp_ns: word(header, 16),
            records,
        })
    }

    pub const fn timestamp_ns(&self) -> u64 {
        self.timestamp_ns
    }

    pub fn processes(&self) -> impl ExactSizeIterator<Item = Process> + '_ {
        self.records
            .chunks_exact(RECORD_BYTES)
            .map(|record| decode_process(record).expect("validated immutable process record"))
    }

    pub fn process(&self, pid: NonZeroU32) -> Option<Process> {
        let (records, _) = self.records.as_chunks::<RECORD_BYTES>();
        let index = records
            .binary_search_by_key(&pid.get(), |record| {
                u32::from_le_bytes(record[..4].try_into().unwrap())
            })
            .ok()?;
        Some(decode_process(&records[index]).expect("validated immutable process record"))
    }

    /// Aggregate process CPU use in basis points of one logical CPU.
    /// Multi-threaded processes can legitimately exceed 10,000. An interval
    /// with a missing metric or process, reused PID, reset counter, or a
    /// repeated/reversed clock has no percentage. The caller uses snapshots
    /// from the same boot and monotonic clock domain.
    pub fn cpu_basis_points_since(&self, previous: &Self, pid: NonZeroU32) -> Option<u128> {
        let now = self.process(pid)?;
        let then = previous.process(pid)?;
        let elapsed = self.timestamp_ns.checked_sub(previous.timestamp_ns)?;
        if now.generation != then.generation || elapsed == 0 {
            return None;
        }
        let runtime = now.runtime_ns?.checked_sub(then.runtime_ns?)?;
        Some(u128::from(runtime) * BASIS_POINTS / u128::from(elapsed))
    }
}

fn decode_process(record: &[u8]) -> Result<Process, Error> {
    let pid = NonZeroU32::new(u32::from_le_bytes(record[..4].try_into().unwrap()))
        .ok_or(Error::Identity)?;
    let flags = record[4];
    if flags & !(RUNTIME_PRESENT | RESIDENT_PRESENT) != 0 || record[5..8] != [0; 3] {
        return Err(Error::Reserved);
    }
    let generation = NonZeroU64::new(word(record, 8)).ok_or(Error::Identity)?;
    let runtime_ns = metric(flags & RUNTIME_PRESENT != 0, word(record, 16))?;
    let resident_bytes = metric(flags & RESIDENT_PRESENT != 0, word(record, 24))?;
    Ok(Process {
        pid,
        generation,
        runtime_ns,
        resident_bytes,
    })
}

fn metric(present: bool, data: u64) -> Result<Option<u64>, Error> {
    if present {
        Ok(Some(data))
    } else if data == 0 {
        Ok(None)
    } else {
        Err(Error::AbsentPayload)
    }
}

fn word(bytes: &[u8], offset: usize) -> u64 {
    u64::from_le_bytes(bytes[offset..offset + 8].try_into().unwrap())
}

#[cfg(test)]
mod tests;
