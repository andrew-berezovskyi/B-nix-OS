use super::*;
use crate::{
    directory::{Entry, Kind},
    inode, inode_index, root_checksum,
    volume::{self, RootDirectory},
};
use bnix_gpt::block::BlockDevice;
use core::ops::Range;

mod root_reopen_budget;

const WIDTH: usize = 512;
const VOLUME: [u8; 16] = [0x59; 16];
const OWNER: Credentials = Credentials {
    uid: 1001,
    gid: 2002,
};
const GROUP: Credentials = Credentials {
    uid: 1002,
    gid: 2002,
};
const EMPTY: Extent = Extent { start: 0, end: 0 };

struct Disk<const BLOCKS: usize = 40> {
    sectors: [[u8; WIDTH]; BLOCKS],
    reads: usize,
    read_fault: Option<(u64, bool)>,
    writes: usize,
    flushes: usize,
    fail_flush: bool,
}

impl<const BLOCKS: usize> BlockDevice for Disk<BLOCKS> {
    type Error = &'static str;
    fn geometry(&self) -> Geometry {
        Geometry::new(WIDTH as u32, self.sectors.len() as u64).unwrap()
    }
    fn read_blocks(&mut self, range: Range<u64>, output: &mut [u8]) -> Result<usize, Self::Error> {
        self.reads += 1;
        if let Some((lba, short)) = self.read_fault
            && range.contains(&lba)
        {
            return if short {
                Ok(output.len() - 1)
            } else {
                Err("read refused")
            };
        }
        assert_eq!(output.len(), (range.end - range.start) as usize * WIDTH);
        for (lba, bytes) in range.zip(output.chunks_exact_mut(WIDTH)) {
            bytes.copy_from_slice(&self.sectors[lba as usize]);
        }
        Ok(output.len())
    }
}

impl<const BLOCKS: usize> WritableBlockDevice for Disk<BLOCKS> {
    fn write_block(&mut self, lba: u64, bytes: &[u8]) -> Result<usize, Self::Error> {
        self.writes += 1;
        self.sectors[lba as usize].copy_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> Result<(), Self::Error> {
        self.flushes += 1;
        if self.fail_flush {
            Err("flush refused")
        } else {
            Ok(())
        }
    }
}

fn id(value: u64) -> NonZeroU64 {
    NonZeroU64::new(value).unwrap()
}
fn extent(start: u64, end: u64) -> Extent {
    Extent { start, end }
}

fn disk(mode: u16) -> Disk {
    let mut disk = Disk {
        sectors: [[0; WIDTH]; 40],
        reads: 0,
        read_fault: None,
        writes: 0,
        flushes: 0,
        fail_flush: false,
    };
    let geometry = disk.geometry();
    let directory = RootDirectory {
        inode: id(1),
        uid: OWNER.uid,
        gid: OWNER.gid,
        mode: 0o750,
    };
    directory::encode(
        directory.inode,
        &[Entry {
            inode: id(9),
            kind: Kind::File,
            name: "report",
        }],
        &mut disk.sectors[4],
    )
    .unwrap();
    inode_index::encode(
        geometry,
        5,
        &[inode_index::Entry {
            inode: id(9),
            metadata_lba: 6,
        }],
        &mut disk.sectors[5],
    )
    .unwrap();
    inode::encode(
        geometry,
        6,
        inode::Metadata {
            inode: id(9),
            len_bytes: 600,
            uid: OWNER.uid,
            gid: OWNER.gid,
            mode,
        },
        &[extent(7, 9)],
        &mut disk.sectors[6],
    )
    .unwrap();
    for index in 0..600 {
        disk.sectors[7 + index / WIDTH][index % WIDTH] =
            (index as u8).wrapping_mul(17).wrapping_add(0x42);
    }
    for (slot, root) in [(0, 2), (1, 3)] {
        volume::encode(
            geometry,
            root,
            directory,
            &[extent(4, 5)],
            &[extent(5, 6)],
            &mut disk.sectors[root as usize],
        )
        .unwrap();
        Checkpoint {
            volume: VOLUME,
            generation: id(7 + slot as u64),
            root_lba: root,
            root_checksum: root_checksum(&disk.sectors[root as usize]),
        }
        .encode(geometry, &mut disk.sectors[slot])
        .unwrap();
    }
    disk
}

type Owner<'a> = WritableMount<'a, Disk, 3, 2>;

fn mount<D: WritableBlockDevice>(disk: &mut D) -> WritableMount<'_, D, 3, 2>
where
    D::Error: core::fmt::Debug,
{
    mount_volume(disk, VOLUME)
}

fn mount_volume<D: WritableBlockDevice>(
    disk: &mut D,
    volume: [u8; 16],
) -> WritableMount<'_, D, 3, 2>
where
    D::Error: core::fmt::Debug,
{
    WritableMount::mount(
        disk,
        volume,
        &mut [0; WIDTH],
        inventory::Scratch {
            nodes: &mut [inventory::Node::default(); 8],
            jobs: &mut [inventory::DirectoryJob::default(); 4],
            claims: &mut [EMPTY; 24],
            root: &mut [0; WIDTH],
            leaf: &mut [0; WIDTH],
            inode: &mut [0; WIDTH],
        },
        8,
    )
    .unwrap()
}

struct Lookup {
    root: [u8; WIDTH],
    sector: [u8; WIDTH],
    inode: [u8; WIDTH],
    extents: [Extent; 4],
    index: [Option<inode_index::Entry>; 8],
}

impl Lookup {
    fn new() -> Self {
        Self {
            root: [0; WIDTH],
            sector: [0; WIDTH],
            inode: [0; WIDTH],
            extents: [EMPTY; 4],
            index: [None; 8],
        }
    }
    fn scratch(&mut self) -> LookupScratch<'_> {
        LookupScratch {
            root: &mut self.root,
            path: PathScratch {
                extents: &mut self.extents,
                index: &mut self.index,
                sector: &mut self.sector,
                inode: &mut self.inode,
            },
            limits: Limits {
                directory_blocks: NonZeroU32::MIN,
                index_blocks: NonZeroU32::MIN,
                data_transfer: NonZeroU32::MIN,
            },
        }
    }
}

fn read<D: WritableBlockDevice>(
    owner: &mut WritableMount<'_, D, 3, 2>,
    process: u64,
    descriptor: usize,
    bytes: &mut [u8],
) -> Result<usize, Error<D::Error>> {
    owner.read(
        id(process),
        descriptor,
        bytes,
        Lookup::new().scratch(),
        ReadScratch {
            inode: &mut [0; WIDTH],
            sector: &mut [0; WIDTH],
            limit: NonZeroU32::MIN,
        },
    )
}

fn write(
    owner: &mut Owner<'_>,
    process: u64,
    descriptor: usize,
    bytes: &[u8],
    pins: &[Extent],
) -> Result<usize, Error<&'static str>> {
    owner.write(
        id(process),
        descriptor,
        bytes,
        file_write::Scratch {
            nodes: &mut [inventory::Node::default(); 2],
            jobs: &mut [],
            current_claims: &mut [EMPTY; 12],
            previous_claims: &mut [EMPTY; 12],
            root: &mut [0; WIDTH],
            leaf: &mut [0; WIDTH],
            index: &mut [0; WIDTH],
            inode: &mut [0; WIDTH],
            new_index: &mut [0; WIDTH],
            transfer: &mut [0; WIDTH],
            stage: &mut [0; WIDTH * 2],
            payload: &mut [0; 2048],
        },
        WriteOptions {
            pinned: pins,
            inventory_budget: 4,
            transfer: NonZeroU32::MIN,
        },
    )
}

#[test]
fn committed_write_updates_the_generation_and_independent_descriptor_cursors() {
    let mut disk = disk(0o640);
    let old = disk.sectors;
    let mut owner = mount(&mut disk);
    owner.register(id(1), OWNER).unwrap();
    owner.register(id(2), GROUP).unwrap();
    assert_eq!(
        owner.open(id(1), "report", Access::ReadWrite, Lookup::new().scratch()),
        Ok(0)
    );
    assert_eq!(
        owner.open(id(2), "report", Access::ReadOnly, Lookup::new().scratch()),
        Ok(0)
    );
    assert_eq!(
        owner.open(id(2), "report", Access::WriteOnly, Lookup::new().scratch()),
        Err(Error::Lookup(volume_read::Error::Denied))
    );
    assert_eq!(
        owner.seek(id(1), 0, Seek::Absolute(509), Lookup::new().scratch()),
        Ok(509)
    );
    assert_eq!(write(&mut owner, 1, 0, b"ABCDE", &[]), Ok(5));
    assert_eq!(owner.checkpoint().generation, id(9));
    assert_eq!(
        owner.seek(id(1), 0, Seek::Current(0), Lookup::new().scratch()),
        Ok(514)
    );
    assert_eq!(
        owner.seek(id(2), 0, Seek::Current(0), Lookup::new().scratch()),
        Ok(0)
    );
    assert_eq!(write(&mut owner, 2, 0, b"denied", &[]), Err(Error::Access));
    assert_eq!(
        owner.seek(id(2), 0, Seek::Absolute(509), Lookup::new().scratch()),
        Ok(509)
    );
    let mut changed = [0; 5];
    assert_eq!(read(&mut owner, 2, 0, &mut changed), Ok(5));
    assert_eq!(&changed, b"ABCDE");
    owner.remove(id(2)).unwrap();
    assert_eq!(
        read(&mut owner, 2, 0, &mut changed),
        Err(Error::UnknownProcess)
    );
    owner.close(id(1), 0).unwrap();
    assert_eq!(
        read(&mut owner, 1, 0, &mut changed),
        Err(Error::InvalidDescriptor)
    );
    assert_eq!(&disk.sectors[2..9], &old[2..9]);
    assert_eq!((disk.writes, disk.flushes), (6, 2));
    assert_eq!(
        crate::recover(&mut disk, &mut [0; WIDTH])
            .unwrap()
            .checkpoint
            .generation,
        id(9)
    );
}

#[test]
fn write_only_open_never_grants_read_and_full_or_empty_operations_keep_cursor() {
    let mut disk = disk(0o200);
    let mut owner = mount(&mut disk);
    owner.register(id(1), OWNER).unwrap();
    assert_eq!(
        owner.open(id(1), "report", Access::ReadOnly, Lookup::new().scratch()),
        Err(Error::Lookup(volume_read::Error::Denied))
    );
    assert_eq!(
        owner.open(id(1), "report", Access::WriteOnly, Lookup::new().scratch()),
        Ok(0)
    );
    assert_eq!(read(&mut owner, 1, 0, &mut [0; 4]), Err(Error::Access));
    assert_eq!(
        owner.seek(id(1), 0, Seek::Absolute(1025), Lookup::new().scratch()),
        Ok(1025)
    );
    assert_eq!(write(&mut owner, 1, 0, &[], &[]), Ok(0));
    assert_eq!(
        write(&mut owner, 1, 0, b"GAP!", &[extent(9, 40)]),
        Err(Error::Write(file_write::Error::Full))
    );
    assert_eq!(owner.checkpoint().generation, id(8));
    assert_eq!(
        owner.seek(id(1), 0, Seek::Current(0), Lookup::new().scratch()),
        Ok(1025)
    );
    assert!(!owner.requires_recovery());
    assert_eq!(write(&mut owner, 1, 0, b"GAP!", &[]), Ok(4));
    assert_eq!(
        owner.seek(id(1), 0, Seek::End(0), Lookup::new().scratch()),
        Ok(1029)
    );
    assert_eq!((disk.writes, disk.flushes), (7, 2));
}

#[test]
fn uncertain_flush_poison_requires_recovery_but_retirement_remains_available() {
    let mut disk = disk(0o640);
    let original = disk.sectors;
    disk.fail_flush = true;
    let mut owner = mount(&mut disk);
    let initial = owner.checkpoint();
    owner.register(id(1), OWNER).unwrap();
    owner.register(id(2), GROUP).unwrap();
    owner
        .open(id(1), "report", Access::ReadWrite, Lookup::new().scratch())
        .unwrap();
    owner
        .open(id(2), "report", Access::ReadOnly, Lookup::new().scratch())
        .unwrap();
    owner
        .seek(id(1), 0, Seek::Absolute(17), Lookup::new().scratch())
        .unwrap();
    owner
        .seek(id(2), 0, Seek::Absolute(29), Lookup::new().scratch())
        .unwrap();

    assert_eq!(
        write(&mut owner, 1, 0, b"uncertain", &[]),
        Err(Error::Write(file_write::Error::Publish(
            crate::commit::Error::Device {
                phase: crate::commit::Phase::RootFlush,
                error: "flush refused",
            }
        )))
    );
    assert!(owner.requires_recovery());
    assert_eq!(owner.checkpoint(), initial);
    // The failed barrier never acknowledges the write or advances a cursor,
    // and leaves the reachable checkpoint pair and file sectors untouched.
    for (process, access, cursor) in [(1, Access::ReadWrite, 17), (2, Access::ReadOnly, 29)] {
        let (_, _, handle) = owner.handle(id(process), 0).unwrap();
        assert_eq!(
            (handle.name(), handle.inode, handle.access, handle.cursor),
            ("report", id(9), access, cursor)
        );
    }
    assert_eq!(owner.device.flushes, 1);
    assert_eq!(&owner.device.sectors[..9], &original[..9]);
    let counts = (
        owner.device.reads,
        owner.device.writes,
        owner.device.flushes,
    );
    let failed_image = owner.device.sectors;

    assert_eq!(
        write(&mut owner, 1, 0, b"retry", &[]),
        Err(Error::RecoveryRequired)
    );
    assert_eq!(
        read(&mut owner, 1, 0, &mut [0; 1]),
        Err(Error::RecoveryRequired)
    );
    assert_eq!(
        owner.seek(id(2), 0, Seek::Current(0), Lookup::new().scratch()),
        Err(Error::RecoveryRequired)
    );
    assert_eq!(owner.register(id(3), OWNER), Err(Error::RecoveryRequired));
    owner.close(id(1), 0).unwrap();
    assert_eq!(owner.close(id(1), 0), Err(Error::InvalidDescriptor));
    owner.remove(id(1)).unwrap();
    // A second process exits with its handle still open.
    owner.remove(id(2)).unwrap();
    assert_eq!(owner.close(id(2), 0), Err(Error::UnknownProcess));
    assert_eq!(owner.remove(id(2)), Err(Error::UnknownProcess));
    assert!(owner.processes.iter().all(Option::is_none));
    assert!(owner.requires_recovery());
    assert_eq!(owner.checkpoint(), initial);
    assert_eq!(
        (
            owner.device.reads,
            owner.device.writes,
            owner.device.flushes
        ),
        counts
    );
    assert_eq!(owner.device.sectors, failed_image);
    assert_eq!(
        crate::recover(&mut disk, &mut [0; WIDTH])
            .unwrap()
            .checkpoint,
        initial
    );
}

#[test]
fn terminal_file_access_errors_poison_without_changing_existing_handles() {
    use crate::{directory_read, file};

    #[derive(Clone, Copy)]
    enum Attempt {
        Open,
        Read,
        SeekEnd,
        BufferedWrite,
    }

    for (attempt, lba, short) in [
        (Attempt::Open, 4, false),
        (Attempt::Open, 4, true),
        (Attempt::Read, 7, false),
        (Attempt::Read, 7, true),
        (Attempt::SeekEnd, 5, false),
        (Attempt::SeekEnd, 5, true),
        (Attempt::BufferedWrite, 7, false),
        (Attempt::BufferedWrite, 7, true),
    ] {
        let mut disk = disk(0o640);
        let original = disk.sectors;
        let mut owner = mount(&mut disk);
        let initial = owner.checkpoint();
        owner.register(id(1), OWNER).unwrap();
        owner
            .open(id(1), "report", Access::ReadWrite, Lookup::new().scratch())
            .unwrap();
        owner
            .seek(id(1), 0, Seek::Absolute(17), Lookup::new().scratch())
            .unwrap();

        // All checkpoint and root reads still succeed; only the subsequent
        // metadata or file-data access returns a device or exact-count error.
        owner.device.read_fault = Some((lba, short));
        let expected = match (attempt, short) {
            (Attempt::Open, false) => {
                Error::Lookup(volume_read::Error::Directory(directory_read::Error::Read {
                    lba,
                    error: "read refused",
                }))
            }
            (Attempt::Open, true) => Error::Lookup(volume_read::Error::Directory(
                directory_read::Error::TransferLength {
                    lba,
                    expected: WIDTH,
                    actual: WIDTH - 1,
                },
            )),
            (Attempt::Read, false) => Error::Lookup(volume_read::Error::File(file::Error::Device(
                "read refused",
            ))),
            (Attempt::Read, true) => {
                Error::Lookup(volume_read::Error::File(file::Error::TransferLength {
                    expected: WIDTH,
                    actual: WIDTH - 1,
                }))
            }
            (Attempt::SeekEnd, false) => Error::Lookup(volume_read::Error::Read {
                lba,
                error: "read refused",
            }),
            (Attempt::SeekEnd, true) => Error::Lookup(volume_read::Error::TransferLength {
                lba,
                expected: WIDTH,
                actual: WIDTH - 1,
            }),
            (Attempt::BufferedWrite, false) => Error::Write(file_write::Error::OldPayload(
                file::Error::Device("read refused"),
            )),
            (Attempt::BufferedWrite, true) => {
                Error::Write(file_write::Error::OldPayload(file::Error::TransferLength {
                    expected: WIDTH,
                    actual: WIDTH - 1,
                }))
            }
        };
        let failure = match attempt {
            Attempt::Open => owner
                .open(id(1), "report", Access::ReadOnly, Lookup::new().scratch())
                .map(|_| ()),
            Attempt::Read => read(&mut owner, 1, 0, &mut [0; 7]).map(|_| ()),
            Attempt::SeekEnd => owner
                .seek(id(1), 0, Seek::End(0), Lookup::new().scratch())
                .map(|_| ()),
            Attempt::BufferedWrite => write(&mut owner, 1, 0, b"test", &[]).map(|_| ()),
        };
        assert_eq!(failure, Err(expected));
        assert!(owner.requires_recovery());
        assert_eq!(owner.checkpoint(), initial);
        let (_, _, handle) = owner.handle(id(1), 0).unwrap();
        assert_eq!(
            (handle.name(), handle.inode, handle.access, handle.cursor),
            ("report", id(9), Access::ReadWrite, 17)
        );
        assert!(matches!(
            owner.handle(id(1), 1),
            Err(Error::InvalidDescriptor)
        ));
        owner.device.read_fault = None;
        let reads = owner.device.reads;
        assert_eq!(
            read(&mut owner, 1, 0, &mut [0; 1]),
            Err(Error::RecoveryRequired)
        );
        assert_eq!(
            owner.seek(id(1), 0, Seek::Current(0), Lookup::new().scratch()),
            Err(Error::RecoveryRequired)
        );
        assert_eq!(
            owner.open(id(1), "report", Access::ReadOnly, Lookup::new().scratch()),
            Err(Error::RecoveryRequired)
        );
        owner.close(id(1), 0).unwrap();
        owner.remove(id(1)).unwrap();
        assert_eq!(
            (
                owner.device.reads,
                owner.device.writes,
                owner.device.flushes
            ),
            (reads, 0, 0)
        );
        assert_eq!(owner.device.sectors, original);
    }
}

#[test]
fn routine_lookup_errors_remain_retryable_on_the_writable_owner() {
    let mut disk = disk(0o640);
    let mut owner = mount(&mut disk);
    owner.register(id(1), OWNER).unwrap();
    owner.register(id(2), GROUP).unwrap();
    assert_eq!(
        owner.open(id(2), "report", Access::ReadWrite, Lookup::new().scratch()),
        Err(Error::Lookup(volume_read::Error::Denied))
    );
    assert_eq!(
        owner.open(id(1), "missing", Access::ReadOnly, Lookup::new().scratch()),
        Err(Error::Lookup(volume_read::Error::Missing))
    );
    let mut scratch = Lookup::new();
    let mut short = scratch.scratch();
    short.path.inode = &mut [];
    assert_eq!(
        owner.open(id(1), "report", Access::ReadOnly, short),
        Err(Error::Lookup(volume_read::Error::ScratchSize))
    );
    assert!(!owner.requires_recovery());
    let descriptor = owner
        .open(id(1), "report", Access::ReadOnly, Lookup::new().scratch())
        .unwrap();
    owner
        .seek(id(1), descriptor, Seek::End(0), Lookup::new().scratch())
        .unwrap();
    let mut eof = [0x29];
    assert_eq!(read(&mut owner, 1, descriptor, &mut eof), Ok(0));
    assert_eq!(eof, [0x29]);
    assert!(!owner.requires_recovery());
    owner.close(id(1), descriptor).unwrap();
}

fn edit_namespace(
    owner: &mut Owner<'_>,
    process: u64,
    name: &str,
    inode_id: u64,
    change: Change<'_>,
    pins: &[Extent],
) -> Result<namespace_edit::Outcome, Error<&'static str>> {
    owner.edit_namespace(
        id(process),
        NamespaceRequest {
            name,
            inode: id(inode_id),
            change,
        },
        pins,
        namespace_edit::Scratch {
            nodes: &mut [inventory::Node::default(); 4],
            jobs: &mut [inventory::DirectoryJob::default(); 2],
            current_claims: &mut [EMPTY; 16],
            previous_claims: &mut [EMPTY; 16],
            root: &mut [0; WIDTH],
            leaf: &mut [0; WIDTH],
            index: &mut [0; WIDTH],
            new_leaf: &mut [0; WIDTH],
            new_index: &mut [0; WIDTH],
            transfer: &mut [0; WIDTH],
        },
        8,
    )
}

#[test]
fn authorized_rename_rebinds_open_handles_across_processes_after_commit() {
    let mut disk = disk(0o640);
    let old = disk.sectors;
    let mut owner = mount(&mut disk);
    owner.register(id(1), OWNER).unwrap();
    owner.register(id(2), GROUP).unwrap();
    let writer = owner
        .open(id(1), "report", Access::ReadWrite, Lookup::new().scratch())
        .unwrap();
    let reader = owner
        .open(id(2), "report", Access::ReadOnly, Lookup::new().scratch())
        .unwrap();
    owner
        .seek(id(1), writer, Seek::Absolute(509), Lookup::new().scratch())
        .unwrap();
    owner
        .seek(id(2), reader, Seek::Absolute(37), Lookup::new().scratch())
        .unwrap();
    assert_eq!(
        edit_namespace(&mut owner, 2, "report", 9, Change::Rename("summary"), &[]),
        Err(Error::Namespace(namespace_edit::Error::Denied))
    );
    assert_eq!(
        edit_namespace(&mut owner, 1, "report", 9, Change::Rename("report"), &[]),
        Ok(namespace_edit::Outcome::Unchanged)
    );
    assert_eq!((owner.device.writes, owner.device.flushes), (0, 0));
    assert_eq!(owner.checkpoint().generation, id(8));
    assert!(
        matches!(edit_namespace(&mut owner, 1, "report", 9, Change::Rename("summary"), &[]), Ok(namespace_edit::Outcome::Committed(commit)) if commit.checkpoint.generation == id(9))
    );
    assert_eq!(owner.checkpoint().generation, id(9));
    let (_, _, writer_handle) = owner.handle(id(1), writer).unwrap();
    let (_, _, reader_handle) = owner.handle(id(2), reader).unwrap();
    assert_eq!(
        (
            writer_handle.name(),
            writer_handle.inode,
            writer_handle.access,
            writer_handle.cursor
        ),
        ("summary", id(9), Access::ReadWrite, 509)
    );
    assert_eq!(
        (
            reader_handle.name(),
            reader_handle.inode,
            reader_handle.access,
            reader_handle.cursor
        ),
        ("summary", id(9), Access::ReadOnly, 37)
    );
    assert_eq!(
        owner.open(id(1), "report", Access::ReadOnly, Lookup::new().scratch()),
        Err(Error::Lookup(volume_read::Error::Missing))
    );
    assert_eq!(
        write(&mut owner, 2, reader, b"denied", &[]),
        Err(Error::Access)
    );
    let mut observed = [0; 4];
    assert_eq!(read(&mut owner, 1, writer, &mut observed), Ok(4));
    assert_eq!(
        observed,
        core::array::from_fn(|i| ((i + 509) as u8).wrapping_mul(17).wrapping_add(0x42))
    );
    assert_eq!(read(&mut owner, 2, reader, &mut observed), Ok(4));
    assert_eq!(
        observed,
        core::array::from_fn(|i| ((i + 37) as u8).wrapping_mul(17).wrapping_add(0x42))
    );
    assert_eq!((owner.device.writes, owner.device.flushes), (3, 2));
    assert_eq!(&owner.device.sectors[2..9], &old[2..9]);
}

#[test]
fn removal_requires_all_handles_retired_and_creation_cannot_reuse_retained_identity() {
    let mut disk = disk(0o640);
    let old = disk.sectors;
    let mut owner = mount(&mut disk);
    owner.register(id(1), OWNER).unwrap();
    owner.register(id(2), GROUP).unwrap();
    let writer = owner
        .open(id(1), "report", Access::ReadWrite, Lookup::new().scratch())
        .unwrap();
    let reader = owner
        .open(id(2), "report", Access::ReadOnly, Lookup::new().scratch())
        .unwrap();
    assert_eq!(
        edit_namespace(&mut owner, 2, "report", 9, Change::Unlink, &[]),
        Err(Error::Namespace(namespace_edit::Error::Denied))
    );
    assert_eq!(
        edit_namespace(&mut owner, 1, "report", 9, Change::Unlink, &[]),
        Err(Error::Namespace(namespace_edit::Error::Busy))
    );
    assert_eq!(
        edit_namespace(
            &mut owner,
            1,
            "other",
            9,
            Change::Create { mode: 0o640 },
            &[]
        ),
        Err(Error::Namespace(namespace_edit::Error::InodeInUse(id(9))))
    );
    owner.close(id(1), writer).unwrap();
    assert_eq!(
        edit_namespace(&mut owner, 1, "report", 9, Change::Unlink, &[]),
        Err(Error::Namespace(namespace_edit::Error::Busy))
    );
    assert_eq!(owner.device.sectors, old);
    assert_eq!((owner.device.writes, owner.device.flushes), (0, 0));
    owner.close(id(2), reader).unwrap();
    assert!(
        matches!(edit_namespace(&mut owner, 1, "report", 9, Change::Unlink, &[]), Ok(namespace_edit::Outcome::Committed(commit)) if commit.checkpoint.generation == id(9))
    );
    let after_unlink = owner.device.sectors;
    let counts = (owner.device.writes, owner.device.flushes);
    assert_eq!(
        edit_namespace(
            &mut owner,
            1,
            "report",
            9,
            Change::Create { mode: 0o640 },
            &[]
        ),
        Err(Error::Namespace(namespace_edit::Error::InodeInUse(id(9))))
    );
    assert_eq!(owner.device.sectors, after_unlink);
    assert_eq!((owner.device.writes, owner.device.flushes), counts);
    // Model an inconsistent local handle retained by a future caller. Even an
    // identity no longer reachable from disk must not be granted to creation.
    let mut name = [0; MAX_NAME];
    name[..5].copy_from_slice(b"stale");
    owner.processes[0].as_mut().unwrap().handles[0] = Some(Handle {
        name,
        name_len: 5,
        inode: id(10),
        access: Access::ReadOnly,
        cursor: 0,
    });
    assert_eq!(
        edit_namespace(
            &mut owner,
            1,
            "report",
            10,
            Change::Create { mode: 0o640 },
            &[]
        ),
        Err(Error::Namespace(namespace_edit::Error::InodeInUse(id(10))))
    );
    owner.close(id(1), 0).unwrap();
    assert!(
        matches!(edit_namespace(&mut owner, 1, "report", 10, Change::Create { mode: 0o640 }, &[]), Ok(namespace_edit::Outcome::Committed(commit)) if commit.checkpoint.generation == id(10))
    );
    assert!(!owner.requires_recovery());
    let created = owner
        .open(id(1), "report", Access::ReadWrite, Lookup::new().scratch())
        .unwrap();
    assert_eq!(owner.handle(id(1), created).unwrap().2.inode, id(10));
    assert_eq!(read(&mut owner, 1, created, &mut [0x23; 4]), Ok(0));
    assert!(
        owner
            .open(id(2), "report", Access::ReadOnly, Lookup::new().scratch())
            .is_ok()
    );
    assert_eq!(
        owner.open(id(2), "report", Access::WriteOnly, Lookup::new().scratch()),
        Err(Error::Lookup(volume_read::Error::Denied))
    );
    assert_eq!(&owner.device.sectors[2..9], &old[2..9]);
    assert_eq!((owner.device.writes, owner.device.flushes), (9, 4));
}

#[test]
fn directory_creation_and_removal_keep_full_and_retained_id_refusals_retryable() {
    let mut disk = disk(0o640);
    let old = disk.sectors;
    let mut owner = mount(&mut disk);
    owner.register(id(1), OWNER).unwrap();
    owner.register(id(2), GROUP).unwrap();
    assert_eq!(
        edit_namespace(
            &mut owner,
            2,
            "folder",
            10,
            Change::Mkdir { mode: 0o750 },
            &[]
        ),
        Err(Error::Namespace(namespace_edit::Error::Denied))
    );
    assert_eq!(
        edit_namespace(
            &mut owner,
            1,
            "folder",
            10,
            Change::Mkdir { mode: 0o750 },
            &[extent(9, 40)]
        ),
        Err(Error::Namespace(namespace_edit::Error::Full))
    );
    assert_eq!(owner.device.sectors, old);
    assert_eq!((owner.device.writes, owner.device.flushes), (0, 0));
    assert!(
        matches!(edit_namespace(&mut owner, 1, "folder", 10, Change::Mkdir { mode: 0o750 }, &[]), Ok(namespace_edit::Outcome::Committed(commit)) if commit.checkpoint.generation == id(9))
    );
    assert_eq!(
        owner.open(id(1), "folder", Access::ReadOnly, Lookup::new().scratch()),
        Err(Error::Lookup(volume_read::Error::NotFile))
    );
    assert_eq!(
        edit_namespace(&mut owner, 2, "folder", 10, Change::Rmdir, &[]),
        Err(Error::Namespace(namespace_edit::Error::Denied))
    );
    assert!(
        matches!(edit_namespace(&mut owner, 1, "folder", 10, Change::Rmdir, &[]), Ok(namespace_edit::Outcome::Committed(commit)) if commit.checkpoint.generation == id(10))
    );
    assert_eq!(
        owner.open(id(1), "folder", Access::ReadOnly, Lookup::new().scratch()),
        Err(Error::Lookup(volume_read::Error::Missing))
    );
    assert_eq!(
        edit_namespace(
            &mut owner,
            1,
            "other",
            10,
            Change::Mkdir { mode: 0o750 },
            &[]
        ),
        Err(Error::Namespace(namespace_edit::Error::InodeInUse(id(10))))
    );
    assert!(!owner.requires_recovery());
    assert_eq!((owner.device.writes, owner.device.flushes), (9, 4));
}

#[test]
fn uncertain_namespace_publication_keeps_handle_fields_and_poison_blocks_retry() {
    let mut disk = disk(0o640);
    disk.fail_flush = true;
    let mut owner = mount(&mut disk);
    owner.register(id(1), OWNER).unwrap();
    let descriptor = owner
        .open(id(1), "report", Access::ReadWrite, Lookup::new().scratch())
        .unwrap();
    owner
        .seek(
            id(1),
            descriptor,
            Seek::Absolute(51),
            Lookup::new().scratch(),
        )
        .unwrap();
    assert!(matches!(
        edit_namespace(&mut owner, 1, "report", 9, Change::Rename("summary"), &[]),
        Err(Error::Namespace(namespace_edit::Error::Publish(_)))
    ));
    assert!(owner.requires_recovery());
    assert_eq!(owner.checkpoint().generation, id(8));
    let (_, _, handle) = owner.handle(id(1), descriptor).unwrap();
    assert_eq!(
        (handle.name(), handle.inode, handle.access, handle.cursor),
        ("report", id(9), Access::ReadWrite, 51)
    );
    assert_eq!(
        edit_namespace(&mut owner, 1, "report", 9, Change::Rename("retry"), &[]),
        Err(Error::RecoveryRequired)
    );
    assert_eq!(
        read(&mut owner, 1, descriptor, &mut [0; 1]),
        Err(Error::RecoveryRequired)
    );
    owner.close(id(1), descriptor).unwrap();
    owner.remove(id(1)).unwrap();
    assert_eq!((owner.device.writes, owner.device.flushes), (2, 1));
    assert_eq!(
        crate::recover(owner.device, &mut [0; WIDTH])
            .unwrap()
            .checkpoint
            .generation,
        id(8)
    );
}

fn replace_same_generation_checkpoint(owner: &mut Owner<'_>) {
    let disk = &mut *owner.device;
    let geometry = disk.geometry();
    let root = 10;
    volume::encode(
        geometry,
        root,
        RootDirectory {
            inode: id(1),
            uid: OWNER.uid,
            gid: OWNER.gid,
            mode: 0o750,
        },
        &[extent(4, 5)],
        &[extent(5, 6)],
        &mut disk.sectors[root as usize],
    )
    .unwrap();
    Checkpoint {
        volume: VOLUME,
        generation: id(8),
        root_lba: root,
        root_checksum: root_checksum(&disk.sectors[root as usize]),
    }
    .encode(geometry, &mut disk.sectors[1])
    .unwrap();
}

#[test]
fn checksum_valid_same_generation_replacement_rejects_both_mutation_apis() {
    for namespace in [false, true] {
        let mut disk = disk(0o640);
        let mut owner = mount(&mut disk);
        owner.register(id(1), OWNER).unwrap();
        let descriptor = owner
            .open(id(1), "report", Access::ReadWrite, Lookup::new().scratch())
            .unwrap();
        owner
            .seek(
                id(1),
                descriptor,
                Seek::Absolute(7),
                Lookup::new().scratch(),
            )
            .unwrap();
        replace_same_generation_checkpoint(&mut owner);
        assert_eq!(
            crate::recover(owner.device, &mut [0; WIDTH])
                .unwrap()
                .checkpoint
                .generation,
            id(8)
        );
        let changed = owner.device.sectors;
        if namespace {
            assert_eq!(
                edit_namespace(&mut owner, 1, "report", 9, Change::Rename("summary"), &[]),
                Err(Error::Namespace(namespace_edit::Error::Stale))
            );
        } else {
            assert_eq!(
                write(&mut owner, 1, descriptor, b"stale", &[]),
                Err(Error::Stale)
            );
        }
        assert!(owner.requires_recovery());
        assert_eq!(owner.handle(id(1), descriptor).unwrap().2.cursor, 7);
        assert_eq!(owner.handle(id(1), descriptor).unwrap().2.name(), "report");
        assert_eq!(owner.checkpoint().root_lba, 3);
        assert_eq!(owner.device.sectors, changed);
        assert_eq!((owner.device.writes, owner.device.flushes), (0, 0));
        owner.close(id(1), descriptor).unwrap();
    }
}

#[test]
fn rename_refuses_inconsistent_live_destination_without_mutation() {
    let mut disk = disk(0o640);
    let old = disk.sectors;
    let mut owner = mount(&mut disk);
    owner.register(id(1), OWNER).unwrap();
    owner.register(id(2), GROUP).unwrap();
    let mut name = [0; MAX_NAME];
    name[..7].copy_from_slice(b"summary");
    owner.processes[1].as_mut().unwrap().handles[0] = Some(Handle {
        name,
        name_len: 7,
        inode: id(11),
        access: Access::ReadOnly,
        cursor: 13,
    });
    assert_eq!(
        edit_namespace(&mut owner, 1, "report", 9, Change::Rename("summary"), &[]),
        Err(Error::Namespace(namespace_edit::Error::Stale))
    );
    assert!(owner.requires_recovery());
    let (_, _, handle) = owner.handle(id(2), 0).unwrap();
    assert_eq!(
        (handle.name(), handle.inode, handle.cursor),
        ("summary", id(11), 13)
    );
    assert_eq!(owner.device.sectors, old);
    assert_eq!((owner.device.writes, owner.device.flushes), (0, 0));
}

#[test]
fn descriptor_rename_uses_stored_source_and_parent_authority_without_widening_access() {
    fn rename(
        owner: &mut Owner<'_>,
        process: u64,
        descriptor: usize,
        name: &str,
    ) -> Result<namespace_edit::Outcome, Error<&'static str>> {
        owner.rename_open(
            id(process),
            descriptor,
            name,
            &[],
            namespace_edit::Scratch {
                nodes: &mut [inventory::Node::default(); 2],
                jobs: &mut [],
                current_claims: &mut [EMPTY; 12],
                previous_claims: &mut [EMPTY; 12],
                root: &mut [0; WIDTH],
                leaf: &mut [0; WIDTH],
                index: &mut [0; WIDTH],
                new_leaf: &mut [0; WIDTH],
                new_index: &mut [0; WIDTH],
                transfer: &mut [0; WIDTH],
            },
            4,
        )
    }
    let mut disk = disk(0o640);
    let mut owner = mount(&mut disk);
    owner.register(id(1), OWNER).unwrap();
    owner.register(id(2), GROUP).unwrap();
    let source = owner
        .open(id(1), "report", Access::ReadOnly, Lookup::new().scratch())
        .unwrap();
    let peer = owner
        .open(id(2), "report", Access::ReadOnly, Lookup::new().scratch())
        .unwrap();
    assert_eq!(
        rename(&mut owner, 2, peer, "renamed"),
        Err(Error::Namespace(namespace_edit::Error::Denied))
    );
    assert_eq!(
        rename(&mut owner, 9, source, "renamed"),
        Err(Error::UnknownProcess)
    );
    assert_eq!(
        rename(&mut owner, 1, 7, "renamed"),
        Err(Error::InvalidDescriptor)
    );
    assert_eq!((owner.device.writes, owner.device.flushes), (0, 0));
    owner
        .seek(id(1), source, Seek::Absolute(99), Lookup::new().scratch())
        .unwrap();
    assert!(
        matches!(rename(&mut owner, 1, source, "renamed"), Ok(namespace_edit::Outcome::Committed(commit)) if commit.checkpoint.generation == id(9))
    );
    let source_handle = owner.handle(id(1), source).unwrap().2;
    let peer_handle = owner.handle(id(2), peer).unwrap().2;
    assert_eq!(
        (
            source_handle.name(),
            source_handle.inode,
            source_handle.access,
            source_handle.cursor
        ),
        ("renamed", id(9), Access::ReadOnly, 99)
    );
    assert_eq!(
        (peer_handle.name(), peer_handle.inode, peer_handle.access),
        ("renamed", id(9), Access::ReadOnly)
    );
    assert_eq!(
        write(&mut owner, 1, source, b"denied", &[]),
        Err(Error::Access)
    );
    assert_eq!(
        rename(&mut owner, 1, source, "renamed"),
        Ok(namespace_edit::Outcome::Unchanged)
    );
    assert_eq!((owner.device.writes, owner.device.flushes), (3, 2));
}

fn remove_name<D: WritableBlockDevice>(
    owner: &mut WritableMount<'_, D, 3, 2>,
    process: u64,
    name: &str,
    removal: Removal,
    pins: &[Extent],
) -> Result<namespace_edit::Outcome, Error<D::Error>> {
    owner.remove_name(
        id(process),
        name,
        removal,
        pins,
        namespace_edit::Scratch {
            nodes: &mut [inventory::Node::default(); 4],
            jobs: &mut [inventory::DirectoryJob::default(); 2],
            current_claims: &mut [EMPTY; 16],
            previous_claims: &mut [EMPTY; 16],
            root: &mut [0; WIDTH],
            leaf: &mut [0; WIDTH],
            index: &mut [0; WIDTH],
            new_leaf: &mut [0; WIDTH],
            new_index: &mut [0; WIDTH],
            transfer: &mut [0; WIDTH],
        },
        8,
    )
}

#[test]
fn path_unlink_checks_parent_and_name_without_file_data_access() {
    let mut disk = disk(0);
    let original = disk.sectors;
    let mut owner = mount(&mut disk);
    owner.register(id(1), OWNER).unwrap();
    owner.register(id(2), GROUP).unwrap();
    assert_eq!(
        owner.open(id(1), "report", Access::ReadOnly, Lookup::new().scratch()),
        Err(Error::Lookup(volume_read::Error::Denied))
    );
    assert_eq!(
        remove_name(&mut owner, 2, "report", Removal::Unlink, &[]),
        Err(Error::Namespace(namespace_edit::Error::Denied))
    );
    assert_eq!(
        remove_name(&mut owner, 2, "missing", Removal::Unlink, &[]),
        Err(Error::Namespace(namespace_edit::Error::Denied))
    );
    assert_eq!(
        remove_name(&mut owner, 1, "missing", Removal::Unlink, &[]),
        Err(Error::Namespace(namespace_edit::Error::Missing))
    );
    assert_eq!(
        remove_name(&mut owner, 1, "../report", Removal::Unlink, &[]),
        Err(Error::InvalidPath)
    );
    assert_eq!(
        remove_name(&mut owner, 1, "report", Removal::Rmdir, &[]),
        Err(Error::Namespace(namespace_edit::Error::NotDirectory))
    );
    assert_eq!(
        remove_name(&mut owner, 1, "report", Removal::Unlink, &[extent(9, 40)]),
        Err(Error::Namespace(namespace_edit::Error::Full))
    );
    assert_eq!(owner.device.sectors, original);
    assert_eq!((owner.device.writes, owner.device.flushes), (0, 0));
    let result = remove_name(&mut owner, 1, "report", Removal::Unlink, &[]).unwrap();
    let namespace_edit::Outcome::Committed(commit) = result else {
        panic!("unlink did not commit")
    };
    assert_eq!(owner.checkpoint(), commit.checkpoint);
    assert_eq!(
        (
            commit.slot,
            commit.checkpoint.generation,
            commit.checkpoint.root_lba
        ),
        (0, id(9), 11)
    );
    assert_eq!(
        owner.open(id(1), "report", Access::ReadOnly, Lookup::new().scratch()),
        Err(Error::Lookup(volume_read::Error::Missing))
    );
    assert_eq!(&owner.device.sectors[2..9], &original[2..9]);
    assert_eq!((owner.device.writes, owner.device.flushes), (4, 2));
    // The old file's identity remains protected by the durable peer checkpoint.
    assert_eq!(
        edit_namespace(
            &mut owner,
            1,
            "other",
            9,
            Change::Create { mode: 0o640 },
            &[]
        ),
        Err(Error::Namespace(namespace_edit::Error::InodeInUse(id(9))))
    );
    assert!(!owner.requires_recovery());
}

#[test]
fn path_unlink_busy_is_authorized_first_and_checks_all_registered_owners() {
    let mut disk = disk(0o640);
    let original = disk.sectors;
    let mut owner = mount(&mut disk);
    owner.register(id(1), OWNER).unwrap();
    owner.register(id(2), GROUP).unwrap();
    let one = owner
        .open(id(1), "report", Access::WriteOnly, Lookup::new().scratch())
        .unwrap();
    let two = owner
        .open(id(2), "report", Access::ReadOnly, Lookup::new().scratch())
        .unwrap();
    assert_eq!(
        remove_name(&mut owner, 2, "report", Removal::Unlink, &[]),
        Err(Error::Namespace(namespace_edit::Error::Denied))
    );
    assert_eq!(
        remove_name(&mut owner, 1, "report", Removal::Unlink, &[]),
        Err(Error::Namespace(namespace_edit::Error::Busy))
    );
    owner.close(id(1), one).unwrap();
    assert_eq!(
        remove_name(&mut owner, 1, "report", Removal::Unlink, &[]),
        Err(Error::Namespace(namespace_edit::Error::Busy))
    );
    assert_eq!(owner.device.sectors, original);
    assert_eq!((owner.device.writes, owner.device.flushes), (0, 0));
    assert_eq!(owner.handle(id(2), two).unwrap().2.name(), "report");
    owner.remove(id(2)).unwrap();
    assert!(
        matches!(remove_name(&mut owner, 1, "report", Removal::Unlink, &[]), Ok(namespace_edit::Outcome::Committed(commit)) if commit.checkpoint.generation == id(9))
    );
    assert_eq!((owner.device.writes, owner.device.flushes), (4, 2));
}

#[test]
fn path_rmdir_rejects_wrong_type_and_removes_inaccessible_empty_child() {
    let mut disk = disk(0o640);
    let mut owner = mount(&mut disk);
    owner.register(id(1), OWNER).unwrap();
    owner.register(id(2), GROUP).unwrap();
    assert!(matches!(
        edit_namespace(&mut owner, 1, "folder", 10, Change::Mkdir { mode: 0 }, &[]),
        Ok(namespace_edit::Outcome::Committed(_))
    ));
    let before = owner.device.sectors;
    let counts = (owner.device.writes, owner.device.flushes);
    assert_eq!(
        remove_name(&mut owner, 1, "folder", Removal::Unlink, &[]),
        Err(Error::Namespace(namespace_edit::Error::NotFile))
    );
    assert_eq!(
        remove_name(&mut owner, 2, "folder", Removal::Rmdir, &[]),
        Err(Error::Namespace(namespace_edit::Error::Denied))
    );
    assert_eq!(owner.device.sectors, before);
    assert_eq!((owner.device.writes, owner.device.flushes), counts);
    assert!(
        matches!(remove_name(&mut owner, 1, "folder", Removal::Rmdir, &[]), Ok(namespace_edit::Outcome::Committed(commit)) if commit.checkpoint.generation == id(10))
    );
    assert_eq!(
        remove_name(&mut owner, 1, "folder", Removal::Rmdir, &[]),
        Err(Error::Namespace(namespace_edit::Error::Missing))
    );
    assert_eq!((owner.device.writes, owner.device.flushes), (9, 4));
    assert_eq!(
        edit_namespace(
            &mut owner,
            1,
            "new-folder",
            10,
            Change::Mkdir { mode: 0o700 },
            &[]
        ),
        Err(Error::Namespace(namespace_edit::Error::InodeInUse(id(10))))
    );
    assert!(!owner.requires_recovery());
}

#[test]
fn path_rmdir_valid_nonempty_child_refuses_without_mutation() {
    let mut disk = disk(0o640);
    {
        let mut owner = mount(&mut disk);
        owner.register(id(1), OWNER).unwrap();
        assert!(
            matches!(edit_namespace(&mut owner, 1, "folder", 10, Change::Mkdir { mode: 0o700 }, &[]), Ok(namespace_edit::Outcome::Committed(commit)) if commit.checkpoint.root_lba == 12)
        );
    }
    let geometry = disk.geometry();
    volume::child::encode(
        geometry,
        11,
        volume::child::Metadata {
            directory: RootDirectory {
                inode: id(10),
                uid: OWNER.uid,
                gid: OWNER.gid,
                mode: 0o700,
            },
            parent: id(1),
        },
        &[extent(13, 14)],
        &mut disk.sectors[11],
    )
    .unwrap();
    directory::encode(
        id(10),
        &[Entry {
            inode: id(11),
            kind: Kind::File,
            name: "inner",
        }],
        &mut disk.sectors[13],
    )
    .unwrap();
    inode::encode(
        geometry,
        14,
        inode::Metadata {
            inode: id(11),
            len_bytes: 0,
            uid: OWNER.uid,
            gid: OWNER.gid,
            mode: 0o600,
        },
        &[],
        &mut disk.sectors[14],
    )
    .unwrap();
    inode_index::encode(
        geometry,
        10,
        &[
            inode_index::Entry {
                inode: id(9),
                metadata_lba: 6,
            },
            inode_index::Entry {
                inode: id(10),
                metadata_lba: 11,
            },
            inode_index::Entry {
                inode: id(11),
                metadata_lba: 14,
            },
        ],
        &mut disk.sectors[10],
    )
    .unwrap();
    let before = disk.sectors;
    let counts = (disk.writes, disk.flushes);
    let mut owner = mount(&mut disk);
    owner.register(id(1), OWNER).unwrap();
    assert_eq!(
        remove_name(&mut owner, 1, "folder", Removal::Rmdir, &[]),
        Err(Error::Namespace(namespace_edit::Error::NotEmpty))
    );
    assert_eq!(owner.device.sectors, before);
    assert_eq!((owner.device.writes, owner.device.flushes), counts);
    assert!(!owner.requires_recovery());
}

#[test]
fn path_removal_stale_and_uncertain_publication_poison_owner() {
    let mut stale = disk(0o640);
    let mut owner = mount(&mut stale);
    owner.register(id(1), OWNER).unwrap();
    replace_same_generation_checkpoint(&mut owner);
    let before = owner.device.sectors;
    assert_eq!(
        remove_name(&mut owner, 1, "report", Removal::Unlink, &[]),
        Err(Error::Namespace(namespace_edit::Error::Stale))
    );
    assert_eq!(owner.device.sectors, before);
    assert_eq!((owner.device.writes, owner.device.flushes), (0, 0));
    assert!(owner.requires_recovery());
    let mut disk = disk(0o640);
    disk.fail_flush = true;
    let mut owner = mount(&mut disk);
    owner.register(id(1), OWNER).unwrap();
    assert!(matches!(
        remove_name(&mut owner, 1, "report", Removal::Unlink, &[]),
        Err(Error::Namespace(namespace_edit::Error::Publish(_)))
    ));
    assert!(owner.requires_recovery());
    assert_eq!(owner.checkpoint().generation, id(8));
    assert_eq!((owner.device.writes, owner.device.flushes), (3, 1));
    assert_eq!(
        remove_name(&mut owner, 1, "report", Removal::Unlink, &[]),
        Err(Error::RecoveryRequired)
    );
    assert_eq!(
        crate::recover(owner.device, &mut [0; WIDTH])
            .unwrap()
            .checkpoint
            .generation,
        id(8)
    );
}

fn create_name<D: WritableBlockDevice>(
    owner: &mut WritableMount<'_, D, 3, 2>,
    process: u64,
    name: &str,
    creation: Creation,
    pins: &[Extent],
) -> Result<namespace_edit::Outcome, Error<D::Error>> {
    owner.create_name(
        id(process),
        name,
        creation,
        pins,
        namespace_edit::Scratch {
            nodes: &mut [inventory::Node::default(); 4],
            jobs: &mut [inventory::DirectoryJob::default(); 2],
            current_claims: &mut [EMPTY; 16],
            previous_claims: &mut [EMPTY; 16],
            root: &mut [0; WIDTH],
            leaf: &mut [0; WIDTH],
            index: &mut [0; WIDTH],
            new_leaf: &mut [0; WIDTH],
            new_index: &mut [0; WIDTH],
            transfer: &mut [0; WIDTH],
        },
        8,
    )
}

fn native_id(generation: u64) -> NonZeroU64 {
    id((1_u64 << 63) + generation)
}

fn named_inode(device: &Disk, checkpoint: Checkpoint, name: &str) -> NonZeroU64 {
    let root = volume::Root::parse(
        device.geometry(),
        checkpoint.root_lba,
        &device.sectors[checkpoint.root_lba as usize],
    )
    .unwrap();
    let leaf = root.directory_extents().next().unwrap().start;
    directory::Directory::parse(&device.sectors[leaf as usize])
        .unwrap()
        .lookup(name)
        .unwrap()
        .inode
}

#[test]
fn filesystem_owned_creation_ids_are_distinct_across_commits_and_reopened_mounts() {
    let mut disk = disk(0o640);
    {
        let mut owner = mount(&mut disk);
        owner.register(id(1), OWNER).unwrap();
        let result =
            create_name(&mut owner, 1, "fresh", Creation::File { mode: 0o640 }, &[]).unwrap();
        assert!(
            matches!(result, namespace_edit::Outcome::Committed(commit) if commit.checkpoint.generation == id(9))
        );
        let descriptor = owner
            .open(id(1), "fresh", Access::ReadWrite, Lookup::new().scratch())
            .unwrap();
        assert_eq!(
            owner.handle(id(1), descriptor).unwrap().2.inode,
            native_id(9)
        );
        assert_eq!(read(&mut owner, 1, descriptor, &mut [0x23; 1]), Ok(0));
        owner.close(id(1), descriptor).unwrap();
    }
    {
        let mut owner = mount(&mut disk);
        owner.register(id(1), OWNER).unwrap();
        let descriptor = owner
            .open(id(1), "fresh", Access::ReadOnly, Lookup::new().scratch())
            .unwrap();
        assert_eq!(
            owner.handle(id(1), descriptor).unwrap().2.inode,
            native_id(9)
        );
        owner.close(id(1), descriptor).unwrap();
        assert!(
            matches!(remove_name(&mut owner, 1, "fresh", Removal::Unlink, &[]), Ok(namespace_edit::Outcome::Committed(commit)) if commit.checkpoint.generation == id(10))
        );
        assert!(
            matches!(create_name(&mut owner, 1, "fresh", Creation::File { mode: 0o600 }, &[]), Ok(namespace_edit::Outcome::Committed(commit)) if commit.checkpoint.generation == id(11))
        );
        assert_eq!(
            named_inode(owner.device, owner.checkpoint(), "fresh"),
            native_id(11)
        );
        assert!(
            matches!(create_name(&mut owner, 1, "folder", Creation::Directory { mode: 0o750 }, &[]), Ok(namespace_edit::Outcome::Committed(commit)) if commit.checkpoint.generation == id(12))
        );
        assert_eq!(
            named_inode(owner.device, owner.checkpoint(), "folder"),
            native_id(12)
        );
        let root_lba = owner.checkpoint().root_lba;
        let root = volume::Root::parse(
            owner.device.geometry(),
            root_lba,
            &owner.device.sectors[root_lba as usize],
        )
        .unwrap();
        let index_lba = root.index_extents().next().unwrap().start;
        let index = inode_index::Index::parse(
            owner.device.geometry(),
            index_lba,
            &owner.device.sectors[index_lba as usize],
        )
        .unwrap();
        let child_lba = index.lookup(native_id(12)).unwrap();
        let child = volume::child::Child::parse(
            owner.device.geometry(),
            child_lba,
            &owner.device.sectors[child_lba as usize],
        )
        .unwrap();
        assert_eq!(
            child.metadata.directory,
            RootDirectory {
                inode: native_id(12),
                uid: OWNER.uid,
                gid: OWNER.gid,
                mode: 0o750
            }
        );
        assert_eq!(child.leaf_extents().len(), 0);
    }
    {
        let mut owner = mount(&mut disk);
        owner.register(id(1), OWNER).unwrap();
        assert_eq!(owner.checkpoint().generation, id(12));
        assert_eq!(
            named_inode(owner.device, owner.checkpoint(), "fresh"),
            native_id(11)
        );
        assert_eq!(
            named_inode(owner.device, owner.checkpoint(), "folder"),
            native_id(12)
        );
        assert!(
            matches!(remove_name(&mut owner, 1, "folder", Removal::Rmdir, &[]), Ok(namespace_edit::Outcome::Committed(commit)) if commit.checkpoint.generation == id(13))
        );
        assert!(
            matches!(create_name(&mut owner, 1, "folder", Creation::Directory { mode: 0o700 }, &[]), Ok(namespace_edit::Outcome::Committed(commit)) if commit.checkpoint.generation == id(14))
        );
        assert_eq!(
            named_inode(owner.device, owner.checkpoint(), "folder"),
            native_id(14)
        );
    }
}

#[test]
fn imported_identity_collision_is_refused_in_current_and_retained_predecessor() {
    let mut imported = disk(0o640);
    let geometry = imported.geometry();
    let candidate = native_id(9);
    directory::encode(
        id(1),
        &[Entry {
            inode: candidate,
            kind: Kind::File,
            name: "report",
        }],
        &mut imported.sectors[4],
    )
    .unwrap();
    inode_index::encode(
        geometry,
        5,
        &[inode_index::Entry {
            inode: candidate,
            metadata_lba: 6,
        }],
        &mut imported.sectors[5],
    )
    .unwrap();
    inode::encode(
        geometry,
        6,
        inode::Metadata {
            inode: candidate,
            len_bytes: 600,
            uid: OWNER.uid,
            gid: OWNER.gid,
            mode: 0o640,
        },
        &[extent(7, 9)],
        &mut imported.sectors[6],
    )
    .unwrap();
    let before = imported.sectors;
    {
        let mut owner = mount(&mut imported);
        owner.register(id(1), OWNER).unwrap();
        assert_eq!(
            create_name(&mut owner, 1, "else", Creation::File { mode: 0o600 }, &[]),
            Err(Error::Namespace(namespace_edit::Error::InodeInUse(
                candidate
            )))
        );
        assert_eq!(owner.device.sectors, before);
        assert_eq!((owner.device.writes, owner.device.flushes), (0, 0));
        assert!(!owner.requires_recovery());
    }
    let mut disk = disk(0o640);
    let mut owner = mount(&mut disk);
    owner.register(id(1), OWNER).unwrap();
    let candidate = native_id(11);
    assert!(
        matches!(edit_namespace(&mut owner, 1, "imported", candidate.get(), Change::Create { mode: 0o600 }, &[]), Ok(namespace_edit::Outcome::Committed(commit)) if commit.checkpoint.generation == id(9))
    );
    assert!(
        matches!(remove_name(&mut owner, 1, "imported", Removal::Unlink, &[]), Ok(namespace_edit::Outcome::Committed(commit)) if commit.checkpoint.generation == id(10))
    );
    let before = owner.device.sectors;
    let counts = (owner.device.writes, owner.device.flushes);
    assert_eq!(
        create_name(
            &mut owner,
            1,
            "else",
            Creation::Directory { mode: 0o700 },
            &[]
        ),
        Err(Error::Namespace(namespace_edit::Error::InodeInUse(
            candidate
        )))
    );
    assert_eq!(owner.device.sectors, before);
    assert_eq!((owner.device.writes, owner.device.flushes), counts);
    assert!(!owner.requires_recovery());
}

#[test]
fn generated_candidate_colliding_with_live_handle_is_refused_without_writes() {
    let mut disk = disk(0o640);
    let before = disk.sectors;
    let mut owner = mount(&mut disk);
    owner.register(id(1), OWNER).unwrap();
    owner.register(id(2), GROUP).unwrap();
    // Adversarial owner state: the live ID is no longer visible on media.
    let mut name = [0; MAX_NAME];
    name[..5].copy_from_slice(b"stale");
    owner.processes[1].as_mut().unwrap().handles[0] = Some(Handle {
        name,
        name_len: 5,
        inode: native_id(9),
        access: Access::ReadOnly,
        cursor: 13,
    });
    assert_eq!(
        create_name(&mut owner, 1, "new", Creation::File { mode: 0o600 }, &[]),
        Err(Error::Namespace(namespace_edit::Error::InodeInUse(
            native_id(9)
        )))
    );
    assert_eq!(owner.device.sectors, before);
    assert_eq!((owner.device.writes, owner.device.flushes), (0, 0));
    assert!(!owner.requires_recovery());
    owner.close(id(2), 0).unwrap();
    assert!(matches!(
        create_name(&mut owner, 1, "new", Creation::File { mode: 0o600 }, &[]),
        Ok(namespace_edit::Outcome::Committed(_))
    ));
    assert_eq!(
        named_inode(owner.device, owner.checkpoint(), "new"),
        native_id(9)
    );
}

#[test]
fn generation_identity_boundary_is_checked_without_wrapping() {
    let mut disk = disk(0o640);
    let geometry = disk.geometry();
    let last_generation = (1_u64 << 63) - 1;
    for (slot, root_lba, generation) in [(0, 2, last_generation - 2), (1, 3, last_generation - 1)] {
        Checkpoint {
            volume: VOLUME,
            generation: id(generation),
            root_lba,
            root_checksum: root_checksum(&disk.sectors[root_lba as usize]),
        }
        .encode(geometry, &mut disk.sectors[slot])
        .unwrap();
    }
    let mut owner = mount(&mut disk);
    owner.register(id(1), OWNER).unwrap();
    owner.register(id(2), GROUP).unwrap();
    assert!(
        matches!(create_name(&mut owner, 1, "last", Creation::File { mode: 0o600 }, &[]), Ok(namespace_edit::Outcome::Committed(commit)) if commit.checkpoint.generation == id(last_generation))
    );
    assert_eq!(
        named_inode(owner.device, owner.checkpoint(), "last"),
        id(u64::MAX)
    );
    let before = owner.device.sectors;
    let counts = (owner.device.writes, owner.device.flushes);
    assert_eq!(
        create_name(
            &mut owner,
            2,
            "forbidden",
            Creation::File { mode: 0o600 },
            &[]
        ),
        Err(Error::Namespace(namespace_edit::Error::Denied))
    );
    assert_eq!(
        create_name(&mut owner, 1, "last", Creation::File { mode: 0o600 }, &[]),
        Err(Error::Namespace(namespace_edit::Error::Exists))
    );
    assert_eq!(
        create_name(
            &mut owner,
            1,
            "exhausted",
            Creation::Directory { mode: 0o700 },
            &[]
        ),
        Err(Error::Namespace(namespace_edit::Error::IdentityExhausted))
    );
    assert_eq!(owner.device.sectors, before);
    assert_eq!((owner.device.writes, owner.device.flushes), counts);
    assert!(!owner.requires_recovery());
}

#[test]
fn creation_permission_full_and_mode_refusals_keep_storage_unchanged() {
    let mut disk = disk(0o640);
    let before = disk.sectors;
    let mut owner = mount(&mut disk);
    owner.register(id(1), OWNER).unwrap();
    owner.register(id(2), GROUP).unwrap();
    assert_eq!(
        create_name(&mut owner, 2, "new", Creation::File { mode: 0o600 }, &[]),
        Err(Error::Namespace(namespace_edit::Error::Denied))
    );
    assert_eq!(
        create_name(&mut owner, 1, "../new", Creation::File { mode: 0o600 }, &[]),
        Err(Error::InvalidPath)
    );
    assert!(matches!(
        create_name(&mut owner, 1, "new", Creation::File { mode: 0o4600 }, &[]),
        Err(Error::Namespace(namespace_edit::Error::Inode(_)))
    ));
    assert!(matches!(
        create_name(
            &mut owner,
            1,
            "new",
            Creation::Directory { mode: 0o4700 },
            &[]
        ),
        Err(Error::Namespace(namespace_edit::Error::Child(_)))
    ));
    assert_eq!(
        create_name(&mut owner, 1, "report", Creation::File { mode: 0o600 }, &[]),
        Err(Error::Namespace(namespace_edit::Error::Exists))
    );
    assert_eq!(
        create_name(
            &mut owner,
            1,
            "new",
            Creation::Directory { mode: 0o700 },
            &[extent(9, 40)]
        ),
        Err(Error::Namespace(namespace_edit::Error::Full))
    );
    assert_eq!(owner.device.sectors, before);
    assert_eq!((owner.device.writes, owner.device.flushes), (0, 0));
    assert!(!owner.requires_recovery());
}

#[test]
fn unacknowledged_creation_poison_requires_reopen_before_retrying_uncommitted_id() {
    let mut disk = disk(0o640);
    disk.fail_flush = true;
    {
        let mut owner = mount(&mut disk);
        owner.register(id(1), OWNER).unwrap();
        assert!(matches!(
            create_name(&mut owner, 1, "new", Creation::File { mode: 0o600 }, &[]),
            Err(Error::Namespace(namespace_edit::Error::Publish(_)))
        ));
        assert!(owner.requires_recovery());
        assert_eq!(owner.checkpoint().generation, id(8));
        assert_eq!((owner.device.writes, owner.device.flushes), (4, 1));
        assert_eq!(
            create_name(&mut owner, 1, "new", Creation::File { mode: 0o600 }, &[]),
            Err(Error::RecoveryRequired)
        );
    }
    assert_eq!(
        crate::recover(&mut disk, &mut [0; WIDTH])
            .unwrap()
            .checkpoint
            .generation,
        id(8)
    );
    disk.fail_flush = false;
    let mut owner = mount(&mut disk);
    owner.register(id(1), OWNER).unwrap();
    assert!(
        matches!(create_name(&mut owner, 1, "new", Creation::File { mode: 0o600 }, &[]), Ok(namespace_edit::Outcome::Committed(commit)) if commit.checkpoint.generation == id(9))
    );
    assert_eq!(
        named_inode(owner.device, owner.checkpoint(), "new"),
        native_id(9)
    );
}

fn stream_write<D: WritableBlockDevice, const P: usize, const F: usize>(
    owner: &mut WritableMount<'_, D, P, F>,
    process: NonZeroU64,
    descriptor: usize,
    bytes: &[u8],
    pins: &[Extent],
) -> Result<usize, Error<D::Error>> {
    owner.write_streaming(
        process,
        descriptor,
        bytes,
        file_write::StreamScratch {
            nodes: &mut [inventory::Node::default(); 4],
            jobs: &mut [inventory::DirectoryJob::default(); 2],
            current_claims: &mut [EMPTY; 16],
            previous_claims: &mut [EMPTY; 16],
            root: &mut [0; WIDTH],
            leaf: &mut [0; WIDTH],
            index: &mut [0; WIDTH],
            inode: &mut [0; WIDTH],
            new_index: &mut [0; WIDTH],
            transfer: &mut [0; WIDTH],
            stage: &mut [0; WIDTH * 2],
        },
        WriteOptions {
            pinned: pins,
            inventory_budget: 8,
            transfer: NonZeroU32::MIN,
        },
    )
}

#[test]
fn streaming_owner_preserves_live_cursors_and_writes_with_empty_child_present() {
    let mut disk = disk(0o640);
    let mut owner = mount(&mut disk);
    owner.register(id(1), OWNER).unwrap();
    owner.register(id(2), GROUP).unwrap();
    let writer = owner
        .open(id(1), "report", Access::ReadWrite, Lookup::new().scratch())
        .unwrap();
    let reader = owner
        .open(id(2), "report", Access::ReadOnly, Lookup::new().scratch())
        .unwrap();
    assert!(
        matches!(create_name(&mut owner, 1, "folder", Creation::Directory { mode: 0o750 }, &[]), Ok(namespace_edit::Outcome::Committed(commit)) if commit.checkpoint.generation == id(9))
    );
    owner
        .seek(id(1), writer, Seek::Absolute(509), Lookup::new().scratch())
        .unwrap();
    owner
        .seek(id(2), reader, Seek::Absolute(45), Lookup::new().scratch())
        .unwrap();
    let before = owner.device.sectors;
    assert_eq!(
        stream_write(&mut owner, id(2), reader, b"denied", &[]),
        Err(Error::Access)
    );
    assert_eq!(owner.device.sectors, before);
    assert_eq!(stream_write(&mut owner, id(1), writer, &[], &[]), Ok(0));
    assert_eq!(owner.checkpoint().generation, id(9));
    assert_eq!(
        stream_write(&mut owner, id(1), writer, b"ABCDE", &[]),
        Ok(5)
    );
    assert_eq!(owner.checkpoint().generation, id(10));
    assert_eq!(owner.handle(id(1), writer).unwrap().2.cursor, 514);
    assert_eq!(owner.handle(id(2), reader).unwrap().2.cursor, 45);
    let mut observed = [0; 5];
    owner
        .seek(id(2), reader, Seek::Absolute(509), Lookup::new().scratch())
        .unwrap();
    assert_eq!(read(&mut owner, 2, reader, &mut observed), Ok(5));
    assert_eq!(&observed, b"ABCDE");
    assert_eq!((owner.device.writes, owner.device.flushes), (11, 4));
    assert!(!owner.requires_recovery());
}

#[test]
fn streaming_owner_checks_exact_checkpoint_and_poison_preserves_cursor() {
    let mut stale = disk(0o640);
    let mut owner = mount(&mut stale);
    owner.register(id(1), OWNER).unwrap();
    let descriptor = owner
        .open(id(1), "report", Access::ReadWrite, Lookup::new().scratch())
        .unwrap();
    owner
        .seek(
            id(1),
            descriptor,
            Seek::Absolute(7),
            Lookup::new().scratch(),
        )
        .unwrap();
    replace_same_generation_checkpoint(&mut owner);
    let before = owner.device.sectors;
    assert_eq!(
        stream_write(&mut owner, id(1), descriptor, b"stale", &[]),
        Err(Error::Stale)
    );
    assert!(owner.requires_recovery());
    assert_eq!(owner.handle(id(1), descriptor).unwrap().2.cursor, 7);
    assert_eq!(owner.device.sectors, before);
    assert_eq!((owner.device.writes, owner.device.flushes), (0, 0));
    let mut disk = disk(0o640);
    disk.fail_flush = true;
    let mut owner = mount(&mut disk);
    owner.register(id(1), OWNER).unwrap();
    let descriptor = owner
        .open(id(1), "report", Access::ReadWrite, Lookup::new().scratch())
        .unwrap();
    owner
        .seek(
            id(1),
            descriptor,
            Seek::Absolute(509),
            Lookup::new().scratch(),
        )
        .unwrap();
    assert!(matches!(
        stream_write(&mut owner, id(1), descriptor, b"uncertain", &[]),
        Err(Error::StreamWrite(file_write::StreamError::AfterStage {
            error: file_write::Error::Publish(_),
            completed_data_blocks: 2
        }))
    ));
    assert_eq!(owner.checkpoint().generation, id(8));
    assert_eq!(owner.handle(id(1), descriptor).unwrap().2.cursor, 509);
    assert!(owner.requires_recovery());
    assert_eq!(
        stream_write(&mut owner, id(1), descriptor, b"retry", &[]),
        Err(Error::RecoveryRequired)
    );
    owner.close(id(1), descriptor).unwrap();
    owner.remove(id(1)).unwrap();
}

#[test]
fn slice_stream_source_only_copies_exact_available_range() {
    use crate::file_write::Source;
    let mut source = SliceSource(b"abcdef");
    let mut output = [0x23; 3];
    assert_eq!(source.read_at(2, &mut output), Ok(3));
    assert_eq!(&output, b"cde");
    assert_eq!(source.read_at(u64::MAX, &mut output), Ok(0));
    assert_eq!(&output, b"cde");
    assert_eq!(source.read_at(4, &mut output), Ok(0));
    assert_eq!(&output, b"cde");
}

#[test]
fn streaming_mount_reopens_file_beyond_legacy_full_payload_limit() {
    extern crate std;
    use std::{vec, vec::Vec};
    struct LargeDisk {
        sectors: Vec<[u8; WIDTH]>,
        writes: usize,
        flushes: usize,
    }
    impl BlockDevice for LargeDisk {
        type Error = &'static str;
        fn geometry(&self) -> Geometry {
            Geometry::new(WIDTH as u32, self.sectors.len() as u64).unwrap()
        }
        fn read_blocks(
            &mut self,
            lbas: Range<u64>,
            bytes: &mut [u8],
        ) -> Result<usize, Self::Error> {
            assert_eq!(bytes.len(), (lbas.end - lbas.start) as usize * WIDTH);
            for (lba, output) in lbas.zip(bytes.chunks_exact_mut(WIDTH)) {
                output.copy_from_slice(&self.sectors[lba as usize]);
            }
            Ok(bytes.len())
        }
    }
    impl WritableBlockDevice for LargeDisk {
        fn write_block(&mut self, lba: u64, bytes: &[u8]) -> Result<usize, Self::Error> {
            self.writes += 1;
            self.sectors[lba as usize].copy_from_slice(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> Result<(), Self::Error> {
            self.flushes += 1;
            Ok(())
        }
    }
    fn mount_large(disk: &mut LargeDisk) -> WritableMount<'_, LargeDisk, 1, 1> {
        WritableMount::mount(
            disk,
            VOLUME,
            &mut [0; WIDTH],
            inventory::Scratch {
                nodes: &mut [inventory::Node::default(); 1],
                jobs: &mut [],
                claims: &mut [EMPTY; 12],
                root: &mut [0; WIDTH],
                leaf: &mut [0; WIDTH],
                inode: &mut [0; WIDTH],
            },
            4,
        )
        .unwrap()
    }
    let mut disk = LargeDisk {
        sectors: vec![[0; WIDTH]; 512],
        writes: 0,
        flushes: 0,
    };
    let geometry = disk.geometry();
    let directory = RootDirectory {
        inode: id(1),
        uid: OWNER.uid,
        gid: OWNER.gid,
        mode: 0o750,
    };
    directory::encode(
        id(1),
        &[Entry {
            inode: id(9),
            kind: Kind::File,
            name: "report",
        }],
        &mut disk.sectors[4],
    )
    .unwrap();
    inode_index::encode(
        geometry,
        5,
        &[inode_index::Entry {
            inode: id(9),
            metadata_lba: 6,
        }],
        &mut disk.sectors[5],
    )
    .unwrap();
    inode::encode(
        geometry,
        6,
        inode::Metadata {
            inode: id(9),
            len_bytes: 0,
            uid: OWNER.uid,
            gid: OWNER.gid,
            mode: 0o640,
        },
        &[],
        &mut disk.sectors[6],
    )
    .unwrap();
    for (slot, root) in [(0, 2), (1, 3)] {
        volume::encode(
            geometry,
            root,
            directory,
            &[extent(4, 5)],
            &[extent(5, 6)],
            &mut disk.sectors[root as usize],
        )
        .unwrap();
        Checkpoint {
            volume: VOLUME,
            generation: id(7 + slot as u64),
            root_lba: root,
            root_checksum: root_checksum(&disk.sectors[root as usize]),
        }
        .encode(geometry, &mut disk.sectors[slot])
        .unwrap();
    }
    let offset = 128 * WIDTH as u64;
    {
        let mut owner = mount_large(&mut disk);
        owner.register(id(1), OWNER).unwrap();
        let fd = owner
            .open(id(1), "report", Access::ReadWrite, Lookup::new().scratch())
            .unwrap();
        owner
            .seek(id(1), fd, Seek::Absolute(offset), Lookup::new().scratch())
            .unwrap();
        assert_eq!(stream_write(&mut owner, id(1), fd, b"X", &[]), Ok(1));
        assert_eq!(owner.checkpoint().generation, id(9));
        assert_eq!(
            owner.seek(id(1), fd, Seek::End(0), Lookup::new().scratch()),
            Ok(offset + 1)
        );
        assert_eq!((owner.device.writes, owner.device.flushes), (133, 2));
    }
    let mut owner = mount_large(&mut disk);
    owner.register(id(1), OWNER).unwrap();
    let fd = owner
        .open(id(1), "report", Access::ReadOnly, Lookup::new().scratch())
        .unwrap();
    assert_eq!(
        owner.seek(
            id(1),
            fd,
            Seek::Absolute(offset - 1),
            Lookup::new().scratch()
        ),
        Ok(offset - 1)
    );
    let mut observed = [0x23; 3];
    assert_eq!(
        owner.read(
            id(1),
            fd,
            &mut observed,
            Lookup::new().scratch(),
            ReadScratch {
                inode: &mut [0; WIDTH],
                sector: &mut [0; WIDTH],
                limit: NonZeroU32::MIN
            }
        ),
        Ok(2)
    );
    assert_eq!(observed, [0, b'X', 0x23]);
}

fn native_workload_disk() -> Disk {
    let mut disk = disk(0o640);
    disk.sectors.fill([0; WIDTH]);
    let geometry = disk.geometry();
    for (slot, generation, root, step, bias) in [(0, 7, 2, 11, 0x65), (1, 12, 8, 17, 0x42)] {
        volume::encode(
            geometry,
            root,
            RootDirectory {
                inode: id(1),
                uid: OWNER.uid,
                gid: OWNER.gid,
                mode: 0o750,
            },
            &[extent(root + 1, root + 2)],
            &[extent(root + 2, root + 3)],
            &mut disk.sectors[root as usize],
        )
        .unwrap();
        directory::encode(
            id(1),
            &[Entry {
                inode: id(9),
                kind: Kind::File,
                name: "report",
            }],
            &mut disk.sectors[root as usize + 1],
        )
        .unwrap();
        inode_index::encode(
            geometry,
            root + 2,
            &[inode_index::Entry {
                inode: id(9),
                metadata_lba: root + 3,
            }],
            &mut disk.sectors[root as usize + 2],
        )
        .unwrap();
        inode::encode(
            geometry,
            root + 3,
            inode::Metadata {
                inode: id(9),
                len_bytes: 600,
                uid: OWNER.uid,
                gid: OWNER.gid,
                mode: 0o640,
            },
            &[extent(root + 4, root + 6)],
            &mut disk.sectors[root as usize + 3],
        )
        .unwrap();
        for index in 0..600 {
            disk.sectors[root as usize + 4 + index / WIDTH][index % WIDTH] =
                (index as u8).wrapping_mul(step).wrapping_add(bias);
        }
        Checkpoint {
            volume: VOLUME,
            generation: id(generation),
            root_lba: root,
            root_checksum: root_checksum(&disk.sectors[root as usize]),
        }
        .encode(geometry, &mut disk.sectors[slot])
        .unwrap();
    }
    disk
}

#[test]
fn repeated_native_profile_workload_reuses_only_unretained_sectors() {
    extern crate std;
    let mut disk = native_workload_disk();
    let mut owner = mount(&mut disk);
    owner.register(id(1), OWNER).unwrap();
    let mut trace = [(0_u64, 0_usize); 8];
    create_name(&mut owner, 1, "work", Creation::File { mode: 0o640 }, &[]).unwrap();
    trace[0] = (owner.checkpoint().root_lba, owner.device.writes);
    let work = owner
        .open(id(1), "work", Access::ReadWrite, Lookup::new().scratch())
        .unwrap();
    assert_eq!(stream_write(&mut owner, id(1), work, b"HELLO", &[]), Ok(5));
    trace[1] = (owner.checkpoint().root_lba, owner.device.writes);
    create_name(
        &mut owner,
        1,
        "folder",
        Creation::Directory { mode: 0o750 },
        &[],
    )
    .unwrap();
    trace[2] = (owner.checkpoint().root_lba, owner.device.writes);
    owner
        .seek(id(1), work, Seek::Absolute(509), Lookup::new().scratch())
        .unwrap();
    assert_eq!(stream_write(&mut owner, id(1), work, b"RANGE", &[]), Ok(5));
    trace[3] = (owner.checkpoint().root_lba, owner.device.writes);
    owner
        .rename_open(
            id(1),
            work,
            "renamed",
            &[],
            namespace_edit::Scratch {
                nodes: &mut [inventory::Node::default(); 4],
                jobs: &mut [inventory::DirectoryJob::default(); 2],
                current_claims: &mut [EMPTY; 16],
                previous_claims: &mut [EMPTY; 16],
                root: &mut [0; WIDTH],
                leaf: &mut [0; WIDTH],
                index: &mut [0; WIDTH],
                new_leaf: &mut [0; WIDTH],
                new_index: &mut [0; WIDTH],
                transfer: &mut [0; WIDTH],
            },
            8,
        )
        .unwrap();
    trace[4] = (owner.checkpoint().root_lba, owner.device.writes);
    owner.close(id(1), work).unwrap();
    create_name(&mut owner, 1, "trash", Creation::File { mode: 0o640 }, &[]).unwrap();
    trace[5] = (owner.checkpoint().root_lba, owner.device.writes);
    let trash = owner
        .open(id(1), "trash", Access::ReadOnly, Lookup::new().scratch())
        .unwrap();
    assert_eq!(
        remove_name(&mut owner, 1, "trash", Removal::Unlink, &[]),
        Err(Error::Namespace(namespace_edit::Error::Busy))
    );
    assert_eq!(owner.device.writes, trace[5].1);
    owner.close(id(1), trash).unwrap();
    remove_name(&mut owner, 1, "trash", Removal::Unlink, &[]).unwrap();
    trace[6] = (owner.checkpoint().root_lba, owner.device.writes);
    remove_name(&mut owner, 1, "folder", Removal::Rmdir, &[]).unwrap();
    trace[7] = (owner.checkpoint().root_lba, owner.device.writes);
    std::println!("workload root LBAs and cumulative writes: {trace:?}");
    assert_eq!(
        trace,
        [
            (17, 5),
            (5, 10),
            (9, 15),
            (19, 21),
            (5, 24),
            (23, 29),
            (26, 33),
            (4, 37)
        ]
    );
    assert_eq!(
        (owner.checkpoint().generation, owner.checkpoint().root_lba),
        (id(20), 4)
    );
    assert_eq!((owner.device.writes, owner.device.flushes), (37, 16));
    let state = crate::recover(owner.device, &mut [0; WIDTH]).unwrap();
    assert_eq!(state.slot, 1);
    assert_eq!(state.other.unwrap().generation, id(19));
    let mut owner = mount(&mut disk);
    owner.register(id(1), OWNER).unwrap();
    let renamed = owner
        .open(id(1), "renamed", Access::ReadOnly, Lookup::new().scratch())
        .unwrap();
    let mut bytes = [0x23; 515];
    assert_eq!(read(&mut owner, 1, renamed, &mut bytes), Ok(514));
    assert_eq!(&bytes[..5], b"HELLO");
    assert!(bytes[5..509].iter().all(|&byte| byte == 0));
    assert_eq!(&bytes[509..], b"RANGE#");
    let report = owner
        .open(id(1), "report", Access::ReadOnly, Lookup::new().scratch())
        .unwrap();
    let mut payload = [0; 600];
    assert_eq!(read(&mut owner, 1, report, &mut payload), Ok(600));
    assert!(
        payload
            .iter()
            .enumerate()
            .all(|(index, &byte)| byte == (index as u8).wrapping_mul(17).wrapping_add(0x42))
    );
    owner.close(id(1), renamed).unwrap();
    owner.close(id(1), report).unwrap();
    for name in ["work", "trash", "folder"] {
        assert_eq!(
            owner.open(id(1), name, Access::ReadOnly, Lookup::new().scratch()),
            Err(Error::Lookup(volume_read::Error::Missing))
        );
    }
}

// A clean restart reopens only the acknowledged stable image. The model
// deliberately makes no assertions about unacknowledged writes or hardware
// caches, and is separate from native interruption tests.
struct RestartDisk {
    active: Disk,
    stable: [[u8; WIDTH]; 40],
}

impl BlockDevice for RestartDisk {
    type Error = &'static str;

    fn geometry(&self) -> Geometry {
        self.active.geometry()
    }

    fn read_blocks(&mut self, range: Range<u64>, output: &mut [u8]) -> Result<usize, Self::Error> {
        self.active.read_blocks(range, output)
    }
}

impl WritableBlockDevice for RestartDisk {
    fn write_block(&mut self, lba: u64, bytes: &[u8]) -> Result<usize, Self::Error> {
        self.active.write_block(lba, bytes)
    }

    fn flush(&mut self) -> Result<(), Self::Error> {
        self.active.flush()?;
        self.stable = self.active.sectors;
        Ok(())
    }
}

impl RestartDisk {
    fn restart(&mut self) {
        self.active.sectors = self.stable;
    }
}

fn validate_retained(device: &mut RestartDisk) -> (crate::Recovered<&'static str>, [bool; 40]) {
    let recovered = crate::recover(device, &mut [0; WIDTH]).unwrap();
    let peer = *recovered.other.as_ref().unwrap();
    let mut retained = [false; 40];
    for (checkpoint, other) in [(recovered.checkpoint, peer), (peer, recovered.checkpoint)] {
        let mut claims = [EMPTY; 16];
        let summary = inventory::scan(
            device,
            checkpoint,
            Some(other),
            inventory::Scratch {
                nodes: &mut [inventory::Node::default(); 4],
                jobs: &mut [inventory::DirectoryJob::default(); 2],
                claims: &mut claims,
                root: &mut [0; WIDTH],
                leaf: &mut [0; WIDTH],
                inode: &mut [0; WIDTH],
            },
            8,
        )
        .unwrap();
        for extent in &claims[..summary.extent_count] {
            for lba in extent.start..extent.end {
                retained[lba as usize] = true;
            }
        }
    }
    (recovered, retained)
}

#[test]
fn completed_native_mutations_recover_after_each_clean_restart() {
    let active = native_workload_disk();
    let mut disk = RestartDisk {
        stable: active.sectors,
        active,
    };
    let steps = [
        (17, 5),
        (5, 5),
        (9, 5),
        (19, 6),
        (5, 3),
        (23, 5),
        (26, 4),
        (4, 4),
    ];
    for (step, (root_lba, expected_writes)) in steps.into_iter().enumerate() {
        let (before, retained) = validate_retained(&mut disk);
        let durable_before = disk.stable;
        let writes = disk.active.writes;
        let flushes = disk.active.flushes;
        {
            let mut owner = mount(&mut disk);
            assert_eq!(owner.checkpoint(), before.checkpoint);
            owner.register(id(1), OWNER).unwrap();
            match step {
                0 => {
                    create_name(&mut owner, 1, "work", Creation::File { mode: 0o640 }, &[])
                        .unwrap();
                }
                1 | 3 => {
                    let fd = owner
                        .open(id(1), "work", Access::ReadWrite, Lookup::new().scratch())
                        .unwrap();
                    if step == 3 {
                        owner
                            .seek(id(1), fd, Seek::Absolute(509), Lookup::new().scratch())
                            .unwrap();
                    }
                    let bytes = if step == 1 { b"HELLO" } else { b"RANGE" };
                    assert_eq!(stream_write(&mut owner, id(1), fd, bytes, &[]), Ok(5));
                    owner.close(id(1), fd).unwrap();
                }
                2 => {
                    create_name(
                        &mut owner,
                        1,
                        "folder",
                        Creation::Directory { mode: 0o750 },
                        &[],
                    )
                    .unwrap();
                }
                4 => {
                    let fd = owner
                        .open(id(1), "work", Access::ReadWrite, Lookup::new().scratch())
                        .unwrap();
                    owner
                        .rename_open(
                            id(1),
                            fd,
                            "renamed",
                            &[],
                            namespace_edit::Scratch {
                                nodes: &mut [inventory::Node::default(); 4],
                                jobs: &mut [inventory::DirectoryJob::default(); 2],
                                current_claims: &mut [EMPTY; 16],
                                previous_claims: &mut [EMPTY; 16],
                                root: &mut [0; WIDTH],
                                leaf: &mut [0; WIDTH],
                                index: &mut [0; WIDTH],
                                new_leaf: &mut [0; WIDTH],
                                new_index: &mut [0; WIDTH],
                                transfer: &mut [0; WIDTH],
                            },
                            8,
                        )
                        .unwrap();
                    owner.close(id(1), fd).unwrap();
                }
                5 => {
                    create_name(&mut owner, 1, "trash", Creation::File { mode: 0o640 }, &[])
                        .unwrap();
                }
                6 => {
                    remove_name(&mut owner, 1, "trash", Removal::Unlink, &[]).unwrap();
                }
                7 => {
                    remove_name(&mut owner, 1, "folder", Removal::Rmdir, &[]).unwrap();
                }
                _ => unreachable!(),
            }
            assert_eq!(owner.checkpoint().generation, id(13 + step as u64));
            assert_eq!(owner.checkpoint().root_lba, root_lba);
        }
        assert_eq!(disk.active.writes - writes, expected_writes);
        assert_eq!(disk.active.flushes - flushes, 2);
        assert_eq!(disk.active.sectors, disk.stable);
        for (lba, &pinned) in retained.iter().enumerate() {
            if pinned {
                assert_eq!(
                    disk.stable[lba], durable_before[lba],
                    "retained LBA {lba} changed during step {step}"
                );
            }
        }
        let active_slot = usize::from(before.slot);
        assert_eq!(disk.stable[active_slot], durable_before[active_slot]);
        disk.restart();
        let (after, _) = validate_retained(&mut disk);
        assert_eq!(after.slot, 1 - before.slot);
        assert_eq!(after.checkpoint.generation, id(13 + step as u64));
        assert_eq!(after.checkpoint.root_lba, root_lba);
        assert_eq!(after.other, Ok(before.checkpoint));

        let writes_before_read = disk.active.writes;
        let flushes_before_read = disk.active.flushes;
        let mut owner = mount(&mut disk);
        owner.register(id(1), OWNER).unwrap();
        let report = owner
            .open(id(1), "report", Access::ReadOnly, Lookup::new().scratch())
            .unwrap();
        let mut report_bytes = [0; 600];
        assert_eq!(read(&mut owner, 1, report, &mut report_bytes), Ok(600));
        assert!(
            report_bytes
                .iter()
                .enumerate()
                .all(|(i, &byte)| byte == (i as u8).wrapping_mul(17).wrapping_add(0x42))
        );
        owner.close(id(1), report).unwrap();
        let (visible, missing) = if step < 4 {
            ("work", "renamed")
        } else {
            ("renamed", "work")
        };
        let fd = owner
            .open(id(1), visible, Access::ReadOnly, Lookup::new().scratch())
            .unwrap();
        let mut observed = [0x23; 515];
        let length = match step {
            0 => 0,
            1 | 2 => 5,
            _ => 514,
        };
        assert_eq!(read(&mut owner, 1, fd, &mut observed), Ok(length));
        if length >= 5 {
            assert_eq!(&observed[..5], b"HELLO");
        }
        if length == 514 {
            assert!(observed[5..509].iter().all(|&byte| byte == 0));
            assert_eq!(&observed[509..514], b"RANGE");
        }
        assert!(observed[length..].iter().all(|&byte| byte == 0x23));
        let mut eof = [0x23];
        assert_eq!(read(&mut owner, 1, fd, &mut eof), Ok(0));
        assert_eq!(eof, [0x23]);
        owner.close(id(1), fd).unwrap();
        assert_eq!(
            owner.open(id(1), missing, Access::ReadOnly, Lookup::new().scratch()),
            Err(Error::Lookup(volume_read::Error::Missing))
        );
        let folder_error = if (2..7).contains(&step) {
            volume_read::Error::NotFile
        } else {
            volume_read::Error::Missing
        };
        assert_eq!(
            owner.open(id(1), "folder", Access::ReadOnly, Lookup::new().scratch()),
            Err(Error::Lookup(folder_error))
        );
        if step == 5 {
            let trash = owner
                .open(id(1), "trash", Access::ReadOnly, Lookup::new().scratch())
                .unwrap();
            assert_eq!(read(&mut owner, 1, trash, &mut eof), Ok(0));
            owner.close(id(1), trash).unwrap();
        } else {
            assert_eq!(
                owner.open(id(1), "trash", Access::ReadOnly, Lookup::new().scratch()),
                Err(Error::Lookup(volume_read::Error::Missing))
            );
        }
        assert_eq!(owner.device.active.writes, writes_before_read);
        assert_eq!(owner.device.active.flushes, flushes_before_read);
    }
    assert_eq!((disk.active.writes, disk.active.flushes), (37, 16));
}

const NESTED_PATH: &str = "docs/notes/report";

fn nested_write_disk() -> Disk {
    let mut disk = disk(0o640);
    populate_nested_fixture(&mut disk.sectors, VOLUME, 8);
    disk
}

fn populate_nested_fixture(sectors: &mut [[u8; WIDTH]], volume: [u8; 16], generation: u64) {
    sectors.fill([0; WIDTH]);
    let geometry = Geometry::new(WIDTH as u32, sectors.len() as u64).unwrap();
    let root = RootDirectory {
        inode: id(1),
        uid: OWNER.uid,
        gid: OWNER.gid,
        mode: 0o750,
    };
    for (slot, lba) in [(0, 2), (1, 3)] {
        volume::encode(
            geometry,
            lba,
            root,
            &[extent(4, 5)],
            &[extent(5, 6)],
            &mut sectors[lba as usize],
        )
        .unwrap();
        Checkpoint {
            volume,
            generation: id(if slot == 0 { 7 } else { generation }),
            root_lba: lba,
            root_checksum: root_checksum(&sectors[lba as usize]),
        }
        .encode(geometry, &mut sectors[slot])
        .unwrap();
    }
    directory::encode(
        id(1),
        &[
            Entry {
                inode: id(2),
                kind: Kind::Directory,
                name: "docs",
            },
            Entry {
                inode: id(5),
                kind: Kind::File,
                name: "sibling",
            },
        ],
        &mut sectors[4],
    )
    .unwrap();
    inode_index::encode(
        geometry,
        5,
        &[
            inode_index::Entry {
                inode: id(2),
                metadata_lba: 6,
            },
            inode_index::Entry {
                inode: id(3),
                metadata_lba: 8,
            },
            inode_index::Entry {
                inode: id(4),
                metadata_lba: 10,
            },
            inode_index::Entry {
                inode: id(5),
                metadata_lba: 13,
            },
        ],
        &mut sectors[5],
    )
    .unwrap();
    for (lba, inode, parent, leaf, mode) in [(6, 2, 1, 7, 0o710), (8, 3, 2, 9, 0o700)] {
        volume::child::encode(
            geometry,
            lba,
            volume::child::Metadata {
                directory: RootDirectory {
                    inode: id(inode),
                    mode,
                    ..root
                },
                parent: id(parent),
            },
            &[extent(leaf, leaf + 1)],
            &mut sectors[lba as usize],
        )
        .unwrap();
    }
    directory::encode(
        id(2),
        &[Entry {
            inode: id(3),
            kind: Kind::Directory,
            name: "notes",
        }],
        &mut sectors[7],
    )
    .unwrap();
    directory::encode(
        id(3),
        &[Entry {
            inode: id(4),
            kind: Kind::File,
            name: "report",
        }],
        &mut sectors[9],
    )
    .unwrap();
    inode::encode(
        geometry,
        10,
        inode::Metadata {
            inode: id(4),
            len_bytes: 600,
            uid: OWNER.uid,
            gid: OWNER.gid,
            mode: 0o660,
        },
        &[extent(11, 13)],
        &mut sectors[10],
    )
    .unwrap();
    for index in 0..600 {
        sectors[11 + index / WIDTH][index % WIDTH] =
            (index as u8).wrapping_mul(17).wrapping_add(0x42);
    }
    inode::encode(
        geometry,
        13,
        inode::Metadata {
            inode: id(5),
            len_bytes: 5,
            uid: OWNER.uid,
            gid: OWNER.gid,
            mode: 0o640,
        },
        &[extent(14, 15)],
        &mut sectors[13],
    )
    .unwrap();
    sectors[14][..5].copy_from_slice(b"guard");
}

fn nested_lookup(lookup: &mut Lookup) -> LookupScratch<'_> {
    let mut scratch = lookup.scratch();
    scratch.limits.directory_blocks = NonZeroU32::new(3).unwrap();
    scratch
}

fn nested_tree_lookup(lookup: &mut Lookup) -> LookupScratch<'_> {
    let mut scratch = lookup.scratch();
    scratch.limits.directory_blocks = NonZeroU32::new(8).unwrap();
    scratch
}

fn nested_stream_write<D: WritableBlockDevice>(
    owner: &mut WritableMount<'_, D, 3, 2>,
    process: NonZeroU64,
    descriptor: usize,
    bytes: &[u8],
) -> Result<usize, Error<D::Error>> {
    owner.write_streaming_path(
        process,
        descriptor,
        bytes,
        nested_lookup(&mut Lookup::new()),
        file_write::StreamScratch {
            nodes: &mut [inventory::Node::default(); 8],
            jobs: &mut [inventory::DirectoryJob::default(); 2],
            current_claims: &mut [EMPTY; 24],
            previous_claims: &mut [EMPTY; 24],
            root: &mut [0; WIDTH],
            leaf: &mut [0; WIDTH],
            index: &mut [0; WIDTH],
            inode: &mut [0; WIDTH],
            new_index: &mut [0; WIDTH],
            transfer: &mut [0; WIDTH],
            stage: &mut [0; WIDTH * 2],
        },
        WriteOptions {
            pinned: &[],
            inventory_budget: 8,
            transfer: NonZeroU32::MIN,
        },
    )
}

fn read_nested<D: WritableBlockDevice>(
    owner: &mut WritableMount<'_, D, 3, 2>,
    process: NonZeroU64,
    descriptor: usize,
    output: &mut [u8],
) -> Result<usize, Error<D::Error>> {
    owner.read(
        process,
        descriptor,
        output,
        nested_lookup(&mut Lookup::new()),
        ReadScratch {
            inode: &mut [0; WIDTH],
            sector: &mut [0; WIDTH],
            limit: NonZeroU32::MIN,
        },
    )
}

fn multipage_nested_disk() -> Disk {
    let mut disk = nested_write_disk();
    let geometry = disk.geometry();
    let original_root = volume::Root::parse(geometry, 3, &disk.sectors[3])
        .unwrap()
        .directory;
    for (lba, entry) in [
        (
            4,
            Entry {
                inode: id(2),
                kind: Kind::Directory,
                name: "docs",
            },
        ),
        (
            18,
            Entry {
                inode: id(5),
                kind: Kind::File,
                name: "sibling",
            },
        ),
    ] {
        directory::encode(id(1), &[entry], &mut disk.sectors[lba]).unwrap();
    }
    for (lba, entries) in [
        (
            15,
            &[
                inode_index::Entry {
                    inode: id(2),
                    metadata_lba: 6,
                },
                inode_index::Entry {
                    inode: id(3),
                    metadata_lba: 8,
                },
            ][..],
        ),
        (
            16,
            &[inode_index::Entry {
                inode: id(4),
                metadata_lba: 10,
            }],
        ),
        (
            17,
            &[inode_index::Entry {
                inode: id(5),
                metadata_lba: 13,
            }],
        ),
    ] {
        inode_index::encode(geometry, lba as u64, entries, &mut disk.sectors[lba]).unwrap();
    }
    for (slot, lba) in [(0, 2), (1, 3)] {
        volume::encode(
            geometry,
            lba,
            original_root,
            &[extent(4, 5), extent(18, 19)],
            &[extent(15, 18)],
            &mut disk.sectors[lba as usize],
        )
        .unwrap();
        Checkpoint {
            volume: VOLUME,
            generation: id(7 + slot as u64),
            root_lba: lba,
            root_checksum: root_checksum(&disk.sectors[lba as usize]),
        }
        .encode(geometry, &mut disk.sectors[slot])
        .unwrap();
    }
    disk
}

fn split_root_single_index() -> Disk {
    let mut disk = multipage_nested_disk();
    let geometry = disk.geometry();
    // Keep both non-contiguous directory leaves. Sector 5 still contains
    // the original complete index from nested_write_disk.
    for (slot, lba) in [(0, 2), (1, 3)] {
        let root = volume::Root::parse(geometry, lba, &disk.sectors[lba as usize])
            .unwrap()
            .directory;
        volume::encode(
            geometry,
            lba,
            root,
            &[extent(4, 5), extent(18, 19)],
            &[extent(5, 6)],
            &mut disk.sectors[lba as usize],
        )
        .unwrap();
        Checkpoint {
            volume: VOLUME,
            generation: id(7 + slot as u64),
            root_lba: lba,
            root_checksum: root_checksum(&disk.sectors[lba as usize]),
        }
        .encode(geometry, &mut disk.sectors[slot])
        .unwrap();
    }
    disk
}

#[test]
fn split_root_nested_create_and_remove_preserve_both_leaf_pages_across_reopen() {
    let mut disk = split_root_single_index();
    let original = disk.sectors;
    let geometry = disk.geometry();
    for generation in [9, 10] {
        let mut owner = mount(&mut disk);
        owner.register(id(1), OWNER).unwrap();
        if generation == 9 {
            create_nested(&mut owner, id(1), "docs/notes", "fresh", 0o640, &[]).unwrap();
        } else {
            remove_nested(&mut owner, id(1), "docs/notes", "fresh", &[]).unwrap();
        }
        let point = owner.checkpoint();
        assert_eq!(point.generation, id(generation));
        let root = volume::Root::parse(
            geometry,
            point.root_lba,
            &owner.device.sectors[point.root_lba as usize],
        )
        .unwrap();
        assert!(root.directory_extents().eq([extent(4, 5), extent(18, 19)]));
        for lba in [4, 6, 7, 13, 14, 18] {
            assert_eq!(owner.device.sectors[lba], original[lba]);
        }
        let mut reopened = mount(&mut disk);
        assert_eq!(reopened.checkpoint(), point);
        reopened.register(id(1), OWNER).unwrap();
        let result = reopened.open_path(
            id(1),
            "docs/notes/fresh",
            Access::ReadOnly,
            nested_tree_lookup(&mut Lookup::new()),
        );
        if generation == 9 {
            result.unwrap();
        } else {
            assert!(matches!(
                result,
                Err(Error::Lookup(volume_read::Error::Missing))
            ));
        }
        reopened
            .open_path(
                id(1),
                "sibling",
                Access::ReadOnly,
                nested_tree_lookup(&mut Lookup::new()),
            )
            .unwrap();
    }
}

#[test]
fn split_root_nested_directory_edits_preserve_peers_and_refuse_unconfirmed_roots() {
    let lookup_new = |disk: &mut Disk, expected: Checkpoint| {
        let mut root = [0; WIDTH];
        let mut reader = Reader::open(disk, VOLUME, &mut root).unwrap();
        assert_eq!(reader.checkpoint(), expected);
        let mut lookup = Lookup::new();
        let scratch = nested_tree_lookup(&mut lookup);
        reader
            .open_parent_for_edit("docs/notes/new", OWNER, scratch.path, scratch.limits)
            .map(|grant| grant.metadata())
    };
    for fail in [true, false] {
        let mut disk = split_root_single_index();
        let original = disk.sectors;
        disk.fail_flush = fail;
        let mut owner = mount(&mut disk);
        owner.register(id(1), OWNER).unwrap();
        let initial = owner.checkpoint();
        assert_eq!(initial.generation, id(8));
        let mkdir = edit_nested_directory(&mut owner, id(1), "docs/notes", "new", Some(0o700), &[]);
        if fail {
            assert!(matches!(
                mkdir,
                Err(Error::Namespace(namespace_edit::Error::Publish(
                    crate::commit::Error::Device {
                        phase: crate::commit::Phase::RootFlush,
                        error: "flush refused",
                    }
                )))
            ));
            assert!(owner.requires_recovery());
            assert_eq!(&owner.device.sectors[..4], &original[..4]);
            assert_eq!(mount(&mut disk).checkpoint(), initial);
            assert_eq!(
                lookup_new(&mut disk, initial),
                Err(volume_read::Error::Missing)
            );
        } else {
            mkdir.unwrap();
            let created = owner.checkpoint();
            assert_eq!(created.generation, id(9));
            let child = lookup_new(&mut disk, created).unwrap();
            assert_eq!(child.directory.inode, native_id(9));
            assert_eq!(child.directory.mode, 0o700);
            assert_eq!(child.parent, id(3));
            let mut reopened = mount(&mut disk);
            assert_eq!(reopened.checkpoint(), created);
            reopened.register(id(1), OWNER).unwrap();
            edit_nested_directory(&mut reopened, id(1), "docs/notes", "new", None, &[]).unwrap();
            let removed = reopened.checkpoint();
            assert_eq!(removed.generation, id(10));
            assert_eq!(mount(&mut disk).checkpoint(), removed);
            assert_eq!(
                lookup_new(&mut disk, removed),
                Err(volume_read::Error::Missing)
            );

            let pair = crate::recover(&mut disk, &mut [0; WIDTH]).unwrap();
            assert_eq!(pair.checkpoint, removed);
            assert_eq!(pair.other.unwrap(), created);
            // Hide only the latest slot from a fresh reader. The retained
            // tree must still resolve the identical child after rmdir.
            disk.read_fault = Some((u64::from(pair.slot), false));
            assert_eq!(lookup_new(&mut disk, created), Ok(child));
            disk.read_fault = None;
        }
        for lba in [4, 6, 7, 13, 14, 18] {
            assert_eq!(disk.sectors[lba], original[lba]);
        }
    }
}

#[test]
fn split_root_nested_create_refuses_multi_block_index_before_staging() {
    let mut disk = multipage_nested_disk();
    let original = disk.sectors;
    let mut owner = mount(&mut disk);
    owner.register(id(1), OWNER).unwrap();
    let result = owner.create_file_in(
        id(1),
        NestedCreation {
            parent: "docs/notes",
            name: "fresh",
            mode: 0o640,
        },
        &[],
        multipage_lookup(&mut Lookup::new()),
        namespace_edit::Scratch {
            nodes: &mut [inventory::Node::default(); 8],
            jobs: &mut [inventory::DirectoryJob::default(); 4],
            current_claims: &mut [EMPTY; 24],
            previous_claims: &mut [EMPTY; 24],
            root: &mut [0; WIDTH],
            leaf: &mut [0; WIDTH],
            index: &mut [0; WIDTH],
            new_leaf: &mut [0; WIDTH],
            new_index: &mut [0; WIDTH],
            transfer: &mut [0; WIDTH],
        },
        8,
    );
    assert!(
        matches!(result, Err(Error::Namespace(namespace_edit::Error::Layout))),
        "{result:?}"
    );
    assert_eq!((owner.device.writes, owner.device.flushes), (0, 0));
    assert_eq!(owner.device.sectors, original);
    // Layout is an inconclusive snapshot under namespace_failure. It is
    // terminal for this mount even when no block has yet been staged.
    assert!(owner.requires_recovery());
    let reads = owner.device.reads;
    assert!(matches!(
        create_nested(&mut owner, id(1), "docs/notes", "retry", 0o640, &[]),
        Err(Error::RecoveryRequired)
    ));
    assert_eq!(owner.device.reads, reads);
    assert_eq!((owner.device.writes, owner.device.flushes), (0, 0));
    assert_eq!(mount(&mut disk).checkpoint().generation, id(8));
}

fn multipage_lookup(lookup: &mut Lookup) -> LookupScratch<'_> {
    let mut scratch = lookup.scratch();
    scratch.limits.directory_blocks = NonZeroU32::new(4).unwrap();
    scratch.limits.index_blocks = NonZeroU32::new(3).unwrap();
    scratch
}

// Logical pages 15 / 16 (empty) / 17. The imported sibling above the
// next generated identity forces an ordered insertion inside the last page.
fn same_index_nested_disk(sibling: NonZeroU64) -> Disk {
    let mut disk = multipage_nested_disk();
    let geometry = disk.geometry();
    let entry = |inode, metadata_lba| inode_index::Entry {
        inode,
        metadata_lba,
    };
    inode_index::encode(geometry, 15, &[entry(id(2), 6)], &mut disk.sectors[15]).unwrap();
    inode_index::encode(geometry, 16, &[], &mut disk.sectors[16]).unwrap();
    inode_index::encode(
        geometry,
        17,
        &[entry(id(3), 8), entry(id(4), 10), entry(sibling, 13)],
        &mut disk.sectors[17],
    )
    .unwrap();
    directory::encode(
        id(1),
        &[Entry {
            name: "sibling",
            kind: Kind::File,
            inode: sibling,
        }],
        &mut disk.sectors[18],
    )
    .unwrap();
    inode::encode(
        geometry,
        13,
        inode::Metadata {
            inode: sibling,
            len_bytes: 5,
            uid: OWNER.uid,
            gid: OWNER.gid,
            mode: 0o640,
        },
        &[extent(14, 15)],
        &mut disk.sectors[13],
    )
    .unwrap();
    disk
}

fn multipage_child_edit<D: WritableBlockDevice>(
    owner: &mut WritableMount<'_, D, 3, 2>,
    name: &str,
    change: Change<'_>,
    budget: u32,
    claims: usize,
) -> Result<namespace_edit::Outcome, Error<D::Error>> {
    let parent = "docs/notes";
    let mut lookup = Lookup::new();
    let path = multipage_lookup(&mut lookup);
    let scratch = namespace_edit::Scratch {
        nodes: &mut [inventory::Node::default(); 8],
        jobs: &mut [inventory::DirectoryJob::default(); 4],
        current_claims: &mut [EMPTY; 24][..claims],
        previous_claims: &mut [EMPTY; 24],
        root: &mut [0; WIDTH],
        leaf: &mut [0; WIDTH],
        index: &mut [0; WIDTH],
        new_leaf: &mut [0; WIDTH],
        new_index: &mut [0; WIDTH],
        transfer: &mut [0; WIDTH],
    };
    let pins = &[extent(19, 20)];
    let creation = |mode| NestedCreation { parent, name, mode };
    let removal = NestedRemoval { parent, name };
    match change {
        Change::Create { mode } => {
            owner.create_file_in(id(1), creation(mode), pins, path, scratch, budget)
        }
        Change::Mkdir { mode } => {
            owner.create_dir_in(id(1), creation(mode), pins, path, scratch, budget)
        }
        Change::Unlink => owner.remove_file_in(id(1), removal, pins, path, scratch, budget),
        Change::Rmdir => owner.remove_dir_in(id(1), removal, pins, path, scratch, budget),
        Change::Rename(_) => unreachable!(),
    }
}

#[test]
fn multipage_nested_same_index_reopens_created_and_removed_children_with_retained_peer() {
    for (create, remove, kind) in [
        (Change::Create { mode: 0o640 }, Change::Unlink, Kind::File),
        (
            Change::Mkdir { mode: 0o700 },
            Change::Rmdir,
            Kind::Directory,
        ),
    ] {
        let sibling = native_id(100);
        let mut disk = same_index_nested_disk(sibling);
        disk.sectors[19].fill(0xa5);
        let original = disk.sectors;
        let geometry = disk.geometry();
        let mut prior = mount(&mut disk).checkpoint();
        for (change, generation, writes) in [(create, 9, 6), (remove, 10, 5)] {
            let before = disk.sectors;
            let counts = (disk.writes, disk.flushes);
            let mut owner = mount(&mut disk);
            owner.register(id(1), OWNER).unwrap();
            multipage_child_edit(&mut owner, "fresh", change, 8, 24).unwrap();
            let published = owner.checkpoint();
            assert_eq!(published.generation, id(generation));
            assert_eq!(
                (disk.writes, disk.flushes),
                (counts.0 + writes, counts.1 + 2)
            );
            let pair = crate::recover(&mut disk, &mut [0; WIDTH]).unwrap();
            assert_eq!(pair.checkpoint, published);
            assert_eq!(pair.other.unwrap(), prior);
            let root = volume::Root::parse(
                geometry,
                published.root_lba,
                &disk.sectors[published.root_lba as usize],
            )
            .unwrap();
            assert!(root.directory_extents().eq([extent(4, 5), extent(18, 19)]));
            let page = published.root_lba - 1;
            assert!(
                root.index_extents()
                    .eq([extent(15, 17), extent(page, page + 1)])
            );
            let index =
                inode_index::Index::parse(geometry, page, &disk.sectors[page as usize]).unwrap();
            assert_eq!(
                index.lookup(id(3)),
                Some(page - 1 - u64::from(generation == 9))
            );
            assert_eq!(index.lookup(id(4)), Some(10));
            assert_eq!(index.lookup(sibling), Some(13));
            assert_eq!(
                index.lookup(native_id(9)),
                (generation == 9).then_some(page - 1)
            );
            for lba in [4, 6, 7, 10, 11, 12, 13, 14, 15, 16, 18, 19] {
                assert_eq!(disk.sectors[lba], original[lba], "peer or pin {lba}");
            }
            // The prior generation's five COW pages and checkpoint remain
            // untouched; a fresh reader must still resolve its old namespace.
            let old_slot = usize::from(1 - pair.slot);
            assert_eq!(disk.sectors[old_slot], before[old_slot]);
            if generation == 10 {
                let end = prior.root_lba as usize + 1;
                assert_eq!(&disk.sectors[end - 5..end], &before[end - 5..end]);
            } else {
                assert_eq!(&disk.sectors[2..19], &before[2..19]);
            }
            for expected in [published, prior] {
                disk.read_fault = (expected == prior).then_some((u64::from(pair.slot), false));
                let mut root = [0; WIDTH];
                let mut reader = Reader::open(&mut disk, VOLUME, &mut root).unwrap();
                assert_eq!(reader.checkpoint(), expected);
                let mut lookup = Lookup::new();
                let scratch = multipage_lookup(&mut lookup);
                let result =
                    reader.open_path("docs/notes/fresh", OWNER, scratch.path, scratch.limits);
                if expected.generation != id(9) {
                    assert!(matches!(result, Err(volume_read::Error::Missing)));
                } else if kind == Kind::File {
                    assert_eq!(result.unwrap().inode_id(), native_id(9));
                } else {
                    assert!(matches!(result, Err(volume_read::Error::NotFile)));
                    let scratch = multipage_lookup(&mut lookup);
                    let grant = reader
                        .open_parent_for_edit(
                            "docs/notes/fresh",
                            OWNER,
                            scratch.path,
                            scratch.limits,
                        )
                        .unwrap();
                    assert_eq!(grant.metadata().directory.inode, native_id(9));
                    assert_eq!(grant.metadata().parent, id(3));
                    assert_eq!(grant.leaf(), None);
                }
            }
            disk.read_fault = None;
            assert_eq!(mount(&mut disk).checkpoint(), published);
            prior = published;
        }
    }
}

#[test]
fn multipage_nested_same_index_refuses_cross_page_reuse_budget_and_failed_publication() {
    for (mut disk, operation, budget, fail) in [
        (multipage_nested_disk(), Change::Unlink, 8, false),
        (
            same_index_nested_disk(native_id(9)),
            Change::Create { mode: 0o600 },
            8,
            false,
        ),
        (
            same_index_nested_disk(id(5)),
            Change::Mkdir { mode: 0o700 },
            2,
            false,
        ),
        (
            same_index_nested_disk(id(5)),
            Change::Mkdir { mode: 0o700 },
            8,
            true,
        ),
    ] {
        let original = disk.sectors;
        disk.fail_flush = fail;
        let mut owner = mount(&mut disk);
        owner.register(id(1), OWNER).unwrap();
        let name = if matches!(operation, Change::Unlink) {
            "report"
        } else {
            "fresh"
        };
        let result = multipage_child_edit(&mut owner, name, operation, budget, 24);
        let expected = if fail {
            namespace_edit::Error::Publish(crate::commit::Error::Device {
                phase: crate::commit::Phase::RootFlush,
                error: "flush refused",
            })
        } else if budget == 2 {
            namespace_edit::Error::Inventory(inventory::Error::Budget)
        } else if matches!(operation, Change::Unlink) {
            namespace_edit::Error::Layout
        } else {
            namespace_edit::Error::InodeInUse(native_id(9))
        };
        assert_eq!(result, Err(Error::Namespace(expected)));
        assert_eq!(
            owner.requires_recovery(),
            !matches!(operation, Change::Create { .. })
        );
        if fail {
            assert_eq!((disk.writes, disk.flushes), (5, 1));
            assert_eq!(&disk.sectors[..19], &original[..19]);
        } else {
            assert_eq!((disk.writes, disk.flushes), (0, 0));
            assert_eq!(disk.sectors, original);
        }
        assert_eq!(mount(&mut disk).checkpoint().generation, id(8));
    }
}

#[test]
fn multipage_nested_same_index_refuses_full_page_and_separate_empty_tail() {
    for empty_tail in [false, true] {
        let mut disk = wide_root_create_disk(empty_tail);
        let geometry = disk.geometry();
        // Keep the original 30 globally ordered IDs and turn the final file
        // into an empty directory. Its record lies on the full second page.
        let original_leaf = disk.sectors[5];
        let leaf = directory::Directory::parse(&original_leaf).unwrap();
        directory::encode_entries(
            id(1),
            leaf.entries().map(|entry| {
                if entry.inode == id(39) {
                    Entry {
                        kind: Kind::Directory,
                        ..entry
                    }
                } else {
                    entry
                }
            }),
            &mut disk.sectors[5],
        )
        .unwrap();
        volume::child::encode(
            geometry,
            39,
            volume::child::Metadata {
                directory: RootDirectory {
                    inode: id(39),
                    uid: OWNER.uid,
                    gid: OWNER.gid,
                    mode: 0o700,
                },
                parent: id(1),
            },
            &[],
            &mut disk.sectors[39],
        )
        .unwrap();
        let original = disk.sectors;
        let mut owner = mount_wide_root(&mut disk, 8);
        owner.register(id(1), OWNER).unwrap();
        let mut lookup = Lookup::new();
        let mut path = multipage_lookup(&mut lookup);
        let mut index = [None; 40];
        path.path.index = &mut index;
        let result = owner.create_file_in(
            id(1),
            NestedCreation {
                parent: "f029",
                name: "fresh",
                mode: 0o640,
            },
            &[],
            path,
            namespace_edit::Scratch {
                nodes: &mut [inventory::Node::default(); 40],
                jobs: &mut [inventory::DirectoryJob::default(); 4],
                current_claims: &mut [EMPTY; 60],
                previous_claims: &mut [EMPTY; 60],
                root: &mut [0; WIDTH],
                leaf: &mut [0; WIDTH],
                index: &mut [0; WIDTH],
                new_leaf: &mut [0; WIDTH],
                new_index: &mut [0; WIDTH],
                transfer: &mut [0; WIDTH],
            },
            8,
        );
        let expected = if empty_tail {
            namespace_edit::Error::Layout
        } else {
            namespace_edit::Error::Index(inode_index::Error::Full)
        };
        assert_eq!(result, Err(Error::Namespace(expected)));
        assert_eq!(owner.requires_recovery(), empty_tail);
        assert_eq!((disk.writes, disk.flushes), (0, 0));
        assert_eq!(disk.sectors, original);
        assert_eq!(mount_wide_root(&mut disk, 8).checkpoint().generation, id(8));
    }
}

fn multipage_stream_write(
    owner: &mut Owner<'_>,
    descriptor: usize,
    bytes: &[u8],
    options: WriteOptions<'_>,
) -> Result<usize, Error<&'static str>> {
    owner.write_streaming_path(
        id(1),
        descriptor,
        bytes,
        multipage_lookup(&mut Lookup::new()),
        file_write::StreamScratch {
            nodes: &mut [inventory::Node::default(); 8],
            jobs: &mut [inventory::DirectoryJob::default(); 2],
            current_claims: &mut [EMPTY; 24],
            previous_claims: &mut [EMPTY; 24],
            root: &mut [0; WIDTH],
            leaf: &mut [0; WIDTH],
            index: &mut [0; WIDTH],
            inode: &mut [0; WIDTH],
            new_index: &mut [0; WIDTH],
            transfer: &mut [0; WIDTH],
            stage: &mut [0; WIDTH * 2],
        },
        options,
    )
}

#[test]
fn multipage_nested_streaming_replaces_one_index_page_and_reopens() {
    let mut disk = multipage_nested_disk();
    let original = disk.sectors;
    let checkpoint;
    {
        let mut owner = mount(&mut disk);
        owner.register(id(1), OWNER).unwrap();
        owner.register(id(2), GROUP).unwrap();
        assert_eq!(
            owner.open_path(
                id(2),
                NESTED_PATH,
                Access::ReadWrite,
                multipage_lookup(&mut Lookup::new())
            ),
            Err(Error::Lookup(volume_read::Error::Denied))
        );
        let writer = owner
            .open_path(
                id(1),
                NESTED_PATH,
                Access::ReadWrite,
                multipage_lookup(&mut Lookup::new()),
            )
            .unwrap();
        let peer = owner
            .open_path(
                id(1),
                NESTED_PATH,
                Access::ReadOnly,
                multipage_lookup(&mut Lookup::new()),
            )
            .unwrap();
        owner
            .seek(
                id(1),
                writer,
                Seek::Absolute(510),
                multipage_lookup(&mut Lookup::new()),
            )
            .unwrap();
        owner
            .seek(
                id(1),
                peer,
                Seek::Absolute(507),
                multipage_lookup(&mut Lookup::new()),
            )
            .unwrap();
        assert_eq!(
            multipage_stream_write(
                &mut owner,
                writer,
                b"nested",
                WriteOptions {
                    pinned: &[],
                    inventory_budget: 8,
                    transfer: NonZeroU32::MIN,
                }
            ),
            Ok(6)
        );
        checkpoint = owner.checkpoint();
        assert_eq!(checkpoint.generation, id(9));
        assert_eq!((owner.device.writes, owner.device.flushes), (6, 2));
        assert_eq!(owner.handle(id(1), writer).unwrap().2.cursor, 516);
        assert_eq!(owner.handle(id(1), peer).unwrap().2.cursor, 507);
        let root_sector = owner.device.sectors[checkpoint.root_lba as usize];
        let root = volume::Root::parse(owner.geometry, checkpoint.root_lba, &root_sector).unwrap();
        assert!(root.directory_extents().eq([extent(4, 5), extent(18, 19)]));
        let mut pages = root
            .index_extents()
            .flat_map(|extent| extent.start..extent.end);
        assert_eq!(pages.next(), Some(15));
        let replacement = pages.next().unwrap();
        assert!(!(15..18).contains(&replacement));
        assert_eq!(pages.next(), Some(17));
        assert_eq!(pages.next(), None);
        let index = inode_index::Index::parse(
            owner.geometry,
            replacement,
            &owner.device.sectors[replacement as usize],
        )
        .unwrap();
        assert_eq!(index.entries().count(), 1);
        assert_ne!(index.lookup(id(4)), Some(10));
        // Old checkpoint slot zero changed, but every reachable predecessor
        // directory, file, index page, and root remains byte-exact.
        for lba in (1..19).filter(|&lba| lba != 5) {
            assert_eq!(owner.device.sectors[lba], original[lba]);
        }
        owner.remove(id(1)).unwrap();
        owner.remove(id(2)).unwrap();
    }
    let reopened = crate::recover(&mut disk, &mut [0; WIDTH]).unwrap();
    assert_eq!(reopened.checkpoint, checkpoint);
    assert_eq!(reopened.other.unwrap().generation, id(8));
    let mut owner = mount(&mut disk);
    owner.register(id(1), OWNER).unwrap();
    let descriptor = owner
        .open_path(
            id(1),
            NESTED_PATH,
            Access::ReadOnly,
            multipage_lookup(&mut Lookup::new()),
        )
        .unwrap();
    let mut payload = [0x23; 601];
    assert_eq!(
        owner.read(
            id(1),
            descriptor,
            &mut payload,
            multipage_lookup(&mut Lookup::new()),
            ReadScratch {
                inode: &mut [0; WIDTH],
                sector: &mut [0; WIDTH],
                limit: NonZeroU32::MIN
            }
        ),
        Ok(600)
    );
    assert!(payload[..600].iter().enumerate().all(|(i, &actual)| actual
        == if (510..516).contains(&i) {
            b"nested"[i - 510]
        } else {
            (i as u8).wrapping_mul(17).wrapping_add(0x42)
        }));
    assert_eq!(payload[600], 0x23);
    let sibling = owner
        .open_path(
            id(1),
            "sibling",
            Access::ReadOnly,
            multipage_lookup(&mut Lookup::new()),
        )
        .unwrap();
    let mut guard = [0; 5];
    assert_eq!(
        owner.read(
            id(1),
            sibling,
            &mut guard,
            multipage_lookup(&mut Lookup::new()),
            ReadScratch {
                inode: &mut [0; WIDTH],
                sector: &mut [0; WIDTH],
                limit: NonZeroU32::MIN
            }
        ),
        Ok(5)
    );
    assert_eq!(&guard, b"guard");
}

#[test]
fn multipage_streaming_refuses_budget_full_and_uncertain_publication() {
    for (budget, pins, fail_flush) in [
        (2, &[][..], false),
        (8, &[extent(5, 6), extent(19, 40)][..], false),
        (8, &[][..], true),
    ] {
        let mut disk = multipage_nested_disk();
        let original = disk.sectors;
        disk.fail_flush = fail_flush;
        let mut owner = mount(&mut disk);
        owner.register(id(1), OWNER).unwrap();
        let descriptor = owner
            .open_path(
                id(1),
                NESTED_PATH,
                Access::ReadWrite,
                multipage_lookup(&mut Lookup::new()),
            )
            .unwrap();
        owner
            .seek(
                id(1),
                descriptor,
                Seek::Absolute(510),
                multipage_lookup(&mut Lookup::new()),
            )
            .unwrap();
        let initial = owner.checkpoint();
        let result = multipage_stream_write(
            &mut owner,
            descriptor,
            b"nested",
            WriteOptions {
                pinned: pins,
                inventory_budget: budget,
                transfer: NonZeroU32::MIN,
            },
        );
        if fail_flush {
            assert!(matches!(
                result,
                Err(Error::StreamWrite(file_write::StreamError::AfterStage {
                    error: file_write::Error::Publish(crate::commit::Error::Device {
                        phase: crate::commit::Phase::RootFlush,
                        ..
                    }),
                    ..
                }))
            ));
            assert!(owner.requires_recovery());
            assert_eq!(owner.device.flushes, 1);
            for lba in (0..19).filter(|&lba| lba != 5) {
                assert_eq!(owner.device.sectors[lba], original[lba]);
            }
        } else {
            let expected = if budget == 2 {
                Error::Write(file_write::Error::Inventory(inventory::Error::Budget))
            } else {
                Error::Write(file_write::Error::Full)
            };
            assert_eq!(result, Err(expected));
            assert_eq!((owner.device.writes, owner.device.flushes), (0, 0));
            assert_eq!(owner.device.sectors, original);
        }
        assert_eq!(owner.checkpoint(), initial);
        assert_eq!(owner.handle(id(1), descriptor).unwrap().2.cursor, 510);
        owner.remove(id(1)).unwrap();
        assert_eq!(
            crate::recover(&mut disk, &mut [0; WIDTH])
                .unwrap()
                .checkpoint,
            initial
        );
    }
}

#[test]
fn nested_streaming_file_publication_preserves_ancestors_sibling_and_retained_data() {
    let mut disk = nested_write_disk();
    let original = disk.sectors;
    {
        let mut owner = mount(&mut disk);
        owner.register(id(1), OWNER).unwrap();
        owner.register(id(2), GROUP).unwrap();
        assert_eq!(
            owner.open(
                id(1),
                NESTED_PATH,
                Access::ReadWrite,
                nested_lookup(&mut Lookup::new())
            ),
            Err(Error::InvalidPath)
        );
        assert_eq!(
            owner.open_path(
                id(2),
                NESTED_PATH,
                Access::ReadWrite,
                nested_lookup(&mut Lookup::new())
            ),
            Err(Error::Lookup(volume_read::Error::Denied))
        );
        assert_eq!(
            owner.open_path(
                id(1),
                "docs/../sibling",
                Access::ReadWrite,
                nested_lookup(&mut Lookup::new())
            ),
            Err(Error::InvalidPath)
        );
        assert_eq!(
            owner.open_path(
                id(1),
                NESTED_PATH,
                Access::ReadWrite,
                Lookup::new().scratch()
            ),
            Err(Error::Lookup(volume_read::Error::Budget))
        );
        assert_eq!((owner.device.writes, owner.device.flushes), (0, 0));
        let writer = owner
            .open_path(
                id(1),
                NESTED_PATH,
                Access::WriteOnly,
                nested_lookup(&mut Lookup::new()),
            )
            .unwrap();
        let reader = owner
            .open_path(
                id(1),
                NESTED_PATH,
                Access::ReadOnly,
                nested_lookup(&mut Lookup::new()),
            )
            .unwrap();
        assert_eq!(
            read_nested(&mut owner, id(1), writer, &mut [0; 1]),
            Err(Error::Access)
        );
        assert_eq!(
            nested_stream_write(&mut owner, id(1), reader, b"denied"),
            Err(Error::Access)
        );
        owner
            .seek(
                id(1),
                writer,
                Seek::Absolute(510),
                nested_lookup(&mut Lookup::new()),
            )
            .unwrap();
        owner
            .seek(
                id(1),
                reader,
                Seek::Absolute(507),
                nested_lookup(&mut Lookup::new()),
            )
            .unwrap();
        assert_eq!(nested_stream_write(&mut owner, id(1), writer, &[]), Ok(0));
        assert_eq!(owner.checkpoint().generation, id(8));
        assert_eq!(
            nested_stream_write(&mut owner, id(1), writer, b"nested"),
            Ok(6)
        );
        assert_eq!(owner.checkpoint().generation, id(9));
        assert_eq!((owner.device.writes, owner.device.flushes), (6, 2));
        assert_eq!(owner.handle(id(1), writer).unwrap().2.cursor, 516);
        assert_eq!(owner.handle(id(1), reader).unwrap().2.cursor, 507);
        assert_eq!(&owner.device.sectors[1..15], &original[1..15]);
        let mut actual = [0; 12];
        assert_eq!(read_nested(&mut owner, id(1), reader, &mut actual), Ok(12));
        assert_eq!(&actual[3..9], b"nested");
        assert!(
            (0..3)
                .chain(9..12)
                .all(|i| actual[i] == ((507 + i) as u8).wrapping_mul(17).wrapping_add(0x42))
        );
    }
    let recovered = crate::recover(&mut disk, &mut [0; WIDTH]).unwrap();
    assert_eq!(recovered.slot, 0);
    assert_eq!(recovered.checkpoint.generation, id(9));
    assert_eq!(recovered.other.unwrap().generation, id(8));
    let mut owner = mount(&mut disk);
    owner.register(id(1), OWNER).unwrap();
    let fd = owner
        .open_path(
            id(1),
            NESTED_PATH,
            Access::ReadOnly,
            nested_lookup(&mut Lookup::new()),
        )
        .unwrap();
    let mut bytes = [0x23; 601];
    assert_eq!(read_nested(&mut owner, id(1), fd, &mut bytes), Ok(600));
    assert!(bytes[..600].iter().enumerate().all(|(i, &actual)| {
        actual
            == if (510..516).contains(&i) {
                b"nested"[i - 510]
            } else {
                (i as u8).wrapping_mul(17).wrapping_add(0x42)
            }
    }));
    assert_eq!(bytes[600], 0x23);
    let sibling = owner
        .open(id(1), "sibling", Access::ReadOnly, Lookup::new().scratch())
        .unwrap();
    let mut sibling_bytes = [0; 5];
    assert_eq!(read(&mut owner, 1, sibling, &mut sibling_bytes), Ok(5));
    assert_eq!(&sibling_bytes, b"guard");
}

#[test]
fn nested_streaming_reauthorizes_current_path_and_poisoned_flush_keeps_cursor() {
    let mut disk = nested_write_disk();
    let geometry = disk.geometry();
    let mut owner = mount(&mut disk);
    owner.register(id(1), OWNER).unwrap();
    let descriptor = owner
        .open_path(
            id(1),
            NESTED_PATH,
            Access::ReadWrite,
            nested_lookup(&mut Lookup::new()),
        )
        .unwrap();
    // Simulate a changed traversal permission despite the exclusive-owner
    // contract. The current path must refuse before publication.
    volume::child::encode(
        geometry,
        8,
        volume::child::Metadata {
            directory: RootDirectory {
                inode: id(3),
                uid: OWNER.uid,
                gid: OWNER.gid,
                mode: 0o600,
            },
            parent: id(2),
        },
        &[extent(9, 10)],
        &mut owner.device.sectors[8],
    )
    .unwrap();
    let changed = owner.device.sectors;
    assert_eq!(
        nested_stream_write(&mut owner, id(1), descriptor, b"denied"),
        Err(Error::Lookup(volume_read::Error::Denied))
    );
    assert_eq!(owner.device.sectors, changed);
    assert_eq!((owner.device.writes, owner.device.flushes), (0, 0));
    assert_eq!(owner.handle(id(1), descriptor).unwrap().2.cursor, 0);

    let mut disk = nested_write_disk();
    disk.fail_flush = true;
    let mut owner = mount(&mut disk);
    owner.register(id(1), OWNER).unwrap();
    let descriptor = owner
        .open_path(
            id(1),
            NESTED_PATH,
            Access::ReadWrite,
            nested_lookup(&mut Lookup::new()),
        )
        .unwrap();
    owner
        .seek(
            id(1),
            descriptor,
            Seek::Absolute(5),
            nested_lookup(&mut Lookup::new()),
        )
        .unwrap();
    assert!(matches!(
        nested_stream_write(&mut owner, id(1), descriptor, b"test"),
        Err(Error::StreamWrite(
            file_write::StreamError::AfterStage { .. }
        ))
    ));
    assert!(owner.requires_recovery());
    assert_eq!(owner.handle(id(1), descriptor).unwrap().2.cursor, 5);
    assert_eq!(owner.checkpoint().generation, id(8));
    assert_eq!(
        nested_stream_write(&mut owner, id(1), descriptor, b"again"),
        Err(Error::RecoveryRequired)
    );
}

#[test]
fn nested_streaming_rejects_wrong_inode_read_only_or_stale_bound_grant() {
    for case in 0..3 {
        let mut disk = nested_write_disk();
        let grant = {
            let mut root = [0; WIDTH];
            let mut reader = Reader::open(&mut disk, VOLUME, &mut root).unwrap();
            let mut lookup = Lookup::new();
            let scratch = nested_lookup(&mut lookup);
            let (path, access) = match case {
                0 => ("sibling", Access::WriteOnly),
                1 => (NESTED_PATH, Access::ReadOnly),
                _ => (NESTED_PATH, Access::WriteOnly),
            };
            reader
                .open_path_access(path, OWNER, access, scratch.path, scratch.limits)
                .unwrap()
        };
        if case == 2 {
            // A CRC-correct metadata substitution after the grant is stale,
            // even though the root checkpoint and inode ID did not change.
            inode::encode(
                disk.geometry(),
                10,
                inode::Metadata {
                    inode: id(4),
                    len_bytes: 599,
                    uid: OWNER.uid,
                    gid: OWNER.gid,
                    mode: 0o660,
                },
                &[extent(11, 13)],
                &mut disk.sectors[10],
            )
            .unwrap();
        }
        let original = disk.sectors;
        let result = file_write::write_at_streaming_target(
            &mut disk,
            file_write::WriteTarget {
                request: file_write::StreamRequest {
                    volume: VOLUME,
                    generation: id(8),
                    credentials: OWNER,
                    name: NESTED_PATH,
                    inode: id(4),
                    offset: 0,
                    length: 1,
                },
                authorized: Some(&grant),
            },
            &mut SliceSource(b"X"),
            &[],
            file_write::StreamScratch {
                nodes: &mut [inventory::Node::default(); 4],
                jobs: &mut [inventory::DirectoryJob::default(); 2],
                current_claims: &mut [EMPTY; 16],
                previous_claims: &mut [EMPTY; 16],
                root: &mut [0; WIDTH],
                leaf: &mut [0; WIDTH],
                index: &mut [0; WIDTH],
                inode: &mut [0; WIDTH],
                new_index: &mut [0; WIDTH],
                transfer: &mut [0; WIDTH],
                stage: &mut [0; WIDTH * 2],
            },
            8,
            NonZeroU32::MIN,
        );
        assert_eq!(
            result,
            Err(file_write::StreamError::File(file_write::Error::Stale))
        );
        assert_eq!((disk.writes, disk.flushes), (0, 0));
        assert_eq!(disk.sectors, original);
    }
}

fn create_nested<D: WritableBlockDevice>(
    owner: &mut WritableMount<'_, D, 3, 2>,
    process: NonZeroU64,
    parent: &str,
    name: &str,
    mode: u16,
    pins: &[Extent],
) -> Result<namespace_edit::Outcome, Error<D::Error>> {
    owner.create_file_in(
        process,
        NestedCreation { parent, name, mode },
        pins,
        nested_tree_lookup(&mut Lookup::new()),
        namespace_edit::Scratch {
            nodes: &mut [inventory::Node::default(); 8],
            jobs: &mut [inventory::DirectoryJob::default(); 4],
            current_claims: &mut [EMPTY; 24],
            previous_claims: &mut [EMPTY; 24],
            root: &mut [0; WIDTH],
            leaf: &mut [0; WIDTH],
            index: &mut [0; WIDTH],
            new_leaf: &mut [0; WIDTH],
            new_index: &mut [0; WIDTH],
            transfer: &mut [0; WIDTH],
        },
        8,
    )
}

#[test]
fn nested_create_relocates_only_parent_descriptor_index_and_root() {
    let mut disk = nested_write_disk();
    let original = disk.sectors;
    let geometry = disk.geometry();
    {
        let mut owner = mount(&mut disk);
        owner.register(id(1), OWNER).unwrap();
        let report = owner
            .open_path(
                id(1),
                NESTED_PATH,
                Access::ReadOnly,
                nested_lookup(&mut Lookup::new()),
            )
            .unwrap();
        owner
            .seek(
                id(1),
                report,
                Seek::Absolute(75),
                nested_lookup(&mut Lookup::new()),
            )
            .unwrap();
        assert!(
            matches!(create_nested(&mut owner, id(1), "docs/notes", "fresh", 0o640, &[]),
            Ok(namespace_edit::Outcome::Committed(commit)) if commit.slot == 0 && commit.checkpoint.generation == id(9) && commit.checkpoint.root_lba == 19)
        );
        assert_eq!((owner.device.writes, owner.device.flushes), (6, 2));
        assert_eq!(&owner.device.sectors[1..15], &original[1..15]);
        assert_eq!(owner.handle(id(1), report).unwrap().2.cursor, 75);
        let root = volume::Root::parse(geometry, 19, &owner.device.sectors[19]).unwrap();
        assert_eq!(root.directory_extents().next(), Some(extent(4, 5)));
        assert_eq!(root.index_extents().next(), Some(extent(18, 19)));
        let index = inode_index::Index::parse(geometry, 18, &owner.device.sectors[18]).unwrap();
        for (identity, location) in [
            (id(2), 6),
            (id(3), 16),
            (id(4), 10),
            (id(5), 13),
            (native_id(9), 17),
        ] {
            assert_eq!(index.lookup(identity), Some(location));
        }
        let child = volume::child::Child::parse(geometry, 16, &owner.device.sectors[16]).unwrap();
        assert_eq!(child.metadata.parent, id(2));
        assert_eq!(
            child.metadata.directory,
            RootDirectory {
                inode: id(3),
                uid: OWNER.uid,
                gid: OWNER.gid,
                mode: 0o700
            }
        );
        assert_eq!(child.leaf_extents().next(), Some(extent(15, 16)));
        let leaf = directory::Directory::parse(&owner.device.sectors[15]).unwrap();
        assert_eq!(leaf.lookup("fresh").unwrap().inode, native_id(9));
        assert_eq!(leaf.lookup("report").unwrap().inode, id(4));
        let created = inode::Inode::parse(geometry, 17, &owner.device.sectors[17]).unwrap();
        assert_eq!(
            created.metadata(),
            inode::Metadata {
                inode: native_id(9),
                len_bytes: 0,
                uid: OWNER.uid,
                gid: OWNER.gid,
                mode: 0o640
            }
        );
        assert_eq!(created.extents().len(), 0);
        let fresh = owner
            .open_path(
                id(1),
                "docs/notes/fresh",
                Access::ReadWrite,
                nested_lookup(&mut Lookup::new()),
            )
            .unwrap();
        let mut eof = [0x23];
        assert_eq!(read_nested(&mut owner, id(1), fresh, &mut eof), Ok(0));
        assert_eq!(eof, [0x23]);
        let mut existing = [0; 1];
        assert_eq!(read_nested(&mut owner, id(1), report, &mut existing), Ok(1));
        assert_eq!(existing[0], (75_u8).wrapping_mul(17).wrapping_add(0x42));
    }
    let recovered = crate::recover(&mut disk, &mut [0; WIDTH]).unwrap();
    assert_eq!(recovered.checkpoint.root_lba, 19);
    assert_eq!(recovered.other.unwrap().root_lba, 3);
    let mut owner = mount(&mut disk);
    owner.register(id(1), OWNER).unwrap();
    let fresh = owner
        .open_path(
            id(1),
            "docs/notes/fresh",
            Access::ReadOnly,
            nested_lookup(&mut Lookup::new()),
        )
        .unwrap();
    assert_eq!(owner.handle(id(1), fresh).unwrap().2.inode, native_id(9));
    let mut eof = [0x23];
    assert_eq!(read_nested(&mut owner, id(1), fresh, &mut eof), Ok(0));
    assert_eq!(eof, [0x23]);
    let sibling = owner
        .open(id(1), "sibling", Access::ReadOnly, Lookup::new().scratch())
        .unwrap();
    let mut guard = [0; 5];
    assert_eq!(read(&mut owner, 1, sibling, &mut guard), Ok(5));
    assert_eq!(&guard, b"guard");
}

fn admit_nested(
    disk: &mut Disk,
    nodes: usize,
    jobs: usize,
    claims: usize,
    budget: u32,
) -> Result<Owner<'_>, Error<&'static str>> {
    WritableMount::mount(
        disk,
        VOLUME,
        &mut [0; WIDTH],
        inventory::Scratch {
            nodes: &mut [inventory::Node::default(); 8][..nodes],
            jobs: &mut [inventory::DirectoryJob::default(); 4][..jobs],
            claims: &mut [EMPTY; 24][..claims],
            root: &mut [0; WIDTH],
            leaf: &mut [0; WIDTH],
            inode: &mut [0; WIDTH],
        },
        budget,
    )
}

#[test]
fn nested_create_reserves_first_leaf_and_inventory_for_same_size_reopen() {
    // The existing report and empty folder need two nodes, one directory
    // job, seven claims (including the peer root), and two traversal pages.
    // Only mkdir needs an additional directory job for the new empty child.
    for (directory, mirrored, nodes, jobs, claims, budget, fits) in [
        (false, false, 3, 1, 9, 2, false),
        (false, false, 2, 1, 9, 3, false),
        (false, false, 3, 1, 8, 3, false),
        (true, false, 3, 1, 9, 3, false),
        (false, true, 3, 1, 8, 3, false),
        (false, true, 3, 1, 9, 3, true),
        (false, false, 3, 1, 9, 3, true),
        (true, false, 3, 2, 9, 3, true),
    ] {
        let mut disk = disk(0o640);
        let mut owner = mount(&mut disk);
        owner.register(id(1), OWNER).unwrap();
        create_name(
            &mut owner,
            1,
            "folder",
            Creation::Directory { mode: 0o750 },
            &[],
        )
        .unwrap();
        // Equal valid slots initially claim only one root sector. The
        // selected replacement will have a distinct retained peer again.
        if mirrored {
            disk.sectors[1] = disk.sectors[0];
        }
        let original = disk.sectors;
        let counts = (disk.writes, disk.flushes);
        let mut owner = admit_nested(&mut disk, nodes, jobs, claims, budget).unwrap();
        let prior = owner.checkpoint();
        assert_eq!(prior.generation, id(9));
        owner.register(id(1), OWNER).unwrap();
        let mut lookup = Lookup::new();
        let path = nested_tree_lookup(&mut lookup);
        let scratch = namespace_edit::Scratch {
            nodes: &mut [inventory::Node::default(); 3][..nodes],
            jobs: &mut [inventory::DirectoryJob::default(); 2][..jobs],
            current_claims: &mut [EMPTY; 9][..claims],
            previous_claims: &mut [EMPTY; 6],
            root: &mut [0; WIDTH],
            leaf: &mut [0; WIDTH],
            index: &mut [0; WIDTH],
            new_leaf: &mut [0; WIDTH],
            new_index: &mut [0; WIDTH],
            transfer: &mut [0; WIDTH],
        };
        let request = NestedCreation {
            parent: "folder",
            name: "empty",
            mode: 0o700,
        };
        let result = if directory {
            owner.create_dir_in(id(1), request, &[], path, scratch, budget)
        } else {
            owner.create_file_in(id(1), request, &[], path, scratch, budget)
        };
        let selected = owner.checkpoint();
        assert_eq!(owner.requires_recovery(), !fits);
        let reopened =
            admit_nested(&mut disk, nodes, jobs, claims, budget).map(|owner| owner.checkpoint());
        if fits {
            result.unwrap();
            assert_eq!(selected.generation, id(10));
            assert_eq!((disk.writes, disk.flushes), (counts.0 + 6, counts.1 + 2));
        } else {
            assert_eq!(
                result,
                Err(Error::Namespace(namespace_edit::Error::Inventory(
                    inventory::Error::Budget
                ))),
                "directory={directory}, mirrored={mirrored}, nodes={nodes}, jobs={jobs}, claims={claims}, budget={budget}, reopen={reopened:?}"
            );
            assert_eq!(selected, prior);
            assert_eq!((disk.writes, disk.flushes), counts);
            assert_eq!(disk.sectors, original);
        }
        assert_eq!(reopened, Ok(selected));
    }
}

#[test]
fn nested_create_reserves_actual_index_extent_splits_but_no_extra_traversal_pages() {
    // The nonempty parent already has a leaf. Its logical index page is
    // selected by the first imported key above native_id(9), even before
    // an empty trailing page. Relocating the end adds one claim; moving the
    // middle leaves two runs and adds two. The original tree has 13 claims.
    for (selected, exact) in [(17, 15), (16, 16)] {
        for claims in [exact - 1, exact] {
            let mut disk = same_index_nested_disk(native_id(100));
            if selected == 16 {
                let geometry = disk.geometry();
                let last = disk.sectors[17];
                let entries = inode_index::Index::parse(geometry, 17, &last).unwrap();
                inode_index::encode_entries(geometry, 16, entries.entries(), &mut disk.sectors[16])
                    .unwrap();
                inode_index::encode(geometry, 17, &[], &mut disk.sectors[17]).unwrap();
            }
            let original = disk.sectors;
            let mut owner = admit_nested(&mut disk, 8, 4, claims, 7).unwrap();
            let prior = owner.checkpoint();
            owner.register(id(1), OWNER).unwrap();
            let result = multipage_child_edit(
                &mut owner,
                "fresh",
                Change::Create { mode: 0o600 },
                7,
                claims,
            );
            let point = owner.checkpoint();
            if claims == exact {
                result.unwrap();
                assert_eq!(point.generation, id(9));
                let descriptor = volume::Root::parse(
                    disk.geometry(),
                    point.root_lba,
                    &disk.sectors[point.root_lba as usize],
                )
                .unwrap();
                assert_eq!(descriptor.index_extents().len(), exact - 13);
                assert_eq!((disk.writes, disk.flushes), (6, 2));
            } else {
                assert_eq!(
                    result,
                    Err(Error::Namespace(namespace_edit::Error::Inventory(
                        inventory::Error::Budget
                    )))
                );
                assert_eq!(point, prior);
                assert_eq!((disk.writes, disk.flushes), (0, 0));
                assert_eq!(disk.sectors, original);
            }
            assert_eq!(
                admit_nested(&mut disk, 8, 4, claims, 7)
                    .unwrap()
                    .checkpoint(),
                point
            );
        }
    }
}

#[test]
fn nested_create_adds_first_leaf_to_an_empty_child() {
    let mut disk = disk(0o640);
    {
        let mut owner = mount(&mut disk);
        owner.register(id(1), OWNER).unwrap();
        create_name(
            &mut owner,
            1,
            "folder",
            Creation::Directory { mode: 0o750 },
            &[],
        )
        .unwrap();
        assert_eq!(owner.checkpoint().generation, id(9));
        let owner_inode = named_inode(owner.device, owner.checkpoint(), "folder");
        let writes_before = owner.device.writes;
        assert!(
            matches!(create_nested(&mut owner, id(1), "folder", "empty", 0o600, &[]),
            Ok(namespace_edit::Outcome::Committed(commit)) if commit.checkpoint.generation == id(10))
        );
        assert_eq!(owner.device.writes - writes_before, 6);
        assert_eq!(
            named_inode(owner.device, owner.checkpoint(), "folder"),
            owner_inode
        );
        assert_eq!(
            remove_name(&mut owner, 1, "folder", Removal::Rmdir, &[]),
            Err(Error::Namespace(namespace_edit::Error::NotEmpty))
        );
    }
    let mut owner = mount(&mut disk);
    owner.register(id(1), OWNER).unwrap();
    let descriptor = owner
        .open_path(
            id(1),
            "folder/empty",
            Access::ReadOnly,
            nested_lookup(&mut Lookup::new()),
        )
        .unwrap();
    assert_eq!(
        owner.handle(id(1), descriptor).unwrap().2.inode,
        native_id(10)
    );
    assert_eq!(
        read_nested(&mut owner, id(1), descriptor, &mut [0; 1]),
        Ok(0)
    );
}

#[test]
fn nested_create_refusals_leave_bytes_and_mount_retryable() {
    let mut disk = nested_write_disk();
    let original = disk.sectors;
    let mut owner = mount(&mut disk);
    owner.register(id(1), OWNER).unwrap();
    owner.register(id(2), GROUP).unwrap();
    assert_eq!(
        create_nested(&mut owner, id(2), "docs/notes", "fresh", 0o640, &[]),
        Err(Error::Lookup(volume_read::Error::Denied))
    );
    assert_eq!(
        create_nested(&mut owner, id(2), "docs", "fresh", 0o640, &[]),
        Err(Error::Lookup(volume_read::Error::Denied))
    );
    assert_eq!(
        create_nested(&mut owner, id(1), "docs/notes", "report", 0o640, &[]),
        Err(Error::Namespace(namespace_edit::Error::Exists))
    );
    assert_eq!(
        create_nested(&mut owner, id(1), "docs/notes", "fresh", 0o4640, &[]),
        Err(Error::Namespace(namespace_edit::Error::Inode(
            inode::Error::Mode
        )))
    );
    assert_eq!(
        create_nested(&mut owner, id(1), "docs/../notes", "fresh", 0o640, &[]),
        Err(Error::InvalidPath)
    );
    assert_eq!(
        create_nested(&mut owner, id(1), "sibling", "fresh", 0o640, &[]),
        Err(Error::Lookup(volume_read::Error::NotDirectory))
    );
    assert_eq!(
        create_nested(
            &mut owner,
            id(1),
            "docs/notes",
            "fresh",
            0o640,
            &[extent(15, 40)]
        ),
        Err(Error::Namespace(namespace_edit::Error::Full))
    );
    assert_eq!((owner.device.writes, owner.device.flushes), (0, 0));
    assert_eq!(owner.device.sectors, original);
    assert!(!owner.requires_recovery());
    assert!(create_nested(&mut owner, id(1), "docs/notes", "fresh", 0o640, &[]).is_ok());
}

#[test]
fn nested_create_conflicting_imported_identity_or_uncertain_flush_refuses() {
    let mut disk = nested_write_disk();
    let geometry = disk.geometry();
    let collision = native_id(9);
    directory::encode(
        id(1),
        &[
            Entry {
                inode: id(2),
                kind: Kind::Directory,
                name: "docs",
            },
            Entry {
                inode: collision,
                kind: Kind::File,
                name: "sibling",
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
                inode: id(2),
                metadata_lba: 6,
            },
            inode_index::Entry {
                inode: id(3),
                metadata_lba: 8,
            },
            inode_index::Entry {
                inode: id(4),
                metadata_lba: 10,
            },
            inode_index::Entry {
                inode: collision,
                metadata_lba: 13,
            },
        ],
        &mut disk.sectors[5],
    )
    .unwrap();
    inode::encode(
        geometry,
        13,
        inode::Metadata {
            inode: collision,
            len_bytes: 5,
            uid: OWNER.uid,
            gid: OWNER.gid,
            mode: 0o640,
        },
        &[extent(14, 15)],
        &mut disk.sectors[13],
    )
    .unwrap();
    let original = disk.sectors;
    let mut owner = mount(&mut disk);
    owner.register(id(1), OWNER).unwrap();
    assert_eq!(
        create_nested(&mut owner, id(1), "docs/notes", "fresh", 0o640, &[]),
        Err(Error::Namespace(namespace_edit::Error::InodeInUse(
            collision
        )))
    );
    assert_eq!(owner.device.sectors, original);
    assert_eq!((owner.device.writes, owner.device.flushes), (0, 0));
    assert!(!owner.requires_recovery());

    let mut disk = nested_write_disk();
    let original = disk.sectors;
    disk.fail_flush = true;
    {
        let mut owner = mount(&mut disk);
        owner.register(id(1), OWNER).unwrap();
        assert!(matches!(
            create_nested(&mut owner, id(1), "docs/notes", "fresh", 0o640, &[]),
            Err(Error::Namespace(namespace_edit::Error::Publish(
                crate::commit::Error::Device {
                    phase: crate::commit::Phase::RootFlush,
                    ..
                }
            )))
        ));
        assert!(owner.requires_recovery());
        assert_eq!(owner.checkpoint().generation, id(8));
        assert_eq!((owner.device.writes, owner.device.flushes), (5, 1));
        assert_eq!(&owner.device.sectors[..15], &original[..15]);
        assert_eq!(
            create_nested(&mut owner, id(1), "docs/notes", "fresh", 0o640, &[]),
            Err(Error::RecoveryRequired)
        );
    }
    disk.fail_flush = false;
    let mut owner = mount(&mut disk);
    owner.register(id(1), OWNER).unwrap();
    assert_eq!(
        owner.open_path(
            id(1),
            "docs/notes/fresh",
            Access::ReadOnly,
            nested_lookup(&mut Lookup::new())
        ),
        Err(Error::Lookup(volume_read::Error::Missing))
    );
    assert!(create_nested(&mut owner, id(1), "docs/notes", "fresh", 0o640, &[]).is_ok());
}

#[test]
fn nested_create_rejects_stale_parent_grant_and_live_path() {
    let mut disk = nested_write_disk();
    let grant = {
        let mut root = [0; WIDTH];
        let mut reader = Reader::open(&mut disk, VOLUME, &mut root).unwrap();
        let mut lookup = Lookup::new();
        let scratch = nested_lookup(&mut lookup);
        let checkpoint = reader.checkpoint();
        let grant = reader
            .open_parent_for_edit("docs/notes", OWNER, scratch.path, scratch.limits)
            .unwrap();
        (checkpoint, grant)
    };
    volume::child::encode(
        disk.geometry(),
        8,
        volume::child::Metadata {
            directory: RootDirectory {
                inode: id(3),
                uid: OWNER.uid,
                gid: OWNER.gid,
                mode: 0o750,
            },
            parent: id(2),
        },
        &[extent(9, 10)],
        &mut disk.sectors[8],
    )
    .unwrap();
    let unchanged = disk.sectors;
    assert_eq!(
        namespace_edit::nested::edit_child(
            &mut disk,
            namespace_edit::nested::NestedEdit {
                checkpoint: grant.0,
                credentials: OWNER,
                parent: &grant.1,
                name: "fresh",
                change: namespace_edit::nested::NestedChange::Create { mode: 0o640 },
            },
            &[],
            namespace_edit::Scratch {
                nodes: &mut [inventory::Node::default(); 8],
                jobs: &mut [inventory::DirectoryJob::default(); 2],
                current_claims: &mut [EMPTY; 24],
                previous_claims: &mut [EMPTY; 24],
                root: &mut [0; WIDTH],
                leaf: &mut [0; WIDTH],
                index: &mut [0; WIDTH],
                new_leaf: &mut [0; WIDTH],
                new_index: &mut [0; WIDTH],
                transfer: &mut [0; WIDTH],
            },
            8,
            |_| Ok(()),
        ),
        Err(namespace_edit::Error::Stale)
    );
    assert_eq!((disk.writes, disk.flushes), (0, 0));
    assert_eq!(disk.sectors, unchanged);

    let mut disk = nested_write_disk();
    let original = disk.sectors;
    let mut owner = mount(&mut disk);
    owner.register(id(1), OWNER).unwrap();
    let descriptor = owner
        .open(id(1), "sibling", Access::ReadOnly, Lookup::new().scratch())
        .unwrap();
    // Construct an inconsistent live handle in test-only state. This should
    // never arise from a successful open, but blocks creation before I/O.
    let live = owner.processes[0].as_mut().unwrap().handles[descriptor]
        .as_mut()
        .unwrap();
    let name = b"docs/notes/fresh";
    live.name.fill(0);
    live.name[..name.len()].copy_from_slice(name);
    live.name_len = name.len() as u8;
    assert_eq!(
        create_nested(&mut owner, id(1), "docs/notes", "fresh", 0o640, &[]),
        Err(Error::Namespace(namespace_edit::Error::Stale))
    );
    assert!(owner.requires_recovery());
    assert_eq!((owner.device.writes, owner.device.flushes), (0, 0));
    assert_eq!(owner.device.sectors, original);
}

struct ShortDisk(Disk);
impl BlockDevice for ShortDisk {
    type Error = &'static str;
    fn geometry(&self) -> Geometry {
        self.0.geometry()
    }
    fn read_blocks(&mut self, lbas: Range<u64>, bytes: &mut [u8]) -> Result<usize, Self::Error> {
        self.0.read_blocks(lbas, bytes)
    }
}
impl WritableBlockDevice for ShortDisk {
    fn write_block(&mut self, lba: u64, bytes: &[u8]) -> Result<usize, Self::Error> {
        self.0.write_block(lba, bytes)?;
        Ok(bytes.len() - 1)
    }
    fn flush(&mut self) -> Result<(), Self::Error> {
        self.0.flush()
    }
}

#[test]
fn nested_create_short_stage_requires_recovery_without_checkpoint_write() {
    let mut disk = ShortDisk(nested_write_disk());
    let original = disk.0.sectors;
    let mut owner = mount(&mut disk);
    owner.register(id(1), OWNER).unwrap();
    let result = create_nested(&mut owner, id(1), "docs/notes", "fresh", 0o640, &[]);
    assert_eq!(
        result,
        Err(Error::Namespace(
            namespace_edit::Error::UncertainShortWrite {
                lba: 17,
                actual: 511
            }
        ))
    );
    assert!(owner.requires_recovery());
    assert_eq!(owner.checkpoint().generation, id(8));
    assert_eq!((owner.device.0.writes, owner.device.0.flushes), (1, 0));
    assert_eq!(&owner.device.0.sectors[..15], &original[..15]);
    assert_eq!(
        create_nested(&mut owner, id(1), "docs/notes", "fresh", 0o640, &[]),
        Err(Error::RecoveryRequired)
    );
}

fn remove_nested<D: WritableBlockDevice>(
    owner: &mut WritableMount<'_, D, 3, 2>,
    process: NonZeroU64,
    parent: &str,
    name: &str,
    pins: &[Extent],
) -> Result<namespace_edit::Outcome, Error<D::Error>> {
    owner.remove_file_in(
        process,
        NestedRemoval { parent, name },
        pins,
        nested_tree_lookup(&mut Lookup::new()),
        namespace_edit::Scratch {
            nodes: &mut [inventory::Node::default(); 8],
            jobs: &mut [inventory::DirectoryJob::default(); 4],
            current_claims: &mut [EMPTY; 24],
            previous_claims: &mut [EMPTY; 24],
            root: &mut [0; WIDTH],
            leaf: &mut [0; WIDTH],
            index: &mut [0; WIDTH],
            new_leaf: &mut [0; WIDTH],
            new_index: &mut [0; WIDTH],
            transfer: &mut [0; WIDTH],
        },
        8,
    )
}

#[test]
fn nested_unlink_retains_other_entry_and_refuses_every_live_handle() {
    let mut disk = nested_write_disk();
    let geometry = disk.geometry();
    {
        let mut owner = mount(&mut disk);
        owner.register(id(1), OWNER).unwrap();
        owner.register(id(2), OWNER).unwrap();
        owner.register(id(3), GROUP).unwrap();
        create_nested(&mut owner, id(1), "docs/notes", "fresh", 0o640, &[]).unwrap();
        let prior = owner.device.sectors;
        let counts = (owner.device.writes, owner.device.flushes);
        let first = owner
            .open_path(
                id(1),
                NESTED_PATH,
                Access::ReadOnly,
                nested_lookup(&mut Lookup::new()),
            )
            .unwrap();
        let second = owner
            .open_path(
                id(2),
                NESTED_PATH,
                Access::WriteOnly,
                nested_lookup(&mut Lookup::new()),
            )
            .unwrap();
        let fresh = owner
            .open_path(
                id(1),
                "docs/notes/fresh",
                Access::ReadWrite,
                nested_lookup(&mut Lookup::new()),
            )
            .unwrap();
        assert_eq!(
            remove_nested(&mut owner, id(3), "docs/notes", "report", &[]),
            Err(Error::Lookup(volume_read::Error::Denied))
        );
        assert_eq!(
            remove_nested(&mut owner, id(1), "docs/notes", "report", &[]),
            Err(Error::Namespace(namespace_edit::Error::Busy))
        );
        owner.close(id(1), first).unwrap();
        assert_eq!(
            remove_nested(&mut owner, id(1), "docs/notes", "report", &[]),
            Err(Error::Namespace(namespace_edit::Error::Busy))
        );
        assert_eq!((owner.device.writes, owner.device.flushes), counts);
        assert_eq!(owner.device.sectors, prior);
        owner.close(id(2), second).unwrap();
        assert!(
            matches!(remove_nested(&mut owner, id(1), "docs/notes", "report", &[]),
            Ok(namespace_edit::Outcome::Committed(commit)) if commit.slot == 1 && commit.checkpoint.generation == id(10) && commit.checkpoint.root_lba == 23)
        );
        assert_eq!(
            (
                owner.device.writes - counts.0,
                owner.device.flushes - counts.1
            ),
            (5, 2)
        );
        assert_eq!(&owner.device.sectors[2..20], &prior[2..20]);
        assert_eq!(owner.device.sectors[0], prior[0]);
        let root = volume::Root::parse(geometry, 23, &owner.device.sectors[23]).unwrap();
        assert_eq!(root.directory_extents().next(), Some(extent(4, 5)));
        assert_eq!(root.index_extents().next(), Some(extent(22, 23)));
        let index = inode_index::Index::parse(geometry, 22, &owner.device.sectors[22]).unwrap();
        assert_eq!(index.lookup(id(3)), Some(21));
        assert_eq!(index.lookup(id(4)), None);
        assert_eq!(index.lookup(native_id(9)), Some(17));
        assert_eq!(index.lookup(id(5)), Some(13));
        let parent = volume::child::Child::parse(geometry, 21, &owner.device.sectors[21]).unwrap();
        assert_eq!(parent.metadata.parent, id(2));
        assert_eq!(parent.metadata.directory.inode, id(3));
        assert_eq!(parent.leaf_extents().next(), Some(extent(20, 21)));
        let leaf = directory::Directory::parse(&owner.device.sectors[20]).unwrap();
        assert_eq!(leaf.entries().count(), 1);
        assert_eq!(leaf.lookup("fresh").unwrap().inode, native_id(9));
        let mut eof = [0x23];
        assert_eq!(read_nested(&mut owner, id(1), fresh, &mut eof), Ok(0));
        assert_eq!(eof, [0x23]);
        owner.close(id(1), fresh).unwrap();
    }
    let recovered = crate::recover(&mut disk, &mut [0; WIDTH]).unwrap();
    assert_eq!(recovered.checkpoint.generation, id(10));
    assert_eq!(recovered.other.unwrap().generation, id(9));
    let mut owner = mount(&mut disk);
    owner.register(id(1), OWNER).unwrap();
    assert_eq!(
        owner.open_path(
            id(1),
            NESTED_PATH,
            Access::ReadOnly,
            nested_lookup(&mut Lookup::new())
        ),
        Err(Error::Lookup(volume_read::Error::Missing))
    );
    let fresh = owner
        .open_path(
            id(1),
            "docs/notes/fresh",
            Access::ReadOnly,
            nested_lookup(&mut Lookup::new()),
        )
        .unwrap();
    assert_eq!(read_nested(&mut owner, id(1), fresh, &mut [0; 1]), Ok(0));
}

#[test]
fn nested_unlink_last_entry_keeps_zero_leaf_parent_without_file_permission() {
    let mut disk = nested_write_disk();
    let geometry = disk.geometry();
    // Parent ownership grants unlink even when regular file data is denied.
    inode::encode(
        geometry,
        10,
        inode::Metadata {
            inode: id(4),
            len_bytes: 600,
            uid: OWNER.uid,
            gid: OWNER.gid,
            mode: 0,
        },
        &[extent(11, 13)],
        &mut disk.sectors[10],
    )
    .unwrap();
    let original = disk.sectors;
    {
        let mut owner = mount(&mut disk);
        owner.register(id(1), OWNER).unwrap();
        assert_eq!(
            owner.open_path(
                id(1),
                NESTED_PATH,
                Access::ReadOnly,
                nested_lookup(&mut Lookup::new())
            ),
            Err(Error::Lookup(volume_read::Error::Denied))
        );
        assert!(
            matches!(remove_nested(&mut owner, id(1), "docs/notes", "report", &[]),
            Ok(namespace_edit::Outcome::Committed(commit)) if commit.slot == 0 && commit.checkpoint.generation == id(9) && commit.checkpoint.root_lba == 17)
        );
        assert_eq!((owner.device.writes, owner.device.flushes), (4, 2));
        assert_eq!(&owner.device.sectors[1..15], &original[1..15]);
        let root = volume::Root::parse(geometry, 17, &owner.device.sectors[17]).unwrap();
        assert_eq!(root.directory_extents().next(), Some(extent(4, 5)));
        assert_eq!(root.index_extents().next(), Some(extent(16, 17)));
        let index = inode_index::Index::parse(geometry, 16, &owner.device.sectors[16]).unwrap();
        assert_eq!(index.lookup(id(2)), Some(6));
        assert_eq!(index.lookup(id(3)), Some(15));
        assert_eq!(index.lookup(id(4)), None);
        assert_eq!(index.lookup(id(5)), Some(13));
        let parent = volume::child::Child::parse(geometry, 15, &owner.device.sectors[15]).unwrap();
        assert_eq!(
            parent.metadata.directory,
            RootDirectory {
                inode: id(3),
                uid: OWNER.uid,
                gid: OWNER.gid,
                mode: 0o700
            }
        );
        assert_eq!(parent.metadata.parent, id(2));
        assert_eq!(parent.leaf_extents().len(), 0);
    }
    let recovered = crate::recover(&mut disk, &mut [0; WIDTH]).unwrap();
    assert_eq!(recovered.checkpoint.root_lba, 17);
    assert_eq!(recovered.other.unwrap().root_lba, 3);
    let mut owner = mount(&mut disk);
    owner.register(id(1), OWNER).unwrap();
    assert_eq!(
        owner.open_path(
            id(1),
            NESTED_PATH,
            Access::ReadOnly,
            nested_lookup(&mut Lookup::new())
        ),
        Err(Error::Lookup(volume_read::Error::Missing))
    );
    assert_eq!(
        owner.open_path(
            id(1),
            "docs/notes",
            Access::ReadOnly,
            nested_lookup(&mut Lookup::new())
        ),
        Err(Error::Lookup(volume_read::Error::NotFile))
    );
    let sibling = owner
        .open(id(1), "sibling", Access::ReadOnly, Lookup::new().scratch())
        .unwrap();
    let mut bytes = [0; 5];
    assert_eq!(read(&mut owner, 1, sibling, &mut bytes), Ok(5));
    assert_eq!(&bytes, b"guard");
    // A fresh create proves the zero-leaf descriptor remains a live directory.
    assert!(create_nested(&mut owner, id(1), "docs/notes", "new", 0o640, &[]).is_ok());
    let new = owner
        .open_path(
            id(1),
            "docs/notes/new",
            Access::ReadOnly,
            nested_lookup(&mut Lookup::new()),
        )
        .unwrap();
    assert_eq!(owner.handle(id(1), new).unwrap().2.inode, native_id(10));
}

#[test]
fn nested_unlink_type_missing_path_and_space_refusals_do_not_write() {
    let mut disk = nested_write_disk();
    let original = disk.sectors;
    let mut owner = mount(&mut disk);
    owner.register(id(1), OWNER).unwrap();
    owner.register(id(2), GROUP).unwrap();
    assert_eq!(
        remove_nested(&mut owner, id(2), "docs/notes", "nonexistent", &[]),
        Err(Error::Lookup(volume_read::Error::Denied))
    );
    assert_eq!(
        remove_nested(&mut owner, id(2), "docs", "notes", &[]),
        Err(Error::Lookup(volume_read::Error::Denied))
    );
    assert_eq!(
        remove_nested(&mut owner, id(1), "docs", "notes", &[]),
        Err(Error::Namespace(namespace_edit::Error::NotFile))
    );
    assert_eq!(
        remove_nested(&mut owner, id(1), "docs/notes", "nonexistent", &[]),
        Err(Error::Namespace(namespace_edit::Error::Missing))
    );
    assert_eq!(
        remove_nested(&mut owner, id(1), "docs/../notes", "report", &[]),
        Err(Error::InvalidPath)
    );
    assert_eq!(
        remove_nested(&mut owner, id(1), "docs/notes", "report", &[extent(15, 40)]),
        Err(Error::Namespace(namespace_edit::Error::Full))
    );
    assert_eq!(owner.device.sectors, original);
    assert_eq!((owner.device.writes, owner.device.flushes), (0, 0));
    assert!(!owner.requires_recovery());
    assert!(remove_nested(&mut owner, id(1), "docs/notes", "report", &[]).is_ok());
}

#[test]
fn nested_unlink_stale_live_path_and_uncertain_flush_poison() {
    let mut disk = nested_write_disk();
    let original = disk.sectors;
    let mut owner = mount(&mut disk);
    owner.register(id(1), OWNER).unwrap();
    let fd = owner
        .open_path(
            id(1),
            NESTED_PATH,
            Access::ReadOnly,
            nested_lookup(&mut Lookup::new()),
        )
        .unwrap();
    let live = owner.processes[0].as_mut().unwrap().handles[fd]
        .as_mut()
        .unwrap();
    live.inode = id(5);
    assert_eq!(
        remove_nested(&mut owner, id(1), "docs/notes", "report", &[]),
        Err(Error::Namespace(namespace_edit::Error::Stale))
    );
    assert!(owner.requires_recovery());
    assert_eq!((owner.device.writes, owner.device.flushes), (0, 0));
    assert_eq!(owner.device.sectors, original);
    let mut disk = nested_write_disk();
    let original = disk.sectors;
    disk.fail_flush = true;
    {
        let mut owner = mount(&mut disk);
        owner.register(id(1), OWNER).unwrap();
        assert!(matches!(
            remove_nested(&mut owner, id(1), "docs/notes", "report", &[]),
            Err(Error::Namespace(namespace_edit::Error::Publish(
                crate::commit::Error::Device {
                    phase: crate::commit::Phase::RootFlush,
                    ..
                }
            )))
        ));
        assert!(owner.requires_recovery());
        assert_eq!((owner.device.writes, owner.device.flushes), (3, 1));
        assert_eq!(owner.checkpoint().generation, id(8));
        assert_eq!(&owner.device.sectors[..15], &original[..15]);
        assert_eq!(
            remove_nested(&mut owner, id(1), "docs/notes", "report", &[]),
            Err(Error::RecoveryRequired)
        );
    }
    disk.fail_flush = false;
    let mut owner = mount(&mut disk);
    owner.register(id(1), OWNER).unwrap();
    let old = owner
        .open_path(
            id(1),
            NESTED_PATH,
            Access::ReadOnly,
            nested_lookup(&mut Lookup::new()),
        )
        .unwrap();
    owner.close(id(1), old).unwrap();
    assert!(remove_nested(&mut owner, id(1), "docs/notes", "report", &[]).is_ok());
}

#[test]
fn nested_unlink_short_parent_stage_refuses_checkpoint_and_retry() {
    let mut disk = ShortDisk(nested_write_disk());
    let original = disk.0.sectors;
    let mut owner = mount(&mut disk);
    owner.register(id(1), OWNER).unwrap();
    assert_eq!(
        remove_nested(&mut owner, id(1), "docs/notes", "report", &[]),
        Err(Error::Namespace(
            namespace_edit::Error::UncertainShortWrite {
                lba: 15,
                actual: 511
            }
        ))
    );
    assert!(owner.requires_recovery());
    assert_eq!(owner.checkpoint().generation, id(8));
    assert_eq!((owner.device.0.writes, owner.device.0.flushes), (1, 0));
    assert_eq!(&owner.device.0.sectors[..15], &original[..15]);
    assert_eq!(
        remove_nested(&mut owner, id(1), "docs/notes", "report", &[]),
        Err(Error::RecoveryRequired)
    );
}

#[test]
fn native_nested_repeated_workload_has_exact_publication_trace() {
    extern crate std;
    use std::{vec, vec::Vec};
    const EXACT_VOLUME: [u8; 16] = [
        3, 0, 0x3d, 0xb4, 0x69, 0x6e, 0, 0x40, 0x80, 0, 0, 0, 0, 0, 0, 1,
    ];
    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    enum Event {
        Write(u64),
        Flush,
    }
    struct TraceDisk {
        sectors: Vec<[u8; WIDTH]>,
        events: Vec<Event>,
    }
    impl BlockDevice for TraceDisk {
        type Error = &'static str;
        fn geometry(&self) -> Geometry {
            Geometry::new(WIDTH as u32, self.sectors.len() as u64).unwrap()
        }
        fn read_blocks(
            &mut self,
            range: Range<u64>,
            output: &mut [u8],
        ) -> Result<usize, Self::Error> {
            assert_eq!(output.len(), (range.end - range.start) as usize * WIDTH);
            for (lba, bytes) in range.zip(output.chunks_exact_mut(WIDTH)) {
                bytes.copy_from_slice(&self.sectors[lba as usize]);
            }
            Ok(output.len())
        }
    }
    impl WritableBlockDevice for TraceDisk {
        fn write_block(&mut self, lba: u64, sector: &[u8]) -> Result<usize, Self::Error> {
            self.sectors[lba as usize].copy_from_slice(sector);
            self.events.push(Event::Write(lba));
            Ok(sector.len())
        }
        fn flush(&mut self) -> Result<(), Self::Error> {
            self.events.push(Event::Flush);
            Ok(())
        }
    }

    let mut disk = TraceDisk {
        sectors: vec![[0; WIDTH]; 1984],
        events: Vec::new(),
    };
    populate_nested_fixture(&mut disk.sectors, EXACT_VOLUME, 12);
    let original = disk.sectors.clone();
    let mut owner = mount_volume(&mut disk, EXACT_VOLUME);
    owner.register(id(1), OWNER).unwrap();
    create_nested(&mut owner, id(1), "docs/notes", "created", 0o640, &[]).unwrap();
    assert_eq!(
        (owner.checkpoint().generation, owner.checkpoint().root_lba),
        (id(13), 19)
    );
    let created = owner
        .open_path(
            id(1),
            "docs/notes/created",
            Access::ReadWrite,
            nested_lookup(&mut Lookup::new()),
        )
        .unwrap();
    assert_eq!(owner.handle(id(1), created).unwrap().2.inode, native_id(13));
    let mut eof = [0x23];
    assert_eq!(read_nested(&mut owner, id(1), created, &mut eof), Ok(0));
    owner.close(id(1), created).unwrap();

    let report = owner
        .open_path(
            id(1),
            NESTED_PATH,
            Access::ReadWrite,
            nested_lookup(&mut Lookup::new()),
        )
        .unwrap();
    owner
        .seek(
            id(1),
            report,
            Seek::Absolute(510),
            nested_lookup(&mut Lookup::new()),
        )
        .unwrap();
    assert_eq!(
        nested_stream_write(&mut owner, id(1), report, b"nested"),
        Ok(6)
    );
    assert_eq!(
        (owner.checkpoint().generation, owner.checkpoint().root_lba),
        (id(14), 24)
    );
    owner.close(id(1), report).unwrap();

    remove_nested(&mut owner, id(1), "docs/notes", "created", &[]).unwrap();
    assert_eq!(
        (owner.checkpoint().generation, owner.checkpoint().root_lba),
        (id(15), 28)
    );
    let expected = [
        Event::Write(17),
        Event::Write(15),
        Event::Write(16),
        Event::Write(18),
        Event::Write(19),
        Event::Flush,
        Event::Write(0),
        Event::Flush,
        Event::Write(20),
        Event::Write(21),
        Event::Write(22),
        Event::Write(23),
        Event::Write(24),
        Event::Flush,
        Event::Write(1),
        Event::Flush,
        Event::Write(25),
        Event::Write(26),
        Event::Write(27),
        Event::Write(28),
        Event::Flush,
        Event::Write(0),
        Event::Flush,
    ];
    assert_eq!(owner.device.events, expected);
    std::println!(
        "exact nested workload write/FLUSH trace: {:?}",
        owner.device.events
    );
    assert_eq!(&owner.device.sectors[2..15], &original[2..15]);
    assert_eq!(&owner.device.sectors[29..], &original[29..]);
    let state = crate::recover(owner.device, &mut [0; WIDTH]).unwrap();
    assert_eq!(state.slot, 0);
    let peer = state.other.unwrap();
    assert_eq!((peer.generation, peer.root_lba), (id(14), 24));
    let summary = inventory::scan(
        owner.device,
        state.checkpoint,
        Some(peer),
        inventory::Scratch {
            nodes: &mut [inventory::Node::default(); 8],
            jobs: &mut [inventory::DirectoryJob::default(); 2],
            claims: &mut [EMPTY; 24],
            root: &mut [0; WIDTH],
            leaf: &mut [0; WIDTH],
            inode: &mut [0; WIDTH],
        },
        4,
    )
    .unwrap();
    assert_eq!(
        (summary.directories, summary.files, summary.file_bytes),
        (3, 2, 605)
    );

    let mut owner = mount_volume(&mut disk, EXACT_VOLUME);
    owner.register(id(1), OWNER).unwrap();
    assert_eq!(
        owner.open_path(
            id(1),
            "docs/notes/created",
            Access::ReadOnly,
            nested_lookup(&mut Lookup::new())
        ),
        Err(Error::Lookup(volume_read::Error::Missing))
    );
    let report = owner
        .open_path(
            id(1),
            NESTED_PATH,
            Access::ReadOnly,
            nested_lookup(&mut Lookup::new()),
        )
        .unwrap();
    let mut actual = [0x23; 601];
    assert_eq!(read_nested(&mut owner, id(1), report, &mut actual), Ok(600));
    for (index, &byte) in actual[..600].iter().enumerate() {
        let expected = if (510..516).contains(&index) {
            b"nested"[index - 510]
        } else {
            (index as u8).wrapping_mul(17).wrapping_add(0x42)
        };
        assert_eq!(byte, expected);
    }
    assert_eq!(actual[600], 0x23);
    let sibling = owner
        .open(id(1), "sibling", Access::ReadOnly, Lookup::new().scratch())
        .unwrap();
    let mut guard = [0; 5];
    assert_eq!(read(&mut owner, 1, sibling, &mut guard), Ok(5));
    assert_eq!(&guard, b"guard");
}

fn rename_nested<D: WritableBlockDevice>(
    owner: &mut WritableMount<'_, D, 3, 2>,
    process: NonZeroU64,
    descriptor: usize,
    name: &str,
    pins: &[Extent],
) -> Result<namespace_edit::Outcome, Error<D::Error>> {
    rename_nested_with_lookup(
        owner,
        process,
        descriptor,
        name,
        pins,
        nested_lookup(&mut Lookup::new()),
        8,
    )
}

fn rename_nested_with_lookup<D: WritableBlockDevice>(
    owner: &mut WritableMount<'_, D, 3, 2>,
    process: NonZeroU64,
    descriptor: usize,
    name: &str,
    pins: &[Extent],
    lookup: LookupScratch<'_>,
    budget: u32,
) -> Result<namespace_edit::Outcome, Error<D::Error>> {
    owner.rename_file_in(
        process,
        NestedRename { descriptor, name },
        pins,
        lookup,
        namespace_edit::Scratch {
            nodes: &mut [inventory::Node::default(); 8],
            jobs: &mut [inventory::DirectoryJob::default(); 2],
            current_claims: &mut [EMPTY; 24],
            previous_claims: &mut [EMPTY; 24],
            root: &mut [0; WIDTH],
            leaf: &mut [0; WIDTH],
            index: &mut [0; WIDTH],
            new_leaf: &mut [0; WIDTH],
            new_index: &mut [0; WIDTH],
            transfer: &mut [0; WIDTH],
        },
        budget,
    )
}

fn multipage_rename_disk() -> Disk {
    let mut disk = multipage_nested_disk();
    let geometry = disk.geometry();
    // An additional empty file on another index page gives a real
    // same-parent collision. Group traversal is allowed, modification denied.
    volume::child::encode(
        geometry,
        8,
        volume::child::Metadata {
            directory: RootDirectory {
                inode: id(3),
                uid: OWNER.uid,
                gid: OWNER.gid,
                mode: 0o750,
            },
            parent: id(2),
        },
        &[extent(9, 10)],
        &mut disk.sectors[8],
    )
    .unwrap();
    directory::encode(
        id(3),
        &[
            Entry {
                name: "report",
                kind: Kind::File,
                inode: id(4),
            },
            Entry {
                name: "spare",
                kind: Kind::File,
                inode: id(6),
            },
        ],
        &mut disk.sectors[9],
    )
    .unwrap();
    inode_index::encode(
        geometry,
        17,
        &[
            inode_index::Entry {
                inode: id(5),
                metadata_lba: 13,
            },
            inode_index::Entry {
                inode: id(6),
                metadata_lba: 19,
            },
        ],
        &mut disk.sectors[17],
    )
    .unwrap();
    inode::encode(
        geometry,
        19,
        inode::Metadata {
            inode: id(6),
            len_bytes: 0,
            uid: OWNER.uid,
            gid: OWNER.gid,
            mode: 0o640,
        },
        &[],
        &mut disk.sectors[19],
    )
    .unwrap();
    disk
}

#[test]
fn multipage_nested_rename_rebinds_handles_and_preserves_unrelated_pages() {
    let mut disk = multipage_rename_disk();
    let original = disk.sectors;
    let checkpoint;
    {
        let mut owner = mount(&mut disk);
        owner.register(id(1), OWNER).unwrap();
        owner.register(id(2), OWNER).unwrap();
        owner.register(id(3), GROUP).unwrap();
        let reader = owner
            .open_path(
                id(1),
                NESTED_PATH,
                Access::ReadOnly,
                multipage_lookup(&mut Lookup::new()),
            )
            .unwrap();
        let writer = owner
            .open_path(
                id(2),
                NESTED_PATH,
                Access::WriteOnly,
                multipage_lookup(&mut Lookup::new()),
            )
            .unwrap();
        let group = owner
            .open_path(
                id(3),
                NESTED_PATH,
                Access::ReadOnly,
                multipage_lookup(&mut Lookup::new()),
            )
            .unwrap();
        owner
            .seek(
                id(1),
                reader,
                Seek::Absolute(75),
                multipage_lookup(&mut Lookup::new()),
            )
            .unwrap();
        owner
            .seek(
                id(2),
                writer,
                Seek::Absolute(510),
                multipage_lookup(&mut Lookup::new()),
            )
            .unwrap();
        assert_eq!(
            rename_nested_with_lookup(
                &mut owner,
                id(3),
                group,
                "renamed",
                &[],
                multipage_lookup(&mut Lookup::new()),
                8
            ),
            Err(Error::Lookup(volume_read::Error::Denied))
        );
        assert_eq!(
            rename_nested_with_lookup(
                &mut owner,
                id(1),
                reader,
                "spare",
                &[],
                multipage_lookup(&mut Lookup::new()),
                8
            ),
            Err(Error::Namespace(namespace_edit::Error::Exists))
        );
        assert_eq!(
            rename_nested_with_lookup(
                &mut owner,
                id(1),
                reader,
                "renamed",
                &[extent(20, 40)],
                multipage_lookup(&mut Lookup::new()),
                8
            ),
            Err(Error::Namespace(namespace_edit::Error::Full))
        );
        assert_eq!(
            rename_nested_with_lookup(
                &mut owner,
                id(1),
                reader,
                "report",
                &[],
                multipage_lookup(&mut Lookup::new()),
                8
            ),
            Ok(namespace_edit::Outcome::Unchanged)
        );
        assert_eq!((owner.device.writes, owner.device.flushes), (0, 0));
        assert_eq!(owner.device.sectors, original);
        assert!(!owner.requires_recovery());
        assert!(
            matches!(rename_nested_with_lookup(&mut owner, id(1), reader, "renamed", &[],
            multipage_lookup(&mut Lookup::new()), 8), Ok(namespace_edit::Outcome::Committed(commit))
                if commit.slot == 0 && commit.checkpoint.generation == id(9) && commit.checkpoint.root_lba == 23)
        );
        checkpoint = owner.checkpoint();
        assert_eq!((owner.device.writes, owner.device.flushes), (5, 2));
        assert_eq!(&owner.device.sectors[1..20], &original[1..20]);
        assert_eq!(&owner.device.sectors[24..], &original[24..]);
        for (process, descriptor, access, cursor) in [
            (id(1), reader, Access::ReadOnly, 75),
            (id(2), writer, Access::WriteOnly, 510),
            (id(3), group, Access::ReadOnly, 0),
        ] {
            let handle = owner.handle(process, descriptor).unwrap().2;
            assert_eq!(
                (handle.name(), handle.inode, handle.access, handle.cursor),
                ("docs/notes/renamed", id(4), access, cursor)
            );
        }
        let root = volume::Root::parse(owner.geometry, 23, &owner.device.sectors[23]).unwrap();
        assert!(root.directory_extents().eq([extent(4, 5), extent(18, 19)]));
        assert!(root.index_extents().eq([extent(22, 23), extent(16, 18)]));
        let index =
            inode_index::Index::parse(owner.geometry, 22, &owner.device.sectors[22]).unwrap();
        assert_eq!(index.lookup(id(2)), Some(6));
        assert_eq!(index.lookup(id(3)), Some(21));
        assert_eq!(index.lookup(id(4)), None);
        let child =
            volume::child::Child::parse(owner.geometry, 21, &owner.device.sectors[21]).unwrap();
        assert_eq!(child.metadata.directory.inode, id(3));
        assert_eq!(child.metadata.parent, id(2));
        assert!(child.leaf_extents().eq([extent(20, 21)]));
        let leaf = directory::Directory::parse(&owner.device.sectors[20]).unwrap();
        assert_eq!(leaf.lookup("renamed").unwrap().inode, id(4));
        assert_eq!(leaf.lookup("spare").unwrap().inode, id(6));
        assert!(leaf.lookup("report").is_none());
    }
    let recovered = crate::recover(&mut disk, &mut [0; WIDTH]).unwrap();
    assert_eq!(recovered.checkpoint, checkpoint);
    assert_eq!(recovered.other.unwrap().generation, id(8));
    let mut owner = mount(&mut disk);
    owner.register(id(1), OWNER).unwrap();
    assert_eq!(
        owner.open_path(
            id(1),
            NESTED_PATH,
            Access::ReadOnly,
            multipage_lookup(&mut Lookup::new())
        ),
        Err(Error::Lookup(volume_read::Error::Missing))
    );
    let renamed = owner
        .open_path(
            id(1),
            "docs/notes/renamed",
            Access::ReadOnly,
            multipage_lookup(&mut Lookup::new()),
        )
        .unwrap();
    let mut payload = [0x23; 601];
    assert_eq!(
        owner.read(
            id(1),
            renamed,
            &mut payload,
            multipage_lookup(&mut Lookup::new()),
            ReadScratch {
                inode: &mut [0; WIDTH],
                sector: &mut [0; WIDTH],
                limit: NonZeroU32::MIN
            }
        ),
        Ok(600)
    );
    assert!(
        payload[..600]
            .iter()
            .enumerate()
            .all(|(i, &byte)| byte == (i as u8).wrapping_mul(17).wrapping_add(0x42))
    );
    assert_eq!(payload[600], 0x23);
    owner.close(id(1), renamed).unwrap();
    let spare = owner
        .open_path(
            id(1),
            "docs/notes/spare",
            Access::ReadOnly,
            multipage_lookup(&mut Lookup::new()),
        )
        .unwrap();
    assert_eq!(
        owner.seek(
            id(1),
            spare,
            Seek::End(0),
            multipage_lookup(&mut Lookup::new())
        ),
        Ok(0)
    );
    owner.close(id(1), spare).unwrap();
    let sibling = owner
        .open_path(
            id(1),
            "sibling",
            Access::ReadOnly,
            multipage_lookup(&mut Lookup::new()),
        )
        .unwrap();
    let mut guard = [0; 5];
    assert_eq!(
        owner.read(
            id(1),
            sibling,
            &mut guard,
            multipage_lookup(&mut Lookup::new()),
            ReadScratch {
                inode: &mut [0; WIDTH],
                sector: &mut [0; WIDTH],
                limit: NonZeroU32::MIN
            }
        ),
        Ok(5)
    );
    assert_eq!(&guard, b"guard");
}

#[test]
fn multipage_nested_rename_budget_and_root_flush_preserve_old_identity() {
    for (budget, fail_flush) in [(2, false), (8, true)] {
        let mut disk = multipage_rename_disk();
        let original = disk.sectors;
        disk.fail_flush = fail_flush;
        let mut owner = mount(&mut disk);
        let initial = owner.checkpoint();
        owner.register(id(1), OWNER).unwrap();
        let descriptor = owner
            .open_path(
                id(1),
                NESTED_PATH,
                Access::ReadOnly,
                multipage_lookup(&mut Lookup::new()),
            )
            .unwrap();
        owner
            .seek(
                id(1),
                descriptor,
                Seek::Absolute(510),
                multipage_lookup(&mut Lookup::new()),
            )
            .unwrap();
        let result = rename_nested_with_lookup(
            &mut owner,
            id(1),
            descriptor,
            "renamed",
            &[],
            multipage_lookup(&mut Lookup::new()),
            budget,
        );
        if fail_flush {
            assert_eq!(
                result,
                Err(Error::Namespace(namespace_edit::Error::Publish(
                    crate::commit::Error::Device {
                        phase: crate::commit::Phase::RootFlush,
                        error: "flush refused"
                    }
                )))
            );
            assert_eq!((owner.device.writes, owner.device.flushes), (4, 1));
            assert_eq!(&owner.device.sectors[..20], &original[..20]);
        } else {
            assert_eq!(
                result,
                Err(Error::Namespace(namespace_edit::Error::Inventory(
                    inventory::Error::Budget
                )))
            );
            assert_eq!((owner.device.writes, owner.device.flushes), (0, 0));
            assert_eq!(owner.device.sectors, original);
        }
        assert!(owner.requires_recovery());
        assert_eq!(owner.checkpoint(), initial);
        let handle = owner.handle(id(1), descriptor).unwrap().2;
        assert_eq!(
            (handle.name(), handle.inode, handle.access, handle.cursor),
            (NESTED_PATH, id(4), Access::ReadOnly, 510)
        );
        assert_eq!(
            rename_nested_with_lookup(
                &mut owner,
                id(1),
                descriptor,
                "again",
                &[],
                multipage_lookup(&mut Lookup::new()),
                8
            ),
            Err(Error::RecoveryRequired)
        );
        owner.remove(id(1)).unwrap();
        assert_eq!(
            crate::recover(&mut disk, &mut [0; WIDTH])
                .unwrap()
                .checkpoint,
            initial
        );
    }
}

#[test]
fn multipage_nested_rename_short_stage_never_changes_live_handle() {
    let mut disk = ShortDisk(multipage_rename_disk());
    let original = disk.0.sectors;
    let mut owner = mount(&mut disk);
    let initial = owner.checkpoint();
    owner.register(id(1), OWNER).unwrap();
    let descriptor = owner
        .open_path(
            id(1),
            NESTED_PATH,
            Access::ReadOnly,
            multipage_lookup(&mut Lookup::new()),
        )
        .unwrap();
    assert_eq!(
        rename_nested_with_lookup(
            &mut owner,
            id(1),
            descriptor,
            "renamed",
            &[],
            multipage_lookup(&mut Lookup::new()),
            8
        ),
        Err(Error::Namespace(
            namespace_edit::Error::UncertainShortWrite {
                lba: 20,
                actual: WIDTH - 1
            }
        ))
    );
    assert!(owner.requires_recovery());
    assert_eq!(owner.checkpoint(), initial);
    assert_eq!(
        owner.handle(id(1), descriptor).unwrap().2.name(),
        NESTED_PATH
    );
    assert_eq!((owner.device.0.writes, owner.device.0.flushes), (1, 0));
    assert_eq!(&owner.device.0.sectors[..20], &original[..20]);
    owner.remove(id(1)).unwrap();
    assert_eq!(
        crate::recover(&mut disk, &mut [0; WIDTH])
            .unwrap()
            .checkpoint,
        initial
    );
}

#[test]
fn nested_rename_rebinds_live_cross_process_handles_after_publication() {
    let mut disk = nested_write_disk();
    let original = disk.sectors;
    let geometry = disk.geometry();
    {
        let mut owner = mount(&mut disk);
        owner.register(id(1), OWNER).unwrap();
        owner.register(id(2), OWNER).unwrap();
        let reader = owner
            .open_path(
                id(1),
                NESTED_PATH,
                Access::ReadOnly,
                nested_lookup(&mut Lookup::new()),
            )
            .unwrap();
        let writer = owner
            .open_path(
                id(2),
                NESTED_PATH,
                Access::WriteOnly,
                nested_lookup(&mut Lookup::new()),
            )
            .unwrap();
        owner
            .seek(
                id(1),
                reader,
                Seek::Absolute(75),
                nested_lookup(&mut Lookup::new()),
            )
            .unwrap();
        owner
            .seek(
                id(2),
                writer,
                Seek::Absolute(510),
                nested_lookup(&mut Lookup::new()),
            )
            .unwrap();
        assert_eq!(
            rename_nested(&mut owner, id(1), reader, "report", &[]),
            Ok(namespace_edit::Outcome::Unchanged)
        );
        assert_eq!((owner.device.writes, owner.device.flushes), (0, 0));
        assert!(
            matches!(rename_nested(&mut owner, id(1), reader, "renamed", &[]),
            Ok(namespace_edit::Outcome::Committed(commit)) if commit.slot == 0 && commit.checkpoint.generation == id(9) && commit.checkpoint.root_lba == 18)
        );
        assert_eq!((owner.device.writes, owner.device.flushes), (5, 2));
        assert_eq!(&owner.device.sectors[1..15], &original[1..15]);
        let read_handle = owner.handle(id(1), reader).unwrap().2;
        let write_handle = owner.handle(id(2), writer).unwrap().2;
        assert_eq!(
            (
                read_handle.name(),
                read_handle.inode,
                read_handle.access,
                read_handle.cursor
            ),
            ("docs/notes/renamed", id(4), Access::ReadOnly, 75)
        );
        assert_eq!(
            (
                write_handle.name(),
                write_handle.inode,
                write_handle.access,
                write_handle.cursor
            ),
            ("docs/notes/renamed", id(4), Access::WriteOnly, 510)
        );
        let mut byte = [0];
        assert_eq!(read_nested(&mut owner, id(1), reader, &mut byte), Ok(1));
        assert_eq!(byte[0], (75_u8).wrapping_mul(17).wrapping_add(0x42));
        assert_eq!(
            read_nested(&mut owner, id(2), writer, &mut byte),
            Err(Error::Access)
        );
        assert_eq!(
            nested_stream_write(&mut owner, id(1), reader, b"denied"),
            Err(Error::Access)
        );
        let root = volume::Root::parse(geometry, 18, &owner.device.sectors[18]).unwrap();
        assert_eq!(root.directory_extents().next(), Some(extent(4, 5)));
        assert_eq!(root.index_extents().next(), Some(extent(17, 18)));
        let index = inode_index::Index::parse(geometry, 17, &owner.device.sectors[17]).unwrap();
        assert_eq!(index.lookup(id(3)), Some(16));
        assert_eq!(index.lookup(id(4)), Some(10));
        assert_eq!(index.lookup(id(5)), Some(13));
        let parent = volume::child::Child::parse(geometry, 16, &owner.device.sectors[16]).unwrap();
        assert_eq!(parent.metadata.directory.inode, id(3));
        assert_eq!(parent.metadata.parent, id(2));
        assert_eq!(parent.leaf_extents().next(), Some(extent(15, 16)));
        let leaf = directory::Directory::parse(&owner.device.sectors[15]).unwrap();
        assert_eq!(leaf.lookup("renamed").unwrap().inode, id(4));
        assert!(leaf.lookup("report").is_none());
    }
    let recovered = crate::recover(&mut disk, &mut [0; WIDTH]).unwrap();
    assert_eq!(recovered.checkpoint.root_lba, 18);
    assert_eq!(recovered.other.unwrap().root_lba, 3);
    let mut owner = mount(&mut disk);
    owner.register(id(1), OWNER).unwrap();
    assert_eq!(
        owner.open_path(
            id(1),
            NESTED_PATH,
            Access::ReadOnly,
            nested_lookup(&mut Lookup::new())
        ),
        Err(Error::Lookup(volume_read::Error::Missing))
    );
    let renamed = owner
        .open_path(
            id(1),
            "docs/notes/renamed",
            Access::ReadOnly,
            nested_lookup(&mut Lookup::new()),
        )
        .unwrap();
    assert_eq!(owner.handle(id(1), renamed).unwrap().2.inode, id(4));
    let mut payload = [0x23; 601];
    assert_eq!(
        read_nested(&mut owner, id(1), renamed, &mut payload),
        Ok(600)
    );
    assert!(
        payload[..600]
            .iter()
            .enumerate()
            .all(|(index, &byte)| byte == (index as u8).wrapping_mul(17).wrapping_add(0x42))
    );
    assert_eq!(payload[600], 0x23);
}

#[test]
fn nested_rename_permission_collision_and_cross_parent_refuse_without_writes() {
    let mut disk = nested_write_disk();
    let geometry = disk.geometry();
    // Permit group traversal/read, while denying parent modification.
    volume::child::encode(
        geometry,
        8,
        volume::child::Metadata {
            directory: RootDirectory {
                inode: id(3),
                uid: OWNER.uid,
                gid: OWNER.gid,
                mode: 0o750,
            },
            parent: id(2),
        },
        &[extent(9, 10)],
        &mut disk.sectors[8],
    )
    .unwrap();
    let mut owner = mount(&mut disk);
    owner.register(id(1), OWNER).unwrap();
    owner.register(id(2), GROUP).unwrap();
    create_nested(&mut owner, id(1), "docs/notes", "created", 0o640, &[]).unwrap();
    let original = owner.device.sectors;
    let counts = (owner.device.writes, owner.device.flushes);
    let source = owner
        .open_path(
            id(1),
            NESTED_PATH,
            Access::ReadOnly,
            nested_lookup(&mut Lookup::new()),
        )
        .unwrap();
    let group = owner
        .open_path(
            id(2),
            NESTED_PATH,
            Access::ReadOnly,
            nested_lookup(&mut Lookup::new()),
        )
        .unwrap();
    let shallow = owner
        .open(id(1), "sibling", Access::ReadOnly, Lookup::new().scratch())
        .unwrap();
    assert_eq!(
        rename_nested(&mut owner, id(2), group, "renamed", &[]),
        Err(Error::Lookup(volume_read::Error::Denied))
    );
    assert_eq!(
        rename_nested(&mut owner, id(1), source, "created", &[]),
        Err(Error::Namespace(namespace_edit::Error::Exists))
    );
    for invalid in ["../elsewhere", "docs/other", "", ".", ".."] {
        assert_eq!(
            rename_nested(&mut owner, id(1), source, invalid, &[]),
            Err(Error::InvalidPath)
        );
    }
    let long = [b'x'; 120];
    assert_eq!(
        rename_nested(
            &mut owner,
            id(1),
            source,
            core::str::from_utf8(&long).unwrap(),
            &[]
        ),
        Err(Error::InvalidPath)
    );
    assert_eq!(
        rename_nested(&mut owner, id(1), shallow, "other", &[]),
        Err(Error::InvalidPath)
    );
    assert_eq!(
        rename_nested(&mut owner, id(1), source, "renamed", &[extent(20, 40)]),
        Err(Error::Namespace(namespace_edit::Error::Full))
    );
    assert_eq!((owner.device.writes, owner.device.flushes), counts);
    assert_eq!(owner.device.sectors, original);
    assert!(!owner.requires_recovery());
    assert_eq!(
        rename_nested(&mut owner, id(1), source, "report", &[]),
        Ok(namespace_edit::Outcome::Unchanged)
    );
}

#[test]
fn nested_rename_stale_source_identity_or_conflicting_live_destination_poison() {
    for mismatch in [true, false] {
        let mut disk = nested_write_disk();
        let original = disk.sectors;
        let mut owner = mount(&mut disk);
        owner.register(id(1), OWNER).unwrap();
        owner.register(id(2), OWNER).unwrap();
        let source = owner
            .open_path(
                id(1),
                NESTED_PATH,
                Access::ReadOnly,
                nested_lookup(&mut Lookup::new()),
            )
            .unwrap();
        let other = owner
            .open(id(2), "sibling", Access::ReadOnly, Lookup::new().scratch())
            .unwrap();
        if mismatch {
            owner.processes[0].as_mut().unwrap().handles[source]
                .as_mut()
                .unwrap()
                .inode = id(5);
        } else {
            let live = owner.processes[1].as_mut().unwrap().handles[other]
                .as_mut()
                .unwrap();
            let name = b"docs/notes/renamed";
            live.name.fill(0);
            live.name[..name.len()].copy_from_slice(name);
            live.name_len = name.len() as u8;
        }
        assert_eq!(
            rename_nested(&mut owner, id(1), source, "renamed", &[]),
            Err(Error::Namespace(namespace_edit::Error::Stale))
        );
        assert!(owner.requires_recovery());
        assert_eq!((owner.device.writes, owner.device.flushes), (0, 0));
        assert_eq!(owner.device.sectors, original);
        assert_eq!(owner.handle(id(1), source).unwrap().2.name(), NESTED_PATH);
    }
}

#[test]
fn nested_rename_uncertain_flush_preserves_old_paths_and_cursors() {
    let mut disk = nested_write_disk();
    let original = disk.sectors;
    disk.fail_flush = true;
    {
        let mut owner = mount(&mut disk);
        owner.register(id(1), OWNER).unwrap();
        owner.register(id(2), OWNER).unwrap();
        let source = owner
            .open_path(
                id(1),
                NESTED_PATH,
                Access::ReadOnly,
                nested_lookup(&mut Lookup::new()),
            )
            .unwrap();
        let peer = owner
            .open_path(
                id(2),
                NESTED_PATH,
                Access::WriteOnly,
                nested_lookup(&mut Lookup::new()),
            )
            .unwrap();
        owner
            .seek(
                id(1),
                source,
                Seek::Absolute(12),
                nested_lookup(&mut Lookup::new()),
            )
            .unwrap();
        owner
            .seek(
                id(2),
                peer,
                Seek::Absolute(98),
                nested_lookup(&mut Lookup::new()),
            )
            .unwrap();
        assert!(matches!(
            rename_nested(&mut owner, id(1), source, "renamed", &[]),
            Err(Error::Namespace(namespace_edit::Error::Publish(
                crate::commit::Error::Device {
                    phase: crate::commit::Phase::RootFlush,
                    ..
                }
            )))
        ));
        assert!(owner.requires_recovery());
        assert_eq!(owner.checkpoint().generation, id(8));
        assert_eq!((owner.device.writes, owner.device.flushes), (4, 1));
        assert_eq!(&owner.device.sectors[..15], &original[..15]);
        for (process, descriptor, access, cursor) in [
            (id(1), source, Access::ReadOnly, 12),
            (id(2), peer, Access::WriteOnly, 98),
        ] {
            let handle = owner.handle(process, descriptor).unwrap().2;
            assert_eq!(
                (handle.name(), handle.inode, handle.access, handle.cursor),
                (NESTED_PATH, id(4), access, cursor)
            );
        }
        assert_eq!(
            rename_nested(&mut owner, id(1), source, "again", &[]),
            Err(Error::RecoveryRequired)
        );
    }
    disk.fail_flush = false;
    let mut owner = mount(&mut disk);
    owner.register(id(1), OWNER).unwrap();
    assert_eq!(
        owner.open_path(
            id(1),
            "docs/notes/renamed",
            Access::ReadOnly,
            nested_lookup(&mut Lookup::new())
        ),
        Err(Error::Lookup(volume_read::Error::Missing))
    );
    let old = owner
        .open_path(
            id(1),
            NESTED_PATH,
            Access::ReadOnly,
            nested_lookup(&mut Lookup::new()),
        )
        .unwrap();
    assert!(rename_nested(&mut owner, id(1), old, "renamed", &[]).is_ok());
}

#[test]
fn nested_rename_short_leaf_keeps_retained_tree_and_never_rebinds() {
    let mut disk = ShortDisk(nested_write_disk());
    let original = disk.0.sectors;
    let mut owner = mount(&mut disk);
    owner.register(id(1), OWNER).unwrap();
    let source = owner
        .open_path(
            id(1),
            NESTED_PATH,
            Access::ReadOnly,
            nested_lookup(&mut Lookup::new()),
        )
        .unwrap();
    assert_eq!(
        rename_nested(&mut owner, id(1), source, "renamed", &[]),
        Err(Error::Namespace(
            namespace_edit::Error::UncertainShortWrite {
                lba: 15,
                actual: 511
            }
        ))
    );
    assert!(owner.requires_recovery());
    assert_eq!(owner.checkpoint().generation, id(8));
    assert_eq!(owner.handle(id(1), source).unwrap().2.name(), NESTED_PATH);
    assert_eq!((owner.device.0.writes, owner.device.0.flushes), (1, 0));
    assert_eq!(&owner.device.0.sectors[..15], &original[..15]);
}

#[test]
fn scoped_nested_rename_rejects_wrong_stored_parent_before_backend_access() {
    struct ReadAudit {
        disk: Disk,
        reads: usize,
    }
    impl BlockDevice for ReadAudit {
        type Error = &'static str;
        fn geometry(&self) -> Geometry {
            self.disk.geometry()
        }
        fn read_blocks(
            &mut self,
            range: Range<u64>,
            output: &mut [u8],
        ) -> Result<usize, Self::Error> {
            self.reads += 1;
            self.disk.read_blocks(range, output)
        }
    }
    impl WritableBlockDevice for ReadAudit {
        fn write_block(&mut self, lba: u64, data: &[u8]) -> Result<usize, Self::Error> {
            self.disk.write_block(lba, data)
        }
        fn flush(&mut self) -> Result<(), Self::Error> {
            self.disk.flush()
        }
    }
    let mut disk = ReadAudit {
        disk: nested_write_disk(),
        reads: 0,
    };
    let original = disk.disk.sectors;
    let mut owner = mount(&mut disk);
    owner.register(id(1), OWNER).unwrap();
    let sibling = owner
        .open(id(1), "sibling", Access::ReadOnly, Lookup::new().scratch())
        .unwrap();
    let report = owner
        .open_path(
            id(1),
            NESTED_PATH,
            Access::ReadOnly,
            nested_lookup(&mut Lookup::new()),
        )
        .unwrap();
    let attempt = |owner: &mut WritableMount<'_, ReadAudit, 3, 2>, descriptor, parent| {
        owner.rename_file_within(
            id(1),
            NestedRenameWithin {
                descriptor,
                parent,
                name: "renamed",
            },
            &[],
            nested_lookup(&mut Lookup::new()),
            namespace_edit::Scratch {
                nodes: &mut [inventory::Node::default(); 8],
                jobs: &mut [inventory::DirectoryJob::default(); 2],
                current_claims: &mut [EMPTY; 24],
                previous_claims: &mut [EMPTY; 24],
                root: &mut [0; WIDTH],
                leaf: &mut [0; WIDTH],
                index: &mut [0; WIDTH],
                new_leaf: &mut [0; WIDTH],
                new_index: &mut [0; WIDTH],
                transfer: &mut [0; WIDTH],
            },
            8,
        )
    };
    let reads = owner.device.reads;
    assert_eq!(
        attempt(&mut owner, sibling, "docs/notes"),
        Err(Error::InvalidPath)
    );
    assert_eq!(attempt(&mut owner, report, "docs"), Err(Error::InvalidPath));
    assert_eq!(owner.device.reads, reads);
    assert_eq!(
        (owner.device.disk.writes, owner.device.disk.flushes),
        (0, 0)
    );
    assert_eq!(owner.device.disk.sectors, original);
    assert!(!owner.requires_recovery());
    assert_eq!(owner.handle(id(1), sibling).unwrap().2.name(), "sibling");
    assert!(
        matches!(attempt(&mut owner, report, "docs/notes"), Ok(namespace_edit::Outcome::Committed(commit)) if commit.checkpoint.root_lba == 18)
    );
    assert_eq!(
        owner.handle(id(1), report).unwrap().2.name(),
        "docs/notes/renamed"
    );
}

fn edit_nested_directory<D: WritableBlockDevice>(
    owner: &mut WritableMount<'_, D, 3, 2>,
    process: NonZeroU64,
    parent: &str,
    name: &str,
    creation_mode: Option<u16>,
    pins: &[Extent],
) -> Result<namespace_edit::Outcome, Error<D::Error>> {
    let scratch = namespace_edit::Scratch {
        nodes: &mut [inventory::Node::default(); 8],
        jobs: &mut [inventory::DirectoryJob::default(); 4],
        current_claims: &mut [EMPTY; 24],
        previous_claims: &mut [EMPTY; 24],
        root: &mut [0; WIDTH],
        leaf: &mut [0; WIDTH],
        index: &mut [0; WIDTH],
        new_leaf: &mut [0; WIDTH],
        new_index: &mut [0; WIDTH],
        transfer: &mut [0; WIDTH],
    };
    if let Some(mode) = creation_mode {
        owner.create_dir_in(
            process,
            NestedCreation { parent, name, mode },
            pins,
            nested_tree_lookup(&mut Lookup::new()),
            scratch,
            8,
        )
    } else {
        owner.remove_dir_in(
            process,
            NestedRemoval { parent, name },
            pins,
            nested_tree_lookup(&mut Lookup::new()),
            scratch,
            8,
        )
    }
}

#[test]
fn nested_directory_mkdir_rmdir_preserve_stable_parent_and_both_predecessors() {
    let mut disk = nested_write_disk();
    let original = disk.sectors;
    let geometry = disk.geometry();
    {
        let mut owner = mount(&mut disk);
        owner.register(id(1), OWNER).unwrap();
        assert!(
            matches!(edit_nested_directory(&mut owner, id(1), "docs/notes", "folder", Some(0o750), &[]),
            Ok(namespace_edit::Outcome::Committed(commit)) if commit.slot == 0 && commit.checkpoint.generation == id(9) && commit.checkpoint.root_lba == 19)
        );
        assert_eq!((owner.device.writes, owner.device.flushes), (6, 2));
        assert_eq!(&owner.device.sectors[1..15], &original[1..15]);
        let child = volume::child::Child::parse(geometry, 17, &owner.device.sectors[17]).unwrap();
        assert_eq!(
            child.metadata.directory,
            RootDirectory {
                inode: native_id(9),
                uid: OWNER.uid,
                gid: OWNER.gid,
                mode: 0o750
            }
        );
        assert_eq!(child.metadata.parent, id(3));
        assert_eq!(child.leaf_extents().len(), 0);
        let index = inode_index::Index::parse(geometry, 18, &owner.device.sectors[18]).unwrap();
        assert_eq!(index.lookup(native_id(9)), Some(17));
        assert_eq!(index.lookup(id(3)), Some(16));
        let parent = volume::child::Child::parse(geometry, 16, &owner.device.sectors[16]).unwrap();
        assert_eq!(parent.metadata.directory.inode, id(3));
        assert_eq!(parent.metadata.parent, id(2));
        assert_eq!(parent.leaf_extents().next(), Some(extent(15, 16)));
        let leaf = directory::Directory::parse(&owner.device.sectors[15]).unwrap();
        assert_eq!(leaf.lookup("folder").unwrap().kind, Kind::Directory);
        assert_eq!(leaf.lookup("report").unwrap().inode, id(4));
    }
    let prior = disk.sectors;
    let mut owner = mount(&mut disk);
    owner.register(id(1), OWNER).unwrap();
    assert_eq!(
        owner.open_path(
            id(1),
            "docs/notes/folder",
            Access::ReadOnly,
            nested_tree_lookup(&mut Lookup::new())
        ),
        Err(Error::Lookup(volume_read::Error::NotFile))
    );
    assert_eq!(
        owner.open_path(
            id(1),
            "docs/notes/folder/absent",
            Access::ReadOnly,
            nested_tree_lookup(&mut Lookup::new())
        ),
        Err(Error::Lookup(volume_read::Error::Missing))
    );
    assert_eq!(
        remove_nested(&mut owner, id(1), "docs/notes", "folder", &[]),
        Err(Error::Namespace(namespace_edit::Error::NotFile))
    );
    assert!(
        matches!(edit_nested_directory(&mut owner, id(1), "docs/notes", "folder", None, &[]),
        Ok(namespace_edit::Outcome::Committed(commit)) if commit.slot == 1 && commit.checkpoint.generation == id(10) && commit.checkpoint.root_lba == 23)
    );
    assert_eq!((owner.device.writes, owner.device.flushes), (11, 4));
    assert_eq!(owner.device.sectors[0], prior[0]);
    assert_eq!(&owner.device.sectors[2..20], &prior[2..20]);
    let index = inode_index::Index::parse(geometry, 22, &owner.device.sectors[22]).unwrap();
    assert_eq!(index.lookup(native_id(9)), None);
    assert_eq!(index.lookup(id(3)), Some(21));
    let recovered = crate::recover(owner.device, &mut [0; WIDTH]).unwrap();
    assert_eq!(recovered.checkpoint.generation, id(10));
    assert_eq!(recovered.other.unwrap().root_lba, 19);
    let mut owner = mount(&mut disk);
    owner.register(id(1), OWNER).unwrap();
    assert_eq!(
        owner.open_path(
            id(1),
            "docs/notes/folder/absent",
            Access::ReadOnly,
            nested_tree_lookup(&mut Lookup::new())
        ),
        Err(Error::Lookup(volume_read::Error::Missing))
    );
    let report = owner
        .open_path(
            id(1),
            NESTED_PATH,
            Access::ReadOnly,
            nested_tree_lookup(&mut Lookup::new()),
        )
        .unwrap();
    let mut payload = [0; 600];
    assert_eq!(
        read_nested(&mut owner, id(1), report, &mut payload),
        Ok(600)
    );
    assert!(
        payload
            .iter()
            .enumerate()
            .all(|(i, &byte)| byte == (i as u8).wrapping_mul(17).wrapping_add(0x42))
    );
}

#[test]
fn nested_directory_rmdir_last_entry_retains_empty_parent_and_needs_no_child_access() {
    let mut disk = nested_write_disk();
    let geometry = disk.geometry();
    {
        let mut owner = mount(&mut disk);
        owner.register(id(1), OWNER).unwrap();
        remove_nested(&mut owner, id(1), "docs/notes", "report", &[]).unwrap();
        assert!(
            edit_nested_directory(&mut owner, id(1), "docs/notes", "only", Some(0), &[]).is_ok()
        );
        assert_eq!(
            owner.open_path(
                id(1),
                "docs/notes/only/absent",
                Access::ReadOnly,
                nested_tree_lookup(&mut Lookup::new())
            ),
            Err(Error::Lookup(volume_read::Error::Denied))
        );
        let writes = owner.device.writes;
        assert!(
            matches!(edit_nested_directory(&mut owner, id(1), "docs/notes", "only", None, &[]),
            Ok(namespace_edit::Outcome::Committed(commit)) if commit.checkpoint.generation == id(11))
        );
        assert_eq!(owner.device.writes - writes, 4);
        let current = owner.checkpoint();
        let root = volume::Root::parse(
            geometry,
            current.root_lba,
            &owner.device.sectors[current.root_lba as usize],
        )
        .unwrap();
        let index_lba = root.index_extents().next().unwrap().start;
        let index = inode_index::Index::parse(
            geometry,
            index_lba,
            &owner.device.sectors[index_lba as usize],
        )
        .unwrap();
        let parent_lba = index.lookup(id(3)).unwrap();
        let parent = volume::child::Child::parse(
            geometry,
            parent_lba,
            &owner.device.sectors[parent_lba as usize],
        )
        .unwrap();
        assert_eq!(parent.metadata.directory.inode, id(3));
        assert_eq!(parent.leaf_extents().len(), 0);
        assert_eq!(index.lookup(native_id(10)), None);
        assert_eq!(owner.device.flushes, 6);
    }
    let mut owner = mount(&mut disk);
    owner.register(id(1), OWNER).unwrap();
    assert_eq!(
        owner.open_path(
            id(1),
            "docs/notes/only",
            Access::ReadOnly,
            nested_tree_lookup(&mut Lookup::new())
        ),
        Err(Error::Lookup(volume_read::Error::Missing))
    );
    assert!(create_nested(&mut owner, id(1), "docs/notes", "fresh", 0o640, &[]).is_ok());
}

#[test]
fn nested_directory_rmdir_nonempty_and_live_descendant_refuse() {
    let mut disk = nested_write_disk();
    let mut owner = mount(&mut disk);
    owner.register(id(1), OWNER).unwrap();
    owner.register(id(2), OWNER).unwrap();
    owner.register(id(3), GROUP).unwrap();
    edit_nested_directory(&mut owner, id(1), "docs/notes", "folder", Some(0o750), &[]).unwrap();
    create_nested(&mut owner, id(1), "docs/notes/folder", "item", 0o640, &[]).unwrap();
    let before = owner.device.sectors;
    let counts = (owner.device.writes, owner.device.flushes);
    let item = owner
        .open_path(
            id(2),
            "docs/notes/folder/item",
            Access::ReadOnly,
            nested_tree_lookup(&mut Lookup::new()),
        )
        .unwrap();
    assert_eq!(
        edit_nested_directory(&mut owner, id(3), "docs/notes", "folder", None, &[]),
        Err(Error::Lookup(volume_read::Error::Denied))
    );
    assert_eq!(
        edit_nested_directory(&mut owner, id(1), "docs/notes", "folder", None, &[]),
        Err(Error::Namespace(namespace_edit::Error::Busy))
    );
    owner.close(id(2), item).unwrap();
    assert_eq!(
        edit_nested_directory(&mut owner, id(1), "docs/notes", "folder", None, &[]),
        Err(Error::Namespace(namespace_edit::Error::NotEmpty))
    );
    assert_eq!(owner.device.sectors, before);
    assert_eq!((owner.device.writes, owner.device.flushes), counts);
    assert!(!owner.requires_recovery());
    remove_nested(&mut owner, id(1), "docs/notes/folder", "item", &[]).unwrap();
    assert!(edit_nested_directory(&mut owner, id(1), "docs/notes", "folder", None, &[]).is_ok());
}

#[test]
fn nested_directory_permission_type_mode_duplicate_and_full_refuse() {
    let mut disk = nested_write_disk();
    let original = disk.sectors;
    let mut owner = mount(&mut disk);
    owner.register(id(1), OWNER).unwrap();
    owner.register(id(2), GROUP).unwrap();
    assert_eq!(
        edit_nested_directory(&mut owner, id(2), "docs/notes", "report", Some(0o750), &[]),
        Err(Error::Lookup(volume_read::Error::Denied))
    );
    assert_eq!(
        edit_nested_directory(&mut owner, id(1), "docs/notes", "report", Some(0o750), &[]),
        Err(Error::Namespace(namespace_edit::Error::Exists))
    );
    assert_eq!(
        edit_nested_directory(&mut owner, id(1), "docs/notes", "report", None, &[]),
        Err(Error::Namespace(namespace_edit::Error::NotDirectory))
    );
    assert_eq!(
        edit_nested_directory(&mut owner, id(1), "docs/notes", "folder", Some(0o4750), &[]),
        Err(Error::Namespace(namespace_edit::Error::Child(
            volume::Error::Mode
        )))
    );
    assert_eq!(
        edit_nested_directory(&mut owner, id(1), "docs/notes", "folder", None, &[]),
        Err(Error::Namespace(namespace_edit::Error::Missing))
    );
    assert_eq!(
        edit_nested_directory(
            &mut owner,
            id(1),
            "docs/notes",
            "folder",
            Some(0o750),
            &[extent(15, 40)]
        ),
        Err(Error::Namespace(namespace_edit::Error::Full))
    );
    assert_eq!((owner.device.writes, owner.device.flushes), (0, 0));
    assert_eq!(owner.device.sectors, original);
    assert!(!owner.requires_recovery());
    assert!(
        edit_nested_directory(&mut owner, id(1), "docs/notes", "folder", Some(0o750), &[]).is_ok()
    );
}

#[test]
fn nested_directory_uncertain_mkdir_stage_and_rmdir_flush_require_recovery() {
    let mut disk = ShortDisk(nested_write_disk());
    let original = disk.0.sectors;
    let mut owner = mount(&mut disk);
    owner.register(id(1), OWNER).unwrap();
    assert_eq!(
        edit_nested_directory(&mut owner, id(1), "docs/notes", "folder", Some(0o750), &[]),
        Err(Error::Namespace(
            namespace_edit::Error::UncertainShortWrite {
                lba: 17,
                actual: 511
            }
        ))
    );
    assert!(owner.requires_recovery());
    assert_eq!(owner.checkpoint().generation, id(8));
    assert_eq!((owner.device.0.writes, owner.device.0.flushes), (1, 0));
    assert_eq!(&owner.device.0.sectors[..15], &original[..15]);

    let mut disk = nested_write_disk();
    {
        let mut owner = mount(&mut disk);
        owner.register(id(1), OWNER).unwrap();
        edit_nested_directory(&mut owner, id(1), "docs/notes", "folder", Some(0o750), &[]).unwrap();
        let before = owner.device.sectors;
        let counts = (owner.device.writes, owner.device.flushes);
        owner.device.fail_flush = true;
        assert!(matches!(
            edit_nested_directory(&mut owner, id(1), "docs/notes", "folder", None, &[]),
            Err(Error::Namespace(namespace_edit::Error::Publish(
                crate::commit::Error::Device {
                    phase: crate::commit::Phase::RootFlush,
                    ..
                }
            )))
        ));
        assert!(owner.requires_recovery());
        assert_eq!(owner.checkpoint().generation, id(9));
        assert_eq!(
            (
                owner.device.writes - counts.0,
                owner.device.flushes - counts.1
            ),
            (4, 1)
        );
        assert_eq!(&owner.device.sectors[..20], &before[..20]);
        assert_eq!(
            edit_nested_directory(&mut owner, id(1), "docs/notes", "folder", None, &[]),
            Err(Error::RecoveryRequired)
        );
    }
    disk.fail_flush = false;
    let mut owner = mount(&mut disk);
    owner.register(id(1), OWNER).unwrap();
    assert_eq!(
        owner.open_path(
            id(1),
            "docs/notes/folder",
            Access::ReadOnly,
            nested_tree_lookup(&mut Lookup::new())
        ),
        Err(Error::Lookup(volume_read::Error::NotFile))
    );
    assert!(edit_nested_directory(&mut owner, id(1), "docs/notes", "folder", None, &[]).is_ok());
}

fn multipage_root_rename_disk() -> Disk {
    let mut disk = disk(0o640);
    let geometry = disk.geometry();
    let root = volume::Root::parse(geometry, 3, &disk.sectors[3])
        .unwrap()
        .directory;
    for (lba, records) in [
        (
            16,
            &[Entry {
                name: "apple",
                kind: Kind::File,
                inode: id(10),
            }][..],
        ),
        (
            4,
            &[
                Entry {
                    name: "report",
                    kind: Kind::File,
                    inode: id(9),
                },
                Entry {
                    name: "spare",
                    kind: Kind::File,
                    inode: id(11),
                },
            ],
        ),
        (
            15,
            &[Entry {
                name: "zulu",
                kind: Kind::File,
                inode: id(12),
            }],
        ),
    ] {
        directory::encode(id(1), records, &mut disk.sectors[lba]).unwrap();
    }
    for (lba, records) in [
        (
            10,
            &[
                inode_index::Entry {
                    inode: id(9),
                    metadata_lba: 6,
                },
                inode_index::Entry {
                    inode: id(10),
                    metadata_lba: 17,
                },
            ][..],
        ),
        (
            11,
            &[
                inode_index::Entry {
                    inode: id(11),
                    metadata_lba: 18,
                },
                inode_index::Entry {
                    inode: id(12),
                    metadata_lba: 19,
                },
            ],
        ),
    ] {
        inode_index::encode(geometry, lba as u64, records, &mut disk.sectors[lba]).unwrap();
    }
    for (lba, inode) in [(17, 10), (18, 11), (19, 12)] {
        inode::encode(
            geometry,
            lba,
            inode::Metadata {
                inode: id(inode),
                len_bytes: 0,
                uid: OWNER.uid,
                gid: OWNER.gid,
                mode: 0o640,
            },
            &[],
            &mut disk.sectors[lba as usize],
        )
        .unwrap();
    }
    for (slot, lba) in [(0, 2), (1, 3)] {
        volume::encode(
            geometry,
            lba,
            root,
            &[extent(16, 17), extent(4, 5), extent(15, 16)],
            &[extent(10, 12)],
            &mut disk.sectors[lba as usize],
        )
        .unwrap();
        Checkpoint {
            volume: VOLUME,
            generation: id(7 + slot as u64),
            root_lba: lba,
            root_checksum: root_checksum(&disk.sectors[lba as usize]),
        }
        .encode(geometry, &mut disk.sectors[slot])
        .unwrap();
    }
    disk
}

fn root_unlink_multipage<D: WritableBlockDevice>(
    owner: &mut WritableMount<'_, D, 3, 2>,
    process: NonZeroU64,
    name: &str,
    pins: &[Extent],
    budget: u32,
) -> Result<namespace_edit::Outcome, Error<D::Error>> {
    owner.remove_name(
        process,
        name,
        Removal::Unlink,
        pins,
        namespace_edit::Scratch {
            nodes: &mut [inventory::Node::default(); 8],
            jobs: &mut [inventory::DirectoryJob::default(); 2],
            current_claims: &mut [EMPTY; 24],
            previous_claims: &mut [EMPTY; 24],
            root: &mut [0; WIDTH],
            leaf: &mut [0; WIDTH],
            index: &mut [0; WIDTH],
            new_leaf: &mut [0; WIDTH],
            new_index: &mut [0; WIDTH],
            transfer: &mut [0; WIDTH],
        },
        budget,
    )
}

#[test]
fn multipage_root_unlink_respects_live_owners_and_preserves_predecessor_data() {
    let mut disk = multipage_root_rename_disk();
    let original = disk.sectors;
    let previous;
    {
        let mut owner = mount(&mut disk);
        previous = owner.checkpoint();
        owner.register(id(1), OWNER).unwrap();
        owner.register(id(2), OWNER).unwrap();
        owner.register(id(3), GROUP).unwrap();
        let held = owner
            .open(
                id(2),
                "report",
                Access::ReadOnly,
                multipage_lookup(&mut Lookup::new()),
            )
            .unwrap();
        let spare = owner
            .open(
                id(1),
                "spare",
                Access::ReadOnly,
                multipage_lookup(&mut Lookup::new()),
            )
            .unwrap();
        owner
            .seek(
                id(1),
                spare,
                Seek::Absolute(17),
                multipage_lookup(&mut Lookup::new()),
            )
            .unwrap();
        assert_eq!(
            root_unlink_multipage(&mut owner, id(3), "report", &[], 8),
            Err(Error::Namespace(namespace_edit::Error::Denied))
        );
        assert_eq!(
            root_unlink_multipage(&mut owner, id(1), "report", &[], 8),
            Err(Error::Namespace(namespace_edit::Error::Busy))
        );
        assert_eq!(
            root_unlink_multipage(&mut owner, id(1), "missing", &[], 8),
            Err(Error::Namespace(namespace_edit::Error::Missing))
        );
        owner.close(id(2), held).unwrap();
        assert_eq!(
            root_unlink_multipage(
                &mut owner,
                id(1),
                "report",
                &[extent(12, 15), extent(20, 40)],
                8
            ),
            Err(Error::Namespace(namespace_edit::Error::Full))
        );
        assert!(!owner.requires_recovery());
        assert_eq!((owner.device.writes, owner.device.flushes), (0, 0));
        assert_eq!(owner.device.sectors, original);
        let outcome = root_unlink_multipage(&mut owner, id(1), "report", &[], 8).unwrap();
        assert!(matches!(outcome, namespace_edit::Outcome::Committed(commit)
            if commit.slot == 0 && commit.checkpoint.generation == id(9) && commit.checkpoint.root_lba == 14));
        assert_eq!((owner.device.writes, owner.device.flushes), (4, 2));
        let handle = owner.handle(id(1), spare).unwrap().2;
        assert_eq!(
            (handle.name(), handle.inode, handle.access, handle.cursor),
            ("spare", id(11), Access::ReadOnly, 17)
        );
        assert_eq!(
            owner.open(
                id(1),
                "report",
                Access::ReadOnly,
                multipage_lookup(&mut Lookup::new())
            ),
            Err(Error::Lookup(volume_read::Error::Missing))
        );
    }
    for lba in (0..40).filter(|&lba| lba != 0 && !(12..15).contains(&lba)) {
        assert_eq!(disk.sectors[lba], original[lba], "retained block {lba}");
    }
    let geometry = disk.geometry();
    let root = volume::Root::parse(geometry, 14, &disk.sectors[14]).unwrap();
    assert!(
        root.directory_extents()
            .eq([extent(16, 17), extent(12, 13), extent(15, 16)])
    );
    assert!(root.index_extents().eq([extent(13, 14), extent(11, 12)]));
    let leaf = directory::Directory::parse(&disk.sectors[12]).unwrap();
    assert!(leaf.entries().map(|entry| entry.name).eq(["spare"]));
    let index = inode_index::Index::parse(geometry, 13, &disk.sectors[13]).unwrap();
    assert!(index.entries().map(|entry| entry.inode).eq([id(10)]));
    let recovered = crate::recover(&mut disk, &mut [0; WIDTH]).unwrap();
    assert_eq!(recovered.other.unwrap(), previous);
    let old = volume::Root::parse(geometry, 3, &disk.sectors[3]).unwrap();
    assert!(
        old.directory_extents()
            .eq([extent(16, 17), extent(4, 5), extent(15, 16)])
    );
    assert_eq!(
        inode_index::Index::parse(geometry, 10, &disk.sectors[10])
            .unwrap()
            .lookup(id(9)),
        Some(6)
    );
    assert_eq!(&disk.sectors[6..9], &original[6..9]);
    let mut owner = mount(&mut disk);
    owner.register(id(1), OWNER).unwrap();
    assert_eq!(
        owner.open(
            id(1),
            "report",
            Access::ReadOnly,
            multipage_lookup(&mut Lookup::new())
        ),
        Err(Error::Lookup(volume_read::Error::Missing))
    );
    for name in ["apple", "spare", "zulu"] {
        let descriptor = owner
            .open(
                id(1),
                name,
                Access::ReadOnly,
                multipage_lookup(&mut Lookup::new()),
            )
            .unwrap();
        assert_eq!(
            owner.seek(
                id(1),
                descriptor,
                Seek::End(0),
                multipage_lookup(&mut Lookup::new())
            ),
            Ok(0)
        );
        owner.close(id(1), descriptor).unwrap();
    }
}

#[test]
fn multipage_root_unlink_protects_peer_only_metadata_and_data_without_file_access() {
    let mut disk = multipage_root_rename_disk();
    let geometry = disk.geometry();
    inode::encode(
        geometry,
        6,
        inode::Metadata {
            inode: id(9),
            len_bytes: 600,
            uid: OWNER.uid,
            gid: OWNER.gid,
            mode: 0,
        },
        &[extent(7, 9)],
        &mut disk.sectors[6],
    )
    .unwrap();
    // The earlier checkpoint independently owns the first prospective free
    // three-sector range and a data block. None belongs to the selected tree.
    let directory = volume::Root::parse(geometry, 2, &disk.sectors[2])
        .unwrap()
        .directory;
    directory::encode(
        id(1),
        &[Entry {
            name: "ancestor",
            kind: Kind::File,
            inode: id(55),
        }],
        &mut disk.sectors[12],
    )
    .unwrap();
    inode_index::encode(
        geometry,
        13,
        &[inode_index::Entry {
            inode: id(55),
            metadata_lba: 14,
        }],
        &mut disk.sectors[13],
    )
    .unwrap();
    inode::encode(
        geometry,
        14,
        inode::Metadata {
            inode: id(55),
            len_bytes: 3,
            uid: OWNER.uid,
            gid: OWNER.gid,
            mode: 0o640,
        },
        &[extent(20, 21)],
        &mut disk.sectors[14],
    )
    .unwrap();
    disk.sectors[20][..3].copy_from_slice(b"old");
    volume::encode(
        geometry,
        2,
        directory,
        &[extent(12, 13)],
        &[extent(13, 14)],
        &mut disk.sectors[2],
    )
    .unwrap();
    Checkpoint {
        volume: VOLUME,
        generation: id(7),
        root_lba: 2,
        root_checksum: root_checksum(&disk.sectors[2]),
    }
    .encode(geometry, &mut disk.sectors[0])
    .unwrap();
    let original = disk.sectors;
    {
        let mut owner = mount(&mut disk);
        owner.register(id(1), OWNER).unwrap();
        assert_eq!(
            owner.open(
                id(1),
                "report",
                Access::ReadOnly,
                multipage_lookup(&mut Lookup::new())
            ),
            Err(Error::Lookup(volume_read::Error::Denied))
        );
        assert!(
            matches!(root_unlink_multipage(&mut owner, id(1), "report", &[], 8), Ok(namespace_edit::Outcome::Committed(commit)) if commit.checkpoint.root_lba == 23 && commit.checkpoint.generation == id(9))
        );
        assert_eq!((owner.device.writes, owner.device.flushes), (4, 2));
    }
    for lba in (1..40).filter(|&lba| !(21..24).contains(&lba)) {
        assert_eq!(disk.sectors[lba], original[lba], "retained block {lba}");
    }
    let recovered = crate::recover(&mut disk, &mut [0; WIDTH]).unwrap();
    assert_eq!(recovered.other.unwrap().generation, id(8));
    let mut owner = mount(&mut disk);
    owner.register(id(1), OWNER).unwrap();
    assert_eq!(
        owner.open(
            id(1),
            "report",
            Access::ReadOnly,
            multipage_lookup(&mut Lookup::new())
        ),
        Err(Error::Lookup(volume_read::Error::Missing))
    );
}

#[test]
fn multipage_root_unlink_leaves_empty_encoded_leaf_and_index_in_logical_order() {
    let mut disk = multipage_root_rename_disk();
    let geometry = disk.geometry();
    inode_index::encode(
        geometry,
        10,
        &[
            inode_index::Entry {
                inode: id(9),
                metadata_lba: 6,
            },
            inode_index::Entry {
                inode: id(10),
                metadata_lba: 17,
            },
            inode_index::Entry {
                inode: id(11),
                metadata_lba: 18,
            },
        ],
        &mut disk.sectors[10],
    )
    .unwrap();
    inode_index::encode(
        geometry,
        11,
        &[inode_index::Entry {
            inode: id(12),
            metadata_lba: 19,
        }],
        &mut disk.sectors[11],
    )
    .unwrap();
    let original = disk.sectors;
    {
        let mut owner = mount(&mut disk);
        owner.register(id(1), OWNER).unwrap();
        assert!(
            matches!(root_unlink_multipage(&mut owner, id(1), "zulu", &[], 8), Ok(namespace_edit::Outcome::Committed(commit)) if commit.checkpoint.root_lba == 14)
        );
        assert_eq!((owner.device.writes, owner.device.flushes), (4, 2));
    }
    for lba in (1..40).filter(|&lba| !(12..15).contains(&lba)) {
        assert_eq!(disk.sectors[lba], original[lba]);
    }
    let root = volume::Root::parse(geometry, 14, &disk.sectors[14]).unwrap();
    assert!(
        root.directory_extents()
            .eq([extent(16, 17), extent(4, 5), extent(12, 13)])
    );
    assert!(root.index_extents().eq([extent(10, 11), extent(13, 14)]));
    let leaf = directory::Directory::parse(&disk.sectors[12]).unwrap();
    assert_eq!(leaf.owner(), id(1));
    assert_eq!(leaf.entries().count(), 0);
    assert_eq!(
        inode_index::Index::parse(geometry, 13, &disk.sectors[13])
            .unwrap()
            .entries()
            .count(),
        0
    );
    let mut owner = mount(&mut disk);
    owner.register(id(1), OWNER).unwrap();
    assert_eq!(
        owner.open(
            id(1),
            "zulu",
            Access::ReadOnly,
            multipage_lookup(&mut Lookup::new())
        ),
        Err(Error::Lookup(volume_read::Error::Missing))
    );
    let report = owner
        .open(
            id(1),
            "report",
            Access::ReadOnly,
            multipage_lookup(&mut Lookup::new()),
        )
        .unwrap();
    let mut output = [0; 600];
    assert_eq!(
        owner.read(
            id(1),
            report,
            &mut output,
            multipage_lookup(&mut Lookup::new()),
            ReadScratch {
                inode: &mut [0; WIDTH],
                sector: &mut [0; WIDTH],
                limit: NonZeroU32::MIN
            }
        ),
        Ok(600)
    );
    assert!(
        output
            .iter()
            .enumerate()
            .all(|(index, byte)| *byte == (index as u8).wrapping_mul(17).wrapping_add(0x42))
    );
}

#[test]
fn multipage_root_unlink_rejects_directory_and_stale_exact_identity_without_writes() {
    let mut disk = multipage_root_rename_disk();
    let geometry = disk.geometry();
    directory::encode(
        id(1),
        &[Entry {
            name: "zulu",
            kind: Kind::Directory,
            inode: id(12),
        }],
        &mut disk.sectors[15],
    )
    .unwrap();
    volume::child::encode(
        geometry,
        19,
        volume::child::Metadata {
            directory: RootDirectory {
                inode: id(12),
                uid: OWNER.uid,
                gid: OWNER.gid,
                mode: 0o750,
            },
            parent: id(1),
        },
        &[],
        &mut disk.sectors[19],
    )
    .unwrap();
    let original = disk.sectors;
    let mut owner = mount(&mut disk);
    owner.register(id(1), OWNER).unwrap();
    assert_eq!(
        root_unlink_multipage(&mut owner, id(1), "zulu", &[], 8),
        Err(Error::Namespace(namespace_edit::Error::NotFile))
    );
    assert!(!owner.requires_recovery());
    assert_eq!(
        owner.edit_namespace(
            id(1),
            NamespaceRequest {
                name: "report",
                inode: id(99),
                change: namespace_edit::Change::Unlink
            },
            &[],
            namespace_edit::Scratch {
                nodes: &mut [inventory::Node::default(); 8],
                jobs: &mut [inventory::DirectoryJob::default(); 2],
                current_claims: &mut [EMPTY; 24],
                previous_claims: &mut [EMPTY; 24],
                root: &mut [0; WIDTH],
                leaf: &mut [0; WIDTH],
                index: &mut [0; WIDTH],
                new_leaf: &mut [0; WIDTH],
                new_index: &mut [0; WIDTH],
                transfer: &mut [0; WIDTH]
            },
            8
        ),
        Err(Error::Namespace(namespace_edit::Error::Stale))
    );
    assert!(owner.requires_recovery());
    assert_eq!((owner.device.writes, owner.device.flushes), (0, 0));
    assert_eq!(owner.device.sectors, original);
}

#[test]
fn multipage_root_unlink_budget_and_uncertain_root_flush_preserve_old_generation() {
    for (budget, fail_flush) in [(4, false), (8, true)] {
        let mut disk = multipage_root_rename_disk();
        let original = disk.sectors;
        disk.fail_flush = fail_flush;
        let previous;
        {
            let mut owner = mount(&mut disk);
            previous = owner.checkpoint();
            owner.register(id(1), OWNER).unwrap();
            let result = root_unlink_multipage(&mut owner, id(1), "report", &[], budget);
            if fail_flush {
                assert_eq!(
                    result,
                    Err(Error::Namespace(namespace_edit::Error::Publish(
                        crate::commit::Error::Device {
                            phase: crate::commit::Phase::RootFlush,
                            error: "flush refused"
                        }
                    )))
                );
                assert_eq!((owner.device.writes, owner.device.flushes), (3, 1));
                for lba in (0..40).filter(|&lba| !(12..15).contains(&lba)) {
                    assert_eq!(owner.device.sectors[lba], original[lba]);
                }
            } else {
                assert_eq!(
                    result,
                    Err(Error::Namespace(namespace_edit::Error::Inventory(
                        inventory::Error::Budget
                    )))
                );
                assert_eq!((owner.device.writes, owner.device.flushes), (0, 0));
                assert_eq!(owner.device.sectors, original);
            }
            assert!(owner.requires_recovery());
            assert_eq!(owner.checkpoint(), previous);
            assert_eq!(
                root_unlink_multipage(&mut owner, id(1), "report", &[], 8),
                Err(Error::RecoveryRequired)
            );
            owner.remove(id(1)).unwrap();
        }
        disk.fail_flush = false;
        assert_eq!(
            crate::recover(&mut disk, &mut [0; WIDTH])
                .unwrap()
                .checkpoint,
            previous
        );
        let mut owner = mount(&mut disk);
        owner.register(id(1), OWNER).unwrap();
        assert!(
            owner
                .open(
                    id(1),
                    "report",
                    Access::ReadOnly,
                    multipage_lookup(&mut Lookup::new())
                )
                .is_ok()
        );
    }
}

#[test]
fn multipage_root_unlink_short_stage_retires_without_recovery_io() {
    let mut disk = ShortDisk(multipage_root_rename_disk());
    let original = disk.0.sectors;
    let previous;
    {
        let mut owner = mount(&mut disk);
        previous = owner.checkpoint();
        owner.register(id(1), OWNER).unwrap();
        assert_eq!(
            root_unlink_multipage(&mut owner, id(1), "report", &[], 8),
            Err(Error::Namespace(
                namespace_edit::Error::UncertainShortWrite {
                    lba: 12,
                    actual: WIDTH - 1
                }
            ))
        );
        assert_eq!((owner.device.0.writes, owner.device.0.flushes), (1, 0));
        assert!(owner.requires_recovery());
        assert_eq!(owner.checkpoint(), previous);
        let reads = owner.device.0.reads;
        assert_eq!(
            root_unlink_multipage(&mut owner, id(1), "report", &[], 8),
            Err(Error::RecoveryRequired)
        );
        owner.remove(id(1)).unwrap();
        assert_eq!(owner.device.0.reads, reads);
    }
    for lba in (0..40).filter(|&lba| lba != 12) {
        assert_eq!(disk.0.sectors[lba], original[lba]);
    }
    assert_eq!(
        crate::recover(&mut disk, &mut [0; WIDTH])
            .unwrap()
            .checkpoint,
        previous
    );
}

fn root_create_multipage<D: WritableBlockDevice>(
    owner: &mut WritableMount<'_, D, 3, 2>,
    process: NonZeroU64,
    name: &str,
    pins: &[Extent],
    budget: u32,
) -> Result<namespace_edit::Outcome, Error<D::Error>> {
    owner.create_name(
        process,
        name,
        Creation::File { mode: 0o640 },
        pins,
        namespace_edit::Scratch {
            nodes: &mut [inventory::Node::default(); 8],
            jobs: &mut [inventory::DirectoryJob::default(); 2],
            current_claims: &mut [EMPTY; 24],
            previous_claims: &mut [EMPTY; 24],
            root: &mut [0; WIDTH],
            leaf: &mut [0; WIDTH],
            index: &mut [0; WIDTH],
            new_leaf: &mut [0; WIDTH],
            new_index: &mut [0; WIDTH],
            transfer: &mut [0; WIDTH],
        },
        budget,
    )
}

#[test]
fn multipage_root_create_preserves_both_trees_and_unique_ids_after_reopen() {
    let mut disk = multipage_root_rename_disk();
    for (name, generation, new_leaf, new_index, new_inode, new_root, expected_pages) in [
        ("aardvark", 9, 20, 21, 22, 23, [20, 4, 15]),
        ("zzzz", 10, 24, 25, 26, 27, [20, 4, 24]),
    ] {
        let original = disk.sectors;
        let counts = (disk.writes, disk.flushes);
        let previous;
        {
            let mut owner = mount(&mut disk);
            previous = owner.checkpoint();
            owner.register(id(1), OWNER).unwrap();
            owner.register(id(2), GROUP).unwrap();
            let guard = owner
                .open(
                    id(1),
                    "report",
                    Access::ReadOnly,
                    multipage_lookup(&mut Lookup::new()),
                )
                .unwrap();
            owner
                .seek(
                    id(1),
                    guard,
                    Seek::Absolute(75),
                    multipage_lookup(&mut Lookup::new()),
                )
                .unwrap();
            assert_eq!(
                root_create_multipage(&mut owner, id(2), name, &[], 8),
                Err(Error::Namespace(namespace_edit::Error::Denied))
            );
            assert_eq!(
                root_create_multipage(&mut owner, id(1), "report", &[], 8),
                Err(Error::Namespace(namespace_edit::Error::Exists))
            );
            assert_eq!(
                root_create_multipage(
                    &mut owner,
                    id(1),
                    name,
                    &[extent(12, 15), extent(20, 40)],
                    8
                ),
                Err(Error::Namespace(namespace_edit::Error::Full))
            );
            assert_eq!((owner.device.writes, owner.device.flushes), counts);
            assert_eq!(owner.device.sectors, original);
            assert!(!owner.requires_recovery());
            assert!(
                matches!(root_create_multipage(&mut owner, id(1), name, &[], 8), Ok(namespace_edit::Outcome::Committed(commit)) if commit.checkpoint.generation == id(generation) && commit.checkpoint.root_lba == new_root)
            );
            assert_eq!(
                (
                    owner.device.writes - counts.0,
                    owner.device.flushes - counts.1
                ),
                (5, 2)
            );
            let handle = owner.handle(id(1), guard).unwrap().2;
            assert_eq!(
                (handle.name(), handle.inode, handle.access, handle.cursor),
                ("report", id(9), Access::ReadOnly, 75)
            );
            let descriptor = owner
                .open(
                    id(1),
                    name,
                    Access::ReadWrite,
                    multipage_lookup(&mut Lookup::new()),
                )
                .unwrap();
            assert_eq!(
                owner.handle(id(1), descriptor).unwrap().2.inode,
                native_id(generation)
            );
            let mut data = [0x23];
            assert_eq!(
                owner.read(
                    id(1),
                    descriptor,
                    &mut data,
                    multipage_lookup(&mut Lookup::new()),
                    ReadScratch {
                        inode: &mut [0; WIDTH],
                        sector: &mut [0; WIDTH],
                        limit: NonZeroU32::MIN
                    }
                ),
                Ok(0)
            );
            assert_eq!(data, [0x23]);
        }
        let slot = (generation - 9) as usize;
        for lba in (0..40)
            .filter(|&lba| lba != slot && !(new_leaf as usize..=new_root as usize).contains(&lba))
        {
            assert_eq!(disk.sectors[lba], original[lba]);
        }
        let geometry = disk.geometry();
        let root =
            volume::Root::parse(geometry, new_root, &disk.sectors[new_root as usize]).unwrap();
        assert!(
            root.directory_extents()
                .flat_map(|value| value.start..value.end)
                .eq(expected_pages)
        );
        assert!(
            root.index_extents()
                .flat_map(|value| value.start..value.end)
                .eq([10, new_index])
        );
        let leaf = directory::Directory::parse(&disk.sectors[new_leaf as usize]).unwrap();
        assert_eq!(leaf.lookup(name).unwrap().inode, native_id(generation));
        let index =
            inode_index::Index::parse(geometry, new_index, &disk.sectors[new_index as usize])
                .unwrap();
        assert_eq!(index.lookup(native_id(generation)), Some(new_inode));
        let file =
            inode::Inode::parse(geometry, new_inode, &disk.sectors[new_inode as usize]).unwrap();
        assert_eq!(
            file.metadata(),
            inode::Metadata {
                inode: native_id(generation),
                len_bytes: 0,
                uid: OWNER.uid,
                gid: OWNER.gid,
                mode: 0o640
            }
        );
        assert_eq!(file.extents().count(), 0);
        assert_eq!(
            crate::recover(&mut disk, &mut [0; WIDTH])
                .unwrap()
                .other
                .unwrap(),
            previous
        );
    }
    let mut owner = mount(&mut disk);
    owner.register(id(1), OWNER).unwrap();
    for (name, identity) in [("aardvark", native_id(9)), ("zzzz", native_id(10))] {
        let descriptor = owner
            .open(
                id(1),
                name,
                Access::ReadOnly,
                multipage_lookup(&mut Lookup::new()),
            )
            .unwrap();
        assert_eq!(owner.handle(id(1), descriptor).unwrap().2.inode, identity);
        assert_eq!(
            owner.seek(
                id(1),
                descriptor,
                Seek::End(0),
                multipage_lookup(&mut Lookup::new())
            ),
            Ok(0)
        );
        owner.close(id(1), descriptor).unwrap();
    }
}

#[test]
fn multipage_root_create_reuses_empty_trailing_pages_in_order() {
    let mut disk = multipage_root_rename_disk();
    let geometry = disk.geometry();
    directory::encode(
        id(1),
        &[
            Entry {
                name: "report",
                kind: Kind::File,
                inode: id(9),
            },
            Entry {
                name: "spare",
                kind: Kind::File,
                inode: id(11),
            },
            Entry {
                name: "zulu",
                kind: Kind::File,
                inode: id(12),
            },
        ],
        &mut disk.sectors[4],
    )
    .unwrap();
    directory::encode(id(1), &[], &mut disk.sectors[15]).unwrap();
    inode_index::encode(
        geometry,
        10,
        &[
            inode_index::Entry {
                inode: id(9),
                metadata_lba: 6,
            },
            inode_index::Entry {
                inode: id(10),
                metadata_lba: 17,
            },
            inode_index::Entry {
                inode: id(11),
                metadata_lba: 18,
            },
            inode_index::Entry {
                inode: id(12),
                metadata_lba: 19,
            },
        ],
        &mut disk.sectors[10],
    )
    .unwrap();
    inode_index::encode(geometry, 11, &[], &mut disk.sectors[11]).unwrap();
    let original = disk.sectors;
    {
        let mut owner = mount(&mut disk);
        owner.register(id(1), OWNER).unwrap();
        assert!(
            matches!(root_create_multipage(&mut owner, id(1), "zzzz", &[], 8), Ok(namespace_edit::Outcome::Committed(commit)) if commit.checkpoint.root_lba == 23)
        );
        assert_eq!((owner.device.writes, owner.device.flushes), (5, 2));
    }
    for lba in (1..40).filter(|&lba| !(20..24).contains(&lba)) {
        assert_eq!(disk.sectors[lba], original[lba]);
    }
    let root = volume::Root::parse(geometry, 23, &disk.sectors[23]).unwrap();
    assert!(
        root.directory_extents()
            .flat_map(|extent| extent.start..extent.end)
            .eq([16, 4, 20])
    );
    assert!(
        root.index_extents()
            .flat_map(|extent| extent.start..extent.end)
            .eq([10, 21])
    );
    assert_eq!(
        directory::Directory::parse(&disk.sectors[20])
            .unwrap()
            .entries()
            .count(),
        1
    );
    assert_eq!(
        inode_index::Index::parse(geometry, 21, &disk.sectors[21])
            .unwrap()
            .lookup(native_id(9)),
        Some(22)
    );
    let mut owner = mount(&mut disk);
    owner.register(id(1), OWNER).unwrap();
    assert!(
        owner
            .open(
                id(1),
                "zzzz",
                Access::ReadOnly,
                multipage_lookup(&mut Lookup::new())
            )
            .is_ok()
    );
}

#[test]
fn multipage_root_create_rejects_identity_collisions_in_live_current_and_peer_trees() {
    let mut disk = multipage_root_rename_disk();
    let geometry = disk.geometry();
    let directory = volume::Root::parse(geometry, 2, &disk.sectors[2])
        .unwrap()
        .directory;
    directory::encode(
        id(1),
        &[Entry {
            name: "imported",
            kind: Kind::File,
            inode: native_id(9),
        }],
        &mut disk.sectors[12],
    )
    .unwrap();
    inode_index::encode(
        geometry,
        13,
        &[inode_index::Entry {
            inode: native_id(9),
            metadata_lba: 14,
        }],
        &mut disk.sectors[13],
    )
    .unwrap();
    inode::encode(
        geometry,
        14,
        inode::Metadata {
            inode: native_id(9),
            len_bytes: 0,
            uid: OWNER.uid,
            gid: OWNER.gid,
            mode: 0o640,
        },
        &[],
        &mut disk.sectors[14],
    )
    .unwrap();
    volume::encode(
        geometry,
        2,
        directory,
        &[extent(12, 13)],
        &[extent(13, 14)],
        &mut disk.sectors[2],
    )
    .unwrap();
    Checkpoint {
        volume: VOLUME,
        generation: id(7),
        root_lba: 2,
        root_checksum: root_checksum(&disk.sectors[2]),
    }
    .encode(geometry, &mut disk.sectors[0])
    .unwrap();
    let original = disk.sectors;
    let mut owner = mount(&mut disk);
    owner.register(id(1), OWNER).unwrap();
    owner.register(id(2), OWNER).unwrap();
    let held = owner
        .open(
            id(2),
            "report",
            Access::ReadOnly,
            multipage_lookup(&mut Lookup::new()),
        )
        .unwrap();
    for (identity, close) in [(id(9), false), (id(9), true), (id(1), false)] {
        if close {
            owner.close(id(2), held).unwrap();
        }
        assert_eq!(
            owner.edit_namespace(
                id(1),
                NamespaceRequest {
                    name: "fresh",
                    inode: identity,
                    change: namespace_edit::Change::Create { mode: 0o640 }
                },
                &[],
                namespace_edit::Scratch {
                    nodes: &mut [inventory::Node::default(); 8],
                    jobs: &mut [inventory::DirectoryJob::default(); 2],
                    current_claims: &mut [EMPTY; 24],
                    previous_claims: &mut [EMPTY; 24],
                    root: &mut [0; WIDTH],
                    leaf: &mut [0; WIDTH],
                    index: &mut [0; WIDTH],
                    new_leaf: &mut [0; WIDTH],
                    new_index: &mut [0; WIDTH],
                    transfer: &mut [0; WIDTH]
                },
                8
            ),
            Err(Error::Namespace(namespace_edit::Error::InodeInUse(
                identity
            )))
        );
    }
    assert_eq!(
        root_create_multipage(&mut owner, id(1), "fresh", &[], 8),
        Err(Error::Namespace(namespace_edit::Error::InodeInUse(
            native_id(9)
        )))
    );
    assert!(!owner.requires_recovery());
    assert_eq!((owner.device.writes, owner.device.flushes), (0, 0));
    assert_eq!(owner.device.sectors, original);
}

#[test]
fn multipage_root_create_budget_and_unacknowledged_publication_leave_retained_snapshots() {
    for (budget, fail_flush) in [(4, false), (8, true)] {
        let mut disk = multipage_root_rename_disk();
        let original = disk.sectors;
        disk.fail_flush = fail_flush;
        let previous;
        {
            let mut owner = mount(&mut disk);
            previous = owner.checkpoint();
            owner.register(id(1), OWNER).unwrap();
            let result = root_create_multipage(&mut owner, id(1), "fresh", &[], budget);
            if fail_flush {
                assert_eq!(
                    result,
                    Err(Error::Namespace(namespace_edit::Error::Publish(
                        crate::commit::Error::Device {
                            phase: crate::commit::Phase::RootFlush,
                            error: "flush refused"
                        }
                    )))
                );
                assert_eq!((owner.device.writes, owner.device.flushes), (4, 1));
                for lba in (0..40).filter(|&lba| !(20..24).contains(&lba)) {
                    assert_eq!(owner.device.sectors[lba], original[lba]);
                }
            } else {
                assert_eq!(
                    result,
                    Err(Error::Namespace(namespace_edit::Error::Inventory(
                        inventory::Error::Budget
                    )))
                );
                assert_eq!((owner.device.writes, owner.device.flushes), (0, 0));
                assert_eq!(owner.device.sectors, original);
            }
            assert!(owner.requires_recovery());
            assert_eq!(owner.checkpoint(), previous);
            assert_eq!(
                root_create_multipage(&mut owner, id(1), "fresh", &[], 8),
                Err(Error::RecoveryRequired)
            );
            owner.remove(id(1)).unwrap();
        }
        disk.fail_flush = false;
        assert_eq!(
            crate::recover(&mut disk, &mut [0; WIDTH])
                .unwrap()
                .checkpoint,
            previous
        );
        let mut owner = mount(&mut disk);
        owner.register(id(1), OWNER).unwrap();
        assert_eq!(
            owner.open(
                id(1),
                "fresh",
                Access::ReadOnly,
                multipage_lookup(&mut Lookup::new())
            ),
            Err(Error::Lookup(volume_read::Error::Missing))
        );
        assert!(matches!(
            root_create_multipage(&mut owner, id(1), "fresh", &[], 8),
            Ok(namespace_edit::Outcome::Committed(_))
        ));
    }
}

#[test]
fn multipage_root_create_short_inode_stage_never_publishes_name() {
    let mut disk = ShortDisk(multipage_root_rename_disk());
    let original = disk.0.sectors;
    let previous;
    {
        let mut owner = mount(&mut disk);
        previous = owner.checkpoint();
        owner.register(id(1), OWNER).unwrap();
        assert_eq!(
            root_create_multipage(&mut owner, id(1), "fresh", &[], 8),
            Err(Error::Namespace(
                namespace_edit::Error::UncertainShortWrite {
                    lba: 22,
                    actual: WIDTH - 1
                }
            ))
        );
        assert_eq!((owner.device.0.writes, owner.device.0.flushes), (1, 0));
        assert_eq!(owner.checkpoint(), previous);
        assert!(owner.requires_recovery());
        owner.remove(id(1)).unwrap();
    }
    for lba in (0..40).filter(|&lba| lba != 22) {
        assert_eq!(disk.0.sectors[lba], original[lba]);
    }
    assert_eq!(
        crate::recover(&mut disk, &mut [0; WIDTH])
            .unwrap()
            .checkpoint,
        previous
    );
}

fn wide_root_create_disk(trailing_empty: bool) -> Disk<80> {
    let mut disk = Disk {
        sectors: [[0; WIDTH]; 80],
        reads: 0,
        read_fault: None,
        writes: 0,
        flushes: 0,
        fail_flush: false,
    };
    let geometry = disk.geometry();
    let names: [[u8; 4]; 30] = core::array::from_fn(|index| {
        [
            b'f',
            b'0',
            b'0' + (index / 10) as u8,
            b'0' + (index % 10) as u8,
        ]
    });
    let leaf_entries: [Entry<'_>; 30] = core::array::from_fn(|index| Entry {
        name: core::str::from_utf8(&names[index]).unwrap(),
        kind: Kind::File,
        inode: id(10 + index as u64),
    });
    directory::encode(id(1), &leaf_entries[..15], &mut disk.sectors[4]).unwrap();
    directory::encode(id(1), &leaf_entries[15..], &mut disk.sectors[5]).unwrap();
    let index_entries: [inode_index::Entry; 30] =
        core::array::from_fn(|index| inode_index::Entry {
            inode: id(10 + index as u64),
            metadata_lba: 10 + index as u64,
        });
    inode_index::encode(geometry, 6, &index_entries[..1], &mut disk.sectors[6]).unwrap();
    inode_index::encode(geometry, 7, &index_entries[1..], &mut disk.sectors[7]).unwrap();
    if trailing_empty {
        inode_index::encode(geometry, 8, &[], &mut disk.sectors[8]).unwrap();
    }
    for entry in index_entries {
        inode::encode(
            geometry,
            entry.metadata_lba,
            inode::Metadata {
                inode: entry.inode,
                len_bytes: 0,
                uid: OWNER.uid,
                gid: OWNER.gid,
                mode: 0o640,
            },
            &[],
            &mut disk.sectors[entry.metadata_lba as usize],
        )
        .unwrap();
    }
    let root = RootDirectory {
        inode: id(1),
        uid: OWNER.uid,
        gid: OWNER.gid,
        mode: 0o750,
    };
    for (slot, lba) in [(0, 2), (1, 3)] {
        volume::encode(
            geometry,
            lba,
            root,
            &[extent(4, 6)],
            &[extent(6, if trailing_empty { 9 } else { 8 })],
            &mut disk.sectors[lba as usize],
        )
        .unwrap();
        Checkpoint {
            volume: VOLUME,
            generation: id(7 + slot as u64),
            root_lba: lba,
            root_checksum: root_checksum(&disk.sectors[lba as usize]),
        }
        .encode(geometry, &mut disk.sectors[slot])
        .unwrap();
    }
    disk
}

fn mount_wide_root<D: WritableBlockDevice>(disk: &mut D, budget: u32) -> WritableMount<'_, D, 3, 2>
where
    D::Error: core::fmt::Debug,
{
    WritableMount::mount(
        disk,
        VOLUME,
        &mut [0; WIDTH],
        inventory::Scratch {
            nodes: &mut [inventory::Node::default(); 40],
            jobs: &mut [inventory::DirectoryJob::default(); 2],
            claims: &mut [EMPTY; 60],
            root: &mut [0; WIDTH],
            leaf: &mut [0; WIDTH],
            inode: &mut [0; WIDTH],
        },
        budget,
    )
    .unwrap()
}

fn wide_create<D: WritableBlockDevice>(
    owner: &mut WritableMount<'_, D, 3, 2>,
    name: &str,
    pins: &[Extent],
    budget: u32,
) -> Result<namespace_edit::Outcome, Error<D::Error>> {
    owner.create_name(
        id(1),
        name,
        Creation::File { mode: 0o640 },
        pins,
        namespace_edit::Scratch {
            nodes: &mut [inventory::Node::default(); 40],
            jobs: &mut [inventory::DirectoryJob::default(); 2],
            current_claims: &mut [EMPTY; 60],
            previous_claims: &mut [EMPTY; 60],
            root: &mut [0; WIDTH],
            leaf: &mut [0; WIDTH],
            index: &mut [0; WIDTH],
            new_leaf: &mut [0; WIDTH],
            new_index: &mut [0; WIDTH],
            transfer: &mut [0; WIDTH],
        },
        budget,
    )
}

#[test]
fn multipage_root_create_grows_full_global_index_and_keeps_empty_tail_fast_path() {
    for trailing_empty in [false, true] {
        let mut disk = wide_root_create_disk(trailing_empty);
        let original = disk.sectors;
        let previous;
        let root_lba = if trailing_empty { 43 } else { 44 };
        {
            let mut owner = mount_wide_root(&mut disk, 8);
            previous = owner.checkpoint();
            owner.register(id(1), OWNER).unwrap();
            assert!(
                matches!(wide_create(&mut owner, "zzzz", &[], 8), Ok(namespace_edit::Outcome::Committed(commit)) if commit.checkpoint.root_lba == root_lba && commit.checkpoint.generation == id(9))
            );
            assert_eq!(
                (owner.device.writes, owner.device.flushes),
                (if trailing_empty { 5 } else { 6 }, 2)
            );
        }
        for lba in (1..80).filter(|&lba| !(40..=root_lba as usize).contains(&lba)) {
            assert_eq!(disk.sectors[lba], original[lba]);
        }
        assert_eq!(
            crate::recover(&mut disk, &mut [0; WIDTH])
                .unwrap()
                .other
                .unwrap(),
            previous
        );
        let geometry = disk.geometry();
        let root =
            volume::Root::parse(geometry, root_lba, &disk.sectors[root_lba as usize]).unwrap();
        assert!(
            root.directory_extents()
                .flat_map(|value| value.start..value.end)
                .eq([4, 40])
        );
        let first = inode_index::Index::parse(geometry, 41, &disk.sectors[41]).unwrap();
        if trailing_empty {
            assert!(
                root.index_extents()
                    .flat_map(|value| value.start..value.end)
                    .eq([6, 7, 41])
            );
            assert_eq!(first.entries().count(), 1);
            assert_eq!(first.lookup(native_id(9)), Some(42));
        } else {
            assert!(
                root.index_extents()
                    .flat_map(|value| value.start..value.end)
                    .eq([6, 41, 42])
            );
            assert!(
                first
                    .entries()
                    .map(|entry| (entry.inode, entry.metadata_lba))
                    .eq((11..26).map(|value| (id(value), value)))
            );
            let second = inode_index::Index::parse(geometry, 42, &disk.sectors[42]).unwrap();
            assert_eq!(second.entries().count(), 15);
            assert!(
                second
                    .entries()
                    .map(|entry| (entry.inode, entry.metadata_lba))
                    .eq((26..40)
                        .map(|value| (id(value), value))
                        .chain(core::iter::once((native_id(9), 43))))
            );
        }
        assert_eq!(
            inode_index::Index::parse(geometry, 7, &disk.sectors[7])
                .unwrap()
                .entries()
                .count(),
            29
        );
        let mut owner = mount_wide_root(&mut disk, 8);
        owner.register(id(1), OWNER).unwrap();
        let descriptor = owner
            .open(
                id(1),
                "zzzz",
                Access::ReadOnly,
                LookupScratch {
                    root: &mut [0; WIDTH],
                    path: PathScratch {
                        extents: &mut [EMPTY; 4],
                        index: &mut [None; 40],
                        sector: &mut [0; WIDTH],
                        inode: &mut [0; WIDTH],
                    },
                    limits: Limits {
                        directory_blocks: NonZeroU32::new(2).unwrap(),
                        index_blocks: NonZeroU32::new(3).unwrap(),
                        data_transfer: NonZeroU32::MIN,
                    },
                },
            )
            .unwrap();
        assert_eq!(
            owner.handle(id(1), descriptor).unwrap().2.inode,
            native_id(9)
        );
    }
}

#[test]
fn multipage_root_create_index_growth_needs_fifth_free_sector_and_extra_budget() {
    for (pins, budget, expected) in [
        (&[extent(44, 80)][..], 8, namespace_edit::Error::Full),
        (
            &[][..],
            4,
            namespace_edit::Error::Inventory(inventory::Error::Budget),
        ),
    ] {
        let mut disk = wide_root_create_disk(false);
        let original = disk.sectors;
        let mut owner = mount_wide_root(&mut disk, 8);
        owner.register(id(1), OWNER).unwrap();
        assert_eq!(
            wide_create(&mut owner, "zzzz", pins, budget),
            Err(Error::Namespace(expected))
        );
        assert_eq!((owner.device.writes, owner.device.flushes), (0, 0));
        assert_eq!(owner.device.sectors, original);
    }
}

#[test]
fn multipage_root_create_index_growth_refuses_full_root_extent_table_before_staging() {
    let mut disk = wide_root_create_disk(false);
    let geometry = disk.geometry();
    let root = volume::Root::parse(geometry, 3, &disk.sectors[3])
        .unwrap()
        .directory;
    // Twenty-seven leaf extents plus one two-page index extent occupy the
    // full v1 descriptor. Growing only its terminal index page would need
    // another extent even though storage and traversal budget remain ample.
    let leaves: [Extent; 27] = core::array::from_fn(|position| {
        let lba = if position < 2 {
            4 + position as u64
        } else {
            38 + position as u64
        };
        extent(lba, lba + 1)
    });
    for lba in 40..65 {
        directory::encode(id(1), &[], &mut disk.sectors[lba]).unwrap();
    }
    for (slot, lba) in [(0, 2), (1, 3)] {
        volume::encode(
            geometry,
            lba,
            root,
            &leaves,
            &[extent(6, 8)],
            &mut disk.sectors[lba as usize],
        )
        .unwrap();
        Checkpoint {
            volume: VOLUME,
            generation: id(7 + slot as u64),
            root_lba: lba,
            root_checksum: root_checksum(&disk.sectors[lba as usize]),
        }
        .encode(geometry, &mut disk.sectors[slot])
        .unwrap();
    }
    let original = disk.sectors;
    let mut owner = mount_wide_root(&mut disk, 32);
    owner.register(id(1), OWNER).unwrap();
    assert_eq!(
        wide_create(&mut owner, "zzzz", &[], 32),
        Err(Error::Namespace(namespace_edit::Error::Root(
            volume::Error::Full
        )))
    );
    assert_eq!((owner.device.writes, owner.device.flushes), (0, 0));
    assert_eq!(owner.device.sectors, original);
}

struct SplitShortDisk(Disk<80>, u64);
impl BlockDevice for SplitShortDisk {
    type Error = &'static str;
    fn geometry(&self) -> Geometry {
        self.0.geometry()
    }
    fn read_blocks(&mut self, range: Range<u64>, data: &mut [u8]) -> Result<usize, Self::Error> {
        self.0.read_blocks(range, data)
    }
}
impl WritableBlockDevice for SplitShortDisk {
    fn write_block(&mut self, lba: u64, data: &[u8]) -> Result<usize, Self::Error> {
        let actual = self.0.write_block(lba, data)?;
        Ok(actual - usize::from(lba == self.1))
    }
    fn flush(&mut self) -> Result<(), Self::Error> {
        self.0.flush()
    }
}

#[test]
fn multipage_root_create_index_growth_stops_on_short_second_index_page() {
    let mut disk = SplitShortDisk(wide_root_create_disk(false), 42);
    let original = disk.0.sectors;
    let previous;
    {
        let mut owner = mount_wide_root(&mut disk, 8);
        previous = owner.checkpoint();
        owner.register(id(1), OWNER).unwrap();
        assert_eq!(
            wide_create(&mut owner, "zzzz", &[], 8),
            Err(Error::Namespace(
                namespace_edit::Error::UncertainShortWrite {
                    lba: 42,
                    actual: WIDTH - 1
                }
            ))
        );
        assert_eq!((owner.device.0.writes, owner.device.0.flushes), (4, 0));
        assert_eq!(owner.checkpoint(), previous);
        assert!(owner.requires_recovery());
        assert_eq!(
            wide_create(&mut owner, "zzzz", &[], 8),
            Err(Error::RecoveryRequired)
        );
        owner.remove(id(1)).unwrap();
    }
    for lba in (0..80).filter(|&lba| !(40..44).contains(&lba)) {
        assert_eq!(disk.0.sectors[lba], original[lba]);
    }
    assert_eq!(
        crate::recover(&mut disk, &mut [0; WIDTH])
            .unwrap()
            .checkpoint,
        previous
    );
}

#[test]
fn multipage_root_create_index_growth_root_flush_failure_preserves_both_checkpoints() {
    let mut disk = wide_root_create_disk(false);
    let original = disk.sectors;
    disk.fail_flush = true;
    let previous;
    {
        let mut owner = mount_wide_root(&mut disk, 8);
        previous = owner.checkpoint();
        owner.register(id(1), OWNER).unwrap();
        assert_eq!(
            wide_create(&mut owner, "zzzz", &[], 8),
            Err(Error::Namespace(namespace_edit::Error::Publish(
                crate::commit::Error::Device {
                    phase: crate::commit::Phase::RootFlush,
                    error: "flush refused"
                }
            )))
        );
        assert_eq!((owner.device.writes, owner.device.flushes), (5, 1));
        assert_eq!(owner.checkpoint(), previous);
        assert!(owner.requires_recovery());
        owner.remove(id(1)).unwrap();
    }
    for lba in (0..80).filter(|&lba| !(40..45).contains(&lba)) {
        assert_eq!(disk.sectors[lba], original[lba]);
    }
    disk.fail_flush = false;
    assert_eq!(
        crate::recover(&mut disk, &mut [0; WIDTH])
            .unwrap()
            .checkpoint,
        previous
    );
    let mut owner = mount_wide_root(&mut disk, 8);
    owner.register(id(1), OWNER).unwrap();
    assert!(matches!(
        wide_create(&mut owner, "zzzz", &[], 8),
        Ok(namespace_edit::Outcome::Committed(_))
    ));
}

#[test]
fn multipage_root_create_trusted_id_uses_selected_earlier_index_page() {
    let mut disk = wide_root_create_disk(false);
    let original = disk.sectors;
    {
        let mut owner = mount_wide_root(&mut disk, 8);
        owner.register(id(1), OWNER).unwrap();
        let result = owner.edit_namespace(
            id(1),
            NamespaceRequest {
                name: "aardvark",
                inode: id(9),
                change: namespace_edit::Change::Create { mode: 0o600 },
            },
            &[],
            namespace_edit::Scratch {
                nodes: &mut [inventory::Node::default(); 40],
                jobs: &mut [inventory::DirectoryJob::default(); 2],
                current_claims: &mut [EMPTY; 60],
                previous_claims: &mut [EMPTY; 60],
                root: &mut [0; WIDTH],
                leaf: &mut [0; WIDTH],
                index: &mut [0; WIDTH],
                new_leaf: &mut [0; WIDTH],
                new_index: &mut [0; WIDTH],
                transfer: &mut [0; WIDTH],
            },
            8,
        );
        assert!(
            matches!(result, Ok(namespace_edit::Outcome::Committed(commit)) if commit.checkpoint.root_lba == 43)
        );
        assert_eq!((owner.device.writes, owner.device.flushes), (5, 2));
    }
    for lba in (1..80).filter(|&lba| !(40..44).contains(&lba)) {
        assert_eq!(disk.sectors[lba], original[lba]);
    }
    let geometry = disk.geometry();
    let root = volume::Root::parse(geometry, 43, &disk.sectors[43]).unwrap();
    assert!(
        root.directory_extents()
            .flat_map(|value| value.start..value.end)
            .eq([40, 5])
    );
    assert!(
        root.index_extents()
            .flat_map(|value| value.start..value.end)
            .eq([41, 7])
    );
    let index = inode_index::Index::parse(geometry, 41, &disk.sectors[41]).unwrap();
    assert!(
        index
            .entries()
            .map(|record| record.inode)
            .eq([id(9), id(10)])
    );
    assert_eq!(index.lookup(id(9)), Some(42));
    let mut owner = mount_wide_root(&mut disk, 8);
    owner.register(id(1), OWNER).unwrap();
    let descriptor = owner
        .open(
            id(1),
            "aardvark",
            Access::ReadOnly,
            LookupScratch {
                root: &mut [0; WIDTH],
                path: PathScratch {
                    extents: &mut [EMPTY; 4],
                    index: &mut [None; 40],
                    sector: &mut [0; WIDTH],
                    inode: &mut [0; WIDTH],
                },
                limits: Limits {
                    directory_blocks: NonZeroU32::new(2).unwrap(),
                    index_blocks: NonZeroU32::new(2).unwrap(),
                    data_transfer: NonZeroU32::MIN,
                },
            },
        )
        .unwrap();
    assert_eq!(owner.handle(id(1), descriptor).unwrap().2.inode, id(9));
}

fn root_rename_multipage<D: WritableBlockDevice>(
    owner: &mut WritableMount<'_, D, 3, 2>,
    process: NonZeroU64,
    descriptor: usize,
    destination: &str,
    pins: &[Extent],
    budget: u32,
) -> Result<namespace_edit::Outcome, Error<D::Error>> {
    owner.rename_open(
        process,
        descriptor,
        destination,
        pins,
        namespace_edit::Scratch {
            nodes: &mut [inventory::Node::default(); 8],
            jobs: &mut [inventory::DirectoryJob::default(); 2],
            current_claims: &mut [EMPTY; 24],
            previous_claims: &mut [EMPTY; 24],
            root: &mut [0; WIDTH],
            leaf: &mut [0; WIDTH],
            index: &mut [0; WIDTH],
            new_leaf: &mut [0; WIDTH],
            new_index: &mut [0; WIDTH],
            transfer: &mut [0; WIDTH],
        },
        budget,
    )
}

#[test]
fn multipage_root_rename_moves_files_in_logical_order_and_reopens() {
    for (source, destination, identity, pages, root_lba) in [
        ("report", "ribbon", 9, [16, 12, 15], 13),
        ("report", "aardvark", 9, [13, 12, 15], 14),
        ("report", "zzzz", 9, [16, 12, 13], 14),
        ("apple", "zzzz", 10, [12, 4, 13], 14),
    ] {
        let mut disk = multipage_root_rename_disk();
        let original = disk.sectors;
        let checkpoint;
        {
            let mut owner = mount(&mut disk);
            owner.register(id(1), OWNER).unwrap();
            owner.register(id(2), OWNER).unwrap();
            owner.register(id(3), GROUP).unwrap();
            let reader = owner
                .open(
                    id(1),
                    source,
                    Access::ReadOnly,
                    multipage_lookup(&mut Lookup::new()),
                )
                .unwrap();
            let writer = owner
                .open(
                    id(2),
                    source,
                    Access::WriteOnly,
                    multipage_lookup(&mut Lookup::new()),
                )
                .unwrap();
            let group = owner
                .open(
                    id(3),
                    source,
                    Access::ReadOnly,
                    multipage_lookup(&mut Lookup::new()),
                )
                .unwrap();
            owner
                .seek(
                    id(1),
                    reader,
                    Seek::Absolute(75),
                    multipage_lookup(&mut Lookup::new()),
                )
                .unwrap();
            owner
                .seek(
                    id(2),
                    writer,
                    Seek::Absolute(510),
                    multipage_lookup(&mut Lookup::new()),
                )
                .unwrap();
            assert_eq!(
                root_rename_multipage(&mut owner, id(3), group, destination, &[], 8),
                Err(Error::Namespace(namespace_edit::Error::Denied))
            );
            assert_eq!(
                root_rename_multipage(&mut owner, id(1), reader, "spare", &[], 8),
                Err(Error::Namespace(namespace_edit::Error::Exists))
            );
            assert_eq!(
                root_rename_multipage(&mut owner, id(1), reader, source, &[], 8),
                Ok(namespace_edit::Outcome::Unchanged)
            );
            assert_eq!(
                root_rename_multipage(
                    &mut owner,
                    id(1),
                    reader,
                    destination,
                    &[extent(12, 15), extent(20, 40)],
                    8
                ),
                Err(Error::Namespace(namespace_edit::Error::Full))
            );
            assert_eq!((owner.device.writes, owner.device.flushes), (0, 0));
            assert_eq!(owner.device.sectors, original);
            assert!(!owner.requires_recovery());
            assert!(
                matches!(root_rename_multipage(&mut owner, id(1), reader, destination, &[], 8),
                Ok(namespace_edit::Outcome::Committed(commit))
                    if commit.slot == 0 && commit.checkpoint.generation == id(9)
                        && commit.checkpoint.root_lba == root_lba)
            );
            checkpoint = owner.checkpoint();
            assert_eq!(
                (owner.device.writes, owner.device.flushes),
                (if root_lba == 13 { 3 } else { 4 }, 2)
            );
            for lba in (1..40).filter(|&lba| !(12..=root_lba as usize).contains(&lba)) {
                assert_eq!(owner.device.sectors[lba], original[lba]);
            }
            for (process, descriptor, access, cursor) in [
                (id(1), reader, Access::ReadOnly, 75),
                (id(2), writer, Access::WriteOnly, 510),
                (id(3), group, Access::ReadOnly, 0),
            ] {
                let handle = owner.handle(process, descriptor).unwrap().2;
                assert_eq!(
                    (handle.name(), handle.inode, handle.access, handle.cursor),
                    (destination, id(identity), access, cursor)
                );
            }
            let root = volume::Root::parse(
                owner.geometry,
                root_lba,
                &owner.device.sectors[root_lba as usize],
            )
            .unwrap();
            assert!(
                root.directory_extents()
                    .flat_map(|extent| extent.start..extent.end)
                    .eq(pages)
            );
            assert!(root.index_extents().eq([extent(10, 12)]));
            if source == "apple" {
                assert!(
                    directory::Directory::parse(&owner.device.sectors[12])
                        .unwrap()
                        .entries()
                        .next()
                        .is_none()
                );
            }
        }
        let recovered = crate::recover(&mut disk, &mut [0; WIDTH]).unwrap();
        assert_eq!(recovered.checkpoint, checkpoint);
        assert_eq!(recovered.other.unwrap().generation, id(8));
        let mut owner = mount(&mut disk);
        owner.register(id(1), OWNER).unwrap();
        assert_eq!(
            owner.open(
                id(1),
                source,
                Access::ReadOnly,
                multipage_lookup(&mut Lookup::new())
            ),
            Err(Error::Lookup(volume_read::Error::Missing))
        );
        let renamed = owner
            .open(
                id(1),
                destination,
                Access::ReadOnly,
                multipage_lookup(&mut Lookup::new()),
            )
            .unwrap();
        let mut bytes = [0x23; 601];
        let expected_length = if source == "report" { 600 } else { 0 };
        assert_eq!(
            owner.read(
                id(1),
                renamed,
                &mut bytes,
                multipage_lookup(&mut Lookup::new()),
                ReadScratch {
                    inode: &mut [0; WIDTH],
                    sector: &mut [0; WIDTH],
                    limit: NonZeroU32::MIN
                }
            ),
            Ok(expected_length)
        );
        assert!(
            bytes[..expected_length]
                .iter()
                .enumerate()
                .all(|(i, &byte)| byte == (i as u8).wrapping_mul(17).wrapping_add(0x42))
        );
        assert!(bytes[expected_length..].iter().all(|&byte| byte == 0x23));
        owner.close(id(1), renamed).unwrap();
        let spare = owner
            .open(
                id(1),
                "spare",
                Access::ReadOnly,
                multipage_lookup(&mut Lookup::new()),
            )
            .unwrap();
        assert_eq!(
            owner.seek(
                id(1),
                spare,
                Seek::End(0),
                multipage_lookup(&mut Lookup::new())
            ),
            Ok(0)
        );
    }
}

#[test]
fn multipage_root_rename_budget_and_uncertain_commit_keep_previous_tree() {
    for (budget, fail_flush) in [(2, false), (8, true)] {
        let mut disk = multipage_root_rename_disk();
        let original = disk.sectors;
        disk.fail_flush = fail_flush;
        let mut owner = mount(&mut disk);
        let initial = owner.checkpoint();
        owner.register(id(1), OWNER).unwrap();
        let descriptor = owner
            .open(
                id(1),
                "report",
                Access::ReadOnly,
                multipage_lookup(&mut Lookup::new()),
            )
            .unwrap();
        owner
            .seek(
                id(1),
                descriptor,
                Seek::Absolute(75),
                multipage_lookup(&mut Lookup::new()),
            )
            .unwrap();
        let result = root_rename_multipage(&mut owner, id(1), descriptor, "aardvark", &[], budget);
        if fail_flush {
            assert_eq!(
                result,
                Err(Error::Namespace(namespace_edit::Error::Publish(
                    crate::commit::Error::Device {
                        phase: crate::commit::Phase::RootFlush,
                        error: "flush refused"
                    }
                )))
            );
            assert_eq!((owner.device.writes, owner.device.flushes), (3, 1));
            for lba in (0..40).filter(|&lba| !(12..15).contains(&lba)) {
                assert_eq!(owner.device.sectors[lba], original[lba]);
            }
        } else {
            assert_eq!(
                result,
                Err(Error::Namespace(namespace_edit::Error::Inventory(
                    inventory::Error::Budget
                )))
            );
            assert_eq!((owner.device.writes, owner.device.flushes), (0, 0));
            assert_eq!(owner.device.sectors, original);
        }
        assert!(owner.requires_recovery());
        assert_eq!(owner.checkpoint(), initial);
        let handle = owner.handle(id(1), descriptor).unwrap().2;
        assert_eq!(
            (handle.name(), handle.inode, handle.access, handle.cursor),
            ("report", id(9), Access::ReadOnly, 75)
        );
        owner.remove(id(1)).unwrap();
        assert_eq!(
            crate::recover(&mut disk, &mut [0; WIDTH])
                .unwrap()
                .checkpoint,
            initial
        );
    }
}

#[test]
fn multipage_root_rename_short_stage_retains_old_checkpoints_and_name() {
    let mut disk = ShortDisk(multipage_root_rename_disk());
    let original = disk.0.sectors;
    let mut owner = mount(&mut disk);
    let initial = owner.checkpoint();
    owner.register(id(1), OWNER).unwrap();
    let descriptor = owner
        .open(
            id(1),
            "report",
            Access::ReadOnly,
            multipage_lookup(&mut Lookup::new()),
        )
        .unwrap();
    assert_eq!(
        root_rename_multipage(&mut owner, id(1), descriptor, "aardvark", &[], 8),
        Err(Error::Namespace(
            namespace_edit::Error::UncertainShortWrite {
                lba: 12,
                actual: WIDTH - 1
            }
        ))
    );
    assert_eq!((owner.device.0.writes, owner.device.0.flushes), (1, 0));
    assert!(owner.requires_recovery());
    assert_eq!(owner.checkpoint(), initial);
    assert_eq!(owner.handle(id(1), descriptor).unwrap().2.name(), "report");
    for lba in (0..40).filter(|&lba| lba != 12) {
        assert_eq!(owner.device.0.sectors[lba], original[lba]);
    }
    owner.remove(id(1)).unwrap();
    assert_eq!(
        crate::recover(&mut disk, &mut [0; WIDTH])
            .unwrap()
            .checkpoint,
        initial
    );
}

fn multipage_root_full_leaf_disk() -> Disk {
    let mut disk = multipage_root_rename_disk();
    let geometry = disk.geometry();
    let b = [b'b'; 120];
    let c = [b'c'; 120];
    let d = [b'd'; 120];
    directory::encode(
        id(1),
        &[
            Entry {
                inode: id(10),
                kind: Kind::File,
                name: "apple",
            },
            Entry {
                inode: id(13),
                kind: Kind::File,
                name: core::str::from_utf8(&b).unwrap(),
            },
            Entry {
                inode: id(14),
                kind: Kind::File,
                name: core::str::from_utf8(&c).unwrap(),
            },
            Entry {
                inode: id(15),
                kind: Kind::File,
                name: core::str::from_utf8(&d).unwrap(),
            },
        ],
        &mut disk.sectors[16],
    )
    .unwrap();
    inode_index::encode(
        geometry,
        11,
        &[
            inode_index::Entry {
                inode: id(11),
                metadata_lba: 18,
            },
            inode_index::Entry {
                inode: id(12),
                metadata_lba: 19,
            },
            inode_index::Entry {
                inode: id(13),
                metadata_lba: 20,
            },
            inode_index::Entry {
                inode: id(14),
                metadata_lba: 21,
            },
            inode_index::Entry {
                inode: id(15),
                metadata_lba: 22,
            },
        ],
        &mut disk.sectors[11],
    )
    .unwrap();
    for (lba, inode) in [(20, 13), (21, 14), (22, 15)] {
        inode::encode(
            geometry,
            lba,
            inode::Metadata {
                inode: id(inode),
                len_bytes: 0,
                uid: OWNER.uid,
                gid: OWNER.gid,
                mode: 0o640,
            },
            &[],
            &mut disk.sectors[lba as usize],
        )
        .unwrap();
    }
    disk
}

#[test]
fn multipage_root_create_splits_full_variable_length_leaf_in_logical_order() {
    let mut disk = multipage_root_full_leaf_disk();
    let original = disk.sectors;
    let name = [b'a'; 100];
    let name = core::str::from_utf8(&name).unwrap();
    let previous;
    {
        let mut owner = mount(&mut disk);
        previous = owner.checkpoint();
        owner.register(id(1), OWNER).unwrap();
        assert!(
            matches!(root_create_multipage(&mut owner,id(1),name,&[],8),Ok(namespace_edit::Outcome::Committed(commit)) if commit.checkpoint.root_lba==27 && commit.checkpoint.generation==id(9))
        );
        assert_eq!((owner.device.writes, owner.device.flushes), (6, 2));
    }
    for lba in (1..40).filter(|&lba| !(23..28).contains(&lba)) {
        assert_eq!(disk.sectors[lba], original[lba]);
    }
    let geometry = disk.geometry();
    let root = volume::Root::parse(geometry, 27, &disk.sectors[27]).unwrap();
    assert!(
        root.directory_extents()
            .flat_map(|value| value.start..value.end)
            .eq([23, 24, 4, 15])
    );
    assert!(
        root.index_extents()
            .flat_map(|value| value.start..value.end)
            .eq([10, 25])
    );
    let b = [b'b'; 120];
    let c = [b'c'; 120];
    let d = [b'd'; 120];
    let first = directory::Directory::parse(&disk.sectors[23]).unwrap();
    let second = directory::Directory::parse(&disk.sectors[24]).unwrap();
    assert!(first.entries().map(|entry| entry.name).eq([
        name,
        "apple",
        core::str::from_utf8(&b).unwrap()
    ]));
    assert!(second.entries().map(|entry| entry.name).eq([
        core::str::from_utf8(&c).unwrap(),
        core::str::from_utf8(&d).unwrap()
    ]));
    assert_eq!(first.lookup(name).unwrap().inode, native_id(9));
    assert_eq!(
        inode_index::Index::parse(geometry, 25, &disk.sectors[25])
            .unwrap()
            .lookup(native_id(9)),
        Some(26)
    );
    assert_eq!(
        crate::recover(&mut disk, &mut [0; WIDTH])
            .unwrap()
            .other
            .unwrap(),
        previous
    );
    let mut owner = mount(&mut disk);
    owner.register(id(1), OWNER).unwrap();
    // The directory gained a fourth leaf, within the existing lookup scratch.
    let mut lookup = Lookup::new();
    let mut scratch = multipage_lookup(&mut lookup);
    scratch.limits.directory_blocks = NonZeroU32::new(4).unwrap();
    let descriptor = owner.open(id(1), name, Access::ReadOnly, scratch).unwrap();
    assert_eq!(
        owner.handle(id(1), descriptor).unwrap().2.inode,
        native_id(9)
    );
}

#[test]
fn multipage_root_create_directory_growth_refuses_impossible_ordered_boundary() {
    let mut disk = multipage_root_rename_disk();
    let geometry = disk.geometry();
    let a = [b'a'; 230];
    let m = [b'm'; 230];
    let h = [b'h'; 255];
    directory::encode(
        id(1),
        &[
            Entry {
                name: core::str::from_utf8(&a).unwrap(),
                kind: Kind::File,
                inode: id(10),
            },
            Entry {
                name: core::str::from_utf8(&m).unwrap(),
                kind: Kind::File,
                inode: id(13),
            },
        ],
        &mut disk.sectors[16],
    )
    .unwrap();
    inode_index::encode(
        geometry,
        11,
        &[
            inode_index::Entry {
                inode: id(11),
                metadata_lba: 18,
            },
            inode_index::Entry {
                inode: id(12),
                metadata_lba: 19,
            },
            inode_index::Entry {
                inode: id(13),
                metadata_lba: 20,
            },
        ],
        &mut disk.sectors[11],
    )
    .unwrap();
    inode::encode(
        geometry,
        20,
        inode::Metadata {
            inode: id(13),
            len_bytes: 0,
            uid: OWNER.uid,
            gid: OWNER.gid,
            mode: 0o640,
        },
        &[],
        &mut disk.sectors[20],
    )
    .unwrap();
    let original = disk.sectors;
    // The lower-level trusted exact import API supports the full v1 name width.
    // Ordered sizes 240,265,240 cannot fit into two 488-byte payloads.
    let result = namespace_edit::apply(
        &mut disk,
        namespace_edit::Request {
            volume: VOLUME,
            generation: id(8),
            credentials: OWNER,
            name: core::str::from_utf8(&h).unwrap(),
            inode: id(14),
            change: namespace_edit::Change::Create { mode: 0o640 },
        },
        &[],
        namespace_edit::Scratch {
            nodes: &mut [inventory::Node::default(); 8],
            jobs: &mut [inventory::DirectoryJob::default(); 2],
            current_claims: &mut [EMPTY; 24],
            previous_claims: &mut [EMPTY; 24],
            root: &mut [0; WIDTH],
            leaf: &mut [0; WIDTH],
            index: &mut [0; WIDTH],
            new_leaf: &mut [0; WIDTH],
            new_index: &mut [0; WIDTH],
            transfer: &mut [0; WIDTH],
        },
        8,
    );
    assert_eq!(
        result,
        Err(namespace_edit::Error::Directory(directory::Error::Full))
    );
    assert_eq!((disk.writes, disk.flushes), (0, 0));
    assert_eq!(disk.sectors, original);
}

fn fill_wide_terminal_leaf(disk: &mut Disk<80>) {
    let names: [[u8; 22]; 15] = core::array::from_fn(|position| {
        let number = 15 + position;
        let mut name = [b'x'; 22];
        name[..4].copy_from_slice(&[
            b'f',
            b'0',
            b'0' + (number / 10) as u8,
            b'0' + (number % 10) as u8,
        ]);
        name
    });
    let entries: [Entry<'_>; 15] = core::array::from_fn(|position| Entry {
        name: core::str::from_utf8(&names[position]).unwrap(),
        inode: id(25 + position as u64),
        kind: Kind::File,
    });
    directory::encode(id(1), &entries, &mut disk.sectors[5]).unwrap();
}

#[test]
fn multipage_root_create_directory_growth_refuses_simultaneous_full_index() {
    let mut disk = wide_root_create_disk(false);
    fill_wide_terminal_leaf(&mut disk);
    let original = disk.sectors;
    let mut owner = mount_wide_root(&mut disk, 8);
    owner.register(id(1), OWNER).unwrap();
    assert_eq!(
        wide_create(&mut owner, "zzzz", &[], 8),
        Err(Error::Namespace(namespace_edit::Error::Directory(
            directory::Error::Full
        )))
    );
    assert_eq!((owner.device.writes, owner.device.flushes), (0, 0));
    assert_eq!(owner.device.sectors, original);
}

#[test]
fn multipage_root_create_directory_growth_needs_fifth_sector_and_added_budget() {
    for (pins, budget, expected) in [
        (&[extent(44, 80)][..], 8, namespace_edit::Error::Full),
        (
            &[][..],
            5,
            namespace_edit::Error::Inventory(inventory::Error::Budget),
        ),
    ] {
        let mut disk = wide_root_create_disk(true);
        fill_wide_terminal_leaf(&mut disk);
        let original = disk.sectors;
        let mut owner = mount_wide_root(&mut disk, 8);
        owner.register(id(1), OWNER).unwrap();
        assert_eq!(
            wide_create(&mut owner, "zzzz", pins, budget),
            Err(Error::Namespace(expected))
        );
        assert_eq!((owner.device.writes, owner.device.flushes), (0, 0));
        assert_eq!(owner.device.sectors, original);
    }
}

#[test]
fn multipage_root_create_directory_growth_refuses_full_root_descriptor() {
    let mut disk = wide_root_create_disk(true);
    fill_wide_terminal_leaf(&mut disk);
    let geometry = disk.geometry();
    let root = volume::Root::parse(geometry, 3, &disk.sectors[3])
        .unwrap()
        .directory;
    let leaves: [Extent; 27] = core::array::from_fn(|position| {
        if position == 0 {
            extent(4, 6)
        } else {
            let lba = 39 + position as u64;
            extent(lba, lba + 1)
        }
    });
    for lba in 40..66 {
        directory::encode(id(1), &[], &mut disk.sectors[lba]).unwrap();
    }
    for (slot, lba) in [(0, 2), (1, 3)] {
        volume::encode(
            geometry,
            lba,
            root,
            &leaves,
            &[extent(6, 9)],
            &mut disk.sectors[lba as usize],
        )
        .unwrap();
        Checkpoint {
            volume: VOLUME,
            generation: id(7 + slot as u64),
            root_lba: lba,
            root_checksum: root_checksum(&disk.sectors[lba as usize]),
        }
        .encode(geometry, &mut disk.sectors[slot])
        .unwrap();
    }
    let original = disk.sectors;
    let mut owner = mount_wide_root(&mut disk, 32);
    owner.register(id(1), OWNER).unwrap();
    assert_eq!(
        wide_create(&mut owner, "f020y", &[], 32),
        Err(Error::Namespace(namespace_edit::Error::Root(
            volume::Error::Full
        )))
    );
    assert_eq!((owner.device.writes, owner.device.flushes), (0, 0));
    assert_eq!(owner.device.sectors, original);
}

#[test]
fn multipage_root_create_directory_growth_stops_on_short_second_leaf() {
    let mut disk = wide_root_create_disk(true);
    fill_wide_terminal_leaf(&mut disk);
    let mut disk = SplitShortDisk(disk, 41);
    let original = disk.0.sectors;
    let previous;
    {
        let mut owner = mount_wide_root(&mut disk, 8);
        previous = owner.checkpoint();
        owner.register(id(1), OWNER).unwrap();
        assert_eq!(
            wide_create(&mut owner, "zzzz", &[], 8),
            Err(Error::Namespace(
                namespace_edit::Error::UncertainShortWrite {
                    lba: 41,
                    actual: WIDTH - 1
                }
            ))
        );
        assert_eq!((owner.device.0.writes, owner.device.0.flushes), (3, 0));
        assert_eq!(owner.checkpoint(), previous);
        assert!(owner.requires_recovery());
        owner.remove(id(1)).unwrap();
    }
    for lba in (0..80).filter(|&lba| ![40, 41, 43].contains(&lba)) {
        assert_eq!(disk.0.sectors[lba], original[lba]);
    }
    assert_eq!(
        crate::recover(&mut disk, &mut [0; WIDTH])
            .unwrap()
            .checkpoint,
        previous
    );
}

#[test]
fn multipage_root_create_directory_growth_failed_root_flush_keeps_previous_generation() {
    let mut disk = wide_root_create_disk(true);
    fill_wide_terminal_leaf(&mut disk);
    let original = disk.sectors;
    disk.fail_flush = true;
    let previous;
    {
        let mut owner = mount_wide_root(&mut disk, 8);
        previous = owner.checkpoint();
        owner.register(id(1), OWNER).unwrap();
        assert_eq!(
            wide_create(&mut owner, "zzzz", &[], 8),
            Err(Error::Namespace(namespace_edit::Error::Publish(
                crate::commit::Error::Device {
                    phase: crate::commit::Phase::RootFlush,
                    error: "flush refused"
                }
            )))
        );
        assert_eq!((owner.device.writes, owner.device.flushes), (5, 1));
        assert_eq!(owner.checkpoint(), previous);
        assert!(owner.requires_recovery());
        owner.remove(id(1)).unwrap();
    }
    for lba in (0..80).filter(|&lba| !(40..45).contains(&lba)) {
        assert_eq!(disk.sectors[lba], original[lba]);
    }
    disk.fail_flush = false;
    assert_eq!(
        crate::recover(&mut disk, &mut [0; WIDTH])
            .unwrap()
            .checkpoint,
        previous
    );
    let mut owner = mount_wide_root(&mut disk, 8);
    owner.register(id(1), OWNER).unwrap();
    assert!(matches!(
        wide_create(&mut owner, "zzzz", &[], 8),
        Ok(namespace_edit::Outcome::Committed(_))
    ));
}

#[test]
fn multipage_root_rename_full_destination_leaf_refuses_without_publication() {
    let mut disk = multipage_root_full_leaf_disk();
    let original = disk.sectors;
    let mut owner = mount(&mut disk);
    let initial = owner.checkpoint();
    owner.register(id(1), OWNER).unwrap();
    let descriptor = owner
        .open(
            id(1),
            "report",
            Access::ReadOnly,
            multipage_lookup(&mut Lookup::new()),
        )
        .unwrap();
    let destination = [b'a'; 100];
    assert_eq!(
        root_rename_multipage(
            &mut owner,
            id(1),
            descriptor,
            core::str::from_utf8(&destination).unwrap(),
            &[],
            8
        ),
        Err(Error::Namespace(namespace_edit::Error::Directory(
            directory::Error::Full
        )))
    );
    assert_eq!(owner.checkpoint(), initial);
    assert_eq!(owner.handle(id(1), descriptor).unwrap().2.name(), "report");
    assert_eq!((owner.device.writes, owner.device.flushes), (0, 0));
    assert_eq!(owner.device.sectors, original);
    assert!(!owner.requires_recovery());
    assert!(matches!(
        root_rename_multipage(&mut owner, id(1), descriptor, "aardvark", &[], 8),
        Ok(namespace_edit::Outcome::Committed(_))
    ));
}

/// Observe even geometry queries, so a completed logical owner cannot hide
/// further device work behind a seemingly pure validation call.
struct ReleaseDisk<'a> {
    inner: Disk,
    activity: &'a core::cell::Cell<[usize; 4]>,
}

impl ReleaseDisk<'_> {
    fn record(&self, kind: usize) {
        let mut counts = self.activity.get();
        counts[kind] += 1;
        self.activity.set(counts);
    }
}

impl BlockDevice for ReleaseDisk<'_> {
    type Error = &'static str;

    fn geometry(&self) -> Geometry {
        self.record(0);
        self.inner.geometry()
    }

    fn read_blocks(&mut self, range: Range<u64>, output: &mut [u8]) -> Result<usize, Self::Error> {
        self.record(1);
        self.inner.read_blocks(range, output)
    }
}

impl WritableBlockDevice for ReleaseDisk<'_> {
    fn write_block(&mut self, lba: u64, sector: &[u8]) -> Result<usize, Self::Error> {
        self.record(2);
        self.inner.write_block(lba, sector)
    }

    fn flush(&mut self) -> Result<(), Self::Error> {
        self.record(3);
        self.inner.flush()
    }
}

fn readonly_lookup(lookup: &mut Lookup) -> (PathScratch<'_>, Limits) {
    let scratch = lookup.scratch();
    (scratch.path, scratch.limits)
}

#[test]
fn read_only_release_counts_live_owners_and_is_idempotent_without_backend_calls() {
    use crate::mounted::Error as ReadOnlyError;
    let activity = core::cell::Cell::new([0; 4]);
    let mut device = ReleaseDisk {
        inner: disk(0o640),
        activity: &activity,
    };
    let mut root = [0; WIDTH];
    let mut owner = MountedVolume::<_, 3, 2>::mount(
        &mut device,
        VOLUME,
        &mut root,
        inventory::Scratch {
            nodes: &mut [inventory::Node::default(); 8],
            jobs: &mut [inventory::DirectoryJob::default(); 4],
            claims: &mut [EMPTY; 24],
            root: &mut [0; WIDTH],
            leaf: &mut [0; WIDTH],
            inode: &mut [0; WIDTH],
        },
        8,
    )
    .unwrap();
    let checkpoint = owner.checkpoint();
    assert_eq!(owner.ownership(), OwnershipSummary::default());
    for (process, credentials) in [(id(1), OWNER), (id(2), GROUP)] {
        owner.register(process, credentials).unwrap();
        let mut lookup = Lookup::new();
        let (scratch, limits) = readonly_lookup(&mut lookup);
        assert_eq!(owner.open(process, "report", scratch, limits), Ok(0));
    }
    assert_eq!(owner.seek(id(1), 0, Seek::Absolute(7)), Ok(7));
    let busy = OwnershipSummary {
        registered_processes: 2,
        open_descriptors: 2,
    };
    let before = activity.get();
    assert_eq!(owner.finish_release(), Err(ReleaseError::Busy(busy)));
    assert_eq!(owner.ownership(), busy);
    assert_eq!(owner.seek(id(1), 0, Seek::Current(0)), Ok(7));
    assert_eq!(owner.seek(id(2), 0, Seek::Current(0)), Ok(0));
    assert_eq!(activity.get(), before);
    owner.close(id(1), 0).unwrap();
    owner.remove(id(2)).unwrap(); // Removes the still-open peer descriptor.
    assert_eq!(
        owner.finish_release(),
        Err(ReleaseError::Busy(OwnershipSummary {
            registered_processes: 1,
            open_descriptors: 0,
        }))
    );
    owner.remove(id(1)).unwrap();
    let evidence = ReleaseEvidence {
        last_verified_checkpoint: checkpoint,
        recovery_required: false,
    };
    assert_eq!(owner.finish_release(), Ok(evidence));
    assert_eq!(owner.finish_release(), Ok(evidence));
    assert_eq!(owner.ownership(), OwnershipSummary::default());
    assert_eq!(owner.checkpoint(), checkpoint);
    assert_eq!(owner.register(id(1), OWNER), Err(ReadOnlyError::Released));
    let mut lookup = Lookup::new();
    let (scratch, limits) = readonly_lookup(&mut lookup);
    assert_eq!(
        owner.open(id(1), "report", scratch, limits),
        Err(ReadOnlyError::Released)
    );
    let mut output = [0x23; 8];
    assert_eq!(
        owner.read(
            id(1),
            0,
            &mut output,
            ReadScratch {
                inode: &mut [0; WIDTH],
                sector: &mut [0; WIDTH],
                limit: NonZeroU32::MIN,
            }
        ),
        Err(ReadOnlyError::Released)
    );
    assert_eq!(output, [0x23; 8]);
    assert_eq!(
        owner.seek(id(1), 0, Seek::Current(0)),
        Err(ReadOnlyError::Released)
    );
    assert_eq!(owner.close(id(1), 0), Err(ReadOnlyError::Released));
    assert_eq!(owner.remove(id(1)), Err(ReadOnlyError::Released));
    assert_eq!(activity.get(), before);
    // Once the finished owner is no longer borrowed, a new independent mount
    // can acquire the device; the completed owner itself cannot reopen.
    let mut next_root = [0; WIDTH];
    let mut fresh = MountedVolume::<_, 1, 1>::mount(
        &mut device,
        VOLUME,
        &mut next_root,
        inventory::Scratch {
            nodes: &mut [inventory::Node::default(); 8],
            jobs: &mut [inventory::DirectoryJob::default(); 4],
            claims: &mut [EMPTY; 24],
            root: &mut [0; WIDTH],
            leaf: &mut [0; WIDTH],
            inode: &mut [0; WIDTH],
        },
        8,
    )
    .unwrap();
    assert_eq!(fresh.checkpoint(), checkpoint);
    assert_eq!(fresh.finish_release(), Ok(evidence));
}

fn assert_released_write_operations(owner: &mut WritableMount<'_, ReleaseDisk<'_>, 3, 2>) {
    assert_eq!(owner.register(id(1), OWNER), Err(Error::Released));
    assert_eq!(
        owner.open(id(1), "report", Access::ReadWrite, Lookup::new().scratch()),
        Err(Error::Released)
    );
    assert_eq!(
        owner.open_path(id(1), "report", Access::ReadOnly, Lookup::new().scratch()),
        Err(Error::Released)
    );
    let mut output = [0x23; 8];
    assert_eq!(read(owner, 1, 0, &mut output), Err(Error::Released));
    assert_eq!(output, [0x23; 8]);
    assert_eq!(
        owner.seek(id(1), 0, Seek::Current(0), Lookup::new().scratch()),
        Err(Error::Released)
    );
    assert_eq!(
        stream_write(owner, id(1), 0, b"rejected", &[]),
        Err(Error::Released)
    );
    assert_eq!(
        mounted_range_write(owner, id(1), 0, b"rejected", &[]),
        Err(Error::Released)
    );
    assert_eq!(
        create_name(owner, 1, "new", Creation::File { mode: 0o640 }, &[]),
        Err(Error::Released)
    );
    assert_eq!(
        remove_name(owner, 1, "report", Removal::Unlink, &[]),
        Err(Error::Released)
    );
    assert_eq!(owner.close(id(1), 0), Err(Error::Released));
    assert_eq!(owner.remove(id(1)), Err(Error::Released));
}

#[test]
fn writable_release_waits_for_retirement_and_preserves_latest_verified_checkpoint() {
    let activity = core::cell::Cell::new([0; 4]);
    let mut device = ReleaseDisk {
        inner: disk(0o640),
        activity: &activity,
    };
    let mut owner = mount(&mut device);
    owner.register(id(1), OWNER).unwrap();
    owner.register(id(2), GROUP).unwrap();
    assert_eq!(
        owner.open(id(1), "report", Access::ReadWrite, Lookup::new().scratch()),
        Ok(0)
    );
    assert_eq!(
        owner.open(id(2), "report", Access::ReadOnly, Lookup::new().scratch()),
        Ok(0)
    );
    assert_eq!(stream_write(&mut owner, id(1), 0, b"hello", &[]), Ok(5));
    let checkpoint = owner.checkpoint();
    assert_eq!(checkpoint.generation, id(9));
    let busy = OwnershipSummary {
        registered_processes: 2,
        open_descriptors: 2,
    };
    let before = activity.get();
    assert_eq!(owner.finish_release(), Err(ReleaseError::Busy(busy)));
    assert_eq!(owner.ownership(), busy);
    assert_eq!(owner.handle(id(1), 0).unwrap().2.cursor, 5);
    assert_eq!(owner.handle(id(2), 0).unwrap().2.cursor, 0);
    owner.remove(id(1)).unwrap(); // A process retirement closes its handles.
    owner.close(id(2), 0).unwrap();
    assert_eq!(
        owner.finish_release(),
        Err(ReleaseError::Busy(OwnershipSummary {
            registered_processes: 1,
            open_descriptors: 0,
        }))
    );
    owner.remove(id(2)).unwrap();
    let evidence = ReleaseEvidence {
        last_verified_checkpoint: checkpoint,
        recovery_required: false,
    };
    assert_eq!(owner.finish_release(), Ok(evidence));
    assert_eq!(owner.finish_release(), Ok(evidence));
    assert_eq!(owner.ownership(), OwnershipSummary::default());
    assert!(!owner.requires_recovery());
    assert_released_write_operations(&mut owner);
    assert_eq!(activity.get(), before);
    let mut fresh = mount(&mut device);
    assert_eq!(fresh.checkpoint(), checkpoint);
    assert_eq!(fresh.finish_release(), Ok(evidence));
}

#[test]
fn writable_recovery_required_release_preserves_original_checkpoint_and_stops_all_io() {
    let activity = core::cell::Cell::new([0; 4]);
    let mut device = ReleaseDisk {
        inner: disk(0o640),
        activity: &activity,
    };
    device.inner.fail_flush = true;
    let mut owner = mount(&mut device);
    let initial = owner.checkpoint();
    owner.register(id(1), OWNER).unwrap();
    owner.register(id(2), GROUP).unwrap();
    assert_eq!(
        owner.open(id(1), "report", Access::ReadWrite, Lookup::new().scratch()),
        Ok(0)
    );
    assert_eq!(
        owner.open(id(2), "report", Access::ReadOnly, Lookup::new().scratch()),
        Ok(0)
    );
    assert!(matches!(
        stream_write(&mut owner, id(1), 0, b"hello", &[]),
        Err(Error::StreamWrite(file_write::StreamError::AfterStage {
            error: file_write::Error::Publish(crate::commit::Error::Device {
                phase: crate::commit::Phase::RootFlush,
                ..
            }),
            ..
        }))
    ));
    assert!(owner.requires_recovery());
    assert_eq!(owner.checkpoint(), initial);
    let before = activity.get();
    assert_eq!(
        owner.finish_release(),
        Err(ReleaseError::Busy(OwnershipSummary {
            registered_processes: 2,
            open_descriptors: 2,
        }))
    );
    assert_eq!(owner.handle(id(1), 0).unwrap().2.cursor, 0);
    assert_eq!(owner.handle(id(2), 0).unwrap().2.cursor, 0);
    assert_eq!(owner.register(id(3), OWNER), Err(Error::RecoveryRequired));
    owner.close(id(1), 0).unwrap();
    owner.remove(id(1)).unwrap();
    owner.remove(id(2)).unwrap();
    let evidence = ReleaseEvidence {
        last_verified_checkpoint: initial,
        recovery_required: true,
    };
    assert_eq!(owner.finish_release(), Ok(evidence));
    assert_eq!(owner.finish_release(), Ok(evidence));
    assert!(owner.requires_recovery());
    assert_released_write_operations(&mut owner);
    assert_eq!(activity.get(), before);
    let mut fresh = mount(&mut device);
    assert_eq!(fresh.checkpoint(), initial);
    fresh.register(id(1), OWNER).unwrap();
    assert_eq!(
        fresh.open(id(1), "report", Access::ReadOnly, Lookup::new().scratch()),
        Ok(0)
    );
    let mut bytes = [0; 4];
    assert_eq!(read(&mut fresh, 1, 0, &mut bytes), Ok(4));
    assert_eq!(bytes, [0x42, 0x53, 0x64, 0x75]);
    fresh.remove(id(1)).unwrap();
    assert_eq!(
        fresh.finish_release(),
        Ok(ReleaseEvidence {
            last_verified_checkpoint: initial,
            recovery_required: false
        })
    );
}

fn mounted_range_write<D: WritableBlockDevice>(
    owner: &mut WritableMount<'_, D, 3, 2>,
    process: NonZeroU64,
    descriptor: usize,
    bytes: &[u8],
    pins: &[Extent],
) -> Result<usize, Error<D::Error>> {
    owner.write_streaming_range_path(
        process,
        descriptor,
        bytes,
        multipage_lookup(&mut Lookup::new()),
        file_write::StreamScratch {
            nodes: &mut [inventory::Node::default(); 8],
            jobs: &mut [inventory::DirectoryJob::default(); 2],
            current_claims: &mut [EMPTY; 24],
            previous_claims: &mut [EMPTY; 24],
            root: &mut [0; WIDTH],
            leaf: &mut [0; WIDTH],
            index: &mut [0; WIDTH],
            inode: &mut [0; WIDTH],
            new_index: &mut [0; WIDTH],
            transfer: &mut [0; WIDTH],
            stage: &mut [0; 2 * WIDTH],
        },
        WriteOptions {
            pinned: pins,
            inventory_budget: 8,
            transfer: NonZeroU32::MIN,
        },
    )
}

#[test]
fn mounted_fixed_range_cow_preserves_other_data_extent_peer_cursor_and_release() {
    let activity = core::cell::Cell::new([0; 4]);
    let mut disk = ReleaseDisk {
        inner: multipage_nested_disk(),
        activity: &activity,
    };
    let original = disk.inner.sectors;
    let checkpoint;
    {
        let mut owner = mount(&mut disk);
        let initial = owner.checkpoint();
        owner.register(id(1), OWNER).unwrap();
        owner.register(id(2), OWNER).unwrap();
        owner.register(id(3), GROUP).unwrap();
        let writer = owner
            .open_path(
                id(1),
                NESTED_PATH,
                Access::ReadWrite,
                multipage_lookup(&mut Lookup::new()),
            )
            .unwrap();
        let peer = owner
            .open_path(
                id(2),
                NESTED_PATH,
                Access::ReadOnly,
                multipage_lookup(&mut Lookup::new()),
            )
            .unwrap();
        assert_eq!(
            owner.open_path(
                id(3),
                NESTED_PATH,
                Access::ReadWrite,
                multipage_lookup(&mut Lookup::new())
            ),
            Err(Error::Lookup(volume_read::Error::Denied))
        );
        let before = activity.get();
        assert_eq!(
            mounted_range_write(&mut owner, id(2), peer, b"deny", &[]),
            Err(Error::Access)
        );
        assert_eq!(
            mounted_range_write(&mut owner, id(3), writer, b"deny", &[]),
            Err(Error::InvalidDescriptor)
        );
        assert_eq!(
            mounted_range_write(&mut owner, id(9), writer, b"deny", &[]),
            Err(Error::UnknownProcess)
        );
        // The existing healthy check can inspect geometry, but invalid
        // owner/descriptor/access never submits a block operation.
        assert_eq!(&activity.get()[1..], &before[1..]);

        owner
            .seek(
                id(1),
                writer,
                Seek::Absolute(599),
                multipage_lookup(&mut Lookup::new()),
            )
            .unwrap();
        assert_eq!(
            mounted_range_write(&mut owner, id(1), writer, b"no", &[]),
            Err(Error::Write(file_write::Error::RangeOutsideFile))
        );
        assert_eq!(owner.handle(id(1), writer).unwrap().2.cursor, 599);
        owner
            .seek(
                id(1),
                writer,
                Seek::Absolute(900),
                multipage_lookup(&mut Lookup::new()),
            )
            .unwrap();
        assert_eq!(
            mounted_range_write(&mut owner, id(1), writer, &[], &[]),
            Ok(0)
        );
        assert_eq!(owner.handle(id(1), writer).unwrap().2.cursor, 900);
        owner
            .seek(
                id(1),
                writer,
                Seek::Absolute(75),
                multipage_lookup(&mut Lookup::new()),
            )
            .unwrap();
        owner
            .seek(
                id(2),
                peer,
                Seek::Absolute(70),
                multipage_lookup(&mut Lookup::new()),
            )
            .unwrap();
        assert_eq!(
            mounted_range_write(
                &mut owner,
                id(1),
                writer,
                b"RANGE",
                &[extent(5, 6), extent(19, 40)]
            ),
            Err(Error::Write(file_write::Error::Full))
        );
        assert_eq!(owner.checkpoint(), initial);
        assert!(!owner.requires_recovery());
        assert_eq!(
            (owner.device.inner.writes, owner.device.inner.flushes),
            (0, 0)
        );
        assert_eq!(owner.device.inner.sectors, original);

        assert_eq!(
            mounted_range_write(&mut owner, id(1), writer, b"RANGE", &[]),
            Ok(5)
        );
        checkpoint = owner.checkpoint();
        assert_eq!((checkpoint.generation, checkpoint.root_lba), (id(9), 22));
        assert_eq!(
            (owner.device.inner.writes, owner.device.inner.flushes),
            (5, 2)
        );
        assert_eq!(owner.handle(id(1), writer).unwrap().2.cursor, 80);
        assert_eq!(owner.handle(id(2), peer).unwrap().2.cursor, 70);
        assert_eq!(&owner.device.inner.sectors[1..19], &original[1..19]);
        assert_eq!(&owner.device.inner.sectors[23..], &original[23..]);
        let replacement =
            inode::Inode::parse(owner.geometry, 20, &owner.device.inner.sectors[20]).unwrap();
        assert_eq!(replacement.metadata().len_bytes, 600);
        assert!(replacement.extents().eq([extent(19, 20), extent(12, 13)]));
        let mut observed = [0; 10];
        assert_eq!(
            owner.read(
                id(2),
                peer,
                &mut observed,
                multipage_lookup(&mut Lookup::new()),
                ReadScratch {
                    inode: &mut [0; WIDTH],
                    sector: &mut [0; WIDTH],
                    limit: NonZeroU32::MIN
                }
            ),
            Ok(10)
        );
        assert!(
            observed[..5]
                .iter()
                .enumerate()
                .all(|(i, &byte)| byte == (70_u8 + i as u8).wrapping_mul(17).wrapping_add(0x42))
        );
        assert_eq!(&observed[5..], b"RANGE");
        assert_eq!(
            owner.finish_release(),
            Err(ReleaseError::Busy(OwnershipSummary {
                registered_processes: 3,
                open_descriptors: 2,
            }))
        );
        let before_release = activity.get();
        owner.close(id(1), writer).unwrap();
        owner.remove(id(1)).unwrap();
        owner.remove(id(2)).unwrap();
        owner.remove(id(3)).unwrap();
        let released = ReleaseEvidence {
            last_verified_checkpoint: checkpoint,
            recovery_required: false,
        };
        assert_eq!(owner.finish_release(), Ok(released));
        assert_eq!(owner.finish_release(), Ok(released));
        assert_eq!(
            mounted_range_write(&mut owner, id(1), writer, b"deny", &[]),
            Err(Error::Released)
        );
        assert_eq!(activity.get(), before_release);
    }
    let recovered = crate::recover(&mut disk, &mut [0; WIDTH]).unwrap();
    assert_eq!(recovered.checkpoint, checkpoint);
    assert_eq!(recovered.other.unwrap().generation, id(8));
    let mut fresh = mount(&mut disk);
    fresh.register(id(1), OWNER).unwrap();
    let descriptor = fresh
        .open_path(
            id(1),
            NESTED_PATH,
            Access::ReadOnly,
            multipage_lookup(&mut Lookup::new()),
        )
        .unwrap();
    let mut payload = [0x23; 601];
    assert_eq!(
        fresh.read(
            id(1),
            descriptor,
            &mut payload,
            multipage_lookup(&mut Lookup::new()),
            ReadScratch {
                inode: &mut [0; WIDTH],
                sector: &mut [0; WIDTH],
                limit: NonZeroU32::MIN
            }
        ),
        Ok(600)
    );
    assert!(payload[..600].iter().enumerate().all(|(i, &actual)| actual
        == if (75..80).contains(&i) {
            b"RANGE"[i - 75]
        } else {
            (i as u8).wrapping_mul(17).wrapping_add(0x42)
        }));
    assert_eq!(payload[600], 0x23);
}

#[test]
fn mounted_fixed_range_failure_poison_keeps_cursor_and_release_blocks_all_backend_activity() {
    let activity = core::cell::Cell::new([0; 4]);
    let mut disk = ReleaseDisk {
        inner: multipage_nested_disk(),
        activity: &activity,
    };
    let original = disk.inner.sectors;
    disk.inner.fail_flush = true;
    let mut owner = mount(&mut disk);
    let initial = owner.checkpoint();
    owner.register(id(1), OWNER).unwrap();
    let descriptor = owner
        .open_path(
            id(1),
            NESTED_PATH,
            Access::ReadWrite,
            multipage_lookup(&mut Lookup::new()),
        )
        .unwrap();
    owner
        .seek(
            id(1),
            descriptor,
            Seek::Absolute(75),
            multipage_lookup(&mut Lookup::new()),
        )
        .unwrap();
    assert_eq!(
        mounted_range_write(&mut owner, id(1), descriptor, b"RANGE", &[]),
        Err(Error::StreamWrite(file_write::StreamError::AfterStage {
            completed_data_blocks: 1,
            error: file_write::Error::Publish(crate::commit::Error::Device {
                phase: crate::commit::Phase::RootFlush,
                error: "flush refused",
            }),
        }))
    );
    assert!(owner.requires_recovery());
    assert_eq!(owner.checkpoint(), initial);
    assert_eq!(owner.handle(id(1), descriptor).unwrap().2.cursor, 75);
    assert_eq!(
        (owner.device.inner.writes, owner.device.inner.flushes),
        (4, 1)
    );
    assert_eq!(&owner.device.inner.sectors[..19], &original[..19]);
    let before_release = activity.get();
    assert_eq!(
        mounted_range_write(&mut owner, id(1), descriptor, b"again", &[]),
        Err(Error::RecoveryRequired)
    );
    assert_eq!(
        owner.finish_release(),
        Err(ReleaseError::Busy(OwnershipSummary {
            registered_processes: 1,
            open_descriptors: 1,
        }))
    );
    owner.remove(id(1)).unwrap();
    let released = ReleaseEvidence {
        last_verified_checkpoint: initial,
        recovery_required: true,
    };
    assert_eq!(owner.finish_release(), Ok(released));
    assert_eq!(owner.finish_release(), Ok(released));
    assert_eq!(
        mounted_range_write(&mut owner, id(1), descriptor, b"deny", &[]),
        Err(Error::Released)
    );
    assert_eq!(activity.get(), before_release);
    assert_eq!(
        crate::recover(&mut disk, &mut [0; WIDTH])
            .unwrap()
            .checkpoint,
        initial
    );
}

#[test]
fn mounted_fixed_range_rejects_substituted_complete_checkpoint_before_staging() {
    let mut disk = disk(0o640);
    let mut owner = mount(&mut disk);
    let initial = owner.checkpoint();
    owner.register(id(1), OWNER).unwrap();
    let descriptor = owner
        .open(id(1), "report", Access::ReadWrite, Lookup::new().scratch())
        .unwrap();
    replace_same_generation_checkpoint(&mut owner);
    let substituted = owner.device.sectors;
    assert_eq!(
        mounted_range_write(&mut owner, id(1), descriptor, b"stale", &[]),
        Err(Error::Stale)
    );
    assert!(owner.requires_recovery());
    assert_eq!(owner.checkpoint(), initial);
    assert_eq!(owner.handle(id(1), descriptor).unwrap().2.cursor, 0);
    assert_eq!((owner.device.writes, owner.device.flushes), (0, 0));
    assert_eq!(owner.device.sectors, substituted);
}

mod nested_shrink_budget;
mod planner_workspace;

mod retained_budget;
mod sibling;
mod single_reopen_budget;
