//! Exact byte authority for the distinct single-publication nested fixtures.

use bnix_gpt::{Geometry, block::BlockDevice};
#[cfg(feature = "storage-write-service")]
use bnix_rootfs::publication_guard::Counts;
use bnix_rootfs::{
    Checkpoint,
    directory::{self, Entry, Kind},
    inode, inode_index,
    publication_guard::Snapshot,
    root_checksum,
    space::Extent,
    volume,
};
use core::num::NonZeroU64;

use super::{
    BYTES,
    storage_native::{LARGE_REPORT_BYTES, Scope},
};

const OWNER: volume::RootDirectory = volume::RootDirectory {
    inode: NonZeroU64::MIN,
    uid: 1001,
    gid: 2002,
    mode: 0o750,
};
const DOCS: NonZeroU64 = NonZeroU64::new(2).unwrap();
const NOTES: NonZeroU64 = NonZeroU64::new(3).unwrap();
const REPORT: NonZeroU64 = NonZeroU64::new(4).unwrap();
const SIBLING: NonZeroU64 = NonZeroU64::new(5).unwrap();
const PATCH: &[u8; 6] = b"nested";
const CREATED: NonZeroU64 = NonZeroU64::new(0x8000_0000_0000_000d).unwrap();

fn extent(start: u64, end: u64) -> Extent {
    Extent { start, end }
}

fn root(geometry: Geometry, lba: u64, index: u64, output: &mut [u8]) -> Result<(), &'static str> {
    volume::encode(
        geometry,
        lba,
        OWNER,
        &[extent(4, 5)],
        &[extent(index, index + 1)],
        output,
    )
    .map_err(|_| "nested-root-encoding")
}

fn index(geometry: Geometry, lba: u64, report: u64, output: &mut [u8]) -> Result<(), &'static str> {
    inode_index::encode(
        geometry,
        lba,
        &[
            inode_index::Entry {
                inode: DOCS,
                metadata_lba: 6,
            },
            inode_index::Entry {
                inode: NOTES,
                metadata_lba: 8,
            },
            inode_index::Entry {
                inode: REPORT,
                metadata_lba: report,
            },
            inode_index::Entry {
                inode: SIBLING,
                metadata_lba: 13,
            },
        ],
        output,
    )
    .map_err(|_| "nested-index-encoding")
}

fn report(geometry: Geometry, lba: u64, data: u64, output: &mut [u8]) -> Result<(), &'static str> {
    inode::encode(
        geometry,
        lba,
        inode::Metadata {
            inode: REPORT,
            len_bytes: 600,
            uid: OWNER.uid,
            gid: OWNER.gid,
            mode: 0o660,
        },
        &[extent(data, data + 2)],
        output,
    )
    .map_err(|_| "nested-inode-encoding")
}

fn payload(block: usize, published: bool, output: &mut [u8]) {
    for (index, byte) in output.iter_mut().enumerate() {
        let logical = block * BYTES + index;
        *byte = if published && (510..516).contains(&logical) {
            PATCH[logical - 510]
        } else if logical < 600 {
            (logical as u8).wrapping_mul(17).wrapping_add(0x42)
        } else {
            0
        };
    }
}

fn child(
    geometry: Geometry,
    lba: u64,
    identity: NonZeroU64,
    parent: NonZeroU64,
    mode: u16,
    output: &mut [u8],
) -> Result<(), &'static str> {
    volume::child::encode(
        geometry,
        lba,
        volume::child::Metadata {
            directory: volume::RootDirectory {
                inode: identity,
                mode,
                ..OWNER
            },
            parent,
        },
        &[extent(lba + 1, lba + 2)],
        output,
    )
    .map_err(|_| "nested-child-encoding")
}

fn checkpoint(
    geometry: Geometry,
    scope: Scope,
    generation: u64,
    lba: u64,
    index: u64,
    output: &mut [u8],
) -> Result<(), &'static str> {
    let mut descriptor = [0; BYTES];
    root(geometry, lba, index, &mut descriptor)?;
    Checkpoint {
        volume: scope.guid(3),
        generation: NonZeroU64::new(generation).ok_or("nested-generation")?,
        root_lba: lba,
        root_checksum: root_checksum(&descriptor),
    }
    .encode(geometry, output)
    .map_err(|_| "nested-checkpoint-encoding")
}

fn initial_sector(
    geometry: Geometry,
    scope: Scope,
    lba: u64,
    output: &mut [u8; BYTES],
) -> Result<(), &'static str> {
    match lba {
        0 => checkpoint(geometry, scope, 7, 2, 5, output),
        1 => checkpoint(geometry, scope, 12, 3, 5, output),
        2 | 3 => root(geometry, lba, 5, output),
        4 => directory::encode(
            OWNER.inode,
            &[
                Entry {
                    inode: DOCS,
                    kind: Kind::Directory,
                    name: "docs",
                },
                Entry {
                    inode: SIBLING,
                    kind: Kind::File,
                    name: "sibling",
                },
            ],
            output,
        )
        .map_err(|_| "nested-root-leaf-encoding"),
        5 => index(geometry, lba, 10, output),
        6 => child(geometry, lba, DOCS, OWNER.inode, 0o710, output),
        7 => directory::encode(
            DOCS,
            &[Entry {
                inode: NOTES,
                kind: Kind::Directory,
                name: "notes",
            }],
            output,
        )
        .map_err(|_| "nested-docs-leaf-encoding"),
        8 => child(geometry, lba, NOTES, DOCS, 0o700, output),
        9 => directory::encode(
            NOTES,
            &[Entry {
                inode: REPORT,
                kind: Kind::File,
                name: "report",
            }],
            output,
        )
        .map_err(|_| "nested-notes-leaf-encoding"),
        10 => report(geometry, lba, 11, output),
        11 | 12 => {
            payload((lba - 11) as usize, false, output);
            Ok(())
        }
        13 => inode::encode(
            geometry,
            lba,
            inode::Metadata {
                inode: SIBLING,
                len_bytes: 5,
                uid: OWNER.uid,
                gid: OWNER.gid,
                mode: 0o640,
            },
            &[extent(14, 15)],
            output,
        )
        .map_err(|_| "nested-sibling-encoding"),
        14 => {
            output.fill(0);
            output[..5].copy_from_slice(b"guard");
            Ok(())
        }
        _ => Err("nested-initial-lba"),
    }
}

fn published_sector(
    geometry: Geometry,
    scope: Scope,
    lba: u64,
    output: &mut [u8; BYTES],
) -> Result<(), &'static str> {
    if scope == Scope::NestedFixedRange {
        return fixed_range_sector(geometry, lba, output);
    }
    if scope == Scope::NestedLargeFixedRange {
        return large_stage_sector(geometry, lba, output);
    }
    if lba == 0 {
        return checkpoint(geometry, scope, 13, 19, 18, output);
    }
    if lba == 19 {
        return root(geometry, lba, 18, output);
    }
    match scope {
        Scope::Nested => match lba {
            15 | 16 => {
                payload((lba - 15) as usize, true, output);
                Ok(())
            }
            17 => report(geometry, lba, 15, output),
            18 => index(geometry, lba, 17, output),
            _ => Err("nested-publication-lba"),
        },
        Scope::NestedCreate => match lba {
            15 => directory::encode(
                NOTES,
                &[
                    Entry {
                        inode: CREATED,
                        kind: Kind::File,
                        name: "created",
                    },
                    Entry {
                        inode: REPORT,
                        kind: Kind::File,
                        name: "report",
                    },
                ],
                output,
            )
            .map_err(|_| "nested-create-leaf-encoding"),
            16 => volume::child::encode(
                geometry,
                lba,
                volume::child::Metadata {
                    directory: volume::RootDirectory {
                        inode: NOTES,
                        mode: 0o700,
                        ..OWNER
                    },
                    parent: DOCS,
                },
                &[extent(15, 16)],
                output,
            )
            .map_err(|_| "nested-create-parent-encoding"),
            17 => inode::encode(
                geometry,
                lba,
                inode::Metadata {
                    inode: CREATED,
                    len_bytes: 0,
                    uid: OWNER.uid,
                    gid: OWNER.gid,
                    mode: 0o640,
                },
                &[],
                output,
            )
            .map_err(|_| "nested-create-inode-encoding"),
            18 => inode_index::encode(
                geometry,
                lba,
                &[
                    inode_index::Entry {
                        inode: DOCS,
                        metadata_lba: 6,
                    },
                    inode_index::Entry {
                        inode: NOTES,
                        metadata_lba: 16,
                    },
                    inode_index::Entry {
                        inode: REPORT,
                        metadata_lba: 10,
                    },
                    inode_index::Entry {
                        inode: SIBLING,
                        metadata_lba: 13,
                    },
                    inode_index::Entry {
                        inode: CREATED,
                        metadata_lba: 17,
                    },
                ],
                output,
            )
            .map_err(|_| "nested-create-index-encoding"),
            _ => Err("nested-create-publication-lba"),
        },
        Scope::General
        | Scope::NestedGeneral
        | Scope::NestedDirectory
        | Scope::NestedFixedRange
        | Scope::NestedLargeFixedRange => Err("nested-scope"),
    }
}

fn verify_sector(
    device: &mut impl BlockDevice,
    lba: u64,
    expected: &[u8; BYTES],
) -> Result<(), &'static str> {
    let mut actual = [0; BYTES];
    if device
        .read_blocks(lba..lba + 1, &mut actual)
        .map_err(|_| "nested-read")?
        != BYTES
        || &actual != expected
    {
        return Err("nested-fixture-sector");
    }
    Ok(())
}

/// In the dynamic nested fixture, only files beneath the existing notes
/// directory may change. The initial ancestor and sibling bytes and their
/// indexed identities stay precise through prospective and recovered scans.
pub(super) fn verify_general_tree(
    device: &mut impl BlockDevice,
    root_leaf: u64,
    index_lba: u64,
) -> Result<(), &'static str> {
    if root_leaf != 4 {
        return Err("native-nested-root-leaf");
    }
    let geometry = device.geometry();
    let mut index_sector = [0; BYTES];
    if device
        .read_blocks(index_lba..index_lba + 1, &mut index_sector)
        .map_err(|_| "native-nested-index-read")?
        != BYTES
    {
        return Err("native-nested-index-short");
    }
    let selected = inode_index::Index::parse(geometry, index_lba, &index_sector)
        .map_err(|_| "native-nested-index")?;
    if selected.lookup(DOCS) != Some(6) || selected.lookup(SIBLING) != Some(13) {
        return Err("native-nested-fixed-index");
    }
    let notes_lba = selected
        .lookup(NOTES)
        .ok_or("native-nested-notes-missing")?;
    let mut expected = [0; BYTES];
    for lba in [4, 6, 7, 13, 14] {
        initial_sector(geometry, Scope::NestedGeneral, lba, &mut expected)?;
        verify_sector(device, lba, &expected)?;
    }
    if device
        .read_blocks(notes_lba..notes_lba + 1, &mut expected)
        .map_err(|_| "native-nested-notes-read")?
        != BYTES
    {
        return Err("native-nested-notes-short");
    }
    let notes = volume::child::Child::parse(geometry, notes_lba, &expected)
        .map_err(|_| "native-nested-notes-descriptor")?;
    if notes.metadata.directory
        != (volume::RootDirectory {
            inode: NOTES,
            mode: 0o700,
            ..OWNER
        })
        || notes.metadata.parent != DOCS
    {
        return Err("native-nested-notes-identity");
    }
    let mut leaves = notes.leaf_extents();
    if let Some(leaf) = leaves.next() {
        if leaf.end - leaf.start != 1 || leaves.next().is_some() {
            return Err("native-nested-notes-leaf-shape");
        }
    }
    Ok(())
}

/// The pre-existing physical trees are exact, independently of whether the
/// checkpoint slot zero still selects generation seven or has been replaced.
pub(super) fn verify(
    device: &mut impl BlockDevice,
    scope: Scope,
    state: Snapshot,
) -> Result<(), &'static str> {
    if !scope.is_nested() {
        return Err("nested-scope");
    }
    if scope == Scope::NestedLargeFixedRange {
        return verify_large_snapshot(device, state);
    }
    let published = match (
        state.slot,
        state.current.generation.get(),
        state.current.root_lba,
        state.previous.generation.get(),
        state.previous.root_lba,
    ) {
        (1, 12, 3, 7, 2) => false,
        (0, 13, 18, 12, 3) if scope == Scope::NestedFixedRange => true,
        (0, 13, 19, 12, 3) if scope != Scope::NestedFixedRange => true,
        _ => return Err("nested-checkpoint-identity"),
    };
    let geometry = device.geometry();
    let mut expected = [0; BYTES];
    for lba in if published { 1 } else { 0 }..=14 {
        initial_sector(geometry, scope, lba, &mut expected)?;
        verify_sector(device, lba, &expected)?;
    }
    if published {
        let stages: &[u64] = if scope == Scope::NestedFixedRange {
            &[15, 16, 17, 18, 0]
        } else {
            &[15, 16, 17, 18, 19, 0]
        };
        for &lba in stages {
            published_sector(geometry, scope, lba, &mut expected)?;
            verify_sector(device, lba, &expected)?;
        }
    }
    Ok(())
}

#[cfg(feature = "storage-write-service")]
pub(super) fn authorize_write(
    geometry: Geometry,
    scope: Scope,
    counts: Counts,
    lba: u64,
    sector: &[u8],
) -> Result<(), &'static str> {
    let order: &[u64] = match scope {
        Scope::Nested => &[15, 16, 17, 18, 19],
        Scope::NestedCreate => &[17, 15, 16, 18, 19],
        Scope::NestedFixedRange | Scope::NestedLargeFixedRange => &[15, 16, 17, 18],
        _ => return Err("nested-scope"),
    };
    let stage_count = order.len() as u64;
    let expected = match (counts.writes, counts.flushes, counts.commits) {
        (writes, 0, 0) if writes < stage_count => order[writes as usize],
        (writes, 1, 0) if writes == stage_count => 0,
        _ => return Err("nested-write-order"),
    };
    if lba != expected {
        return Err("nested-write-lba");
    }
    let mut bytes = [0; BYTES];
    published_sector(geometry, scope, lba, &mut bytes)?;
    if sector != bytes {
        return Err("nested-write-bytes");
    }
    Ok(())
}

#[cfg(feature = "storage-write-service")]
pub(super) fn authorize_flush(scope: Scope, counts: Counts) -> Result<(), &'static str> {
    let stage_count = scope.fixed_stage_count().ok_or("nested-scope")?;
    match (counts.writes, counts.flushes, counts.commits) {
        (writes, 0, 0) if writes == stage_count => Ok(()),
        (writes, 1, 0) if writes == stage_count + 1 => Ok(()),
        _ => Err("nested-flush-order"),
    }
}

// The directory profile has two exact publications. The stage bytes are
// verified before queue submission; complete selected/retained trees are
// independently checked before and after publishing each checkpoint.
fn directory_sector(
    geometry: Geometry,
    lba: u64,
    output: &mut [u8; BYTES],
) -> Result<(), &'static str> {
    let scope = Scope::NestedDirectory;
    match lba {
        0 => checkpoint(geometry, scope, 13, 19, 18, output),
        1 => checkpoint(geometry, scope, 14, 23, 22, output),
        15 => directory::encode(
            NOTES,
            &[
                Entry {
                    inode: CREATED,
                    kind: Kind::Directory,
                    name: "folder",
                },
                Entry {
                    inode: REPORT,
                    kind: Kind::File,
                    name: "report",
                },
            ],
            output,
        )
        .map_err(|_| "nested-directory-leaf"),
        20 => directory::encode(
            NOTES,
            &[Entry {
                inode: REPORT,
                kind: Kind::File,
                name: "report",
            }],
            output,
        )
        .map_err(|_| "nested-directory-leaf"),
        16 | 21 => volume::child::encode(
            geometry,
            lba,
            volume::child::Metadata {
                directory: volume::RootDirectory {
                    inode: NOTES,
                    mode: 0o700,
                    ..OWNER
                },
                parent: DOCS,
            },
            &[extent(lba - 1, lba)],
            output,
        )
        .map_err(|_| "nested-directory-parent"),
        17 => volume::child::encode(
            geometry,
            lba,
            volume::child::Metadata {
                directory: volume::RootDirectory {
                    inode: CREATED,
                    mode: 0o750,
                    ..OWNER
                },
                parent: NOTES,
            },
            &[],
            output,
        )
        .map_err(|_| "nested-directory-child"),
        18 | 22 => {
            let entries = [
                inode_index::Entry {
                    inode: DOCS,
                    metadata_lba: 6,
                },
                inode_index::Entry {
                    inode: NOTES,
                    metadata_lba: if lba == 18 { 16 } else { 21 },
                },
                inode_index::Entry {
                    inode: REPORT,
                    metadata_lba: 10,
                },
                inode_index::Entry {
                    inode: SIBLING,
                    metadata_lba: 13,
                },
                inode_index::Entry {
                    inode: CREATED,
                    metadata_lba: 17,
                },
            ];
            let count = if lba == 18 { 5 } else { 4 };
            inode_index::encode(geometry, lba, &entries[..count], output)
                .map_err(|_| "nested-directory-index")
        }
        19 | 23 => root(geometry, lba, lba - 1, output),
        _ => Err("nested-directory-lba"),
    }
}

pub(super) fn verify_directory_tree(
    device: &mut impl BlockDevice,
    current: Checkpoint,
) -> Result<(), &'static str> {
    let geometry = device.geometry();
    let (root_lba, index_lba, stages): (_, _, &[u64]) = match current.generation.get() {
        7 => (2, 5, &[]),
        12 => (3, 5, &[]),
        13 => (19, 18, &[15, 16, 17, 18, 19]),
        14 => (23, 22, &[20, 21, 22, 23]),
        _ => return Err("nested-directory-generation"),
    };
    let mut expected = [0; BYTES];
    root(geometry, root_lba, index_lba, &mut expected)?;
    if current.volume != Scope::NestedDirectory.guid(3)
        || current.root_lba != root_lba
        || current.root_checksum != root_checksum(&expected)
    {
        return Err("nested-directory-checkpoint");
    }
    // Even retired original tree bytes remain fixed in this scoped fixture.
    for lba in 2..=14 {
        initial_sector(geometry, Scope::NestedDirectory, lba, &mut expected)?;
        verify_sector(device, lba, &expected)?;
    }
    for &lba in stages {
        directory_sector(geometry, lba, &mut expected)?;
        verify_sector(device, lba, &expected)?;
    }
    Ok(())
}

pub(super) fn verify_directory_snapshot(
    device: &mut impl BlockDevice,
    state: Snapshot,
) -> Result<(), &'static str> {
    let generations = (
        state.slot,
        state.current.generation.get(),
        state.previous.generation.get(),
    );
    if !matches!(generations, (1, 12, 7) | (0, 13, 12) | (1, 14, 13)) {
        return Err("nested-directory-pair");
    }
    verify_directory_tree(device, state.current)?;
    verify_directory_tree(device, state.previous)?;
    let geometry = device.geometry();
    let mut expected = [0; BYTES];
    for slot in [0, 1] {
        let published = if slot == 0 {
            generations.1 >= 13
        } else {
            generations.1 >= 14
        };
        if published {
            directory_sector(geometry, slot, &mut expected)?;
        } else {
            initial_sector(geometry, Scope::NestedDirectory, slot, &mut expected)?;
        }
        verify_sector(device, slot, &expected)?;
    }
    Ok(())
}

#[cfg(feature = "storage-write-service")]
pub(super) fn authorize_directory_write(
    geometry: Geometry,
    counts: Counts,
    lba: u64,
    sector: &[u8],
) -> Result<(), &'static str> {
    let expected = match (counts.writes, counts.flushes, counts.commits) {
        (writes @ 0..=4, 0, 0) => [17, 15, 16, 18, 19][writes as usize],
        (5, 1, 0) => 0,
        (writes @ 6..=9, 2, 1) => [20, 21, 22, 23][(writes - 6) as usize],
        (10, 3, 1) => 1,
        _ => return Err("nested-directory-write-order"),
    };
    if lba != expected {
        return Err("nested-directory-write-lba");
    }
    let mut bytes = [0; BYTES];
    directory_sector(geometry, lba, &mut bytes)?;
    if sector != bytes {
        return Err("nested-directory-write-bytes");
    }
    Ok(())
}

#[cfg(feature = "storage-write-service")]
pub(super) fn authorize_directory_flush(counts: Counts) -> Result<(), &'static str> {
    match (counts.writes, counts.flushes, counts.commits) {
        (5, 0, 0) | (6, 1, 0) | (10, 2, 1) | (11, 3, 1) => Ok(()),
        _ => Err("nested-directory-flush-order"),
    }
}

// Exact one-sector fixed-range publication for the separately enrolled
// immutable predecessor fixture. The shared old logical suffix is not
// rewritten, and the original data remains reachable in the peer tree.
fn fixed_range_sector(
    geometry: Geometry,
    lba: u64,
    output: &mut [u8; BYTES],
) -> Result<(), &'static str> {
    match lba {
        15 => {
            payload(0, false, output);
            output[75..80].copy_from_slice(b"RANGE");
            Ok(())
        }
        16 => inode::encode(
            geometry,
            lba,
            inode::Metadata {
                inode: REPORT,
                len_bytes: 600,
                uid: OWNER.uid,
                gid: OWNER.gid,
                mode: 0o660,
            },
            &[extent(15, 16), extent(12, 13)],
            output,
        )
        .map_err(|_| "nested-fixed-range-inode"),
        17 => index(geometry, lba, 16, output),
        18 => root(geometry, lba, 17, output),
        0 => checkpoint(geometry, Scope::NestedFixedRange, 13, 18, 17, output),
        _ => Err("nested-fixed-range-lba"),
    }
}

/// Independently compare the tree bytes before any prospective checkpoint
/// can be admitted. This does not read a not-yet-published checkpoint slot.
pub(super) fn verify_fixed_range_tree(
    device: &mut impl BlockDevice,
    current: Checkpoint,
) -> Result<(), &'static str> {
    let geometry = device.geometry();
    let (root_lba, index_lba, published) = match current.generation.get() {
        7 => (2, 5, false),
        12 => (3, 5, false),
        13 => (18, 17, true),
        _ => return Err("nested-fixed-range-generation"),
    };
    let mut expected = [0; BYTES];
    root(geometry, root_lba, index_lba, &mut expected)?;
    if current.volume != Scope::NestedFixedRange.guid(3)
        || current.root_lba != root_lba
        || current.root_checksum != root_checksum(&expected)
    {
        return Err("nested-fixed-range-checkpoint");
    }
    for lba in 2..=14 {
        initial_sector(geometry, Scope::NestedFixedRange, lba, &mut expected)?;
        verify_sector(device, lba, &expected)?;
    }
    if published {
        for lba in 15..=18 {
            fixed_range_sector(geometry, lba, &mut expected)?;
            verify_sector(device, lba, &expected)?;
        }
    }
    Ok(())
}

// The separate tag 0x42 fixture contains two physically reversed 16 MiB
// fragments. These constants describe that admitted fixture only.
const LARGE_HIGH: u64 = 36_000;
const LARGE_LOW: u64 = 256;
const LARGE_HALF_BLOCKS: u64 = LARGE_REPORT_BYTES / 2 / BYTES as u64;
const LARGE_SCOPE: Scope = Scope::NestedLargeFixedRange;

fn large_payload(block: u64, salt: u8, output: &mut [u8; BYTES]) {
    for (index, byte) in output.iter_mut().enumerate() {
        let position = block * BYTES as u64 + index as u64;
        *byte = (position as u8)
            .wrapping_mul(17)
            .wrapping_add(block as u8)
            .wrapping_add(salt);
    }
}

fn large_inode(
    geometry: Geometry,
    lba: u64,
    extents: &[Extent],
    output: &mut [u8],
) -> Result<(), &'static str> {
    inode::encode(
        geometry,
        lba,
        inode::Metadata {
            inode: REPORT,
            len_bytes: LARGE_REPORT_BYTES,
            uid: OWNER.uid,
            gid: OWNER.gid,
            mode: 0o660,
        },
        extents,
        output,
    )
    .map_err(|_| "nested-large-fixed-range-inode")
}

fn large_stage_sector(
    geometry: Geometry,
    lba: u64,
    output: &mut [u8; BYTES],
) -> Result<(), &'static str> {
    match lba {
        15 => {
            large_payload(0, 0x42, output);
            output[75..80].copy_from_slice(b"RANGE");
            Ok(())
        }
        16 => large_inode(
            geometry,
            lba,
            &[
                extent(15, 16),
                extent(LARGE_HIGH + 1, LARGE_HIGH + LARGE_HALF_BLOCKS),
                extent(LARGE_LOW, LARGE_LOW + LARGE_HALF_BLOCKS),
            ],
            output,
        ),
        17 => index(geometry, lba, 16, output),
        18 => root(geometry, lba, 17, output),
        0 => checkpoint(geometry, LARGE_SCOPE, 13, 18, 17, output),
        _ => Err("nested-large-fixed-range-lba"),
    }
}

fn large_media_sector(
    geometry: Geometry,
    lba: u64,
    published: bool,
    output: &mut [u8; BYTES],
) -> Result<(), &'static str> {
    if published && (lba == 0 || (15..=18).contains(&lba)) {
        return large_stage_sector(geometry, lba, output);
    }
    match lba {
        10 => large_inode(
            geometry,
            lba,
            &[
                extent(LARGE_HIGH, LARGE_HIGH + LARGE_HALF_BLOCKS),
                extent(LARGE_LOW, LARGE_LOW + LARGE_HALF_BLOCKS),
            ],
            output,
        ),
        11 | 12 => {
            output.fill(0);
            Ok(())
        }
        0..=14 => initial_sector(geometry, LARGE_SCOPE, lba, output),
        lba if (LARGE_HIGH..LARGE_HIGH + LARGE_HALF_BLOCKS).contains(&lba) => {
            large_payload(lba - LARGE_HIGH, 0x42, output);
            Ok(())
        }
        lba if (LARGE_LOW..LARGE_LOW + LARGE_HALF_BLOCKS).contains(&lba) => {
            large_payload(lba - LARGE_LOW, 0xb7, output);
            Ok(())
        }
        lba => {
            let guard = match lba {
                x if x == LARGE_HIGH - 1 => 0x91,
                x if x == LARGE_HIGH + LARGE_HALF_BLOCKS => 0x92,
                x if x == LARGE_LOW - 1 => 0x93,
                x if x == LARGE_LOW + LARGE_HALF_BLOCKS => 0x94,
                _ => 0,
            };
            output.fill(guard);
            Ok(())
        }
    }
}

fn large_published(geometry: Geometry, state: Snapshot) -> Result<bool, &'static str> {
    if geometry != LARGE_SCOPE.geometry()
        || state.current.volume != LARGE_SCOPE.guid(3)
        || state.previous.volume != LARGE_SCOPE.guid(3)
    {
        return Err("nested-large-fixed-range-identity");
    }
    match (
        state.slot,
        state.current.generation.get(),
        state.current.root_lba,
        state.previous.generation.get(),
        state.previous.root_lba,
    ) {
        (1, 12, 3, 7, 2) => Ok(false),
        (0, 13, 18, 12, 3) => Ok(true),
        _ => Err("nested-large-fixed-range-checkpoint"),
    }
}

// The exact exclusive fixture and both retained inventories must already have
// been identified by the caller. Verify every partition sector once before
// entering native userspace. Progress counts only successful exact reads;
// it grants no authority and never extends the device or host deadline.
pub(super) fn verify_large_media(
    device: &mut impl BlockDevice,
    state: Snapshot,
) -> Result<(), &'static str> {
    let geometry = device.geometry();
    let published = large_published(geometry, state)?;
    let mut expected = [0; BYTES];
    for lba in 0..geometry.block_count() {
        large_media_sector(geometry, lba, published, &mut expected)?;
        verify_sector(device, lba, &expected)?;
        let verified = lba + 1;
        if verified % 8192 == 0 || verified == geometry.block_count() {
            crate::arch::serial::line(format_args!(
                "BNIX_STORAGE_LARGE_MEDIA_PROGRESS verified={} total={} published={}",
                verified,
                geometry.block_count(),
                u8::from(published)
            ));
        }
    }
    Ok(())
}

// Later checkpoint operations remain within the same exclusive lease. The
// original data and unowned sectors cannot be written through this scope;
// validate the exact selected/retained metadata and newly staged sectors
// without repeating the full original media sweep on every inventory scan.
fn verify_large_snapshot(
    device: &mut impl BlockDevice,
    state: Snapshot,
) -> Result<(), &'static str> {
    let geometry = device.geometry();
    let published = large_published(geometry, state)?;
    let mut expected = [0; BYTES];
    for lba in 0..=14 {
        large_media_sector(geometry, lba, published, &mut expected)?;
        verify_sector(device, lba, &expected)?;
    }
    if published {
        for lba in 15..=18 {
            large_stage_sector(geometry, lba, &mut expected)?;
            verify_sector(device, lba, &expected)?;
        }
    }
    Ok(())
}

pub(super) fn verify_large_fixed_range_tree(
    device: &mut impl BlockDevice,
    current: Checkpoint,
) -> Result<(), &'static str> {
    let geometry = device.geometry();
    let (root_lba, index_lba, published) = match current.generation.get() {
        7 => (2, 5, false),
        12 => (3, 5, false),
        13 => (18, 17, true),
        _ => return Err("nested-large-fixed-range-generation"),
    };
    let mut expected = [0; BYTES];
    root(geometry, root_lba, index_lba, &mut expected)?;
    if geometry != LARGE_SCOPE.geometry()
        || current.volume != LARGE_SCOPE.guid(3)
        || current.root_lba != root_lba
        || current.root_checksum != root_checksum(&expected)
    {
        return Err("nested-large-fixed-range-checkpoint");
    }
    for lba in 2..=14 {
        large_media_sector(geometry, lba, false, &mut expected)?;
        verify_sector(device, lba, &expected)?;
    }
    if published {
        for lba in 15..=18 {
            large_stage_sector(geometry, lba, &mut expected)?;
            verify_sector(device, lba, &expected)?;
        }
    }
    Ok(())
}
