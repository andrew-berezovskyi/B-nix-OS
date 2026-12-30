extern crate std;

use super::*;
use crate::root_checksum;
use crate::{
    Checkpoint, directory,
    volume::{RootDirectory, child},
};
use bnix_gpt::Geometry;
use bnix_initramfs::crc32;
use core::{num::NonZeroU64, ops::Range};
use std::vec::Vec;

const LBS: usize = 512;
const VOLUME: [u8; 16] = [7; 16];
const ALLOWED: Credentials = Credentials {
    uid: 1003,
    gid: 2002,
};
const UNCHANGED: [u8; 12] = [0x23; 12];
const NAME: &str = "docs/notes/report";

struct Disk {
    data: [[u8; LBS]; 32],
    reads: Vec<u64>,
}

impl BlockDevice for Disk {
    type Error = ();

    fn geometry(&self) -> Geometry {
        Geometry::new(LBS as u32, self.data.len() as u64).unwrap()
    }

    fn read_blocks(&mut self, lbas: Range<u64>, bytes: &mut [u8]) -> Result<usize, ()> {
        assert_eq!(lbas.end - lbas.start, 1);
        self.reads.push(lbas.start);
        bytes.copy_from_slice(&self.data[lbas.start as usize]);
        Ok(bytes.len())
    }
}

fn id(number: u64) -> NonZeroU64 {
    NonZeroU64::new(number).unwrap()
}

fn extent(block: u64) -> Extent {
    Extent {
        start: block,
        end: block + 1,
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

fn name(inode: u64, kind: Kind, name: &str) -> directory::Entry<'_> {
    directory::Entry {
        inode: id(inode),
        kind,
        name,
    }
}

fn index_entry(inode: u64, metadata_lba: u64) -> inode_index::Entry {
    inode_index::Entry {
        inode: id(inode),
        metadata_lba,
    }
}

fn child_metadata(inode: u64, parent: u64, mode: u16) -> child::Metadata {
    child::Metadata {
        directory: directory_identity(inode, mode),
        parent: id(parent),
    }
}

impl Disk {
    fn set_child(&mut self, lba: u64, metadata: child::Metadata, leaf: u64) {
        child::encode(
            self.geometry(),
            lba,
            metadata,
            &[extent(leaf)],
            &mut self.data[lba as usize],
        )
        .unwrap();
    }

    fn set_file(&mut self, first: u64) {
        inode::encode(
            self.geometry(),
            11,
            inode::Metadata {
                inode: id(4),
                len_bytes: 600,
                uid: 1001,
                gid: 2002,
                mode: 0o440,
            },
            &[extent(first), extent(14)],
            &mut self.data[11],
        )
        .unwrap();
    }

    fn update_index(&mut self, records: &[inode_index::Entry]) {
        inode_index::encode(self.geometry(), 6, records, &mut self.data[6]).unwrap();
    }

    fn leaf(&mut self, lba: usize, inode: u64, entry: directory::Entry<'_>) {
        directory::encode(id(inode), &[entry], &mut self.data[lba]).unwrap();
    }
}

fn disk() -> Disk {
    let mut disk = Disk {
        data: [[0; LBS]; 32],
        reads: Vec::new(),
    };
    let geometry = disk.geometry();
    for (slot, generation, root_lba) in [(0, 7, 2), (1, 12, 3)] {
        volume::encode(
            geometry,
            root_lba,
            directory_identity(1, 0o710),
            &[extent(4)],
            &[Extent { start: 5, end: 7 }],
            &mut disk.data[root_lba as usize],
        )
        .unwrap();
        let checkpoint = Checkpoint {
            volume: VOLUME,
            generation: id(generation),
            root_lba,
            root_checksum: root_checksum(&disk.data[root_lba as usize]),
        };
        checkpoint.encode(geometry, &mut disk.data[slot]).unwrap();
    }
    disk.leaf(4, 1, name(2, Kind::Directory, "docs"));
    inode_index::encode(geometry, 5, &[index_entry(2, 7)], &mut disk.data[5]).unwrap();
    disk.update_index(&[index_entry(3, 9), index_entry(4, 11), index_entry(5, 13)]);
    disk.set_child(7, child_metadata(2, 1, 0o710), 8);
    disk.leaf(8, 2, name(3, Kind::Directory, "notes"));
    disk.set_child(9, child_metadata(3, 2, 0o710), 10);
    disk.leaf(10, 3, name(4, Kind::File, "report"));
    disk.set_file(15);
    disk.data[15].fill(0x33);
    disk.data[14].fill(0xb7);
    disk
}

fn read(
    disk: &mut Disk,
    pathname: &str,
    credentials: Credentials,
    blocks: (u32, u32),
) -> (Result<usize, Error<()>>, [u8; 12]) {
    let mut root = [0; LBS];
    let mut reader = Reader::open(disk, VOLUME, &mut root).unwrap();
    reader.device.reads.clear();
    let mut output = UNCHANGED;
    let result = reader.read_path(
        PathRequest {
            credentials,
            path: pathname,
            offset: 510,
        },
        &mut output,
        PathScratch {
            extents: &mut [Extent { start: 0, end: 0 }; 3],
            index: &mut [None; 4],
            sector: &mut [0; LBS],
            inode: &mut [0; LBS],
        },
        Limits {
            directory_blocks: NonZeroU32::new(blocks.0).unwrap(),
            index_blocks: NonZeroU32::new(blocks.1).unwrap(),
            data_transfer: NonZeroU32::MIN,
        },
    );
    (result, output)
}

fn denied(
    disk: &mut Disk,
    path: &str,
    credentials: Credentials,
    budget: (u32, u32),
    error: Error<()>,
    observed: &[u64],
) {
    assert_eq!(
        read(disk, path, credentials, budget),
        (Err(error), UNCHANGED)
    );
    assert_eq!(disk.reads, observed);
}

#[test]
fn nested_read_has_one_index_pass_and_two_ordered_fragments() {
    let mut disk = disk();
    let (result, output) = read(&mut disk, NAME, ALLOWED, (3, 2));
    assert_eq!(result, Ok(12));
    assert_eq!(output[..2], [0x33; 2]);
    assert_eq!(output[2..], [0xb7; 10]);
    assert_eq!(disk.reads, [4, 5, 6, 7, 8, 9, 10, 11, 15, 14]);
}

#[test]
fn an_open_handle_reads_only_its_validated_inode_and_fragments() {
    let mut disk = disk();
    let mut root = [0; LBS];
    let mut reader = Reader::open(&mut disk, VOLUME, &mut root).unwrap();
    reader.device.reads.clear();
    let handle = open_handle(&mut reader);
    assert_eq!(handle.len_bytes(), 600);
    assert_eq!(reader.open_length(&handle), Ok(600));
    assert_eq!(reader.device.reads, [4, 5, 6, 7, 8, 9, 10, 11]);
    reader.device.reads.clear();
    let mut output = UNCHANGED;
    assert_eq!(read_handle(&mut reader, &handle, &mut output), Ok(12));
    assert_eq!(output[..2], [0x33; 2]);
    assert_eq!(output[2..], [0xb7; 10]);
    assert_eq!(reader.device.reads, [11, 15, 14]);
}

#[test]
fn stale_snapshot_and_reencoded_inode_are_refused_before_payload_reads() {
    let mut disk = disk();
    let handle = {
        let mut root = [0; LBS];
        open_handle(&mut Reader::open(&mut disk, VOLUME, &mut root).unwrap())
    };
    disk.set_file(16);
    let mut root = [0; LBS];
    let mut output = UNCHANGED;
    {
        let mut reader = Reader::open(&mut disk, VOLUME, &mut root).unwrap();
        reader.device.reads.clear();
        assert_eq!(
            read_handle(&mut reader, &handle, &mut output),
            Err(Error::OpenFileChanged)
        );
        assert_eq!(reader.device.reads, [11]);
        assert_eq!(output, UNCHANGED);
    }
    let geometry = disk.geometry();
    let mut record = Checkpoint::decode(geometry, &disk.data[1]).unwrap();
    record.generation = id(13);
    record.encode(geometry, &mut disk.data[1]).unwrap();
    let mut reader = Reader::open(&mut disk, VOLUME, &mut root).unwrap();
    reader.device.reads.clear();
    assert_eq!(reader.open_length(&handle), Err(Error::OpenFileChanged));
    assert_eq!(
        read_handle(&mut reader, &handle, &mut output),
        Err(Error::OpenFileChanged)
    );
    assert!(reader.device.reads.is_empty());
    assert_eq!(output, UNCHANGED);
}

#[test]
fn foreign_volume_and_geometry_handles_refuse_cached_length_and_reads_without_io() {
    let mut disk = disk();
    let mut handle = {
        let mut root = [0; LBS];
        open_handle(&mut Reader::open(&mut disk, VOLUME, &mut root).unwrap())
    };
    let geometry = disk.geometry();
    handle.geometry = Geometry::new(LBS as u32, geometry.block_count() + 1).unwrap();
    let mut root = [0; LBS];
    let mut output = UNCHANGED;
    {
        let mut reader = Reader::open(&mut disk, VOLUME, &mut root).unwrap();
        reader.device.reads.clear();
        assert_eq!(reader.open_length(&handle), Err(Error::OpenFileChanged));
        assert_eq!(
            read_handle(&mut reader, &handle, &mut output),
            Err(Error::OpenFileChanged)
        );
        assert!(reader.device.reads.is_empty());
    }
    handle.geometry = geometry;
    let foreign = [0x31; 16];
    for slot in 0..=1 {
        let mut checkpoint = Checkpoint::decode(geometry, &disk.data[slot]).unwrap();
        checkpoint.volume = foreign;
        checkpoint.encode(geometry, &mut disk.data[slot]).unwrap();
    }
    let mut reader = Reader::open(&mut disk, foreign, &mut root).unwrap();
    reader.device.reads.clear();
    assert_eq!(reader.open_length(&handle), Err(Error::OpenFileChanged));
    assert_eq!(
        read_handle(&mut reader, &handle, &mut output),
        Err(Error::OpenFileChanged)
    );
    assert!(reader.device.reads.is_empty());
    assert_eq!(output, UNCHANGED);
}

fn open_handle(reader: &mut Reader<'_, '_, Disk>) -> OpenFile {
    reader
        .open_path(
            NAME,
            ALLOWED,
            PathScratch {
                extents: &mut [Extent { start: 0, end: 0 }; 3],
                index: &mut [None; 4],
                sector: &mut [0; LBS],
                inode: &mut [0; LBS],
            },
            Limits {
                directory_blocks: NonZeroU32::new(3).unwrap(),
                index_blocks: NonZeroU32::new(2).unwrap(),
                data_transfer: NonZeroU32::MIN,
            },
        )
        .unwrap()
}

fn read_handle(
    reader: &mut Reader<'_, '_, Disk>,
    handle: &OpenFile,
    output: &mut [u8],
) -> Result<usize, Error<()>> {
    reader.read_open(
        handle,
        510,
        output,
        &mut [0; LBS],
        &mut [0; LBS],
        NonZeroU32::MIN,
    )
}

#[test]
fn rejects_noncanonical_paths_and_unsearchable_directories_before_their_leaves() {
    let mut disk = disk();
    for path in [
        "",
        "/docs",
        "docs/",
        "docs//report",
        "docs/./report",
        "docs/../report",
        "docs/\u{7f}",
        "a/a/a/a/a/a/a/a/a",
    ] {
        denied(&mut disk, path, ALLOWED, (3, 2), Error::InvalidPath, &[]);
    }
    let no_group = Credentials {
        uid: 1003,
        gid: 1001,
    };
    denied(&mut disk, NAME, no_group, (3, 2), Error::Denied, &[]);
    disk.set_child(7, child_metadata(2, 1, 0o700), 8);
    denied(
        &mut disk,
        NAME,
        ALLOWED,
        (3, 2),
        Error::Denied,
        &[4, 5, 6, 7],
    );
}

#[test]
fn rejects_cross_parent_repeated_ancestor_and_self_parent_metadata() {
    let mut disk = disk();
    disk.set_child(9, child_metadata(3, 1, 0o710), 10);
    denied(
        &mut disk,
        NAME,
        ALLOWED,
        (3, 2),
        Error::BadReference,
        &[4, 5, 6, 7, 8, 9],
    );

    disk.leaf(8, 2, name(1, Kind::Directory, "notes"));
    denied(
        &mut disk,
        NAME,
        ALLOWED,
        (3, 2),
        Error::DirectoryCycle,
        &[4, 5, 6, 7, 8],
    );

    disk.leaf(8, 2, name(3, Kind::Directory, "notes"));
    disk.set_child(9, child_metadata(3, 2, 0o710), 10);
    disk.data[9][40..48].copy_from_slice(&3_u64.to_le_bytes());
    let crc = crc32(&disk.data[9][..72]);
    disk.data[9][72..76].copy_from_slice(&crc.to_le_bytes());
    denied(
        &mut disk,
        NAME,
        ALLOWED,
        (3, 2),
        Error::DirectoryInode(volume::Error::Identity),
        &[4, 5, 6, 7, 8, 9],
    );
}

#[test]
fn rejects_mismatched_types_and_corrupt_child_metadata() {
    let mut disk = disk();
    disk.leaf(4, 1, name(2, Kind::File, "docs"));
    denied(&mut disk, NAME, ALLOWED, (3, 2), Error::NotDirectory, &[4]);
    disk.leaf(4, 1, name(4, Kind::Directory, "docs"));
    denied(
        &mut disk,
        NAME,
        ALLOWED,
        (3, 2),
        Error::DirectoryInode(volume::Error::Header),
        &[4, 5, 6, 11],
    );
    disk.leaf(4, 1, name(2, Kind::Directory, "docs"));
    disk.data[7][48] ^= 1;
    denied(
        &mut disk,
        NAME,
        ALLOWED,
        (3, 2),
        Error::DirectoryInode(volume::Error::Checksum),
        &[4, 5, 6, 7],
    );
}

#[test]
fn rejects_aliases_between_index_pages_and_in_path_allocations() {
    let mut disk = disk();
    disk.update_index(&[index_entry(3, 7), index_entry(4, 11)]);
    denied(
        &mut disk,
        NAME,
        ALLOWED,
        (3, 2),
        Error::BadReference,
        &[4, 5, 6],
    );

    disk.update_index(&[index_entry(3, 9), index_entry(4, 11), index_entry(5, 13)]);
    for alias in [2, 3, 4, 5, 8, 13] {
        disk.set_child(9, child_metadata(3, 2, 0o710), alias);
        denied(
            &mut disk,
            NAME,
            ALLOWED,
            (3, 2),
            Error::BadReference,
            &[4, 5, 6, 7, 8, 9],
        );
    }
    disk.set_child(9, child_metadata(3, 2, 0o710), 10);
    for alias in [2, 3, 5, 8, 10, 13] {
        disk.set_file(alias);
        denied(
            &mut disk,
            NAME,
            ALLOWED,
            (3, 2),
            Error::BadReference,
            &[4, 5, 6, 7, 8, 9, 10, 11],
        );
    }
}

#[test]
fn bounded_index_and_leaf_budgets_are_cumulative_per_request() {
    let mut disk = disk();
    denied(&mut disk, NAME, ALLOWED, (3, 1), Error::Budget, &[4, 5]);
    denied(
        &mut disk,
        NAME,
        ALLOWED,
        (2, 2),
        Error::Budget,
        &[4, 5, 6, 7, 8, 9],
    );
    denied(&mut disk, "absent", ALLOWED, (3, 2), Error::Missing, &[4]);
}

fn clean_inventory_disk() -> Disk {
    let mut disk = disk();
    disk.update_index(&[index_entry(3, 9), index_entry(4, 11)]);
    disk
}

fn mount_fixture<'device, 'root>(
    disk: &'device mut Disk,
    root: &'root mut [u8; LBS],
) -> Result<crate::mounted::MountedVolume<'device, 'root, Disk, 2, 1>, crate::mounted::MountError<()>>
{
    use crate::{inventory, mounted::MountedVolume};
    MountedVolume::mount(
        disk,
        VOLUME,
        root,
        inventory::Scratch {
            nodes: &mut [inventory::Node::default(); 3],
            jobs: &mut [inventory::DirectoryJob::default(); 2],
            claims: &mut [Extent { start: 0, end: 0 }; 16],
            root: &mut [0; LBS],
            leaf: &mut [0; LBS],
            inode: &mut [0; LBS],
        },
        10,
    )
}

#[test]
fn mounted_admission_binds_the_scanned_pair_and_physical_slot() {
    use crate::{
        inventory,
        mounted::{MountError, MountedVolume},
        publication_guard::Snapshot,
        recover,
    };
    for change in 0..=3 {
        let mut disk = clean_inventory_disk();
        let observed = recover(&mut disk, &mut [0; LBS]).unwrap();
        let expected = Snapshot {
            slot: observed.slot,
            current: observed.checkpoint,
            previous: observed.other.unwrap(),
        };
        // Each replacement is independently valid. A fresh open by volume
        // alone cannot tell it apart from the pair scanned by the caller.
        let geometry = disk.geometry();
        match change {
            0 => (),
            1 => disk.data.swap(0, 1),
            2 => Checkpoint {
                generation: id(8),
                ..expected.previous
            }
            .encode(geometry, &mut disk.data[0])
            .unwrap(),
            3 => Checkpoint {
                generation: id(13),
                ..expected.current
            }
            .encode(geometry, &mut disk.data[1])
            .unwrap(),
            _ => unreachable!(),
        }
        assert!(mount_fixture(&mut disk, &mut [0; LBS]).is_ok());
        let original = disk.data;
        disk.reads.clear();
        let mut root = [0x55; LBS];
        let attempt = MountedVolume::<_, 2, 1>::mount_snapshot(
            &mut disk,
            VOLUME,
            expected,
            &mut root,
            inventory::Scratch {
                nodes: &mut [inventory::Node::default(); 3],
                jobs: &mut [inventory::DirectoryJob::default(); 2],
                claims: &mut [Extent { start: 0, end: 0 }; 16],
                root: &mut [0; LBS],
                leaf: &mut [0; LBS],
                inode: &mut [0; LBS],
            },
            10,
        );
        if change == 0 {
            let mut owner = attempt.unwrap();
            assert_eq!(owner.checkpoint(), expected.current);
            assert_eq!(owner.ownership(), Default::default());
            assert!(!owner.finish_release().unwrap().recovery_required);
        } else {
            assert!(
                matches!(attempt, Err(MountError::SnapshotChanged)),
                "change {change}"
            );
            // Recovery reads the two records and their roots, nothing else.
            assert_eq!(disk.reads.len(), 4);
            assert_eq!(root, [0x55; LBS]);
        }
        assert_eq!(disk.data, original);
    }
}

#[test]
fn mounted_admission_binds_the_volume_before_scan_and_the_slot_after_scan() {
    use crate::{
        inventory,
        mounted::{MountError, MountedVolume},
        publication_guard::Snapshot,
        recover,
    };

    struct SwapOnReopen(Disk);

    impl BlockDevice for SwapOnReopen {
        type Error = ();

        fn geometry(&self) -> Geometry {
            self.0.geometry()
        }

        fn read_blocks(&mut self, lbas: Range<u64>, bytes: &mut [u8]) -> Result<usize, ()> {
            // Neither inventory nor payload can claim the two checkpoint sectors.
            // Only the mount's second recovery sees the opposite physical order.
            if lbas.start == 0 && self.0.reads.contains(&0) {
                self.0.data.swap(0, 1);
            }
            self.0.read_blocks(lbas, bytes)
        }
    }

    for volume in [VOLUME, [9; 16]] {
        let mut disk = clean_inventory_disk();
        let first = recover(&mut disk, &mut [0; LBS]).unwrap();
        let expected = Snapshot {
            slot: first.slot,
            current: first.checkpoint,
            previous: first.other.unwrap(),
        };
        assert_eq!(expected.current.volume, VOLUME);
        assert_eq!(expected.previous.volume, VOLUME);
        disk.reads.clear();
        let mut media = SwapOnReopen(disk);
        let mut root = [0x55; LBS];
        let attempt = MountedVolume::<_, 2, 1>::mount_snapshot(
            &mut media,
            volume,
            expected,
            &mut root,
            inventory::Scratch {
                nodes: &mut [inventory::Node::default(); 3],
                jobs: &mut [inventory::DirectoryJob::default(); 2],
                claims: &mut [Extent { start: 0, end: 0 }; 16],
                root: &mut [0; LBS],
                leaf: &mut [0; LBS],
                inode: &mut [0; LBS],
            },
            10,
        );
        if volume != VOLUME {
            // Matching the caller's pair does not confer access to another volume.
            assert!(matches!(attempt, Err(MountError::VolumeMismatch)));
            assert_eq!(media.0.reads, [0, 2, 1, 3]);
            assert_eq!(root, [0x55; LBS]);
        } else {
            assert!(matches!(attempt, Err(MountError::SnapshotChanged)));
            let reads = &media.0.reads;
            assert_eq!(&reads[..4], &[0, 2, 1, 3]);
            // The deepest directory and its sole file were actually scanned.
            let inventory = &reads[4..reads.len() - 4];
            assert!(inventory.contains(&10) && inventory.contains(&11));
            assert_eq!(&reads[reads.len() - 4..], &[0, 3, 1, 2]);
            // Both records remain valid. Only their slot assignment changed.
            let reopened = recover(&mut media.0, &mut [0; LBS]).unwrap();
            assert_ne!(reopened.slot, expected.slot);
            assert_eq!(reopened.checkpoint, expected.current);
            assert_eq!(reopened.other.unwrap(), expected.previous);
        }
    }
}

#[test]
fn mounted_owner_rejects_denied_and_invalid_requests_without_additional_reads() {
    use crate::mounted::{Error as MountedError, ReadScratch};
    let mut disk = clean_inventory_disk();
    let mut root = [0; LBS];
    {
        let mount = mount_fixture(&mut disk, &mut root).unwrap();
        assert_eq!(mount.summary().files, 1);
    }
    let mount_reads = disk.reads.clone();
    disk.reads.clear();
    let mut mount = mount_fixture(&mut disk, &mut root).unwrap();
    mount
        .register(id(1), Credentials { uid: 999, gid: 999 })
        .unwrap();
    assert_eq!(
        mount.register(id(1), ALLOWED),
        Err(MountedError::DuplicateProcess)
    );
    mount.register(id(2), ALLOWED).unwrap();
    assert_eq!(
        mount.register(id(3), ALLOWED),
        Err(MountedError::ProcessLimit)
    );
    let mut open = |process, path| {
        mount.open(
            process,
            path,
            PathScratch {
                extents: &mut [Extent { start: 0, end: 0 }; 3],
                index: &mut [None; 3],
                sector: &mut [0; LBS],
                inode: &mut [0; LBS],
            },
            Limits {
                directory_blocks: NonZeroU32::new(3).unwrap(),
                index_blocks: NonZeroU32::new(2).unwrap(),
                data_transfer: NonZeroU32::MIN,
            },
        )
    };
    assert_eq!(open(id(3), NAME), Err(MountedError::UnknownProcess));
    assert_eq!(
        open(id(2), "../report"),
        Err(MountedError::Lookup(Error::InvalidPath))
    );
    assert_eq!(open(id(1), NAME), Err(MountedError::Lookup(Error::Denied)));
    let mut output = UNCHANGED;
    assert_eq!(
        mount.read(
            id(2),
            0,
            &mut output,
            ReadScratch {
                inode: &mut [0; LBS],
                sector: &mut [0; LBS],
                limit: NonZeroU32::MIN
            }
        ),
        Err(MountedError::Descriptor(bnix_vfs::Error::InvalidDescriptor))
    );
    assert_eq!(output, UNCHANGED);
    mount.remove(id(1)).unwrap();
    assert_eq!(mount.close(id(1), 0), Err(MountedError::UnknownProcess));
    assert_eq!(disk.reads, mount_reads);
}

#[test]
fn mounted_owner_keeps_process_credentials_offsets_and_cleanup_isolated() {
    use crate::mounted::{Error as MountedError, ReadScratch};
    use bnix_vfs::Seek;
    let mut disk = clean_inventory_disk();
    let mut root = [0; LBS];
    let mut volume = mount_fixture(&mut disk, &mut root).unwrap();
    volume.register(id(11), ALLOWED).unwrap();
    volume.register(id(12), ALLOWED).unwrap();
    let mut open = |process| {
        volume.open(
            process,
            NAME,
            PathScratch {
                extents: &mut [Extent { start: 0, end: 0 }; 3],
                index: &mut [None; 3],
                sector: &mut [0; LBS],
                inode: &mut [0; LBS],
            },
            Limits {
                directory_blocks: NonZeroU32::new(3).unwrap(),
                index_blocks: NonZeroU32::new(2).unwrap(),
                data_transfer: NonZeroU32::MIN,
            },
        )
    };
    assert_eq!(open(id(11)), Ok(0));
    assert_eq!(open(id(11)), Err(MountedError::DescriptorLimit));
    assert_eq!(open(id(12)), Ok(0));
    assert_eq!(volume.seek(id(11), 0, Seek::Absolute(510)), Ok(510));
    assert_eq!(volume.seek(id(12), 0, Seek::Current(0)), Ok(0));
    let mut output = UNCHANGED;
    assert_eq!(
        volume.read(
            id(11),
            0,
            &mut output,
            ReadScratch {
                inode: &mut [0; LBS],
                sector: &mut [0; LBS],
                limit: NonZeroU32::MIN
            }
        ),
        Ok(12)
    );
    assert_eq!(&output[..2], &[0x33; 2]);
    assert_eq!(&output[2..], &[0xb7; 10]);
    volume.remove(id(11)).unwrap();
    assert_eq!(
        volume.seek(id(11), 0, Seek::Current(0)),
        Err(MountedError::UnknownProcess)
    );
    assert_eq!(volume.seek(id(12), 0, Seek::End(-1)), Ok(599));
    assert_eq!(
        volume.read(
            id(12),
            0,
            &mut output,
            ReadScratch {
                inode: &mut [0; LBS],
                sector: &mut [0; LBS],
                limit: NonZeroU32::MIN
            }
        ),
        Ok(1)
    );
    assert_eq!(output[0], 0xb7);
    volume.close(id(12), 0).unwrap();
    volume.remove(id(12)).unwrap();
    assert_eq!(volume.register(id(13), ALLOWED), Ok(()));
    assert_eq!(
        volume.seek(id(13), 0, Seek::Absolute(0)),
        Err(MountedError::Descriptor(bnix_vfs::Error::InvalidDescriptor))
    );
    assert_eq!(disk.reads.iter().filter(|&&lba| lba == 15).count(), 1);
    assert_eq!(disk.reads.iter().filter(|&&lba| lba == 14).count(), 2);
}

#[test]
fn mounted_owner_fails_closed_on_orphan_and_degraded_peer() {
    use crate::mounted::MountError;
    let mut disk = disk();
    let mut root = [0; LBS];
    assert!(matches!(
        mount_fixture(&mut disk, &mut root),
        Err(MountError::Inventory(_))
    ));
    let mut disk = clean_inventory_disk();
    disk.data[0][0] ^= 1;
    assert!(matches!(
        mount_fixture(&mut disk, &mut root),
        Err(MountError::Peer(_))
    ));
    assert!(!disk.reads.contains(&14) && !disk.reads.contains(&15));
}

#[test]
fn nested_create_parent_grant_denies_before_final_leaf_and_obeys_budget() {
    let owner = Credentials {
        uid: 1001,
        gid: 2002,
    };
    let mut disk = disk();
    let mut root = [0; LBS];
    let mut reader = Reader::open(&mut disk, VOLUME, &mut root).unwrap();
    let mut extents = [Extent { start: 0, end: 0 }; 3];
    let mut records = [None; 4];
    let mut sector = [0; LBS];
    let mut inode = [0; LBS];
    let mut query = |credentials, directory_blocks| {
        reader.device.reads.clear();
        let result = reader.open_parent_for_edit(
            "docs/notes",
            credentials,
            PathScratch {
                extents: &mut extents,
                index: &mut records,
                sector: &mut sector,
                inode: &mut inode,
            },
            Limits {
                directory_blocks: NonZeroU32::new(directory_blocks).unwrap(),
                index_blocks: NonZeroU32::new(2).unwrap(),
                data_transfer: NonZeroU32::MIN,
            },
        );
        assert_eq!(reader.device.reads, [4, 5, 6, 7, 8, 9]);
        result
    };
    // Group can search the parent, but lacks write permission. None of these
    // grant checks permit reading the final parent's leaf or file payload.
    assert!(matches!(query(ALLOWED, 3), Err(Error::Denied)));
    assert!(matches!(query(owner, 2), Err(Error::Budget)));
    let grant = query(owner, 3).unwrap();
    assert_eq!(grant.metadata().directory.inode, id(3));
    assert_eq!(grant.metadata().parent, id(2));
    assert_eq!(grant.lba(), 9);
    assert_eq!(grant.leaf(), Some(10));
}
