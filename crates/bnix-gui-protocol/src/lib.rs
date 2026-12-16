//! Experimental GUI handshake framing, independent of the transport.
#![no_std]
#![forbid(unsafe_code)]

pub mod buffer_pool;
pub mod damage;
pub mod input;
pub mod input_router;
pub mod surface;
pub mod surface_registry;

const MAGIC: [u8; 4] = *b"BNXG";
const FRAMING_VERSION: u16 = 1;
const HEADER_BYTES: usize = 16;
const OFFER: u16 = 1;
const ACCEPT: u16 = 2;

pub const MAX_FRAME_BYTES: usize = 4096;
pub const HANDSHAKE_BYTES: usize = HEADER_BYTES + 4;
pub const CURRENT_PROTOCOL: u16 = 1;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Truncated,
    Magic,
    FramingVersion,
    Length,
    Limit,
    Reserved,
    UnknownOpcode,
    VersionRange,
    NoCommonVersion,
    UnexpectedSelection,
}

/// A contiguous inclusive set of protocol versions. Version zero is reserved.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Versions {
    minimum: u16,
    maximum: u16,
}

impl Versions {
    pub const fn new(minimum: u16, maximum: u16) -> Result<Self, Error> {
        if minimum == 0 || minimum > maximum {
            return Err(Error::VersionRange);
        }
        Ok(Self { minimum, maximum })
    }

    /// Server selects the newest protocol supported by both peers.
    pub fn negotiate(self, offered: Self) -> Result<u16, Error> {
        let minimum = self.minimum.max(offered.minimum);
        let maximum = self.maximum.min(offered.maximum);
        if minimum > maximum {
            return Err(Error::NoCommonVersion);
        }
        Ok(maximum)
    }

    /// Client validates the peer's choice against its original offer.
    pub const fn check_selection(self, selected: u16) -> Result<(), Error> {
        if selected < self.minimum || selected > self.maximum {
            return Err(Error::UnexpectedSelection);
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Handshake {
    Offer(Versions),
    Accept(u16),
}

impl Handshake {
    /// Decode exactly one complete frame. The caller owns delivery and peer identity.
    pub fn decode(bytes: &[u8]) -> Result<Self, Error> {
        let (opcode, payload) = decode_frame(bytes)?;
        if opcode != OFFER && opcode != ACCEPT {
            return Err(Error::UnknownOpcode);
        }
        let &[first_lo, first_hi, second_lo, second_hi] = payload else {
            return Err(Error::Length);
        };
        let first = u16::from_le_bytes([first_lo, first_hi]);
        let second = u16::from_le_bytes([second_lo, second_hi]);
        match opcode {
            OFFER => Ok(Self::Offer(Versions::new(first, second)?)),
            ACCEPT if second != 0 => Err(Error::Reserved),
            ACCEPT if first == 0 => Err(Error::VersionRange),
            _ => Ok(Self::Accept(first)),
        }
    }

    /// Encode a frame with explicit little-endian fields and zero reserved bits.
    pub fn encode(self) -> Result<[u8; HANDSHAKE_BYTES], Error> {
        let (opcode, first, second) = match self {
            Self::Offer(versions) => (OFFER, versions.minimum, versions.maximum),
            Self::Accept(0) => return Err(Error::VersionRange),
            Self::Accept(selected) => (ACCEPT, selected, 0),
        };
        let mut bytes = [0; HANDSHAKE_BYTES];
        frame_header(&mut bytes, opcode);
        bytes[16..18].copy_from_slice(&first.to_le_bytes());
        bytes[18..20].copy_from_slice(&second.to_le_bytes());
        Ok(bytes)
    }
}

fn decode_frame(bytes: &[u8]) -> Result<(u16, &[u8]), Error> {
    if bytes.len() > MAX_FRAME_BYTES {
        return Err(Error::Limit);
    }
    let (header, payload) = bytes
        .split_at_checked(HEADER_BYTES)
        .ok_or(Error::Truncated)?;
    if header[0..4] != MAGIC {
        return Err(Error::Magic);
    }
    if u16::from_le_bytes([header[4], header[5]]) != FRAMING_VERSION {
        return Err(Error::FramingVersion);
    }
    let length = u32::from_le_bytes([header[8], header[9], header[10], header[11]]);
    if length > MAX_FRAME_BYTES as u32 {
        return Err(Error::Limit);
    }
    if length as usize != bytes.len() {
        return Err(Error::Length);
    }
    if header[12..16] != [0; 4] {
        return Err(Error::Reserved);
    }
    let opcode = u16::from_le_bytes([header[6], header[7]]);
    Ok((opcode, payload))
}

fn frame_header(bytes: &mut [u8], opcode: u16) {
    let length = bytes.len() as u32;
    bytes[0..4].copy_from_slice(&MAGIC);
    bytes[4..6].copy_from_slice(&FRAMING_VERSION.to_le_bytes());
    bytes[6..8].copy_from_slice(&opcode.to_le_bytes());
    bytes[8..12].copy_from_slice(&length.to_le_bytes());
}

#[cfg(test)]
mod tests;
