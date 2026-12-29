//! Provisional root sector for a shallow read-only namespace.

use bnix_gpt::Geometry;
use bnix_initramfs::crc32;
use core::num::NonZeroU64;

use crate::{FIRST_ROOT_LBA, file::Credentials, space::Extent};

pub mod child;

const MAGIC: &[u8; 8] = b"BNIXVOL0";
const HEADER: usize = 48;
const RECORD: usize = 16;
const CHECKSUM: usize = 4;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RootDirectory {
    pub inode: NonZeroU64,
    pub uid: u32,
    pub gid: u32,
    pub mode: u16,
}

impl RootDirectory {
    pub fn searchable(self, credentials: Credentials) -> bool {
        self.mode & self.search_bit(credentials) != 0
    }

    pub(crate) fn modifiable(self, credentials: Credentials) -> bool {
        let search = self.search_bit(credentials);
        let required = search | search << 1;
        self.mode & required == required
    }

    fn search_bit(self, credentials: Credentials) -> u16 {
        if credentials.uid == self.uid {
            0o100
        } else if credentials.gid == self.gid {
            0o010
        } else {
            0o001
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Geometry,
    Location,
    Header,
    Checksum,
    Identity,
    Mode,
    Extent,
    Full,
}

pub fn encode(
    geometry: Geometry,
    lba: u64,
    directory: RootDirectory,
    leaves: &[Extent],
    index: &[Extent],
    sector: &mut [u8],
) -> Result<(), Error> {
    encode_extents(
        geometry,
        lba,
        directory,
        leaves.iter().copied(),
        index.iter().copied(),
        sector,
    )
}

fn encode_extents(
    geometry: Geometry,
    lba: u64,
    directory: RootDirectory,
    leaves: impl Iterator<Item = Extent> + Clone,
    index: impl Iterator<Item = Extent> + Clone,
    sector: &mut [u8],
) -> Result<(), Error> {
    validate_sector(geometry, lba, sector.len())?;
    validate_mode(directory.mode)?;
    let leaf_count = leaves.clone().count();
    let index_count = index.clone().count();
    let count = leaf_count.checked_add(index_count).ok_or(Error::Full)?;
    if count > (sector.len() - HEADER - CHECKSUM) / RECORD {
        return Err(Error::Full);
    }
    validate_extents(geometry, lba, leaves.clone().chain(index.clone()))?;
    sector.fill(0);
    sector[..8].copy_from_slice(MAGIC);
    sector[8..12].copy_from_slice(&geometry.block_bytes().to_le_bytes());
    sector[12..14].copy_from_slice(&directory.mode.to_le_bytes());
    sector[14] = leaf_count as u8;
    sector[15] = index_count as u8;
    sector[16..24].copy_from_slice(&geometry.block_count().to_le_bytes());
    sector[24..32].copy_from_slice(&lba.to_le_bytes());
    sector[32..40].copy_from_slice(&directory.inode.get().to_le_bytes());
    sector[40..44].copy_from_slice(&directory.uid.to_le_bytes());
    sector[44..48].copy_from_slice(&directory.gid.to_le_bytes());
    let end = HEADER + count * RECORD;
    for (record, extent) in sector[HEADER..end]
        .chunks_exact_mut(RECORD)
        .zip(leaves.chain(index))
    {
        record[..8].copy_from_slice(&extent.start.to_le_bytes());
        record[8..].copy_from_slice(&extent.end.to_le_bytes());
    }
    let checksum = crc32(&sector[..end]);
    sector[end..end + CHECKSUM].copy_from_slice(&checksum.to_le_bytes());
    Ok(())
}

#[derive(Clone, Copy)]
pub(crate) struct PageReplacement {
    pub old_page: u64,
    pub new_page: u64,
}

/// Bounded namespace growth relocates at most one metadata type to two pages.
#[derive(Clone, Copy, Eq, PartialEq)]
pub(crate) enum NamespaceGrowth {
    None,
    Directory,
    Index,
}

impl NamespaceGrowth {
    pub(crate) const fn directory_pages(self) -> u64 {
        1 + matches!(self, Self::Directory) as u64
    }

    pub(crate) const fn index_pages(self) -> u64 {
        1 + matches!(self, Self::Index) as u64
    }
}

pub struct Root<'a> {
    pub directory: RootDirectory,
    leaves: &'a [u8],
    index: &'a [u8],
}

impl<'a> Root<'a> {
    pub fn parse(geometry: Geometry, lba: u64, sector: &'a [u8]) -> Result<Self, Error> {
        validate_sector(geometry, lba, sector.len())?;
        if &sector[..8] != MAGIC {
            return Err(Error::Header);
        }
        let leaves = usize::from(sector[14]);
        let count = leaves + usize::from(sector[15]);
        let end = HEADER + count * RECORD;
        if end + CHECKSUM > sector.len() || sector[end + CHECKSUM..].iter().any(|&byte| byte != 0) {
            return Err(Error::Header);
        }
        if crc32(&sector[..end]).to_le_bytes() != sector[end..end + CHECKSUM] {
            return Err(Error::Checksum);
        }
        if sector[8..12] != geometry.block_bytes().to_le_bytes()
            || sector[16..24] != geometry.block_count().to_le_bytes()
        {
            return Err(Error::Geometry);
        }
        if sector[24..32] != lba.to_le_bytes() {
            return Err(Error::Location);
        }
        let mode = u16::from_le_bytes(sector[12..14].try_into().unwrap());
        validate_mode(mode)?;
        let directory = RootDirectory {
            inode: NonZeroU64::new(read_u64(&sector[32..40])).ok_or(Error::Identity)?,
            uid: u32::from_le_bytes(sector[40..44].try_into().unwrap()),
            gid: u32::from_le_bytes(sector[44..48].try_into().unwrap()),
            mode,
        };
        let records = &sector[HEADER..end];
        validate_extents(
            geometry,
            lba,
            records.chunks_exact(RECORD).map(decode_extent),
        )?;
        let (leaves, index) = records.split_at(leaves * RECORD);
        Ok(Self {
            directory,
            leaves,
            index,
        })
    }

    pub fn directory_extents(&self) -> impl ExactSizeIterator<Item = Extent> + Clone + '_ {
        self.leaves.chunks_exact(RECORD).map(decode_extent)
    }

    pub fn index_extents(&self) -> impl ExactSizeIterator<Item = Extent> + Clone + '_ {
        self.index.chunks_exact(RECORD).map(decode_extent)
    }

    /// Copy this descriptor to a new root, replacing exactly one global-index
    /// page. Leave directory extents and other index pages in logical order.
    /// The caller must reserve both new locations outside retained ownership.
    pub(crate) fn encode_replaced_index_page(
        &self,
        geometry: Geometry,
        root_lba: u64,
        old_page: u64,
        new_page: u64,
        output: &mut [u8],
    ) -> Result<(), Error> {
        self.encode_replaced_index_pages(
            geometry,
            root_lba,
            PageReplacement { old_page, new_page },
            None,
            output,
        )
    }

    /// Relocate one or two distinct index pages in logical order. Reserve
    /// the new locations outside both retained inventories before encoding.
    pub(crate) fn encode_replaced_index_pages(
        &self,
        geometry: Geometry,
        root_lba: u64,
        first: PageReplacement,
        second: Option<PageReplacement>,
        output: &mut [u8],
    ) -> Result<(), Error> {
        let relocated = self.relocated_pages(self.index_extents(), first, second)?;
        encode_extents(
            geometry,
            root_lba,
            self.directory,
            self.directory_extents(),
            relocated,
            output,
        )
    }

    /// Relocate one directory leaf and one index page, optionally growing
    /// exactly one to two consecutive pages while preserving other logical
    /// metadata extents. All new pages must exclude both retained inventories.
    pub(crate) fn encode_replaced_namespace_pages(
        &self,
        geometry: Geometry,
        root_lba: u64,
        directory: PageReplacement,
        index: PageReplacement,
        growth: NamespaceGrowth,
        output: &mut [u8],
    ) -> Result<(), Error> {
        if !self
            .directory_extents()
            .any(|extent| (extent.start..extent.end).contains(&directory.old_page))
            || !self
                .index_extents()
                .any(|extent| (extent.start..extent.end).contains(&index.old_page))
        {
            return Err(Error::Extent);
        }
        let directory_extent = Extent {
            start: directory.new_page,
            end: directory
                .new_page
                .checked_add(growth.directory_pages())
                .ok_or(Error::Extent)?,
        };
        let index_extent = Extent {
            start: index.new_page,
            end: index
                .new_page
                .checked_add(growth.index_pages())
                .ok_or(Error::Extent)?,
        };
        if directory_extent.start < index_extent.end && index_extent.start < directory_extent.end {
            return Err(Error::Extent);
        }
        for replacement in [directory_extent, index_extent] {
            if self
                .directory_extents()
                .chain(self.index_extents())
                .any(|extent| replacement.start < extent.end && extent.start < replacement.end)
            {
                return Err(Error::Extent);
            }
        }
        let leaves = self.directory_extents().flat_map(|extent| {
            split_page_extent(extent, directory.old_page, directory_extent)
                .into_iter()
                .flatten()
        });
        let indices = self.index_extents().flat_map(|extent| {
            split_page_extent(extent, index.old_page, index_extent)
                .into_iter()
                .flatten()
        });
        encode_extents(geometry, root_lba, self.directory, leaves, indices, output)
    }

    /// Relocate one or two directory pages while keeping every other page,
    /// all index extents, and the original logical order. Both new pages
    /// must already be reserved outside both retained inventories.
    pub(crate) fn encode_replaced_directory_pages(
        &self,
        geometry: Geometry,
        root_lba: u64,
        first: PageReplacement,
        second: Option<PageReplacement>,
        output: &mut [u8],
    ) -> Result<(), Error> {
        let relocated = self.relocated_pages(self.directory_extents(), first, second)?;
        encode_extents(
            geometry,
            root_lba,
            self.directory,
            relocated,
            self.index_extents(),
            output,
        )
    }

    // Only sort replacements within a run. The descriptor's logical order
    // must survive even when its runs are in descending physical order.
    fn relocated_pages<'runs>(
        &self,
        selected: impl Iterator<Item = Extent> + Clone + 'runs,
        first: PageReplacement,
        second: Option<PageReplacement>,
    ) -> Result<impl Iterator<Item = Extent> + Clone + 'runs, Error> {
        if second.is_some_and(|replacement| {
            replacement.old_page == first.old_page || replacement.new_page == first.new_page
        }) {
            return Err(Error::Extent);
        }
        let ordered = if second.is_some_and(|replacement| replacement.old_page < first.old_page) {
            [second, Some(first)]
        } else {
            [Some(first), second]
        };
        for replacement in ordered.into_iter().flatten() {
            if !selected
                .clone()
                .any(|extent| (extent.start..extent.end).contains(&replacement.old_page))
                || self
                    .directory_extents()
                    .chain(self.index_extents())
                    .any(|extent| (extent.start..extent.end).contains(&replacement.new_page))
                || replacement.new_page.checked_add(1).is_none()
            {
                return Err(Error::Extent);
            }
        }
        Ok(selected.flat_map(move |extent| {
            // Two replacements in one extent can produce at most five
            // disjoint pieces: prefix, page, middle, page, suffix.
            let mut pieces = [None; 5];
            let mut used = 0;
            let mut start = extent.start;
            for replacement in ordered
                .into_iter()
                .flatten()
                .filter(|replacement| (extent.start..extent.end).contains(&replacement.old_page))
            {
                if start < replacement.old_page {
                    pieces[used] = Some(Extent {
                        start,
                        end: replacement.old_page,
                    });
                    used += 1;
                }
                pieces[used] = Some(Extent {
                    start: replacement.new_page,
                    end: replacement.new_page + 1,
                });
                used += 1;
                start = replacement.old_page + 1;
            }
            if start < extent.end {
                pieces[used] = Some(Extent {
                    start,
                    end: extent.end,
                });
            }
            pieces.into_iter().flatten()
        }))
    }
}

// The caller validates the replacement's non-overflowing end and all
// original descriptor extents. Preserve prefix/suffix logical order.
fn split_page_extent(extent: Extent, old_page: u64, replacement: Extent) -> [Option<Extent>; 3] {
    if !(extent.start..extent.end).contains(&old_page) {
        return [Some(extent), None, None];
    }
    [
        (extent.start < old_page).then_some(Extent {
            start: extent.start,
            end: old_page,
        }),
        Some(replacement),
        (old_page + 1 < extent.end).then_some(Extent {
            start: old_page + 1,
            end: extent.end,
        }),
    ]
}

fn read_u64(bytes: &[u8]) -> u64 {
    u64::from_le_bytes(bytes.try_into().unwrap())
}

fn decode_extent(bytes: &[u8]) -> Extent {
    Extent {
        start: read_u64(&bytes[..8]),
        end: read_u64(&bytes[8..]),
    }
}

fn validate_sector(geometry: Geometry, lba: u64, length: usize) -> Result<(), Error> {
    if geometry.block_bytes() as usize != length {
        return Err(Error::Geometry);
    }
    if !(FIRST_ROOT_LBA..geometry.block_count()).contains(&lba) {
        return Err(Error::Location);
    }
    Ok(())
}

pub(crate) fn validate_mode(mode: u16) -> Result<(), Error> {
    if mode & !0o777 != 0 {
        return Err(Error::Mode);
    }
    Ok(())
}

fn validate_extents(
    geometry: Geometry,
    lba: u64,
    extents: impl Iterator<Item = Extent> + Clone,
) -> Result<(), Error> {
    for (index, current) in extents.clone().enumerate() {
        if current.start < FIRST_ROOT_LBA
            || current.start >= current.end
            || current.end > geometry.block_count()
            || (current.start..current.end).contains(&lba)
            || extents
                .clone()
                .take(index)
                .any(|prior| prior.start < current.end && current.start < prior.end)
        {
            return Err(Error::Extent);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
