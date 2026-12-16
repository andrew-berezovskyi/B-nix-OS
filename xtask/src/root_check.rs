//! Offline inspection of a read-only GPT image and its current root namespace.

use std::{
    collections::BTreeMap,
    fs::{File, OpenOptions},
    io::{self, Read, Seek, SeekFrom},
    num::NonZeroU64,
    ops::Range,
    os::{fd::AsRawFd, unix::fs::OpenOptionsExt},
    path::Path,
};

use bnix_gpt::{
    Geometry,
    block::{self, BlockDevice, partition::PartitionDevice},
};
use bnix_initramfs::crc32;
use bnix_rootfs::{
    directory::{Directory, Kind},
    inode::Inode,
    inode_index::Index,
    recover,
    volume::Root,
};

use crate::Result;

const MAX_GPT_BYTES: usize = 1024 * 1024;
const MAX_LEAF_BLOCKS: u64 = 4096;
const MAX_FILES: usize = 8192;

pub(super) fn run(path: &Path, sector: u32, partition_id: &str, volume_id: &str) -> Result {
    let partition_id = parse_id(partition_id)?;
    let volume_id = parse_id(volume_id)?;
    let mut image = RawImage::open(path, sector)?;
    let original = image.file.metadata()?;
    let mut header = vec![0; sector as usize];
    let mut primary = vec![0; MAX_GPT_BYTES];
    let mut backup = vec![0; MAX_GPT_BYTES];
    let gpt = block::discover(&mut image, &mut header, &mut primary, &mut backup)
        .map_err(|error| format!("GPT discovery: {error:?}"))?;
    let partition = gpt
        .table
        .iter()
        .find(|entry| entry.unique_guid == partition_id)
        .ok_or("requested GPT partition ID is absent")?;
    let mut volume = PartitionDevice::new(&mut image, partition)
        .map_err(|error| format!("root partition: {error:?}"))?;
    let report = check(&mut volume, volume_id)?;
    let current = image.file.metadata()?;
    if original.len() != current.len() || original.modified()? != current.modified()? {
        return Err("image changed during inspection".into());
    }
    println!(
        "Root metadata verified: gpt={:?} checkpoint={} generation={} other={} files={} file_bytes={} owned_blocks={}",
        gpt.copies,
        report.slot,
        report.generation,
        report.other,
        report.files,
        report.file_bytes,
        report.owned_blocks,
    );
    Ok(())
}

fn parse_id(value: &str) -> Result<[u8; 16]> {
    if value.len() != 32 || !value.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err("IDs must contain exactly 32 hexadecimal digits in disk byte order".into());
    }
    let mut id = [0; 16];
    for (index, pair) in id.iter_mut().enumerate() {
        *pair = u8::from_str_radix(&value[index * 2..index * 2 + 2], 16)?;
    }
    Ok(id)
}

struct RawImage {
    file: File,
    geometry: Geometry,
}

impl RawImage {
    fn open(path: &Path, sector: u32) -> Result<Self> {
        // Linux O_PATH pins the inode without opening a device or blocking on
        // a FIFO. O_NOFOLLOW lets the metadata check reject symlinks as well.
        const O_PATH: i32 = 0o10_000_000;
        const O_NOFOLLOW: i32 = 0o400_000;
        let pinned = OpenOptions::new()
            .read(true)
            .custom_flags(O_PATH | O_NOFOLLOW)
            .open(path)?;
        let metadata = pinned.metadata()?;
        if !metadata.is_file() {
            return Err("input must be a regular raw image file".into());
        }
        let length = metadata.len();
        let bytes = u64::from(sector);
        if sector == 0 || length % bytes != 0 {
            return Err("image length is not an exact number of sectors".into());
        }
        let geometry = Geometry::new(sector, length / bytes)
            .map_err(|error| format!("image geometry: {error:?}"))?;
        let file = File::open(format!("/proc/self/fd/{}", pinned.as_raw_fd()))?;
        Ok(Self { file, geometry })
    }
}

impl BlockDevice for RawImage {
    type Error = io::Error;

    fn geometry(&self) -> Geometry {
        self.geometry
    }

    fn read_blocks(&mut self, lbas: Range<u64>, bytes: &mut [u8]) -> io::Result<usize> {
        let sector = u64::from(self.geometry.block_bytes());
        if lbas.start >= lbas.end
            || lbas.end > self.geometry.block_count()
            || (lbas.end - lbas.start) * sector != bytes.len() as u64
        {
            return Err(io::Error::other("bad raw image transfer range"));
        }
        self.file.seek(SeekFrom::Start(lbas.start * sector))?;
        self.file.read_exact(bytes)?;
        Ok(bytes.len())
    }
}

#[derive(Debug)]
struct Report {
    slot: u8,
    generation: NonZeroU64,
    other: String,
    files: usize,
    file_bytes: u64,
    owned_blocks: u64,
}

fn check<D: BlockDevice>(device: &mut D, volume: [u8; 16]) -> Result<Report>
where
    D::Error: std::fmt::Debug,
{
    let geometry = device.geometry();
    let mut scratch = vec![0; geometry.block_bytes() as usize];
    let recovered =
        recover(device, &mut scratch).map_err(|error| format!("root recovery: {error:?}"))?;
    let checkpoint = recovered.checkpoint;
    if checkpoint.volume != volume {
        return Err("selected checkpoint has a different volume ID".into());
    }
    read_sector(device, checkpoint.root_lba, &mut scratch)?;
    if crc32(&scratch) != checkpoint.root_checksum {
        return Err("current root changed after checkpoint recovery".into());
    }
    let root = Root::parse(geometry, checkpoint.root_lba, &scratch)
        .map_err(|error| format!("root descriptor: {error:?}"))?;
    let leaves = root.directory_extents().collect::<Vec<_>>();
    let indexes = root.index_extents().collect::<Vec<_>>();
    let root_id = root.directory.inode;

    let mut owners = Owners::default();
    owners.claim(0..2)?;
    owners.claim(checkpoint.root_lba..checkpoint.root_lba + 1)?;
    if let Ok(previous) = &recovered.other {
        if previous.root_lba != checkpoint.root_lba {
            owners.claim(previous.root_lba..previous.root_lba + 1)?;
        }
    }
    let mut leaf_blocks = 0_u64;
    for extent in leaves.iter().chain(&indexes) {
        owners.claim(extent.start..extent.end)?;
        leaf_blocks += extent.end - extent.start;
    }
    if leaf_blocks > MAX_LEAF_BLOCKS {
        return Err("root directory and index exceed the checker block budget".into());
    }

    let mut indexed = BTreeMap::new();
    let mut previous = None;
    for lba in indexes
        .into_iter()
        .flat_map(|extent| extent.start..extent.end)
    {
        read_sector(device, lba, &mut scratch)?;
        let index = Index::parse(geometry, lba, &scratch)
            .map_err(|error| format!("index sector {lba}: {error:?}"))?;
        for entry in index.entries() {
            if indexed.len() == MAX_FILES {
                return Err("inode index exceeds the checker file budget".into());
            }
            if entry.inode == root_id || previous.is_some_and(|prior| prior >= entry.inode) {
                return Err("invalid inode or order across index sectors".into());
            }
            owners.claim(entry.metadata_lba..entry.metadata_lba + 1)?;
            indexed.insert(entry.inode, entry.metadata_lba);
            previous = Some(entry.inode);
        }
    }
    let files = indexed.len();
    let mut inode_scratch = vec![0; scratch.len()];
    let mut previous_name = String::new();
    let mut file_bytes = 0_u64;
    for lba in leaves
        .into_iter()
        .flat_map(|extent| extent.start..extent.end)
    {
        read_sector(device, lba, &mut scratch)?;
        let directory = Directory::parse(&scratch)
            .map_err(|error| format!("directory sector {lba}: {error:?}"))?;
        if directory.owner() != root_id {
            return Err(format!("directory sector {lba} has the wrong owner").into());
        }
        for entry in directory.entries() {
            if entry.name <= previous_name.as_str() {
                return Err("invalid name order across directory sectors".into());
            }
            if entry.kind != Kind::File {
                return Err("nested directories require a newer root checker".into());
            }
            let location = indexed
                .remove(&entry.inode)
                .ok_or_else(|| format!("missing or multiply named inode {}", entry.inode))?;
            read_sector(device, location, &mut inode_scratch)?;
            let inode = Inode::parse(geometry, location, &inode_scratch)
                .map_err(|error| format!("inode sector {location}: {error:?}"))?;
            if inode.metadata().inode != entry.inode {
                return Err(format!("inode sector {location} has the wrong identity").into());
            }
            for extent in inode.extents() {
                owners.claim(extent.start..extent.end)?;
            }
            file_bytes = file_bytes
                .checked_add(inode.metadata().len_bytes)
                .ok_or("total file length overflow")?;
            previous_name.clear();
            previous_name.push_str(entry.name);
        }
    }
    if !indexed.is_empty() {
        return Err(format!("{} unreferenced inode index entries", indexed.len()).into());
    }
    Ok(Report {
        slot: recovered.slot,
        generation: checkpoint.generation,
        other: format!("{:?}", recovered.other.map(|previous| previous.generation)),
        files,
        file_bytes,
        owned_blocks: owners.blocks,
    })
}

fn read_sector<D: BlockDevice>(device: &mut D, lba: u64, bytes: &mut [u8]) -> Result
where
    D::Error: std::fmt::Debug,
{
    let count = device
        .read_blocks(lba..lba + 1, bytes)
        .map_err(|error| format!("read sector {lba}: {error:?}"))?;
    if count != bytes.len() {
        return Err(format!("short read of sector {lba}: {count} bytes").into());
    }
    Ok(())
}

#[derive(Default)]
struct Owners {
    by_start: BTreeMap<u64, u64>,
    blocks: u64,
}

impl Owners {
    fn claim(&mut self, range: Range<u64>) -> Result {
        if self
            .by_start
            .range(..range.end)
            .next_back()
            .is_some_and(|(_, end)| *end > range.start)
        {
            return Err(format!(
                "overlapping ownership at sectors {}..{}",
                range.start, range.end
            )
            .into());
        }
        self.blocks += range.end - range.start;
        self.by_start.insert(range.start, range.end);
        Ok(())
    }
}

#[cfg(test)]
mod tests;
