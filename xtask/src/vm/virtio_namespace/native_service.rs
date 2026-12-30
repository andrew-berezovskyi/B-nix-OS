//! Explicit expected sector contents for eight operations on one disposable volume.

use std::path::Path;

use bnix_gpt::Geometry;
use bnix_rootfs::{
    directory::{self, Entry, Kind},
    inode::{self, Metadata},
    inode_index::{self, Entry as IndexEntry},
    space::Extent,
    volume::{self, RootDirectory, child},
};

use super::{Result, checkpoint, geometry, guid, id, replacement, sector};
use crate::vm::virtio_write::Disk;

const LAST: u64 = 2047;
const TAG: u8 = 0x3a;
const WORK: u64 = (1 << 63) | 13;
const FOLDER: u64 = (1 << 63) | 15;
const TRASH: u64 = (1 << 63) | 18;

fn entry(name: &str, inode: u64, kind: Kind) -> Entry<'_> {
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

fn root_directory(inode: u64) -> RootDirectory {
    RootDirectory {
        inode: id(inode),
        uid: 1001,
        gid: 2002,
        mode: 0o750,
    }
}

fn leaf(image: &mut [u8], lba: u64, entries: &[Entry<'_>]) -> Result {
    directory::encode(id(1), entries, sector(image, lba))
        .map_err(|error| format!("native service leaf: {error:?}").into())
}

fn index(image: &mut [u8], g: Geometry, lba: u64, entries: &[IndexEntry]) -> Result {
    inode_index::encode(g, lba, entries, sector(image, lba))
        .map_err(|error| format!("native service index: {error:?}").into())
}

fn file(
    image: &mut [u8],
    g: Geometry,
    lba: u64,
    file: u64,
    length: u64,
    extents: &[Extent],
) -> Result {
    inode::encode(
        g,
        lba,
        Metadata {
            inode: id(file),
            len_bytes: length,
            uid: 1001,
            gid: 2002,
            mode: 0o640,
        },
        extents,
        sector(image, lba),
    )
    .map_err(|error| format!("native service inode: {error:?}").into())
}

fn publish(
    image: &mut [u8],
    g: Geometry,
    generation: u64,
    root: u64,
    leaf: u64,
    index: u64,
) -> Result {
    volume::encode(
        g,
        root,
        root_directory(1),
        &[Extent {
            start: leaf,
            end: leaf + 1,
        }],
        &[Extent {
            start: index,
            end: index + 1,
        }],
        sector(image, root),
    )
    .map_err(|error| format!("native service root: {error:?}"))?;
    checkpoint(image, g, guid(TAG, 3), 1 - generation % 2, generation, root)
}

fn images() -> Result<(Vec<u8>, Vec<Vec<u8>>)> {
    let g = geometry(LAST);
    let initial = replacement::original_image_for(g, TAG, LAST)?;
    let mut image = initial.clone();
    let mut history = Vec::with_capacity(8);
    let report = entry("report", 9, Kind::File);
    let work = entry("work", WORK, Kind::File);
    let folder = entry("folder", FOLDER, Kind::Directory);
    let renamed = entry("renamed", WORK, Kind::File);
    let trash = entry("trash", TRASH, Kind::File);
    let report_ref = reference(9, 11);

    file(&mut image, g, 16, WORK, 0, &[])?;
    leaf(&mut image, 14, &[report, work])?;
    index(&mut image, g, 15, &[report_ref, reference(WORK, 16)])?;
    publish(&mut image, g, 13, 17, 14, 15)?;
    history.push(image.clone());

    sector(&mut image, 2).fill(0);
    sector(&mut image, 2)[..5].copy_from_slice(b"HELLO");
    file(&mut image, g, 3, WORK, 5, &[Extent { start: 2, end: 3 }])?;
    let work_ref = reference(WORK, 3);
    index(&mut image, g, 4, &[report_ref, work_ref])?;
    publish(&mut image, g, 14, 5, 14, 4)?;
    history.push(image.clone());

    child::encode(
        g,
        8,
        child::Metadata {
            directory: root_directory(FOLDER),
            parent: id(1),
        },
        &[],
        sector(&mut image, 8),
    )
    .map_err(|error| format!("native service child: {error:?}"))?;
    leaf(&mut image, 6, &[folder, report, work])?;
    let folder_ref = reference(FOLDER, 8);
    index(&mut image, g, 7, &[report_ref, work_ref, folder_ref])?;
    publish(&mut image, g, 15, 9, 6, 7)?;
    history.push(image.clone());

    sector(&mut image, 15).fill(0);
    sector(&mut image, 16).fill(0);
    sector(&mut image, 15)[..5].copy_from_slice(b"HELLO");
    sector(&mut image, 15)[509..].copy_from_slice(b"RAN");
    sector(&mut image, 16)[..2].copy_from_slice(b"GE");
    file(
        &mut image,
        g,
        17,
        WORK,
        514,
        &[Extent { start: 15, end: 17 }],
    )?;
    let work_ref = reference(WORK, 17);
    index(&mut image, g, 18, &[report_ref, work_ref, folder_ref])?;
    publish(&mut image, g, 16, 19, 6, 18)?;
    history.push(image.clone());

    leaf(&mut image, 4, &[folder, renamed, report])?;
    publish(&mut image, g, 17, 5, 4, 18)?;
    history.push(image.clone());

    file(&mut image, g, 22, TRASH, 0, &[])?;
    leaf(&mut image, 20, &[folder, renamed, report, trash])?;
    index(
        &mut image,
        g,
        21,
        &[report_ref, work_ref, folder_ref, reference(TRASH, 22)],
    )?;
    publish(&mut image, g, 18, 23, 20, 21)?;
    history.push(image.clone());

    leaf(&mut image, 24, &[folder, renamed, report])?;
    index(&mut image, g, 25, &[report_ref, work_ref, folder_ref])?;
    publish(&mut image, g, 19, 26, 24, 25)?;
    history.push(image.clone());

    leaf(&mut image, 2, &[renamed, report])?;
    index(&mut image, g, 3, &[report_ref, work_ref])?;
    publish(&mut image, g, 20, 4, 2, 3)?;
    history.push(image);
    Ok((initial, history))
}

pub(crate) fn create_disk(output: &Path) -> Result<Disk> {
    let (initial, mut history) = images()?;
    let expected = history.pop().ok_or("missing final native service oracle")?;
    Disk::create_with_images(output, &initial, expected)
}

pub(crate) fn restart_disk(output: &Path) -> Result<(Disk, Vec<Vec<u8>>)> {
    let (initial, history) = images()?;
    let expected = history
        .last()
        .ok_or("missing native service history")?
        .clone();
    Ok((
        Disk::create_with_images(output, &initial, expected)?,
        history,
    ))
}

/// Complete checkpoint alternatives for step two, the first HELLO write.
/// The four relative stage blocks replace sectors of the retired generation
/// seven tree. Slot zero still selects generation thirteen in the prefix.
pub(crate) fn second_barrier() -> Result<[Vec<u8>; 2]> {
    let (_, mut history) = images()?;
    let (before, after) = history.split_at_mut(1);
    let mut staged = before[0].clone();
    for block in 2..=5 {
        sector(&mut staged, block).copy_from_slice(sector(&mut after[0], block));
    }
    let mut published = staged.clone();
    sector(&mut published, 1).copy_from_slice(sector(&mut after[0], 1));
    if published != after[0] || staged == published || staged == before[0] {
        return Err("unexpected second publication footprint".into());
    }
    Ok([staged, published])
}

/// Both possible complete checkpoint states after the seventh operation.
/// In the older state only the three staged sectors may differ from step 6.
pub(crate) fn seventh_barrier() -> Result<[Vec<u8>; 2]> {
    let (_, mut history) = images()?;
    let (before, after) = history.split_at_mut(6);
    let mut staged = before[5].clone();
    for block in 24..=26 {
        sector(&mut staged, block).copy_from_slice(sector(&mut after[0], block));
    }
    let mut published = staged.clone();
    sector(&mut published, 0).copy_from_slice(sector(&mut after[0], 0));
    if published != after[0] || staged == published || staged == before[5] {
        return Err("unexpected seventh publication footprint".into());
    }
    Ok([staged, published])
}

#[cfg(test)]
fn changed(left: &[u8], right: &[u8]) -> Vec<usize> {
    assert_eq!(left.len(), right.len());
    assert!(left.len().is_multiple_of(super::SECTOR));
    left.chunks_exact(super::SECTOR)
        .zip(right.chunks_exact(super::SECTOR))
        .enumerate()
        .filter_map(|(i, (a, b))| (a != b).then_some(i))
        .collect()
}

#[cfg(test)]
#[test]
fn second_stage_preserves_creation_and_the_retained_report_before_slot_one() {
    use bnix_rootfs::{Checkpoint, root_checksum};

    let [mut staged, mut published] = second_barrier().unwrap();
    let (_, history) = images().unwrap();
    assert_eq!(changed(&history[0], &staged), [66, 67, 68, 69]);
    assert_eq!(changed(&staged, &published), [65]);
    assert_eq!(published, history[1]);
    let mut payload = [0; super::SECTOR];
    payload[..5].copy_from_slice(b"HELLO");
    assert_eq!(sector(&mut staged, 2), payload);

    // Decode both physical records including the unmodified peer and its
    // actual root. The new data is unreachable while generation 12 survives.
    for (image, other) in [(&mut staged, (12, 8)), (&mut published, (14, 5))] {
        for (slot, point) in [(0, (13, 17)), (1, other)] {
            let record = Checkpoint::decode(geometry(LAST), sector(image, slot)).unwrap();
            assert_eq!(record.volume, guid(TAG, 3));
            assert_eq!((record.generation.get(), record.root_lba), point);
            assert_eq!(record.root_checksum, root_checksum(sector(image, point.1)));
        }
    }
}

#[cfg(test)]
#[test]
fn seventh_stage_retains_both_slots_until_only_the_older_slot_is_replaced() {
    let [staged, published] = seventh_barrier().unwrap();
    let (_, history) = images().unwrap();
    assert_eq!(changed(&history[5], &staged), [88, 89, 90]);
    assert_eq!(changed(&staged, &published), [64]);
    assert_eq!(published, history[6]);
}

pub(crate) fn refusal_disk(output: &Path) -> Result<Disk> {
    let (initial, _) = images()?;
    Disk::create_with_images(output, &initial, initial.clone())
}
