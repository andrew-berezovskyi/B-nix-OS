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
const GENERAL_TAG: u8 = 0x3d;
const DIRECTORY_TAG: u8 = 0x3e;
pub(crate) const DIRECTORY_INITIAL_SHA256: &str =
    "45976babc60f96f132eac8d8bf04575c3c456c101d798daf3a2ef1446e9f998c";
pub(crate) const DIRECTORY_PUBLISHED_SHA256: &str =
    "3641d1a855f243827393a5a20982172ae5ab035f34b7161535d03c4d8fdf51fd";
#[cfg(test)]
const DIRECTORY_INTERMEDIATE_SHA256: &str =
    "50e7d9620d977051bc8e83665425c2db7fce3a20d66f4aac97ee456812af7c31";
pub(crate) const GENERAL_INITIAL_SHA256: &str =
    "d2d4eacc1b48e50c995896a1b93289e70f156585402233968726c5d4cc5331e3";
pub(crate) const GENERAL_PUBLISHED_SHA256: &str =
    "6ff145a4f33015e669430881d9f26e35e26c8f2bb6570772e1fc9fe2d645f085";
pub(crate) const GENERAL_RENAME_SHA256: &str =
    "75d7cac50ca01779f0c7ccb08a0c352008ff02c145ee09c16dbf3b3cbbe2c654";
const CREATED: u64 = (1_u64 << 63) | 13;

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

fn apply_creation(committed: &mut [u8], g: Geometry, tag: u8) -> Result {
    inode::encode(
        g,
        17,
        file_metadata(CREATED, 0o640, 0),
        &[],
        sector(committed, 17),
    )
    .map_err(|error| format!("nested creation inode: {error:?}"))?;
    leaf(
        committed,
        15,
        3,
        &[
            record("created", CREATED, Kind::File),
            record("report", 4, Kind::File),
        ],
    )?;
    child_descriptor(committed, g, 16, directory_identity(3, 0o700), 2, 15)?;
    inode_index::encode(
        g,
        18,
        &[
            reference(2, 6),
            reference(3, 16),
            reference(4, 10),
            reference(5, 13),
            reference(CREATED, 17),
        ],
        sector(committed, 18),
    )
    .map_err(|error| format!("nested creation index: {error:?}"))?;
    root(committed, g, 19, 18)?;
    checkpoint(committed, g, guid(tag, 3), 0, 13, 19)?;
    Ok(())
}

fn creation_images() -> Result<(Vec<u8>, Vec<u8>)> {
    let g = geometry(LAST);
    let original = initial_image(g, CREATE_TAG)?;
    let mut committed = original.clone();
    apply_creation(&mut committed, g, CREATE_TAG)?;
    Ok((original, committed))
}

// Independently encode the known three publication trace. No production
// allocation or namespace planner participates in this whole-image oracle.
fn general_images() -> Result<(Vec<u8>, Vec<u8>)> {
    let g = geometry(LAST);
    let mut original = initial_image(g, GENERAL_TAG)?;
    let mut committed = original.clone();
    apply_creation(&mut committed, g, GENERAL_TAG)?;

    for (source, target) in [(11, 20), (12, 21)] {
        let mut data = [0; super::SECTOR];
        data.copy_from_slice(sector(&mut original, source));
        sector(&mut committed, target).copy_from_slice(&data);
    }
    sector(&mut committed, 20)[510..].copy_from_slice(b"ne");
    sector(&mut committed, 21)[..4].copy_from_slice(b"sted");
    file(
        &mut committed,
        g,
        22,
        file_metadata(4, 0o660, 600),
        extent(20, 2),
    )?;
    inode_index::encode(
        g,
        23,
        &[
            reference(2, 6),
            reference(3, 16),
            reference(4, 22),
            reference(5, 13),
            reference(CREATED, 17),
        ],
        sector(&mut committed, 23),
    )
    .map_err(|error| format!("nested general write index: {error:?}"))?;
    root(&mut committed, g, 24, 23)?;
    checkpoint(&mut committed, g, guid(GENERAL_TAG, 3), 1, 14, 24)?;

    leaf(&mut committed, 25, 3, &[record("report", 4, Kind::File)])?;
    child_descriptor(&mut committed, g, 26, directory_identity(3, 0o700), 2, 25)?;
    inode_index::encode(
        g,
        27,
        &[
            reference(2, 6),
            reference(3, 26),
            reference(4, 22),
            reference(5, 13),
        ],
        sector(&mut committed, 27),
    )
    .map_err(|error| format!("nested general unlink index: {error:?}"))?;
    root(&mut committed, g, 28, 27)?;
    checkpoint(&mut committed, g, guid(GENERAL_TAG, 3), 0, 15, 28)?;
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

fn general_rename_images() -> Result<(Vec<u8>, Vec<u8>)> {
    let g = geometry(LAST);
    let original = initial_image(g, GENERAL_TAG)?;
    let mut committed = original.clone();
    leaf(&mut committed, 15, 3, &[record("renamed", 4, Kind::File)])?;
    child_descriptor(&mut committed, g, 16, directory_identity(3, 0o700), 2, 15)?;
    inode_index::encode(
        g,
        17,
        &[
            reference(2, 6),
            reference(3, 16),
            reference(4, 10),
            reference(5, 13),
        ],
        sector(&mut committed, 17),
    )
    .map_err(|error| format!("nested general rename index: {error:?}"))?;
    root(&mut committed, g, 18, 17)?;
    checkpoint(&mut committed, g, guid(GENERAL_TAG, 3), 0, 13, 18)?;
    Ok((original, committed))
}

pub(crate) fn create_general_rename_disk(output: &Path, refusal: bool) -> Result<Disk> {
    let (original, committed) = general_rename_images()?;
    let expected = if refusal { original.clone() } else { committed };
    Disk::create_with_images(output, &original, expected)
}

pub(crate) fn create_general_disk(output: &Path, refusal: bool) -> Result<Disk> {
    let (original, committed) = general_images()?;
    let expected = if refusal { original.clone() } else { committed };
    Disk::create_with_images(output, &original, expected)
}

#[cfg(test)]
fn assert_general_hashes(images: (Vec<u8>, Vec<u8>), published: &str) {
    use std::{
        io::Write,
        process::{Command, Stdio},
    };

    let (initial, committed) = images;
    for (image, expected) in [(&initial, GENERAL_INITIAL_SHA256), (&committed, published)] {
        let mut child = Command::new("sha256sum")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(image).unwrap();
        let result = child.wait_with_output().unwrap();
        assert!(result.status.success());
        let digest = String::from_utf8(result.stdout).unwrap();
        assert_eq!(digest.split_whitespace().next(), Some(expected));
    }
}

#[cfg(test)]
#[test]
fn general_oracle_matches_independent_exact_image_hashes() {
    assert_general_hashes(general_images().unwrap(), GENERAL_PUBLISHED_SHA256);
}

#[cfg(test)]
#[test]
fn general_rename_oracle_matches_independent_exact_image_hashes() {
    assert_general_hashes(general_rename_images().unwrap(), GENERAL_RENAME_SHA256);
}

fn directory_images() -> Result<(Vec<u8>, Vec<u8>, Vec<u8>)> {
    let g = geometry(LAST);
    let original = initial_image(g, DIRECTORY_TAG)?;
    let mut created = original.clone();
    child::encode(
        g,
        17,
        child::Metadata {
            directory: directory_identity(CREATED, 0o750),
            parent: id(3),
        },
        &[],
        sector(&mut created, 17),
    )
    .map_err(|error| format!("nested directory descriptor: {error:?}"))?;
    leaf(
        &mut created,
        15,
        3,
        &[
            record("folder", CREATED, Kind::Directory),
            record("report", 4, Kind::File),
        ],
    )?;
    child_descriptor(&mut created, g, 16, directory_identity(3, 0o700), 2, 15)?;
    inode_index::encode(
        g,
        18,
        &[
            reference(2, 6),
            reference(3, 16),
            reference(4, 10),
            reference(5, 13),
            reference(CREATED, 17),
        ],
        sector(&mut created, 18),
    )
    .map_err(|error| format!("nested directory mkdir index: {error:?}"))?;
    root(&mut created, g, 19, 18)?;
    checkpoint(&mut created, g, guid(DIRECTORY_TAG, 3), 0, 13, 19)?;
    let mut removed = created.clone();
    leaf(&mut removed, 20, 3, &[record("report", 4, Kind::File)])?;
    child_descriptor(&mut removed, g, 21, directory_identity(3, 0o700), 2, 20)?;
    inode_index::encode(
        g,
        22,
        &[
            reference(2, 6),
            reference(3, 21),
            reference(4, 10),
            reference(5, 13),
        ],
        sector(&mut removed, 22),
    )
    .map_err(|error| format!("nested directory rmdir index: {error:?}"))?;
    root(&mut removed, g, 23, 22)?;
    checkpoint(&mut removed, g, guid(DIRECTORY_TAG, 3), 1, 14, 23)?;
    Ok((original, created, removed))
}

pub(crate) fn create_directory_disk(output: &Path, refusal: bool) -> Result<Disk> {
    let (original, _, removed) = directory_images()?;
    let expected = if refusal { original.clone() } else { removed };
    Disk::create_with_images(output, &original, expected)
}

#[cfg(test)]
#[test]
fn directory_oracle_matches_independent_exact_image_hashes() {
    use std::{
        io::Write,
        process::{Command, Stdio},
    };
    let (original, intermediate, published) = directory_images().unwrap();
    for (image, expected) in [
        (&original, DIRECTORY_INITIAL_SHA256),
        (&intermediate, DIRECTORY_INTERMEDIATE_SHA256),
        (&published, DIRECTORY_PUBLISHED_SHA256),
    ] {
        let mut child = Command::new("sha256sum")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(image).unwrap();
        let result = child.wait_with_output().unwrap();
        assert!(result.status.success());
        assert_eq!(
            String::from_utf8(result.stdout)
                .unwrap()
                .split_whitespace()
                .next(),
            Some(expected)
        );
    }
}
