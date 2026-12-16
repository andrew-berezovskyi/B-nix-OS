//! Offline inspection of a read-only GPT image and its current root namespace.

use std::{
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
use bnix_rootfs::{
    inventory::{self, DirectoryJob, Node},
    recover,
    space::Extent,
};

use crate::Result;

const MAX_GPT_BYTES: usize = 1024 * 1024;
const MAX_LEAF_BLOCKS: u32 = 4096;
const MAX_NODES: usize = 8192;
const MAX_CLAIMS: usize = 32768;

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
        "Root metadata verified: gpt={:?} checkpoint={} generation={} other={} directories={} files={} file_bytes={} owned_blocks={}",
        gpt.copies,
        report.slot,
        report.generation,
        report.other,
        report.directories,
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
    directories: usize,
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
    let peer = recovered.other.as_ref().ok().copied();
    let summary = inventory::scan(
        device,
        checkpoint,
        peer,
        inventory::Scratch {
            nodes: &mut vec![Node::default(); MAX_NODES],
            jobs: &mut vec![DirectoryJob::default(); MAX_NODES],
            claims: &mut vec![Extent { start: 0, end: 0 }; MAX_CLAIMS],
            root: &mut scratch,
            leaf: &mut vec![0; geometry.block_bytes() as usize],
            inode: &mut vec![0; geometry.block_bytes() as usize],
        },
        MAX_LEAF_BLOCKS,
    )
    .map_err(|error| format!("root inventory: {error:?}"))?;
    Ok(Report {
        slot: recovered.slot,
        generation: checkpoint.generation,
        other: format!("{:?}", recovered.other.map(|previous| previous.generation)),
        directories: summary.directories,
        files: summary.files,
        file_bytes: summary.file_bytes,
        owned_blocks: summary.owned_blocks,
    })
}

#[cfg(test)]
mod tests;
