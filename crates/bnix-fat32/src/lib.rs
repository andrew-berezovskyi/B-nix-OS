#![no_std]
#![forbid(unsafe_code)]

//! Bounded read-only access to short-name files in a FAT32 root directory.
//!
//! Mount an exclusively borrowed, stable block device or GPT partition.
//! The caller owns authorization, exact output storage and traversal limits.

mod layout;
use layout::Layout;

use bnix_gpt::{Geometry, block::BlockDevice};
use core::num::NonZeroU32;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FormatError {
    BootSector,
    Geometry,
    Unsupported,
    Cluster,
    FatMirror,
    ChainCycle,
    ChainLength,
    DuplicateName,
}

#[derive(Debug, Eq, PartialEq)]
pub enum Error<E> {
    Device(E),
    ReadLength { expected: usize, actual: usize },
    GeometryChanged,
    Scratch { required: usize },
    Output { required: usize },
    TraversalLimit,
    Format(FormatError),
    NotFound,
    NotFile,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct InvalidShortName;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ShortName([u8; 11]);

impl ShortName {
    /// Accept one ASCII 8.3 component, with an optional extension.
    /// Lowercase letters are normalized to the on-disk uppercase alias.
    pub fn parse(name: &str) -> Result<Self, InvalidShortName> {
        let mut output = [b' '; 11];
        if let Some((base, extension)) = name.split_once('.') {
            copy_name(base, &mut output[..8])?;
            copy_name(extension, &mut output[8..])?;
        } else {
            copy_name(name, &mut output[..8])?;
        }
        Ok(Self(output))
    }
}

fn copy_name(source: &str, target: &mut [u8]) -> Result<(), InvalidShortName> {
    if source.is_empty() || source.len() > target.len() {
        return Err(InvalidShortName);
    }
    for (destination, byte) in target.iter_mut().zip(source.bytes()) {
        if !byte.is_ascii_alphanumeric() && !b"$%'-_@~`!(){}^#&".contains(&byte) {
            return Err(InvalidShortName);
        }
        *destination = byte.to_ascii_uppercase();
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Limits {
    pub root_clusters: NonZeroU32,
    pub file_clusters: NonZeroU32,
}

pub struct Volume<'a, D> {
    device: &'a mut D,
    geometry: Geometry,
    layout: Layout,
}

impl<'a, D: BlockDevice> Volume<'a, D> {
    /// Validate the boot record within the caller's block-device geometry.
    /// Scratch must hold at least one logical sector.
    pub fn mount(device: &'a mut D, scratch: &mut [u8]) -> Result<Self, Error<D::Error>> {
        let geometry = device.geometry();
        let sector = scratch_sector(geometry, scratch)?;
        read_sector(device, geometry, 0, sector)?;
        let layout = Layout::parse(geometry, sector).map_err(Error::Format)?;
        Ok(Self {
            device,
            geometry,
            layout,
        })
    }

    /// Read a root file into a caller-owned buffer and return the file size.
    /// Unused output remains untouched. An I/O or chain error can leave the
    /// written prefix incomplete, and the caller must discard the result.
    pub fn read_root_file(
        &mut self,
        name: ShortName,
        output: &mut [u8],
        scratch: &mut [u8],
        limits: Limits,
    ) -> Result<usize, Error<D::Error>> {
        let sector = scratch_sector(self.geometry, scratch)?;
        let entry = self.find(name, sector, limits.root_clusters)?;
        let length = entry.bytes as usize;
        let destination = output
            .get_mut(..length)
            .ok_or(Error::Output { required: length })?;
        if entry.bytes == 0 {
            if entry.cluster != 0 {
                return Err(Error::Format(FormatError::ChainLength));
            }
            return Ok(0);
        }
        if !self.layout.contains_cluster(entry.cluster) {
            return Err(Error::Format(FormatError::Cluster));
        }
        let cluster_bytes = sector.len() as u64 * self.layout.sectors_per_cluster;
        let expected_clusters = u64::from(entry.bytes).div_ceil(cluster_bytes);
        if expected_clusters > u64::from(self.layout.clusters) {
            return Err(Error::Format(FormatError::ChainLength));
        }
        if expected_clusters > u64::from(limits.file_clusters.get()) {
            return Err(Error::TraversalLimit);
        }

        let mut chain = Chain::new(entry.cluster, limits.file_clusters);
        let mut remaining = destination;
        for index in 0..expected_clusters {
            let cluster = chain.current;
            let link = self.link(cluster, sector)?;
            let last = index + 1 == expected_clusters;
            if link.is_none() != last {
                return Err(Error::Format(FormatError::ChainLength));
            }
            let first = self.layout.first_sector(cluster);
            for offset in 0..self.layout.sectors_per_cluster {
                if remaining.is_empty() {
                    break;
                }
                self.read(first + offset, sector)?;
                let copied = remaining.len().min(sector.len());
                let (portion, tail) = remaining.split_at_mut(copied);
                portion.copy_from_slice(&sector[..copied]);
                remaining = tail;
            }
            if let Some(next) = link {
                chain.advance(next)?;
            }
        }
        Ok(length)
    }

    fn find(
        &mut self,
        name: ShortName,
        sector: &mut [u8],
        limit: NonZeroU32,
    ) -> Result<Entry, Error<D::Error>> {
        let mut chain = Chain::new(self.layout.root, limit);
        let mut found = None;
        loop {
            let cluster = chain.current;
            let next = self.link(cluster, sector)?;
            let first = self.layout.first_sector(cluster);
            for offset in 0..self.layout.sectors_per_cluster {
                self.read(first + offset, sector)?;
                for raw in sector.chunks_exact(32) {
                    if raw[0] == 0 {
                        return found.ok_or(Error::NotFound);
                    }
                    let attributes = raw[11];
                    if raw[0] == 0xe5 || attributes & 0x08 != 0 || raw[..11] != name.0 {
                        continue;
                    }
                    if attributes & 0xd0 != 0 {
                        return Err(Error::NotFile);
                    }
                    let entry = Entry {
                        cluster: (u32::from(le16(raw, 20)) << 16) | u32::from(le16(raw, 26)),
                        bytes: le32(raw, 28),
                    };
                    if found.replace(entry).is_some() {
                        return Err(Error::Format(FormatError::DuplicateName));
                    }
                }
            }
            match next {
                Some(next) => chain.advance(next)?,
                None => return found.ok_or(Error::NotFound),
            }
        }
    }

    fn link(&mut self, cluster: u32, sector: &mut [u8]) -> Result<Option<u32>, Error<D::Error>> {
        let offset = u64::from(cluster) * 4;
        let width = sector.len() as u64;
        let position = (offset % width) as usize;
        let first = self.layout.first_fat + offset / width;
        let mut value = 0;
        for copy in 0..self.layout.fats_to_check {
            self.read(first + u64::from(copy) * self.layout.fat_sectors, sector)?;
            let current = le32(sector, position) & 0x0fff_ffff;
            if copy != 0 && current != value {
                return Err(Error::Format(FormatError::FatMirror));
            }
            value = current;
        }
        if value >= 0x0fff_fff8 {
            Ok(None)
        } else if value == cluster {
            Err(Error::Format(FormatError::ChainCycle))
        } else if self.layout.contains_cluster(value) {
            Ok(Some(value))
        } else {
            Err(Error::Format(FormatError::Cluster))
        }
    }

    fn read(&mut self, lba: u64, sector: &mut [u8]) -> Result<(), Error<D::Error>> {
        if lba >= self.layout.total {
            return Err(Error::Format(FormatError::Geometry));
        }
        read_sector(self.device, self.geometry, lba, sector)
    }
}

struct Entry {
    cluster: u32,
    bytes: u32,
}

struct Chain {
    current: u32,
    anchor: u32,
    span: u32,
    power: u32,
    remaining: u32,
}

impl Chain {
    fn new(first: u32, limit: NonZeroU32) -> Self {
        Self {
            current: first,
            anchor: first,
            span: 0,
            power: 1,
            remaining: limit.get() - 1,
        }
    }

    fn advance<E>(&mut self, next: u32) -> Result<(), Error<E>> {
        if next == self.anchor {
            return Err(Error::Format(FormatError::ChainCycle));
        }
        self.remaining = self.remaining.checked_sub(1).ok_or(Error::TraversalLimit)?;
        self.current = next;
        // Brent's cycle detector uses constant storage and reads each
        // visited FAT link only once, regardless of the caller's budget.
        self.span += 1;
        if self.span == self.power {
            self.anchor = next;
            self.power = self.power.saturating_mul(2);
            self.span = 0;
        }
        Ok(())
    }
}

fn scratch_sector<E>(geometry: Geometry, scratch: &mut [u8]) -> Result<&mut [u8], Error<E>> {
    let required = geometry.block_bytes() as usize;
    scratch
        .get_mut(..required)
        .ok_or(Error::Scratch { required })
}

fn read_sector<D: BlockDevice>(
    device: &mut D,
    expected: Geometry,
    lba: u64,
    sector: &mut [u8],
) -> Result<(), Error<D::Error>> {
    if device.geometry() != expected {
        return Err(Error::GeometryChanged);
    }
    let actual = device
        .read_blocks(lba..lba + 1, sector)
        .map_err(Error::Device)?;
    if actual != sector.len() {
        return Err(Error::ReadLength {
            expected: sector.len(),
            actual,
        });
    }
    Ok(())
}

fn le16(bytes: &[u8], position: usize) -> u16 {
    u16::from_le_bytes(bytes[position..position + 2].try_into().unwrap())
}

fn le32(bytes: &[u8], position: usize) -> u32 {
    u32::from_le_bytes(bytes[position..position + 4].try_into().unwrap())
}

#[cfg(test)]
extern crate std;

#[cfg(test)]
mod tests;
