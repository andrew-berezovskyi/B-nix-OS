//! Disposable storage images with known namespace ownership and payloads.

#[cfg(test)]
mod combined_scale;
pub(super) mod edit;
pub(super) mod inventory;
pub(super) mod native_service;
pub(super) mod nested_service;
pub(super) mod replacement;
#[cfg(test)]
mod root_index_growth;
pub(super) mod streaming;
pub(super) mod write_at;

use bnix_gpt::Geometry;
use bnix_rootfs::Checkpoint;
use bnix_rootfs::root_checksum;
use std::num::NonZeroU64;

use super::{
    Result, pci_hotplug,
    virtio_gpt::{SECTOR, partitioned_image},
    virtio_root::guid,
};

const FIRST: u64 = 64;

#[derive(Clone, Copy)]
pub(super) enum ServiceMedia {
    Healthy,
    BadGpt,
    BadCheckpoints,
    BadActiveRoot,
    BadDirectory,
    BadPayload,
}

pub(super) fn service_disk(
    output: &std::path::Path,
    media: ServiceMedia,
) -> Result<super::virtio_write::Disk> {
    let image = service_image(media)?;
    super::virtio_write::Disk::create_with_images(output, &image, image.clone())
}

fn service_image(media: ServiceMedia) -> Result<Vec<u8>> {
    let mut image = replacement::original_image(geometry(255))?;
    match media {
        ServiceMedia::Healthy => {}
        ServiceMedia::BadGpt => {
            image[SECTOR] ^= 1;
            image[4095 * SECTOR] ^= 1;
        }
        ServiceMedia::BadCheckpoints => {
            sector(&mut image, 0)[0] ^= 1;
            sector(&mut image, 1)[0] ^= 1;
        }
        ServiceMedia::BadActiveRoot => sector(&mut image, 8)[0] ^= 1,
        ServiceMedia::BadDirectory => sector(&mut image, 9)[0] ^= 1,
        // A fully valid RootFS layout whose immutable report contains a
        // different byte than the enrolled private fixture's expectation.
        ServiceMedia::BadPayload => sector(&mut image, 12)[17] ^= 0x80,
    }
    Ok(image)
}

pub(super) const BAD_PAYLOAD_SHA256: &str =
    "980b8f6dd1e50932e8b72cc63b05f5f8195fc9a5f2e493fae7be72ea15a48ae3";

#[cfg(test)]
#[test]
fn service_payload_mismatch_changes_only_one_existing_file_byte() {
    let original = service_image(ServiceMedia::Healthy).unwrap();
    let altered = service_image(ServiceMedia::BadPayload).unwrap();
    let offset = ((FIRST + 12) as usize) * SECTOR + 17;
    assert_eq!(original.len(), altered.len());
    assert_eq!(original[offset], 0x63);
    assert_eq!(altered[offset], 0xe3);
    assert_eq!(&original[..offset], &altered[..offset]);
    assert_eq!(&original[offset + 1..], &altered[offset + 1..]);
}

/// Independently encode the expected ordinary rename publication. The new
/// root reuses the current inode index and both predecessor trees remain exact.
pub(super) fn rename_service_disk(output: &std::path::Path) -> Result<super::virtio_write::Disk> {
    let (original, committed) = rename_service_images()?;
    super::virtio_write::Disk::create_with_images(output, &original, committed)
}

fn rename_service_images() -> Result<(Vec<u8>, Vec<u8>)> {
    use bnix_rootfs::{
        directory::{self, Entry, Kind},
        space::Extent,
        volume::{self, RootDirectory},
    };

    let geometry = geometry(255);
    let original = replacement::original_image(geometry)?;
    let mut committed = original.clone();
    directory::encode(
        id(1),
        &[Entry {
            inode: id(9),
            kind: Kind::File,
            name: "renamed",
        }],
        sector(&mut committed, 14),
    )
    .map_err(|error| format!("rename fixture directory: {error:?}"))?;
    volume::encode(
        geometry,
        15,
        RootDirectory {
            inode: id(1),
            uid: 1001,
            gid: 2002,
            mode: 0o750,
        },
        &[Extent { start: 14, end: 15 }],
        &[Extent { start: 10, end: 11 }],
        sector(&mut committed, 15),
    )
    .map_err(|error| format!("rename fixture root: {error:?}"))?;
    checkpoint(&mut committed, geometry, guid(0x38, 3), 0, 13, 15)?;
    Ok((original, committed))
}

pub(super) fn unlink_service_disk(output: &std::path::Path) -> Result<super::virtio_write::Disk> {
    let (original, committed) = unlink_service_images()?;
    super::virtio_write::Disk::create_with_images(output, &original, committed)
}

pub(super) fn create_service_disk(
    output: &std::path::Path,
    directory: bool,
) -> Result<super::virtio_write::Disk> {
    let (original, committed) = create_service_images(directory)?;
    super::virtio_write::Disk::create_with_images(output, &original, committed)
}

pub(super) fn rmdir_service_disk(
    output: &std::path::Path,
    readonly: bool,
) -> Result<super::virtio_write::Disk> {
    let (initial, committed) = rmdir_service_images()?;
    let expected = if readonly { initial.clone() } else { committed };
    super::virtio_write::Disk::create_with_images(output, &initial, expected)
}

fn rmdir_service_images() -> Result<(Vec<u8>, Vec<u8>)> {
    use bnix_rootfs::{
        directory::{self, Entry, Kind},
        inode_index,
        space::Extent,
        volume::{self, RootDirectory},
    };
    let geometry = geometry(255);
    let (_, initial) = create_service_images(true)?;
    let mut committed = initial.clone();
    directory::encode(
        id(1),
        &[Entry {
            inode: id(9),
            kind: Kind::File,
            name: "report",
        }],
        sector(&mut committed, 2),
    )
    .map_err(|error| format!("rmdir fixture directory: {error:?}"))?;
    inode_index::encode(
        geometry,
        3,
        &[inode_index::Entry {
            inode: id(9),
            metadata_lba: 11,
        }],
        sector(&mut committed, 3),
    )
    .map_err(|error| format!("rmdir fixture index: {error:?}"))?;
    volume::encode(
        geometry,
        4,
        RootDirectory {
            inode: id(1),
            uid: 1001,
            gid: 2002,
            mode: 0o750,
        },
        &[Extent { start: 2, end: 3 }],
        &[Extent { start: 3, end: 4 }],
        sector(&mut committed, 4),
    )
    .map_err(|error| format!("rmdir fixture root: {error:?}"))?;
    checkpoint(&mut committed, geometry, guid(0x38, 3), 1, 14, 4)?;
    Ok((initial, committed))
}

#[cfg(test)]
#[test]
fn rmdir_service_oracle_reuses_only_unretained_free_sectors() {
    let (initial, committed) = rmdir_service_images().unwrap();
    let changed: Vec<_> = initial
        .chunks_exact(SECTOR)
        .zip(committed.chunks_exact(SECTOR))
        .enumerate()
        .filter_map(|(lba, (old, new))| (old != new).then_some(lba))
        .collect();
    assert_eq!(changed, [65, 66, 67, 68]);
    let leaf =
        bnix_rootfs::directory::Directory::parse(&committed[66 * SECTOR..67 * SECTOR]).unwrap();
    assert!(leaf.lookup("folder").is_none());
    assert_eq!(leaf.lookup("report").unwrap().inode, id(9));
}

fn create_service_images(directory: bool) -> Result<(Vec<u8>, Vec<u8>)> {
    use bnix_rootfs::{
        directory::{self as leaf, Entry, Kind},
        inode, inode_index,
        space::Extent,
        volume::{self, RootDirectory, child},
    };
    let geometry = geometry(255);
    let original = replacement::original_image(geometry)?;
    let mut committed = original.clone();
    let generated = id((1 << 63) | 13);
    let (name, kind) = if directory {
        ("folder", Kind::Directory)
    } else {
        ("created", Kind::File)
    };
    if directory {
        child::encode(
            geometry,
            16,
            child::Metadata {
                directory: RootDirectory {
                    inode: generated,
                    uid: 1001,
                    gid: 2002,
                    mode: 0o750,
                },
                parent: id(1),
            },
            &[],
            sector(&mut committed, 16),
        )
        .map_err(|error| format!("mkdir fixture child: {error:?}"))?;
    } else {
        inode::encode(
            geometry,
            16,
            inode::Metadata {
                inode: generated,
                len_bytes: 0,
                uid: 1001,
                gid: 2002,
                mode: 0o640,
            },
            &[],
            sector(&mut committed, 16),
        )
        .map_err(|error| format!("create fixture inode: {error:?}"))?;
    }
    leaf::encode(
        id(1),
        &[
            Entry {
                inode: generated,
                kind,
                name,
            },
            Entry {
                inode: id(9),
                kind: Kind::File,
                name: "report",
            },
        ],
        sector(&mut committed, 14),
    )
    .map_err(|error| format!("creation fixture leaf: {error:?}"))?;
    inode_index::encode(
        geometry,
        15,
        &[
            inode_index::Entry {
                inode: id(9),
                metadata_lba: 11,
            },
            inode_index::Entry {
                inode: generated,
                metadata_lba: 16,
            },
        ],
        sector(&mut committed, 15),
    )
    .map_err(|error| format!("creation fixture index: {error:?}"))?;
    volume::encode(
        geometry,
        17,
        RootDirectory {
            inode: id(1),
            uid: 1001,
            gid: 2002,
            mode: 0o750,
        },
        &[Extent { start: 14, end: 15 }],
        &[Extent { start: 15, end: 16 }],
        sector(&mut committed, 17),
    )
    .map_err(|error| format!("creation fixture root: {error:?}"))?;
    checkpoint(&mut committed, geometry, guid(0x38, 3), 0, 13, 17)?;
    Ok((original, committed))
}

#[cfg(test)]
#[test]
fn creation_service_oracles_preserve_report_and_encode_generated_identity() {
    use bnix_rootfs::directory::{Directory, Kind};
    for directory in [false, true] {
        let (original, committed) = create_service_images(directory).unwrap();
        let changed: Vec<_> = original
            .chunks_exact(SECTOR)
            .zip(committed.chunks_exact(SECTOR))
            .enumerate()
            .filter_map(|(lba, (old, new))| (old != new).then_some(lba))
            .collect();
        assert_eq!(changed, [64, 78, 79, 80, 81]);
        let leaf = Directory::parse(&committed[78 * SECTOR..79 * SECTOR]).unwrap();
        let (name, kind) = if directory {
            ("folder", Kind::Directory)
        } else {
            ("created", Kind::File)
        };
        let entry = leaf.lookup(name).unwrap();
        assert_eq!(entry.inode, id((1 << 63) | 13));
        assert_eq!(entry.kind, kind);
        assert_eq!(leaf.lookup("report").unwrap().inode, id(9));
    }
}

fn unlink_service_images() -> Result<(Vec<u8>, Vec<u8>)> {
    use bnix_rootfs::{
        directory, inode_index,
        space::Extent,
        volume::{self, RootDirectory},
    };
    let geometry = geometry(255);
    let original = replacement::original_image(geometry)?;
    let mut committed = original.clone();
    directory::encode(id(1), &[], sector(&mut committed, 14))
        .map_err(|error| format!("unlink fixture directory: {error:?}"))?;
    inode_index::encode(geometry, 15, &[], sector(&mut committed, 15))
        .map_err(|error| format!("unlink fixture index: {error:?}"))?;
    volume::encode(
        geometry,
        16,
        RootDirectory {
            inode: id(1),
            uid: 1001,
            gid: 2002,
            mode: 0o750,
        },
        &[Extent { start: 14, end: 15 }],
        &[Extent { start: 15, end: 16 }],
        sector(&mut committed, 16),
    )
    .map_err(|error| format!("unlink fixture root: {error:?}"))?;
    checkpoint(&mut committed, geometry, guid(0x38, 3), 0, 13, 16)?;
    Ok((original, committed))
}

#[cfg(test)]
#[test]
fn unlink_service_oracle_preserves_both_old_trees_and_payloads() {
    let (original, committed) = unlink_service_images().unwrap();
    assert_eq!(original.len(), 4096 * SECTOR);
    let changed: Vec<_> = original
        .chunks_exact(SECTOR)
        .zip(committed.chunks_exact(SECTOR))
        .enumerate()
        .filter_map(|(lba, (old, new))| (old != new).then_some(lba))
        .collect();
    assert_eq!(changed, [64, 78, 79, 80]);
    let leaf =
        bnix_rootfs::directory::Directory::parse(&committed[78 * SECTOR..79 * SECTOR]).unwrap();
    assert!(leaf.entries().next().is_none());
}

#[cfg(test)]
#[test]
fn rename_service_oracle_changes_only_new_leaf_root_and_checkpoint() {
    let (original, committed) = rename_service_images().unwrap();
    assert_eq!(original.len(), 4096 * SECTOR);
    assert_eq!(committed.len(), original.len());
    let changed: Vec<_> = original
        .chunks_exact(SECTOR)
        .zip(committed.chunks_exact(SECTOR))
        .enumerate()
        .filter_map(|(lba, (old, new))| (old != new).then_some(lba))
        .collect();
    assert_eq!(changed, [64, 78, 79]);
    let leaf =
        bnix_rootfs::directory::Directory::parse(&committed[78 * SECTOR..79 * SECTOR]).unwrap();
    assert!(leaf.lookup("report").is_none());
    let entry = leaf.lookup("renamed").unwrap();
    assert_eq!(entry.inode, id(9));
    assert_eq!(entry.kind, bnix_rootfs::directory::Kind::File);
}

fn partition_image(id: u8, last: u64) -> Vec<u8> {
    partitioned_image(4096, FIRST, last, guid(id, 0), guid(id, 2))
}

fn geometry(last: u64) -> Geometry {
    Geometry::new(SECTOR as u32, last - FIRST + 1).expect("fixture geometry")
}

fn sector(disk: &mut [u8], lba: u64) -> &mut [u8] {
    let start = (FIRST + lba) as usize * SECTOR;
    &mut disk[start..start + SECTOR]
}

fn id(raw: u64) -> NonZeroU64 {
    NonZeroU64::new(raw).expect("nonzero fixture identity")
}

fn checkpoint(
    disk: &mut [u8],
    geometry: Geometry,
    volume: [u8; 16],
    slot: u64,
    generation: u64,
    root: u64,
) -> Result {
    let record = Checkpoint {
        volume,
        generation: id(generation),
        root_lba: root,
        root_checksum: root_checksum(sector(disk, root)),
    };
    record
        .encode(geometry, sector(disk, slot))
        .map_err(|error| format!("fixture checkpoint: {error:?}"))?;
    Ok(())
}

fn verdict(lines: &[&str], exceptions: &[&str], prefix: &str, outcome: &str) -> Result {
    let mut evidence = lines
        .iter()
        .copied()
        .filter(|line| line.starts_with("BNIX_PCI_HOTPLUG_READY ") || line.starts_with(prefix));
    let (_, target) =
        pci_hotplug::ready_target(evidence.next()).ok_or("missing storage hotplug readiness")?;
    let expected = format!(
        "{prefix}bdf={target} {outcome} status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1"
    );
    if exceptions.is_empty()
        && evidence.next() == Some(expected.as_str())
        && evidence.next().is_none()
    {
        return Ok(());
    }
    Err(format!("missing exact storage and teardown evidence {expected:?}").into())
}
