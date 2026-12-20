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

// The fixture oracle is independent of the range writer and allocator.
const FIXED_RANGE_TAG: u8 = 0x40;
pub(crate) const FIXED_RANGE_INITIAL_SHA256: &str =
    "b264ab35f770510066550c6885221cb4d5a691667e5f869f4093ec2bd36410f5";
pub(crate) const FIXED_RANGE_PUBLISHED_SHA256: &str =
    "c697091c0679cd54513845d27c52c0ad10f870c68f328966f3388b383d9a55cd";

fn fixed_range_images() -> Result<(Vec<u8>, Vec<u8>)> {
    let g = geometry(LAST);
    let mut original = initial_image(g, FIXED_RANGE_TAG)?;
    let mut committed = original.clone();
    let mut first = [0; super::SECTOR];
    first.copy_from_slice(sector(&mut original, 11));
    first[75..80].copy_from_slice(b"RANGE");
    sector(&mut committed, 15).copy_from_slice(&first);
    inode::encode(
        g,
        16,
        file_metadata(4, 0o660, 600),
        &[extent(15, 1), extent(12, 1)],
        sector(&mut committed, 16),
    )
    .map_err(|error| format!("fixed range inode: {error:?}"))?;
    index(&mut committed, g, 17, 16)?;
    root(&mut committed, g, 18, 17)?;
    checkpoint(&mut committed, g, guid(FIXED_RANGE_TAG, 3), 0, 13, 18)?;
    Ok((original, committed))
}

pub(crate) fn create_fixed_range_disk(output: &Path, refusal: bool) -> Result<Disk> {
    let (original, committed) = fixed_range_images()?;
    let expected = if refusal { original.clone() } else { committed };
    Disk::create_with_images(output, &original, expected)
}

#[cfg(test)]
#[test]
fn fixed_range_oracle_preserves_all_predecessor_and_untouched_data_bytes() {
    use bnix_rootfs::Checkpoint;

    let g = geometry(LAST);
    let (initial, committed) = fixed_range_images().unwrap();
    assert_eq!(initial.len(), 4096 * super::SECTOR);
    assert_eq!(committed.len(), initial.len());
    let changed: Vec<_> = initial
        .chunks_exact(super::SECTOR)
        .zip(committed.chunks_exact(super::SECTOR))
        .enumerate()
        .filter_map(|(lba, (old, new))| (old != new).then_some(lba))
        .collect();
    assert_eq!(changed, [64, 79, 80, 81, 82]);
    fn at(image: &[u8], lba: u64) -> &[u8] {
        let start = (super::FIRST + lba) as usize * super::SECTOR;
        &image[start..start + super::SECTOR]
    }
    let mut first = [0; super::SECTOR];
    first.copy_from_slice(at(&initial, 11));
    first[75..80].copy_from_slice(b"RANGE");
    assert_eq!(at(&committed, 15), &first);
    assert_eq!(at(&committed, 12), at(&initial, 12));
    let inode = inode::Inode::parse(g, 16, at(&committed, 16)).unwrap();
    assert_eq!(inode.metadata(), file_metadata(4, 0o660, 600));
    assert!(inode.extents().eq([extent(15, 1), extent(12, 1)]));
    let index = inode_index::Index::parse(g, 17, at(&committed, 17)).unwrap();
    assert!(index.entries().eq([
        reference(2, 6),
        reference(3, 8),
        reference(4, 16),
        reference(5, 13)
    ]));
    let root = volume::Root::parse(g, 18, at(&committed, 18)).unwrap();
    assert_eq!(root.directory, directory_identity(1, 0o750));
    assert!(root.directory_extents().eq([extent(4, 1)]));
    assert!(root.index_extents().eq([extent(17, 1)]));
    let current = Checkpoint::decode(g, at(&committed, 0)).unwrap();
    let retained = Checkpoint::decode(g, at(&committed, 1)).unwrap();
    assert_eq!(
        (current.volume, current.generation, current.root_lba),
        (guid(FIXED_RANGE_TAG, 3), id(13), 18)
    );
    assert_eq!(
        current.root_checksum,
        bnix_rootfs::root_checksum(at(&committed, 18))
    );
    assert_eq!(
        (retained.volume, retained.generation, retained.root_lba),
        (guid(FIXED_RANGE_TAG, 3), id(12), 3)
    );
    assert_eq!(
        retained.root_checksum,
        bnix_rootfs::root_checksum(at(&committed, 3))
    );
    let mut report = at(&committed, 15).to_vec();
    report.extend_from_slice(&at(&committed, 12)[..88]);
    assert_eq!(
        sha256(&report),
        "053a22a35f536dfe6bb847866cb0a5fb216eecf899f294b7d1403d880aa1ffaa"
    );
    assert_image_hashes(
        (initial, committed),
        FIXED_RANGE_INITIAL_SHA256,
        FIXED_RANGE_PUBLISHED_SHA256,
    );
}

#[cfg(test)]
fn sha256(image: &[u8]) -> String {
    use std::{
        io::Write,
        process::{Command, Stdio},
    };
    let mut child = Command::new("sha256sum")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(image).unwrap();
    let result = child.wait_with_output().unwrap();
    assert!(result.status.success());
    String::from_utf8(result.stdout)
        .unwrap()
        .split_whitespace()
        .next()
        .unwrap()
        .to_owned()
}

#[cfg(test)]
fn assert_image_hashes(images: (Vec<u8>, Vec<u8>), initial_digest: &str, published: &str) {
    let (initial, committed) = images;
    assert_eq!(sha256(&initial), initial_digest);
    assert_eq!(sha256(&committed), published);
}

#[cfg(test)]
#[test]
fn general_oracle_matches_independent_exact_image_hashes() {
    assert_image_hashes(
        general_images().unwrap(),
        GENERAL_INITIAL_SHA256,
        GENERAL_PUBLISHED_SHA256,
    );
}

#[cfg(test)]
#[test]
fn general_rename_oracle_matches_independent_exact_image_hashes() {
    assert_image_hashes(
        general_rename_images().unwrap(),
        GENERAL_INITIAL_SHA256,
        GENERAL_RENAME_SHA256,
    );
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

#[cfg(test)]
mod large_fixed_range;
