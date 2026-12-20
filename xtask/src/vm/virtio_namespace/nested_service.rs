//! Whole-image oracles for explicitly authorized nested file publications.

use std::path::Path;

use bnix_gpt::Geometry;
use bnix_rootfs::{
    directory::{self, Entry, Kind},
    inode::{self, Metadata},
    inode_index::{self, Entry as IndexEntry},
    space::Extent,
    volume::{self, RootDirectory, child},
};

use super::{Result, checkpoint, geometry, guid, id, partition_image, sector};
use crate::vm::virtio_write::Disk;

const LAST: u64 = 2047;
const TAG: u8 = 0x3b;
const CREATE_TAG: u8 = 0x3c;

fn extent(start: u64, length: u64) -> Extent {
    Extent {
        start,
        end: start + length,
    }
}

fn directory_identity(inode: u64, mode: u16) -> RootDirectory {
    RootDirectory {
        inode: id(inode),
        uid: 1001,
        gid: 2002,
        mode,
    }
}

fn record(name: &str, inode: u64, kind: Kind) -> Entry<'_> {
    Entry {
        name,
        inode: id(inode),
        kind,
    }
}

fn reference(inode: u64, metadata_lba: u64) -> IndexEntry {
    IndexEntry {
        inode: id(inode),
        metadata_lba,
    }
}

fn root(image: &mut [u8], g: Geometry, lba: u64, index: u64) -> Result {
    volume::encode(
        g,
        lba,
        directory_identity(1, 0o750),
        &[extent(4, 1)],
        &[extent(index, 1)],
        sector(image, lba),
    )
    .map_err(|error| format!("nested fixture root: {error:?}").into())
}

fn leaf(image: &mut [u8], lba: u64, owner: u64, entries: &[Entry<'_>]) -> Result {
    directory::encode(id(owner), entries, sector(image, lba))
        .map_err(|error| format!("nested fixture leaf: {error:?}").into())
}

fn child_descriptor(
    image: &mut [u8],
    g: Geometry,
    lba: u64,
    directory: RootDirectory,
    parent: u64,
    leaf_lba: u64,
) -> Result {
    child::encode(
        g,
        lba,
        child::Metadata {
            directory,
            parent: id(parent),
        },
        &[extent(leaf_lba, 1)],
        sector(image, lba),
    )
    .map_err(|error| format!("nested fixture child: {error:?}").into())
}

fn file(image: &mut [u8], g: Geometry, lba: u64, metadata: Metadata, data: Extent) -> Result {
    inode::encode(g, lba, metadata, &[data], sector(image, lba))
        .map_err(|error| format!("nested fixture inode: {error:?}").into())
}

fn file_metadata(inode: u64, mode: u16, len_bytes: u64) -> Metadata {
    Metadata {
        inode: id(inode),
        len_bytes,
        uid: 1001,
        gid: 2002,
        mode,
    }
}

fn index(image: &mut [u8], g: Geometry, lba: u64, report: u64) -> Result {
    inode_index::encode(
        g,
        lba,
        &[
            reference(2, 6),
            reference(3, 8),
            reference(4, report),
            reference(5, 13),
        ],
        sector(image, lba),
    )
    .map_err(|error| format!("nested fixture index: {error:?}").into())
}

fn initial_image(g: Geometry, tag: u8) -> Result<Vec<u8>> {
    let mut original = partition_image(tag, LAST);
    root(&mut original, g, 2, 5)?;
    root(&mut original, g, 3, 5)?;
    leaf(
        &mut original,
        4,
        1,
        &[
            record("docs", 2, Kind::Directory),
            record("sibling", 5, Kind::File),
        ],
    )?;
    index(&mut original, g, 5, 10)?;
    child_descriptor(&mut original, g, 6, directory_identity(2, 0o710), 1, 7)?;
    leaf(&mut original, 7, 2, &[record("notes", 3, Kind::Directory)])?;
    child_descriptor(&mut original, g, 8, directory_identity(3, 0o700), 2, 9)?;
    leaf(&mut original, 9, 3, &[record("report", 4, Kind::File)])?;
    let report = file_metadata(4, 0o660, 600);
    file(&mut original, g, 10, report, extent(11, 2))?;
    file(
        &mut original,
        g,
        13,
        file_metadata(5, 0o640, 5),
        extent(14, 1),
    )?;
    sector(&mut original, 14)[..5].copy_from_slice(b"guard");
    for offset in 0..600 {
        sector(&mut original, 11 + (offset / super::SECTOR) as u64)[offset % super::SECTOR] =
            (offset as u8).wrapping_mul(17).wrapping_add(0x42);
    }
    checkpoint(&mut original, g, guid(tag, 3), 0, 7, 2)?;
    checkpoint(&mut original, g, guid(tag, 3), 1, 12, 3)?;
    Ok(original)
}

fn images() -> Result<(Vec<u8>, Vec<u8>)> {
    let g = geometry(LAST);
    let mut original = initial_image(g, TAG)?;
    let mut committed = original.clone();
    for (source, target) in [(11, 15), (12, 16)] {
        let mut data = [0; super::SECTOR];
        data.copy_from_slice(sector(&mut original, source));
        sector(&mut committed, target).copy_from_slice(&data);
    }
    sector(&mut committed, 15)[510..].copy_from_slice(b"ne");
    sector(&mut committed, 16)[..4].copy_from_slice(b"sted");
    file(
        &mut committed,
        g,
        17,
        file_metadata(4, 0o660, 600),
        extent(15, 2),
    )?;
    index(&mut committed, g, 18, 17)?;
    root(&mut committed, g, 19, 18)?;
    checkpoint(&mut committed, g, guid(TAG, 3), 0, 13, 19)?;
    Ok((original, committed))
}

fn creation_images() -> Result<(Vec<u8>, Vec<u8>)> {
    let g = geometry(LAST);
    let original = initial_image(g, CREATE_TAG)?;
    let mut committed = original.clone();
    let created = (1_u64 << 63) | 13;
    inode::encode(
        g,
        17,
        file_metadata(created, 0o640, 0),
        &[],
        sector(&mut committed, 17),
    )
    .map_err(|error| format!("nested creation inode: {error:?}"))?;
    leaf(
        &mut committed,
        15,
        3,
        &[
            record("created", created, Kind::File),
            record("report", 4, Kind::File),
        ],
    )?;
    child_descriptor(&mut committed, g, 16, directory_identity(3, 0o700), 2, 15)?;
    inode_index::encode(
        g,
        18,
        &[
            reference(2, 6),
            reference(3, 16),
            reference(4, 10),
            reference(5, 13),
            reference(created, 17),
        ],
        sector(&mut committed, 18),
    )
    .map_err(|error| format!("nested creation index: {error:?}"))?;
    root(&mut committed, g, 19, 18)?;
    checkpoint(&mut committed, g, guid(CREATE_TAG, 3), 0, 13, 19)?;
    Ok((original, committed))
}

pub(crate) fn create_disk(output: &Path, refusal: bool) -> Result<Disk> {
    let (original, committed) = images()?;
    let expected = if refusal { original.clone() } else { committed };
    Disk::create_with_images(output, &original, expected)
}

pub(crate) fn create_nested_file_disk(output: &Path, refusal: bool) -> Result<Disk> {
    let (original, committed) = creation_images()?;
    let expected = if refusal { original.clone() } else { committed };
    Disk::create_with_images(output, &original, expected)
}
