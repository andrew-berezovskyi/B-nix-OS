extern crate std;

use super::*;
use crate::directory::{Entry, encode};
use core::ops::Range;
use std::{
    format,
    fs::{self, File, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    path::PathBuf,
    string::String,
    time::{SystemTime, UNIX_EPOCH},
    vec::Vec,
};

const SECTOR: usize = 512;

fn inode(id: u64) -> NonZeroU64 {
    NonZeroU64::new(id).unwrap()
}

fn budget(blocks: u32) -> NonZeroU32 {
    NonZeroU32::new(blocks).unwrap()
}

struct ScratchImage(PathBuf);

impl Drop for ScratchImage {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

struct ReadOnlyImage(File);

impl BlockDevice for ReadOnlyImage {
    type Error = std::io::Error;

    fn geometry(&self) -> Geometry {
        Geometry::new(SECTOR as u32, 64).unwrap()
    }

    fn read_blocks(&mut self, lbas: Range<u64>, bytes: &mut [u8]) -> Result<usize, Self::Error> {
        assert_eq!(lbas.end - lbas.start, 1);
        self.0.seek(SeekFrom::Start(lbas.start * SECTOR as u64))?;
        self.0.read_exact(bytes)?;
        Ok(bytes.len())
    }
}

#[test]
fn looks_up_one_thousand_entries_from_a_reopened_fragmented_image() {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let path =
        std::env::temp_dir().join(format!("bnix-directory-{}-{nonce}.raw", std::process::id()));
    let mut disk = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .unwrap();
    let image = ScratchImage(path);
    disk.set_len(64 * SECTOR as u64).unwrap();
    let names: Vec<String> = (0..1000).map(|index| format!("entry-{index:04}")).collect();
    let entries: Vec<_> = names
        .iter()
        .enumerate()
        .map(|(index, name)| Entry {
            inode: inode(index as u64 + 2),
            kind: Kind::File,
            name,
        })
        .collect();
    let extents = [Extent { start: 32, end: 53 }, Extent { start: 4, end: 25 }];
    let mut sector = [0; SECTOR];
    let lbas = extents.iter().flat_map(|extent| extent.start..extent.end);
    assert_eq!(lbas.clone().count(), entries.chunks(24).len());
    for (lba, leaf) in lbas.zip(entries.chunks(24)) {
        encode(inode(1), leaf, &mut sector).unwrap();
        disk.seek(SeekFrom::Start(lba * SECTOR as u64)).unwrap();
        disk.write_all(&sector).unwrap();
    }
    disk.sync_all().unwrap();
    drop(disk);
    let mut reopened = ReadOnlyImage(File::open(&image.0).unwrap());
    let found = lookup(
        &mut reopened,
        inode(1),
        &extents,
        budget(42),
        "entry-0999",
        &mut sector,
    )
    .unwrap();
    assert_eq!(
        found,
        Some(InodeRef {
            inode: inode(1001),
            kind: Kind::File
        })
    );
    let absent = lookup(
        &mut reopened,
        inode(1),
        &extents,
        budget(42),
        "missing",
        &mut sector,
    )
    .unwrap();
    assert_eq!(absent, None);
}

struct MemoryDisk {
    leaves: [[u8; SECTOR]; 2],
    reads: usize,
}

impl BlockDevice for MemoryDisk {
    type Error = ();

    fn geometry(&self) -> Geometry {
        Geometry::new(SECTOR as u32, 4).unwrap()
    }

    fn read_blocks(&mut self, lbas: Range<u64>, bytes: &mut [u8]) -> Result<usize, Self::Error> {
        self.reads += 1;
        bytes.copy_from_slice(&self.leaves[lbas.start as usize - 2]);
        Ok(bytes.len())
    }
}

#[test]
fn early_match_waits_for_later_owner_and_order_validation() {
    let mut device = MemoryDisk {
        leaves: [[0; SECTOR]; 2],
        reads: 0,
    };
    let first = Entry {
        inode: inode(2),
        kind: Kind::Directory,
        name: "first",
    };
    encode(inode(1), &[first], &mut device.leaves[0]).unwrap();
    encode(inode(3), &[], &mut device.leaves[1]).unwrap();
    let extents = [Extent { start: 2, end: 4 }];
    let mut scratch = [0; SECTOR];
    assert_eq!(
        lookup(
            &mut device,
            inode(1),
            &extents,
            budget(2),
            "first",
            &mut scratch
        ),
        Err(Error::WrongOwner { lba: 3 })
    );
    encode(inode(1), &[first], &mut device.leaves[1]).unwrap();
    assert_eq!(
        lookup(
            &mut device,
            inode(1),
            &extents,
            budget(2),
            "first",
            &mut scratch
        ),
        Err(Error::UnorderedLeaves { lba: 3 })
    );
}

#[test]
fn overlapping_reserved_and_unbounded_requests_do_not_read_the_device() {
    let mut device = MemoryDisk {
        leaves: [[0; SECTOR]; 2],
        reads: 0,
    };
    let extent = Extent { start: 2, end: 4 };
    let mut scratch = [0; SECTOR];
    assert_eq!(
        lookup(
            &mut device,
            inode(1),
            &[extent],
            budget(1),
            "first",
            &mut scratch
        ),
        Err(Error::Budget)
    );
    assert_eq!(
        lookup(
            &mut device,
            inode(1),
            &[extent, Extent { start: 3, end: 4 }],
            budget(3),
            "first",
            &mut scratch
        ),
        Err(Error::InvalidExtent)
    );
    assert_eq!(
        lookup(
            &mut device,
            inode(1),
            &[Extent { start: 1, end: 2 }],
            budget(1),
            "first",
            &mut scratch
        ),
        Err(Error::InvalidExtent)
    );
    assert_eq!(device.reads, 0);
}
