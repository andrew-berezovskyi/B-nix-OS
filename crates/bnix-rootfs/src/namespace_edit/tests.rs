extern crate std;

use std::vec::Vec;

use super::*;
use crate::{Checkpoint, inode, volume::RootDirectory};

const BYTES: usize = 512;
const VOLUME: [u8; 16] = [0x26; 16];
const OWNER: Credentials = Credentials {
    uid: 1001,
    gid: 2002,
};

#[derive(Debug, Eq, PartialEq)]
enum Action {
    Write(u64),
    Flush,
}

struct Disk {
    sectors: [[u8; BYTES]; 32],
    reads: Vec<u64>,
    writes: Vec<Action>,
    short_write: Option<u64>,
}

impl BlockDevice for Disk {
    type Error = ();

    fn geometry(&self) -> Geometry {
        Geometry::new(BYTES as u32, self.sectors.len() as u64).unwrap()
    }

    fn read_blocks(&mut self, range: core::ops::Range<u64>, bytes: &mut [u8]) -> Result<usize, ()> {
        assert_eq!(range.start + 1, range.end);
        self.reads.push(range.start);
        bytes.copy_from_slice(&self.sectors[range.start as usize]);
        Ok(BYTES)
    }
}

impl WritableBlockDevice for Disk {
    fn write_block(&mut self, lba: u64, bytes: &[u8]) -> Result<usize, ()> {
        self.writes.push(Action::Write(lba));
        let length = if self.short_write == Some(lba) {
            BYTES / 2
        } else {
            BYTES
        };
        self.sectors[lba as usize][..length].copy_from_slice(&bytes[..length]);
        Ok(length)
    }

    fn flush(&mut self) -> Result<(), ()> {
        self.writes.push(Action::Flush);
        Ok(())
    }
}

fn id(raw: u64) -> NonZeroU64 {
    NonZeroU64::new(raw).unwrap()
}

fn disk() -> Disk {
    let mut disk = Disk {
        sectors: [[0; BYTES]; 32],
        reads: Vec::new(),
        writes: Vec::new(),
        short_write: None,
    };
    let geometry = disk.geometry();
    let root = RootDirectory {
        inode: id(1),
        uid: OWNER.uid,
        gid: OWNER.gid,
        mode: 0o750,
    };
    directory::encode(
        root.inode,
        &[
            Entry {
                inode: id(4),
                kind: Kind::File,
                name: "note",
            },
            Entry {
                inode: id(3),
                kind: Kind::File,
                name: "report",
            },
        ],
        &mut disk.sectors[4],
    )
    .unwrap();
    inode_index::encode(
        geometry,
        5,
        &[
            inode_index::Entry {
                inode: id(3),
                metadata_lba: 6,
            },
            inode_index::Entry {
                inode: id(4),
                metadata_lba: 8,
            },
        ],
        &mut disk.sectors[5],
    )
    .unwrap();
    for (file, location) in [(3, 6), (4, 8)] {
        inode::encode(
            geometry,
            location,
            inode::Metadata {
                inode: id(file),
                len_bytes: 9,
                uid: OWNER.uid,
                gid: OWNER.gid,
                mode: 0o600,
            },
            &[one_block(location + 1)],
            &mut disk.sectors[location as usize],
        )
        .unwrap();
        disk.sectors[location as usize + 1].fill(file as u8);
    }
    for (slot, location) in [(0, 2), (1, 3)] {
        volume::encode(
            geometry,
            location,
            root,
            &[one_block(4)],
            &[one_block(5)],
            &mut disk.sectors[location as usize],
        )
        .unwrap();
        let checkpoint = Checkpoint {
            volume: VOLUME,
            generation: id(7 + slot as u64),
            root_lba: location,
            root_checksum: root_checksum(&disk.sectors[location as usize]),
        };
        checkpoint
            .encode(geometry, &mut disk.sectors[slot])
            .unwrap();
    }
    disk
}

fn request(change: Change<'_>) -> Request<'_> {
    Request {
        volume: VOLUME,
        generation: id(8),
        credentials: OWNER,
        name: "report",
        inode: id(3),
        change,
    }
}

fn edit(disk: &mut Disk, request: Request<'_>, pinned: &[Extent]) -> Result<Outcome, Error<()>> {
    const EMPTY: Extent = Extent { start: 0, end: 0 };
    apply(
        disk,
        request,
        pinned,
        Scratch {
            nodes: &mut [Node::default(); 4],
            jobs: &mut [DirectoryJob::default(); 4],
            current_claims: &mut [EMPTY; 12],
            previous_claims: &mut [EMPTY; 12],
            root: &mut [0; BYTES],
            leaf: &mut [0; BYTES],
            index: &mut [0; BYTES],
            new_leaf: &mut [0; BYTES],
            new_index: &mut [0; BYTES],
            transfer: &mut [0; BYTES],
        },
        4,
    )
}

fn changed(before: &[[u8; BYTES]], after: &[[u8; BYTES]]) -> Vec<usize> {
    before
        .iter()
        .zip(after)
        .enumerate()
        .filter_map(|(lba, (old, new))| (old != new).then_some(lba))
        .collect()
}

#[test]
fn rename_preserves_inode_and_reorders_new_leaf_before_checkpoint_publication() {
    let mut disk = disk();
    let before = disk.sectors;
    let Outcome::Committed(result) =
        edit(&mut disk, request(Change::Rename("alpha")), &[]).unwrap()
    else {
        panic!("expected a renamed file");
    };
    assert_eq!(result.checkpoint.generation, id(9));
    assert_eq!(
        disk.writes,
        [
            Action::Write(10),
            Action::Write(11),
            Action::Flush,
            Action::Write(0),
            Action::Flush
        ]
    );
    assert_eq!(changed(&before, &disk.sectors), [0, 10, 11]);
    let root = Root::parse(disk.geometry(), 11, &disk.sectors[11]).unwrap();
    assert_eq!(single_block(root.index_extents()), Some(5));
    let leaf = Directory::parse(&disk.sectors[10]).unwrap();
    assert_eq!(
        leaf.entries().map(|entry| entry.name).collect::<Vec<_>>(),
        ["alpha", "note"]
    );
    assert_eq!(leaf.lookup("alpha").unwrap().inode, id(3));
}

#[test]
fn unlink_removes_the_index_link_while_an_earlier_tree_remains_readable() {
    let mut disk = disk();
    let before = disk.sectors;
    let Outcome::Committed(result) =
        edit(&mut disk, request(Change::Unlink), &[one_block(10)]).unwrap()
    else {
        panic!("expected an unlinked file");
    };
    assert_eq!(result.checkpoint.root_lba, 13);
    assert_eq!(
        disk.writes,
        [
            Action::Write(11),
            Action::Write(12),
            Action::Write(13),
            Action::Flush,
            Action::Write(0),
            Action::Flush
        ]
    );
    assert_eq!(changed(&before, &disk.sectors), [0, 11, 12, 13]);
    assert!(
        Directory::parse(&disk.sectors[11])
            .unwrap()
            .lookup("report")
            .is_none()
    );
    let index = Index::parse(disk.geometry(), 12, &disk.sectors[12]).unwrap();
    assert_eq!(index.lookup(id(3)), None);
    assert_eq!(index.lookup(id(4)), Some(8));
    assert_eq!(
        Index::parse(disk.geometry(), 5, &disk.sectors[5])
            .unwrap()
            .lookup(id(3)),
        Some(6)
    );
}

#[test]
fn permission_staleness_collision_and_full_issue_no_writes() {
    let mut disk = disk();
    let before = disk.sectors;
    let denied = Request {
        credentials: Credentials {
            uid: 1002,
            gid: OWNER.gid,
        },
        ..request(Change::Unlink)
    };
    assert_eq!(edit(&mut disk, denied, &[]), Err(Error::Denied));
    assert!(!disk.reads.contains(&4));
    let stale = Request {
        generation: id(7),
        ..request(Change::Unlink)
    };
    assert_eq!(edit(&mut disk, stale, &[]), Err(Error::Stale));
    assert_eq!(
        edit(&mut disk, request(Change::Rename("note")), &[]),
        Err(Error::Exists)
    );
    assert_eq!(
        edit(&mut disk, request(Change::Rename("report")), &[]),
        Ok(Outcome::Unchanged)
    );
    assert_eq!(
        edit(
            &mut disk,
            request(Change::Unlink),
            &[Extent { start: 10, end: 32 }]
        ),
        Err(Error::Full)
    );
    assert!(disk.writes.is_empty());
    assert_eq!(before, disk.sectors);
}

#[test]
fn uncertain_staging_transfer_preserves_the_published_tree() {
    let mut disk = disk();
    let before = disk.sectors;
    disk.short_write = Some(11);
    assert_eq!(
        edit(&mut disk, request(Change::Unlink), &[]),
        Err(Error::UncertainShortWrite {
            lba: 11,
            actual: BYTES / 2
        })
    );
    assert_eq!(disk.writes, [Action::Write(10), Action::Write(11)]);
    assert_eq!(changed(&before, &disk.sectors), [10, 11]);
    let recovered = recover(&mut disk, &mut [0; BYTES]).unwrap();
    assert_eq!(recovered.checkpoint.generation, id(8));
    assert_eq!(recovered.checkpoint.root_lba, 3);
}

#[test]
fn legacy_or_unverified_peer_cannot_mutate_a_version_one_namespace() {
    let mut disk = disk();
    let legacy_root = disk.sectors[2];
    crate::tests::encode_legacy_checksum(&mut disk.sectors[0], &legacy_root);
    let before = disk.sectors;
    assert_eq!(
        edit(&mut disk, request(Change::Unlink), &[]),
        Err(Error::AlternateUnverified)
    );
    assert!(disk.writes.is_empty());
    assert_eq!(before, disk.sectors);

    let current_root = disk.sectors[3];
    crate::tests::encode_legacy_checksum(&mut disk.sectors[1], &current_root);
    let before = disk.sectors;
    assert_eq!(
        edit(&mut disk, request(Change::Rename("alpha")), &[]),
        Err(Error::Recovery(RecoveryError::BothInvalid(
            crate::CopyError::Format(crate::FormatError::UnsupportedVersion(0)),
            crate::CopyError::Format(crate::FormatError::UnsupportedVersion(0)),
        )))
    );
    assert!(disk.writes.is_empty());
    assert_eq!(before, disk.sectors);
}

fn create_request() -> Request<'static> {
    Request {
        name: "empty",
        inode: id(5),
        ..request(Change::Create { mode: 0o640 })
    }
}

#[test]
fn create_empty_file_stages_only_new_metadata_and_reopens_as_eof() {
    use crate::volume_read::{Limits, PathScratch, Reader};
    use core::num::NonZeroU32;
    let mut disk = disk();
    let before = disk.sectors;
    let Outcome::Committed(result) = edit(&mut disk, create_request(), &[one_block(10)]).unwrap()
    else {
        panic!("create must publish new checkpoint");
    };
    assert_eq!(result.checkpoint.generation, id(9));
    assert_eq!(result.checkpoint.root_lba, 14);
    assert_eq!(
        disk.writes,
        [
            Action::Write(13),
            Action::Write(11),
            Action::Write(12),
            Action::Write(14),
            Action::Flush,
            Action::Write(0),
            Action::Flush
        ]
    );
    assert_eq!(changed(&before, &disk.sectors), [0, 11, 12, 13, 14]);
    let recovered = recover(&mut disk, &mut [0; BYTES]).unwrap();
    assert_eq!(recovered.checkpoint, result.checkpoint);
    assert_eq!(recovered.other.unwrap().generation, id(8));
    let root = Root::parse(disk.geometry(), 14, &disk.sectors[14]).unwrap();
    assert_eq!(single_block(root.directory_extents()), Some(11));
    assert_eq!(single_block(root.index_extents()), Some(12));
    let leaf = Directory::parse(&disk.sectors[11]).unwrap();
    assert_eq!(
        leaf.entries().map(|entry| entry.name).collect::<Vec<_>>(),
        ["empty", "note", "report"]
    );
    assert_eq!(leaf.lookup("empty").unwrap().inode, id(5));
    let index = Index::parse(disk.geometry(), 12, &disk.sectors[12]).unwrap();
    assert_eq!(index.lookup(id(3)), Some(6));
    assert_eq!(index.lookup(id(4)), Some(8));
    assert_eq!(index.lookup(id(5)), Some(13));
    let inode = inode::Inode::parse(disk.geometry(), 13, &disk.sectors[13]).unwrap();
    assert_eq!(
        inode.metadata(),
        inode::Metadata {
            inode: id(5),
            len_bytes: 0,
            uid: OWNER.uid,
            gid: OWNER.gid,
            mode: 0o640
        }
    );
    assert_eq!(inode.extents().len(), 0);
    let mut root = [0; BYTES];
    let mut reader = Reader::open(&mut disk, VOLUME, &mut root).unwrap();
    let opened = reader
        .open_path(
            "empty",
            OWNER,
            PathScratch {
                extents: &mut [Extent { start: 0, end: 0 }; 1],
                index: &mut [None; 3],
                sector: &mut [0; BYTES],
                inode: &mut [0; BYTES],
            },
            Limits {
                directory_blocks: NonZeroU32::MIN,
                index_blocks: NonZeroU32::MIN,
                data_transfer: NonZeroU32::MIN,
            },
        )
        .unwrap();
    assert_eq!(reader.open_length(&opened), Ok(0));
    let mut output = [0x23; 16];
    assert_eq!(
        reader.read_open(
            &opened,
            0,
            &mut output,
            &mut [0; BYTES],
            &mut [0; BYTES],
            NonZeroU32::MIN
        ),
        Ok(0)
    );
    assert_eq!(output, [0x23; 16]);
    assert!(!disk.reads.contains(&7) && !disk.reads.contains(&9));
}

#[test]
fn create_rejects_bad_mode_name_permission_duplicate_full_and_existing_id_without_changes() {
    let mut disk = disk();
    let before = disk.sectors;
    assert_eq!(
        edit(
            &mut disk,
            Request {
                change: Change::Create { mode: 0o4640 },
                ..create_request()
            },
            &[]
        ),
        Err(Error::Inode(inode::Error::Mode))
    );
    assert_eq!(
        edit(
            &mut disk,
            Request {
                name: "../empty",
                ..create_request()
            },
            &[]
        ),
        Err(Error::BadName)
    );
    assert!(disk.reads.is_empty());
    assert_eq!(
        edit(
            &mut disk,
            Request {
                credentials: Credentials {
                    uid: OWNER.uid + 1,
                    gid: OWNER.gid
                },
                ..create_request()
            },
            &[]
        ),
        Err(Error::Denied)
    );
    assert!(!disk.reads.contains(&4));
    assert_eq!(
        edit(
            &mut disk,
            Request {
                name: "note",
                ..create_request()
            },
            &[]
        ),
        Err(Error::Exists)
    );
    assert_eq!(
        edit(
            &mut disk,
            Request {
                generation: id(7),
                ..create_request()
            },
            &[]
        ),
        Err(Error::Stale)
    );
    for identity in [id(1), id(3), id(4)] {
        assert_eq!(
            edit(
                &mut disk,
                Request {
                    inode: identity,
                    ..create_request()
                },
                &[]
            ),
            Err(Error::InodeInUse(identity))
        );
    }
    assert_eq!(
        edit(
            &mut disk,
            create_request(),
            &[Extent { start: 13, end: 32 }]
        ),
        Err(Error::Full)
    );
    assert!(disk.writes.is_empty());
    assert_eq!(disk.sectors, before);
}

#[test]
fn create_rejects_inode_reachable_only_from_the_predecessor_and_mixed_versions() {
    let mut disk = disk();
    edit(&mut disk, request(Change::Unlink), &[]).unwrap();
    disk.writes.clear();
    let before = disk.sectors;
    assert_eq!(
        edit(
            &mut disk,
            Request {
                generation: id(9),
                inode: id(3),
                ..create_request()
            },
            &[]
        ),
        Err(Error::InodeInUse(id(3)))
    );
    assert_eq!(disk.sectors, before);
    let old_root = disk.sectors[3];
    crate::tests::encode_legacy_checksum(&mut disk.sectors[1], &old_root);
    let before = disk.sectors;
    assert_eq!(
        edit(
            &mut disk,
            Request {
                generation: id(9),
                ..create_request()
            },
            &[]
        ),
        Err(Error::AlternateUnverified)
    );
    assert!(disk.writes.is_empty());
    assert_eq!(disk.sectors, before);
}

#[test]
fn create_short_stage_never_publishes_and_new_inode_gets_callers_primary_identity() {
    let mut disk = disk();
    let geometry = disk.geometry();
    let caller = Credentials {
        uid: OWNER.uid + 7,
        gid: OWNER.gid,
    };
    for (slot, location) in [(0, 2), (1, 3)] {
        volume::encode(
            geometry,
            location,
            RootDirectory {
                inode: id(1),
                uid: OWNER.uid,
                gid: OWNER.gid,
                mode: 0o770,
            },
            &[one_block(4)],
            &[one_block(5)],
            &mut disk.sectors[location as usize],
        )
        .unwrap();
        Checkpoint {
            volume: VOLUME,
            generation: id(7 + slot as u64),
            root_lba: location,
            root_checksum: root_checksum(&disk.sectors[location as usize]),
        }
        .encode(geometry, &mut disk.sectors[slot])
        .unwrap();
    }
    let before = disk.sectors;
    disk.short_write = Some(10);
    assert_eq!(
        edit(
            &mut disk,
            Request {
                credentials: caller,
                ..create_request()
            },
            &[]
        ),
        Err(Error::UncertainShortWrite {
            lba: 10,
            actual: BYTES / 2
        })
    );
    assert_eq!(disk.writes, [Action::Write(12), Action::Write(10)]);
    assert_eq!(changed(&before, &disk.sectors), [10, 12]);
    assert_eq!(
        recover(&mut disk, &mut [0; BYTES])
            .unwrap()
            .checkpoint
            .generation,
        id(8)
    );
    disk.short_write = None;
    disk.writes.clear();
    edit(
        &mut disk,
        Request {
            credentials: caller,
            ..create_request()
        },
        &[],
    )
    .unwrap();
    let new = inode::Inode::parse(geometry, 12, &disk.sectors[12]).unwrap();
    assert_eq!(new.metadata().uid, caller.uid);
    assert_eq!(new.metadata().gid, caller.gid);
    assert_eq!(new.metadata().mode, 0o640);
}

fn mkdir_request(mode: u16) -> Request<'static> {
    Request {
        name: "folder",
        inode: id(5),
        ..request(Change::Mkdir { mode })
    }
}

fn rmdir_request() -> Request<'static> {
    Request {
        generation: id(9),
        name: "folder",
        inode: id(5),
        ..request(Change::Rmdir)
    }
}

#[test]
fn mkdir_publishes_zero_leaf_child_and_reopens_empty_name() {
    use crate::volume_read::{self, Limits, PathRequest, PathScratch, Reader};
    use core::num::NonZeroU32;
    let mut disk = disk();
    let before = disk.sectors;
    let Outcome::Committed(result) =
        edit(&mut disk, mkdir_request(0o750), &[one_block(10)]).unwrap()
    else {
        panic!("mkdir must publish");
    };
    assert_eq!(result.checkpoint.root_lba, 14);
    assert_eq!(result.checkpoint.generation, id(9));
    assert_eq!(
        disk.writes,
        [
            Action::Write(13),
            Action::Write(11),
            Action::Write(12),
            Action::Write(14),
            Action::Flush,
            Action::Write(0),
            Action::Flush
        ]
    );
    assert_eq!(changed(&before, &disk.sectors), [0, 11, 12, 13, 14]);
    let leaf = Directory::parse(&disk.sectors[11]).unwrap();
    assert_eq!(
        leaf.lookup("folder"),
        Some(Entry {
            inode: id(5),
            name: "folder",
            kind: Kind::Directory
        })
    );
    let index = Index::parse(disk.geometry(), 12, &disk.sectors[12]).unwrap();
    assert_eq!(index.lookup(id(5)), Some(13));
    let child = child::Child::parse(disk.geometry(), 13, &disk.sectors[13]).unwrap();
    assert_eq!(
        child.metadata,
        child::Metadata {
            directory: RootDirectory {
                inode: id(5),
                uid: OWNER.uid,
                gid: OWNER.gid,
                mode: 0o750
            },
            parent: id(1)
        }
    );
    assert_eq!(child.leaf_extents().len(), 0);
    let before_reads = disk.reads.len();
    let mut root = [0; BYTES];
    let mut reader = Reader::open(&mut disk, VOLUME, &mut root).unwrap();
    let mut output = [0x23; 16];
    let mut read = |name| {
        reader.read_path(
            PathRequest {
                credentials: OWNER,
                path: name,
                offset: 0,
            },
            &mut output,
            PathScratch {
                extents: &mut [Extent { start: 0, end: 0 }; 2],
                index: &mut [None; 3],
                sector: &mut [0; BYTES],
                inode: &mut [0; BYTES],
            },
            Limits {
                directory_blocks: NonZeroU32::MIN,
                index_blocks: NonZeroU32::MIN,
                data_transfer: NonZeroU32::MIN,
            },
        )
    };
    assert_eq!(read("folder"), Err(volume_read::Error::NotFile));
    assert_eq!(read("folder/missing"), Err(volume_read::Error::Missing));
    assert_eq!(output, [0x23; 16]);
    assert!(!disk.reads[before_reads..].contains(&7) && !disk.reads[before_reads..].contains(&9));
}

#[test]
fn rmdir_empty_child_preserves_predecessor_and_refuses_recycling_its_identity() {
    let mut disk = disk();
    // Child mode is intentionally inaccessible. Removal authorizes the parent.
    edit(&mut disk, mkdir_request(0), &[]).unwrap();
    let before = disk.sectors;
    disk.writes.clear();
    let Outcome::Committed(result) = edit(&mut disk, rmdir_request(), &[one_block(14)]).unwrap()
    else {
        panic!("rmdir must publish");
    };
    assert_eq!(result.checkpoint.generation, id(10));
    assert_eq!(result.checkpoint.root_lba, 17);
    assert_eq!(
        disk.writes,
        [
            Action::Write(15),
            Action::Write(16),
            Action::Write(17),
            Action::Flush,
            Action::Write(1),
            Action::Flush
        ]
    );
    assert_eq!(changed(&before, &disk.sectors), [1, 15, 16, 17]);
    assert!(
        Directory::parse(&disk.sectors[15])
            .unwrap()
            .lookup("folder")
            .is_none()
    );
    assert_eq!(
        Index::parse(disk.geometry(), 16, &disk.sectors[16])
            .unwrap()
            .lookup(id(5)),
        None
    );
    assert_eq!(
        Directory::parse(&disk.sectors[10])
            .unwrap()
            .lookup("folder")
            .unwrap()
            .inode,
        id(5)
    );
    assert_eq!(
        Index::parse(disk.geometry(), 11, &disk.sectors[11])
            .unwrap()
            .lookup(id(5)),
        Some(12)
    );
    assert_eq!(
        child::Child::parse(disk.geometry(), 12, &disk.sectors[12])
            .unwrap()
            .metadata
            .directory
            .mode,
        0
    );
    let recovered = recover(&mut disk, &mut [0; BYTES]).unwrap();
    assert_eq!(recovered.checkpoint, result.checkpoint);
    assert_eq!(recovered.other.unwrap().generation, id(9));
    {
        use crate::volume_read::{self, Limits, PathRequest, PathScratch, Reader};
        use core::num::NonZeroU32;
        let mut root = [0; BYTES];
        let mut reader = Reader::open(&mut disk, VOLUME, &mut root).unwrap();
        let mut untouched = [0x23; 8];
        assert_eq!(
            reader.read_path(
                PathRequest {
                    credentials: OWNER,
                    path: "folder/missing",
                    offset: 0
                },
                &mut untouched,
                PathScratch {
                    extents: &mut [Extent { start: 0, end: 0 }; 2],
                    index: &mut [None; 3],
                    sector: &mut [0; BYTES],
                    inode: &mut [0; BYTES]
                },
                Limits {
                    directory_blocks: NonZeroU32::MIN,
                    index_blocks: NonZeroU32::MIN,
                    data_transfer: NonZeroU32::MIN
                }
            ),
            Err(volume_read::Error::Missing)
        );
        assert_eq!(untouched, [0x23; 8]);
    }
    let before = disk.sectors;
    disk.writes.clear();
    assert_eq!(
        edit(
            &mut disk,
            Request {
                generation: id(10),
                name: "other",
                ..mkdir_request(0o700)
            },
            &[]
        ),
        Err(Error::InodeInUse(id(5)))
    );
    assert!(disk.writes.is_empty());
    assert_eq!(disk.sectors, before);
}

fn child_with_leaf(nonempty: bool) -> Disk {
    let mut disk = disk();
    edit(&mut disk, mkdir_request(0o700), &[]).unwrap();
    disk.writes.clear();
    let geometry = disk.geometry();
    child::encode(
        geometry,
        12,
        child::Metadata {
            directory: RootDirectory {
                inode: id(5),
                uid: OWNER.uid,
                gid: OWNER.gid,
                mode: 0o700,
            },
            parent: id(1),
        },
        &[one_block(14)],
        &mut disk.sectors[12],
    )
    .unwrap();
    if nonempty {
        directory::encode(
            id(5),
            &[Entry {
                inode: id(6),
                kind: Kind::File,
                name: "inner",
            }],
            &mut disk.sectors[14],
        )
        .unwrap();
        inode::encode(
            geometry,
            15,
            inode::Metadata {
                inode: id(6),
                len_bytes: 0,
                uid: OWNER.uid,
                gid: OWNER.gid,
                mode: 0o600,
            },
            &[],
            &mut disk.sectors[15],
        )
        .unwrap();
        inode_index::encode(
            geometry,
            11,
            &[
                inode_index::Entry {
                    inode: id(3),
                    metadata_lba: 6,
                },
                inode_index::Entry {
                    inode: id(4),
                    metadata_lba: 8,
                },
                inode_index::Entry {
                    inode: id(5),
                    metadata_lba: 12,
                },
                inode_index::Entry {
                    inode: id(6),
                    metadata_lba: 15,
                },
            ],
            &mut disk.sectors[11],
        )
        .unwrap();
    } else {
        directory::encode(id(5), &[], &mut disk.sectors[14]).unwrap();
    }
    disk
}

#[test]
fn rmdir_checks_real_allocated_child_leaves_and_refuses_nonempty() {
    let mut disk = child_with_leaf(true);
    let before = disk.sectors;
    assert_eq!(
        edit(&mut disk, rmdir_request(), &[Extent { start: 16, end: 32 }]),
        Err(Error::NotEmpty)
    );
    assert!(disk.writes.is_empty());
    assert_eq!(disk.sectors, before);
    let mut disk = child_with_leaf(false);
    let before = disk.sectors;
    let Outcome::Committed(commit) = edit(&mut disk, rmdir_request(), &[]).unwrap() else {
        panic!("empty leaf directory must be removable");
    };
    assert_eq!(commit.checkpoint.root_lba, 17);
    assert_eq!(changed(&before, &disk.sectors), [1, 15, 16, 17]);
    assert_eq!(disk.sectors[14], before[14]);
}

#[test]
fn directory_mutations_refuse_wrong_type_mode_permission_full_and_mixed_version() {
    let mut disk = disk();
    let before = disk.sectors;
    assert_eq!(
        edit(&mut disk, mkdir_request(0o2750), &[]),
        Err(Error::Child(volume::Error::Mode))
    );
    assert_eq!(
        edit(
            &mut disk,
            Request {
                name: "..",
                ..mkdir_request(0o700)
            },
            &[]
        ),
        Err(Error::BadName)
    );
    assert!(disk.reads.is_empty());
    let denied = Credentials {
        uid: OWNER.uid + 1,
        gid: OWNER.gid,
    };
    assert_eq!(
        edit(
            &mut disk,
            Request {
                credentials: denied,
                ..mkdir_request(0o700)
            },
            &[]
        ),
        Err(Error::Denied)
    );
    assert!(!disk.reads.contains(&4));
    assert_eq!(
        edit(
            &mut disk,
            Request {
                name: "note",
                ..mkdir_request(0o700)
            },
            &[]
        ),
        Err(Error::Exists)
    );
    assert_eq!(
        edit(
            &mut disk,
            Request {
                generation: id(8),
                name: "note",
                inode: id(4),
                ..rmdir_request()
            },
            &[]
        ),
        Err(Error::NotDirectory)
    );
    assert_eq!(
        edit(
            &mut disk,
            mkdir_request(0o700),
            &[Extent { start: 13, end: 32 }]
        ),
        Err(Error::Full)
    );
    assert!(disk.writes.is_empty());
    assert_eq!(disk.sectors, before);
    let old = disk.sectors[2];
    crate::tests::encode_legacy_checksum(&mut disk.sectors[0], &old);
    let before = disk.sectors;
    assert_eq!(
        edit(&mut disk, mkdir_request(0o700), &[]),
        Err(Error::AlternateUnverified)
    );
    assert!(disk.writes.is_empty());
    assert_eq!(disk.sectors, before);
    let mut disk = child_with_leaf(false);
    let before = disk.sectors;
    assert_eq!(
        edit(
            &mut disk,
            Request {
                credentials: denied,
                ..rmdir_request()
            },
            &[]
        ),
        Err(Error::Denied)
    );
    assert_eq!(
        edit(
            &mut disk,
            Request {
                inode: id(6),
                ..rmdir_request()
            },
            &[]
        ),
        Err(Error::Stale)
    );
    assert_eq!(
        edit(
            &mut disk,
            Request {
                generation: id(9),
                name: "folder",
                inode: id(5),
                ..request(Change::Unlink)
            },
            &[]
        ),
        Err(Error::NotFile)
    );
    assert_eq!(
        edit(&mut disk, rmdir_request(), &[Extent { start: 17, end: 32 }]),
        Err(Error::Full)
    );
    assert!(disk.writes.is_empty());
    assert_eq!(disk.sectors, before);
    let old = disk.sectors[3];
    crate::tests::encode_legacy_checksum(&mut disk.sectors[1], &old);
    let before = disk.sectors;
    assert_eq!(
        edit(&mut disk, rmdir_request(), &[]),
        Err(Error::AlternateUnverified)
    );
    assert!(disk.writes.is_empty());
    assert_eq!(disk.sectors, before);
}

#[test]
fn uncertain_mkdir_and_rmdir_writes_leave_both_selected_predecessors_intact() {
    let mut disk = disk();
    let before = disk.sectors;
    disk.short_write = Some(10);
    assert_eq!(
        edit(&mut disk, mkdir_request(0o700), &[]),
        Err(Error::UncertainShortWrite {
            lba: 10,
            actual: BYTES / 2
        })
    );
    assert_eq!(disk.writes, [Action::Write(12), Action::Write(10)]);
    assert_eq!(changed(&before, &disk.sectors), [10, 12]);
    assert_eq!(
        recover(&mut disk, &mut [0; BYTES])
            .unwrap()
            .checkpoint
            .generation,
        id(8)
    );
    let mut disk = child_with_leaf(false);
    let before = disk.sectors;
    disk.short_write = Some(16);
    assert_eq!(
        edit(&mut disk, rmdir_request(), &[]),
        Err(Error::UncertainShortWrite {
            lba: 16,
            actual: BYTES / 2
        })
    );
    assert_eq!(disk.writes, [Action::Write(15), Action::Write(16)]);
    assert_eq!(changed(&before, &disk.sectors), [15, 16]);
    assert_eq!(
        recover(&mut disk, &mut [0; BYTES])
            .unwrap()
            .checkpoint
            .generation,
        id(9)
    );
}
