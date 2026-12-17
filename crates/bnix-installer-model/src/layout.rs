//! Calculate guided partition extents from a disposable fixture description.

use core::{num::NonZeroU64, ops::Range};

use crate::{FIXTURE_SECTOR_BYTES, Fixture};

// Keep room for the minimum entry-array reservation accepted by bnix-gpt.
const ENTRY_ARRAY_LBAS: u64 = (16 * 1024) / FIXTURE_SECTOR_BYTES;
const MIN_PRIMARY_LBAS: u64 = 2 + ENTRY_ARRAY_LBAS; // Protective MBR and primary header.
const MIN_BACKUP_LBAS: u64 = 1 + ENTRY_ARRAY_LBAS; // Backup header.

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Request {
    pub esp_bytes: NonZeroU64,
    pub root_bytes: NonZeroU64,
    /// Both partition starts must be multiples of this count of fixture sectors.
    pub alignment_lbas: NonZeroU64,
    /// Full reservation from LBA 0, including the protective MBR and GPT copy.
    pub primary_reserved_lbas: u64,
    /// Full reservation ending at the final sector, including the backup GPT copy.
    pub backup_reserved_lbas: u64,
}

/// An advisory plan with half-open ranges of 512-byte fixture sectors.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Layout {
    pub fixture: Fixture,
    pub usable: Range<u64>,
    pub esp: Range<u64>,
    pub root: Range<u64>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    MetadataReservation,
    NoUsableSectors,
    Overflow,
    InsufficientCapacity {
        needed_end_lba: u64,
        usable_end_lba: u64,
    },
}

impl Request {
    /// Plan an EFI System Partition followed by a root partition. The caller
    /// supplies both requested sizes and the space needed by each GPT copy.
    pub fn plan(self, fixture: Fixture) -> Result<Layout, Error> {
        if self.primary_reserved_lbas < MIN_PRIMARY_LBAS
            || self.backup_reserved_lbas < MIN_BACKUP_LBAS
        {
            return Err(Error::MetadataReservation);
        }
        let disk_lbas = fixture.capacity_bytes() / FIXTURE_SECTOR_BYTES;
        let usable_end = disk_lbas
            .checked_sub(self.backup_reserved_lbas)
            .ok_or(Error::NoUsableSectors)?;
        let usable = self.primary_reserved_lbas..usable_end;
        if usable.is_empty() {
            return Err(Error::NoUsableSectors);
        }

        let esp = extent(usable.start, self.esp_bytes, self.alignment_lbas)?;
        let root = extent(esp.end, self.root_bytes, self.alignment_lbas)?;
        if root.end > usable.end {
            return Err(Error::InsufficientCapacity {
                needed_end_lba: root.end,
                usable_end_lba: usable.end,
            });
        }
        Ok(Layout {
            fixture,
            usable,
            esp,
            root,
        })
    }
}

fn extent(
    minimum_lba: u64,
    bytes: NonZeroU64,
    alignment_lbas: NonZeroU64,
) -> Result<Range<u64>, Error> {
    let start = minimum_lba
        .checked_next_multiple_of(alignment_lbas.get())
        .ok_or(Error::Overflow)?;
    let end = start
        .checked_add(bytes.get().div_ceil(FIXTURE_SECTOR_BYTES))
        .ok_or(Error::Overflow)?;
    Ok(start..end)
}

#[cfg(test)]
mod tests;
