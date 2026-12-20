//! Sorted directory leaf sectors in the experimental native root format.

use bnix_initramfs::crc32;
use core::num::NonZeroU64;

const MAGIC: &[u8; 8] = b"BNIXDIR0";
const HEADER: usize = 20;
const RECORD: usize = 10;
const CHECKSUM: usize = 4;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Kind {
    File,
    Directory,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Entry<'a> {
    pub inode: NonZeroU64,
    pub kind: Kind,
    pub name: &'a str,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    SectorSize,
    Header,
    Checksum,
    Truncated,
    Inode,
    Kind,
    Name,
    Order,
    Full,
}

pub fn encode(owner: NonZeroU64, entries: &[Entry<'_>], sector: &mut [u8]) -> Result<(), Error> {
    encode_entries(owner, entries.iter().copied(), sector)
}

pub(crate) fn encode_entries<'a>(
    owner: NonZeroU64,
    entries: impl Iterator<Item = Entry<'a>> + Clone,
    sector: &mut [u8],
) -> Result<(), Error> {
    validate_sector_size(sector.len())?;
    let available = payload_capacity(sector.len());
    let mut previous = None;
    let mut used = 0;
    let mut count = 0_u16;
    for entry in entries.clone() {
        validate_entry(owner, entry, previous)?;
        previous = Some(entry.name);
        used += RECORD + entry.name.len();
        count += 1;
        if used > available {
            return Err(Error::Full);
        }
    }

    sector.fill(0);
    sector[..8].copy_from_slice(MAGIC);
    sector[8..16].copy_from_slice(&owner.get().to_le_bytes());
    sector[16..18].copy_from_slice(&count.to_le_bytes());
    sector[18..20].copy_from_slice(&(used as u16).to_le_bytes());
    let mut offset = HEADER;
    for entry in entries {
        let end = offset + RECORD + entry.name.len();
        sector[offset..offset + 8].copy_from_slice(&entry.inode.get().to_le_bytes());
        sector[offset + 8] = match entry.kind {
            Kind::File => 1,
            Kind::Directory => 2,
        };
        sector[offset + 9] = entry.name.len() as u8;
        sector[offset + RECORD..end].copy_from_slice(entry.name.as_bytes());
        offset = end;
    }
    let checksum = crc32(&sector[..offset]);
    sector[offset..offset + CHECKSUM].copy_from_slice(&checksum.to_le_bytes());
    Ok(())
}

fn payload_capacity(sector_bytes: usize) -> usize {
    sector_bytes - HEADER - CHECKSUM
}

/// Find a two-leaf insertion boundary that fits both ordered payloads. Split
/// at the most even serialized record-byte counts, with the earlier boundary
/// winning ties. Every entry is validated before an answer is returned.
pub(crate) fn split_entries<'a>(
    owner: NonZeroU64,
    entries: impl Iterator<Item = Entry<'a>> + Clone,
    sector_bytes: usize,
) -> Result<usize, Error> {
    validate_sector_size(sector_bytes)?;
    let available = payload_capacity(sector_bytes);
    let mut total = 0;
    let mut previous = None;
    for entry in entries.clone() {
        validate_entry(owner, entry, previous)?;
        previous = Some(entry.name);
        total += RECORD + entry.name.len();
        if total > 2 * available {
            return Err(Error::Full);
        }
    }
    let mut best = None;
    let mut left = 0;
    for (position, entry) in entries.enumerate() {
        left += RECORD + entry.name.len();
        let right = total - left;
        if left <= available && right > 0 && right <= available {
            let imbalance = left.abs_diff(right);
            if best.is_none_or(|(_, best_imbalance)| imbalance < best_imbalance) {
                best = Some((position + 1, imbalance));
            }
        }
    }
    best.map(|(position, _)| position).ok_or(Error::Full)
}

pub struct Directory<'a> {
    owner: NonZeroU64,
    records: &'a [u8],
}

impl<'a> Directory<'a> {
    pub fn parse(sector: &'a [u8]) -> Result<Self, Error> {
        validate_sector_size(sector.len())?;
        if &sector[..8] != MAGIC {
            return Err(Error::Header);
        }
        let owner = NonZeroU64::new(u64::from_le_bytes(sector[8..16].try_into().unwrap()))
            .ok_or(Error::Inode)?;
        let count = u16::from_le_bytes(sector[16..18].try_into().unwrap());
        let used = usize::from(u16::from_le_bytes(sector[18..20].try_into().unwrap()));
        let checksum_start = HEADER + used;
        let checksum_end = checksum_start + CHECKSUM;
        if checksum_end > sector.len() || sector[checksum_end..].iter().any(|&byte| byte != 0) {
            return Err(Error::Header);
        }
        if crc32(&sector[..checksum_start]).to_le_bytes() != sector[checksum_start..checksum_end] {
            return Err(Error::Checksum);
        }
        let records = &sector[HEADER..checksum_start];
        let mut pending = records;
        let mut previous = None;
        for _ in 0..count {
            let entry = read_entry(&mut pending)?;
            validate_entry(owner, entry, previous)?;
            previous = Some(entry.name);
        }
        if !pending.is_empty() {
            return Err(Error::Header);
        }
        Ok(Self { owner, records })
    }

    pub const fn owner(&self) -> NonZeroU64 {
        self.owner
    }

    pub fn entries(&self) -> impl Iterator<Item = Entry<'a>> + Clone {
        let mut records = self.records;
        core::iter::from_fn(move || {
            (!records.is_empty())
                .then(|| read_entry(&mut records).expect("validated directory record"))
        })
    }

    /// A validated leaf's existing payload plus the supplied validated name
    /// requires growth when it exceeds the codec's payload capacity.
    pub(crate) fn needs_page_for(&self, name: &str, sector_bytes: usize) -> bool {
        self.records.len() + RECORD + name.len() > payload_capacity(sector_bytes)
    }

    pub fn lookup(&self, name: &str) -> Option<Entry<'a>> {
        self.entries()
            .take_while(|entry| entry.name <= name)
            .find(|entry| entry.name == name)
    }
}

fn read_entry<'a>(records: &mut &'a [u8]) -> Result<Entry<'a>, Error> {
    let (header, payload) = records.split_at_checked(RECORD).ok_or(Error::Truncated)?;
    let (name, tail) = payload
        .split_at_checked(usize::from(header[9]))
        .ok_or(Error::Truncated)?;
    let inode =
        NonZeroU64::new(u64::from_le_bytes(header[..8].try_into().unwrap())).ok_or(Error::Inode)?;
    let kind = match header[8] {
        1 => Kind::File,
        2 => Kind::Directory,
        _ => return Err(Error::Kind),
    };
    let name = core::str::from_utf8(name).map_err(|_| Error::Name)?;
    *records = tail;
    Ok(Entry { inode, kind, name })
}

fn validate_entry(
    owner: NonZeroU64,
    entry: Entry<'_>,
    previous: Option<&str>,
) -> Result<(), Error> {
    if entry.inode == owner {
        return Err(Error::Inode);
    }
    validate_name(entry.name)?;
    if previous.is_some_and(|earlier| earlier >= entry.name) {
        return Err(Error::Order);
    }
    Ok(())
}

pub(crate) fn validate_name(name: &str) -> Result<(), Error> {
    if name.is_empty()
        || name.len() > usize::from(u8::MAX)
        || matches!(name, "." | "..")
        || name.as_bytes().contains(&b'/')
        || name.chars().any(char::is_control)
    {
        return Err(Error::Name);
    }

    Ok(())
}

fn validate_sector_size(length: usize) -> Result<(), Error> {
    if (512..=4096).contains(&length) && length.is_power_of_two() {
        return Ok(());
    }
    Err(Error::SectorSize)
}

#[cfg(test)]
mod tests;
