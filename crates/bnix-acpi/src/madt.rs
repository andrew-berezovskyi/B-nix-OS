use crate::{Error, Table, read_u32, read_u64};

pub mod routing;

pub const MAX_MADT_RECORDS: usize = 512;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum InterruptController {
    LocalApic {
        uid: u32,
        id: u32,
        flags: u32,
    },
    LocalX2Apic {
        uid: u32,
        id: u32,
        flags: u32,
    },
    IoApic {
        id: u8,
        address: u32,
        gsi_base: u32,
    },
    IrqOverride {
        bus: u8,
        source: u8,
        gsi: u32,
        flags: u16,
    },
    LocalApicAddress(u64),
    Other(u8),
}

#[derive(Clone, Copy, Debug)]
pub struct Madt<'a> {
    address: u64,
    flags: u32,
    records: &'a [u8],
}

impl<'a> Madt<'a> {
    pub fn parse(table: Table<'a>) -> Result<Self, Error> {
        if table.signature() != *b"APIC" {
            return Err(Error::Signature);
        }
        let body = table.body();
        let header = body.get(..8).ok_or(Error::Truncated)?;
        let records = &body[8..];
        let mut remaining = records;
        let mut count = 0;
        let mut override_address = None;
        while !remaining.is_empty() {
            if count == MAX_MADT_RECORDS {
                return Err(Error::Length);
            }
            count += 1;
            let (record, rest) = next_record(remaining)?;
            if let InterruptController::LocalApicAddress(address) = record {
                if override_address.replace(address).is_some() {
                    return Err(Error::Duplicate);
                }
            }
            remaining = rest;
        }
        Ok(Self {
            address: override_address.unwrap_or_else(|| u64::from(read_u32(&header[..4]))),
            flags: read_u32(&header[4..]),
            records,
        })
    }

    pub fn local_apic_address(self) -> u64 {
        self.address
    }

    pub fn has_legacy_pic(self) -> bool {
        self.flags & 1 != 0
    }

    pub fn records(self) -> impl Iterator<Item = InterruptController> + 'a {
        let mut remaining = self.records;
        core::iter::from_fn(move || {
            if remaining.is_empty() {
                return None;
            }
            let (record, rest) = next_record(remaining).expect("validated immutable MADT");
            remaining = rest;
            Some(record)
        })
    }
}

fn next_record(bytes: &[u8]) -> Result<(InterruptController, &[u8]), Error> {
    let header = bytes.get(..2).ok_or(Error::Truncated)?;
    let kind = header[0];
    let length = usize::from(header[1]);
    let expected = match kind {
        0 => 8,
        1 | 5 => 12,
        2 => 10,
        9 => 16,
        _ => 2,
    };
    if length < expected {
        return Err(Error::Length);
    }
    let (record, remaining) = bytes.split_at_checked(length).ok_or(Error::Truncated)?;
    let parsed = match kind {
        0 => InterruptController::LocalApic {
            uid: u32::from(record[2]),
            id: u32::from(record[3]),
            flags: read_u32(&record[4..8]),
        },
        1 => InterruptController::IoApic {
            id: record[2],
            address: read_u32(&record[4..8]),
            gsi_base: read_u32(&record[8..12]),
        },
        2 => InterruptController::IrqOverride {
            bus: record[2],
            source: record[3],
            gsi: read_u32(&record[4..8]),
            flags: u16::from_le_bytes([record[8], record[9]]),
        },
        5 => InterruptController::LocalApicAddress(read_u64(&record[4..12])),
        9 => InterruptController::LocalX2Apic {
            uid: read_u32(&record[12..16]),
            id: read_u32(&record[4..8]),
            flags: read_u32(&record[8..12]),
        },
        _ => InterruptController::Other(kind),
    };
    Ok((parsed, remaining))
}
