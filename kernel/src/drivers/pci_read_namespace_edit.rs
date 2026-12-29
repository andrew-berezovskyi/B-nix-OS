//! Native copy-on-write namespace edits on freshly created virtual media.

use bnix_gpt::{
    Geometry,
    block::{BlockDevice, partition::PartitionDevice},
};
use bnix_rootfs::{
    commit::WritableBlockDevice,
    directory::{self, Entry, Kind},
    file::Credentials,
    inode, inode_index,
    inventory::{DirectoryJob, Node},
    namespace_edit::{self, Change, Outcome, Request},
    recover,
    space::Extent,
    volume::{self, RootDirectory, child},
    volume_read::{Error, Limits, PathRequest, PathScratch, Reader as Volume},
};
use bnix_virtio_pci::{
    block::BlockConfiguration,
    read::{Error as ReadError, Reader},
};
use core::{
    num::{NonZeroU32, NonZeroU64},
    ops::Range,
};

use super::{
    Access, BYTES, FrameAllocator, ReadBus, Tables,
    blocks::NativeBlocks,
    probe, probe_device,
    replacement::{fixture_partition, verify_predecessor_trees},
    root_commit::WritableDisk,
    serial,
};

const BLOCKS: u64 = 4096;
const FIRST: u64 = 64;
const VOLUME: [u8; 16] = [
    3, 0, 0x38, 0xb4, 0x69, 0x6e, 0, 0x40, 0x80, 0, 0, 0, 0, 0, 0, 1,
];
const OWNER: Credentials = Credentials {
    uid: 1001,
    gid: 2002,
};
const FILE: NonZeroU64 = NonZeroU64::new(9).unwrap();
const SOURCE: &str = "report";
const RENAMED: &str = "summary";
const CREATED: &str = "empty";
const FOLDER: &str = "folder";
const OLDER_PINS: &[Extent] = &[Extent { start: 2, end: 8 }];
const NEW_FILE: NonZeroU64 = NonZeroU64::new(10).unwrap();
const EMPTY_EXTENT: Extent = Extent { start: 0, end: 0 };

#[derive(Clone, Copy, Eq, PartialEq)]
enum Io {
    Write(u64),
    Flush,
}

const RENAME: &[Io] = &[
    Io::Write(14),
    Io::Write(15),
    Io::Flush,
    Io::Write(0),
    Io::Flush,
];
const UNLINK: &[Io] = &[
    Io::Write(14),
    Io::Write(15),
    Io::Write(16),
    Io::Flush,
    Io::Write(0),
    Io::Flush,
];

const CREATE: &[Io] = &[
    Io::Write(16),
    Io::Write(14),
    Io::Write(15),
    Io::Write(17),
    Io::Flush,
    Io::Write(0),
    Io::Flush,
];

const RMDIR: &[Io] = &[
    Io::Write(18),
    Io::Write(19),
    Io::Write(20),
    Io::Flush,
    Io::Write(1),
    Io::Flush,
];
#[derive(Clone, Copy, Eq, PartialEq)]
enum Operation {
    Rename,
    Unlink,
    Create,
    Mkdir,
    Rmdir,
}

impl Operation {
    fn root(self) -> u64 {
        match self {
            Self::Rename => 15,
            Self::Unlink => 16,
            Self::Create | Self::Mkdir => 17,
            Self::Rmdir => 20,
        }
    }

    fn order(self) -> &'static [Io] {
        match self {
            Self::Rename => RENAME,
            Self::Unlink => UNLINK,
            Self::Create | Self::Mkdir => CREATE,
            Self::Rmdir => RMDIR,
        }
    }

    fn checkpoint(self) -> (u8, u64, u64, u64) {
        if self == Self::Rmdir {
            (1, 14, 13, 17)
        } else {
            (0, 13, 12, 8)
        }
    }

    fn pins(self) -> &'static [Extent] {
        if self == Self::Rmdir { OLDER_PINS } else { &[] }
    }
    fn outcome(self) -> &'static str {
        match self {
            Self::Rename => "renamed payload=600",
            Self::Unlink => "unlinked",
            Self::Create => "created empty_bytes=0 original_payload=600",
            Self::Mkdir => "mkdir child_leaves=0 original_payload=600",
            Self::Rmdir => "rmdir folder_absent=1 original_payload=600 pinned_old_gen7=1",
        }
    }
}
/// # Safety
/// The one-BSP fixture owns the exclusive late-inserted QEMU function and its
/// fresh regular-file image. Reopen phases require read-only backing.
pub(crate) unsafe fn probe_hotplug_virtio_namespace_edit(
    tables: &mut Tables,
    frames: &mut FrameAllocator<'_>,
    phase: &str,
) {
    let (operation, reopen) = match phase {
        "rename" => (Operation::Rename, false),
        "rename-reopen" => (Operation::Rename, true),
        "unlink" => (Operation::Unlink, false),
        "unlink-reopen" => (Operation::Unlink, true),
        "create" => (Operation::Create, false),
        "create-reopen" => (Operation::Create, true),
        "mkdir" => (Operation::Mkdir, false),
        "mkdir-reopen" => (Operation::Mkdir, true),
        "rmdir" => (Operation::Rmdir, false),
        "rmdir-reopen" => (Operation::Rmdir, true),
        _ => panic!("unknown VirtIO namespace edit phase"),
    };
    let (bus, result) = if reopen {
        // SAFETY: Only the authorized read-only fixture can reach this path.
        unsafe { probe(tables, frames, |reader| reopen_fixture(reader, operation)) }
    } else {
        // SAFETY: Commit owns the new writable fixture and the isolated DMA.
        unsafe {
            probe_device(tables, frames, Access::BusMaster, |adapter| {
                edit_fixture(adapter, operation).map(|()| None)
            })
        }
    };
    let Some(previous) = result else {
        serial::line(format_args!(
            "BNIX_VIRTIO_NAMESPACE_EDIT target=absent phase={phase} bus={bus:02x}"
        ));
        return;
    };
    if let Some(staged) = previous {
        let prior = match operation {
            Operation::Create => "empty_absent=1",
            Operation::Unlink => "report_present=1",
            _ => panic!("unexpected namespace predecessor"),
        };
        serial::line(format_args!(
            "BNIX_VIRTIO_NAMESPACE_EDIT bdf={bus:02x}:00.0 phase={phase} slot=1 generation=12 root_lba=8 previous_generation=7 previous_root=2 outcome=prior {prior} original_payload=600 staged={} old_trees_match=1 writes=0 flushes=0 status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1",
            u8::from(staged),
        ));
        return;
    }
    let root = operation.root();
    let (slot, generation, previous_generation, previous_root) = operation.checkpoint();
    let name = operation.outcome();
    let controls = match (operation, reopen) {
        (Operation::Create | Operation::Mkdir, false) => " denied=1 duplicate=1 full=1",
        (Operation::Rmdir, false) => " denied=1 wrong_type=1 full=1",
        _ => "",
    };
    let writes = if reopen {
        0
    } else {
        operation.order().len() - 2
    };
    let flushes = if reopen { 0 } else { 2 };
    serial::line(format_args!(
        "BNIX_VIRTIO_NAMESPACE_EDIT bdf={bus:02x}:00.0 phase={phase} slot={slot} generation={generation} root_lba={root} previous_generation={previous_generation} previous_root={previous_root} outcome={name}{controls} old_trees_match=1 writes={writes} flushes={flushes} status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1"
    ));
}

fn edit_fixture(
    adapter: &mut BlockConfiguration<ReadBus<'_>>,
    operation: Operation,
) -> Result<(), &'static str> {
    let mut disk = WritableDisk::new(adapter, BLOCKS)?;
    let partition = fixture_partition(&mut disk)?;
    let geometry = Geometry::new(BYTES as u32, partition.last_lba - partition.first_lba + 1)
        .map_err(|_| "namespace fixture partition geometry")?;
    let order = operation.order();
    let mut volume = NamespaceDisk {
        disk,
        geometry,
        order,
        completed: 0,
    };
    let denied = Credentials {
        uid: 1002,
        gid: OWNER.gid,
    };
    if !matches!(
        edit(&mut volume, edit_request(denied, operation), &[]),
        Err(namespace_edit::Error::Denied)
    ) || volume.completed != 0
    {
        return Err("namespace edit permission denial issued a mutation");
    }
    if matches!(operation, Operation::Create | Operation::Mkdir)
        && (!matches!(
            edit(
                &mut volume,
                Request {
                    name: SOURCE,
                    ..edit_request(OWNER, operation)
                },
                &[]
            ),
            Err(namespace_edit::Error::Exists)
        ) || !matches!(
            edit(
                &mut volume,
                edit_request(OWNER, operation),
                &[Extent {
                    start: 14,
                    end: 192
                }]
            ),
            Err(namespace_edit::Error::Full)
        ) || volume.completed != 0)
    {
        return Err("creation duplicate or full refusal issued a mutation");
    }
    if operation == Operation::Rmdir {
        verify(&mut volume, Operation::Mkdir)?;
        if !matches!(
            edit(
                &mut volume,
                Request {
                    name: SOURCE,
                    inode: FILE,
                    ..edit_request(OWNER, operation)
                },
                operation.pins()
            ),
            Err(namespace_edit::Error::NotDirectory)
        ) || !matches!(
            edit(
                &mut volume,
                edit_request(OWNER, operation),
                &[
                    Extent { start: 2, end: 8 },
                    Extent {
                        start: 18,
                        end: 192
                    }
                ]
            ),
            Err(namespace_edit::Error::Full)
        ) || volume.completed != 0
        {
            return Err("rmdir wrong type or full refusal issued a mutation");
        }
    }
    let (slot, generation, _, _) = operation.checkpoint();
    let result = edit(
        &mut volume,
        edit_request(OWNER, operation),
        operation.pins(),
    )
    .map_err(|error| {
        serial::line(format_args!("Namespace edit: {error:?}"));
        "namespace edit refused"
    })?;
    if !matches!(result, Outcome::Committed(committed) if committed.slot == slot && committed.checkpoint.generation.get() == generation && committed.checkpoint.root_lba == operation.root())
        || volume.completed != order.len()
    {
        return Err("namespace edit did not complete exact publication order");
    }
    verify(&mut volume, operation)
}

fn edit_request(credentials: Credentials, operation: Operation) -> Request<'static> {
    let (name, inode, change) = match operation {
        Operation::Rename => (SOURCE, FILE, Change::Rename(RENAMED)),
        Operation::Unlink => (SOURCE, FILE, Change::Unlink),
        Operation::Create => (CREATED, NEW_FILE, Change::Create { mode: 0o640 }),
        Operation::Mkdir => (FOLDER, NEW_FILE, Change::Mkdir { mode: 0o750 }),
        Operation::Rmdir => (FOLDER, NEW_FILE, Change::Rmdir),
    };
    Request {
        volume: VOLUME,
        generation: NonZeroU64::new(if operation == Operation::Rmdir {
            13
        } else {
            12
        })
        .unwrap(),
        credentials,
        name,
        inode,
        change,
    }
}

fn edit<D: WritableBlockDevice>(
    volume: &mut D,
    request: Request<'_>,
    pinned: &[Extent],
) -> Result<Outcome, namespace_edit::Error<D::Error>> {
    namespace_edit::apply(
        volume,
        request,
        pinned,
        namespace_edit::Scratch {
            nodes: &mut [Node::default(); 2],
            jobs: &mut [DirectoryJob::default(); 1],
            current_claims: &mut [EMPTY_EXTENT; 12],
            previous_claims: &mut [EMPTY_EXTENT; 12],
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

fn reopen_fixture(
    reader: &mut Reader<'_, ReadBus<'_>>,
    operation: Operation,
) -> Result<Option<bool>, &'static str> {
    let mut disk = NativeBlocks::new(reader, BLOCKS)?;
    let entry = fixture_partition(&mut disk)?;
    let mut partition =
        PartitionDevice::new(&mut disk, entry).map_err(|_| "namespace reopen bounds")?;
    if matches!(operation, Operation::Create | Operation::Unlink) {
        let state = recover(&mut partition, &mut [0; BYTES])
            .map_err(|_| "namespace reopen checkpoint recovery failed")?;
        if state.slot == 1
            && state.checkpoint.volume == VOLUME
            && state.checkpoint.generation.get() == 12
            && state.checkpoint.root_lba == 8
            && state.other.is_ok_and(|old| {
                old.volume == VOLUME && old.generation.get() == 7 && old.root_lba == 2
            })
        {
            verify_predecessor_trees(&mut partition)?;
            let staged = if operation == Operation::Unlink {
                verify_unlink_staging(&mut partition)?
            } else {
                verify_new_entry_staging(&mut partition, Kind::File)?
            };
            verify_contents(&mut partition, operation, false)?;
            return Ok(Some(staged));
        }
    }
    verify(&mut partition, operation)?;
    Ok(None)
}

// The NBD cut model retains complete flush prefixes. Before publication
// the selected tree must still expose the original file, even when all
// three new metadata blocks have reached durable media.
fn verify_unlink_staging(device: &mut impl BlockDevice) -> Result<bool, &'static str> {
    let mut observed = [0; BYTES];
    if device.read_blocks(14..15, &mut observed).ok() != Some(BYTES) {
        return Err("unlink staging leaf read failed");
    }
    let mut expected = [0; BYTES];
    if observed == expected {
        require_staged_sector(device, 15, &expected)?;
        require_staged_sector(device, 16, &expected)?;
        return Ok(false);
    }
    directory::encode(NonZeroU64::MIN, &[], &mut expected)
        .map_err(|_| "unlink staged leaf encoding failed")?;
    if observed != expected {
        return Err("unlink staged leaf differs");
    }
    let geometry = device.geometry();
    inode_index::encode(geometry, 15, &[], &mut expected)
        .map_err(|_| "unlink staged index encoding failed")?;
    require_staged_sector(device, 15, &expected)?;
    volume::encode(
        geometry,
        16,
        RootDirectory {
            inode: NonZeroU64::MIN,
            uid: OWNER.uid,
            gid: OWNER.gid,
            mode: 0o750,
        },
        &[Extent { start: 14, end: 15 }],
        &[Extent { start: 15, end: 16 }],
        &mut expected,
    )
    .map_err(|_| "unlink staged root encoding failed")?;
    require_staged_sector(device, 16, &expected)?;
    Ok(true)
}

fn verify_new_entry_staging(
    device: &mut impl BlockDevice,
    kind: Kind,
) -> Result<bool, &'static str> {
    let mut observed = [0; BYTES];
    if device.read_blocks(14..15, &mut observed).ok() != Some(BYTES) {
        return Err("create staging leaf read failed");
    }
    let blank = [0; BYTES];
    if observed == blank {
        for lba in 15..18 {
            require_staged_sector(device, lba, &blank)?;
        }
        return Ok(false);
    }

    let geometry = device.geometry();
    let mut leaf = [0; BYTES];
    directory::encode(
        NonZeroU64::MIN,
        &[
            Entry {
                inode: NEW_FILE,
                kind,
                name: if kind == Kind::Directory {
                    FOLDER
                } else {
                    CREATED
                },
            },
            Entry {
                inode: FILE,
                kind: Kind::File,
                name: SOURCE,
            },
        ],
        &mut leaf,
    )
    .map_err(|_| "create staged leaf encoding failed")?;
    if observed != leaf {
        return Err("create staged leaf differs");
    }
    let mut index = [0; BYTES];
    inode_index::encode(
        geometry,
        15,
        &[
            inode_index::Entry {
                inode: FILE,
                metadata_lba: 11,
            },
            inode_index::Entry {
                inode: NEW_FILE,
                metadata_lba: 16,
            },
        ],
        &mut index,
    )
    .map_err(|_| "create staged index encoding failed")?;
    let mut inode_sector = [0; BYTES];
    if kind == Kind::Directory {
        child::encode(
            geometry,
            16,
            child::Metadata {
                directory: RootDirectory {
                    inode: NEW_FILE,
                    uid: OWNER.uid,
                    gid: OWNER.gid,
                    mode: 0o750,
                },
                parent: NonZeroU64::MIN,
            },
            &[],
            &mut inode_sector,
        )
        .map_err(|_| "mkdir staged child encoding failed")?;
    } else {
        inode::encode(
            geometry,
            16,
            inode::Metadata {
                inode: NEW_FILE,
                len_bytes: 0,
                uid: OWNER.uid,
                gid: OWNER.gid,
                mode: 0o640,
            },
            &[],
            &mut inode_sector,
        )
        .map_err(|_| "create staged inode encoding failed")?;
    }
    let mut root = [0; BYTES];
    volume::encode(
        geometry,
        17,
        RootDirectory {
            inode: NonZeroU64::MIN,
            uid: OWNER.uid,
            gid: OWNER.gid,
            mode: 0o750,
        },
        &[Extent { start: 14, end: 15 }],
        &[Extent { start: 15, end: 16 }],
        &mut root,
    )
    .map_err(|_| "create staged root encoding failed")?;
    require_staged_sector(device, 15, &index)?;
    require_staged_sector(device, 16, &inode_sector)?;
    require_staged_sector(device, 17, &root)?;
    Ok(true)
}

fn require_staged_sector(
    device: &mut impl BlockDevice,
    lba: u64,
    expected: &[u8; BYTES],
) -> Result<(), &'static str> {
    let mut observed = [0; BYTES];
    if device.read_blocks(lba..lba + 1, &mut observed).ok() != Some(BYTES) || observed != *expected
    {
        return Err("namespace staged sector differs");
    }
    Ok(())
}
fn verify<D: BlockDevice>(device: &mut D, operation: Operation) -> Result<(), &'static str> {
    let state =
        recover(device, &mut [0; BYTES]).map_err(|_| "namespace checkpoint recovery failed")?;
    let (slot, generation, previous_generation, previous_root) = operation.checkpoint();
    if state.slot != slot
        || state.checkpoint.volume != VOLUME
        || state.checkpoint.generation.get() != generation
        || state.checkpoint.root_lba != operation.root()
        || !state.other.is_ok_and(|old| {
            old.volume == VOLUME
                && old.generation.get() == previous_generation
                && old.root_lba == previous_root
        })
    {
        return Err("unexpected namespace checkpoints");
    }
    verify_predecessor_trees(device)?;
    if matches!(operation, Operation::Mkdir | Operation::Rmdir)
        && !verify_new_entry_staging(device, Kind::Directory)?
    {
        return Err("mkdir metadata missing from retained tree");
    }
    if operation == Operation::Create {
        let geometry = device.geometry();
        let mut sector = [0; BYTES];
        if device.read_blocks(16..17, &mut sector).ok() != Some(BYTES) {
            return Err("created inode read failed");
        }
        let created =
            inode::Inode::parse(geometry, 16, &sector).map_err(|_| "created inode invalid")?;
        if created.metadata()
            != (inode::Metadata {
                inode: NEW_FILE,
                len_bytes: 0,
                uid: OWNER.uid,
                gid: OWNER.gid,
                mode: 0o640,
            })
            || created.extents().len() != 0
        {
            return Err("created inode ownership or allocation changed");
        }
    }
    verify_contents(device, operation, true)
}

fn verify_contents<D: BlockDevice>(
    device: &mut D,
    operation: Operation,
    published: bool,
) -> Result<(), &'static str> {
    let mut root = [0; BYTES];
    let mut reader =
        Volume::open(device, VOLUME, &mut root).map_err(|_| "namespace reader refused")?;
    let mut buffer = [0; 600];
    let mut read = |name| {
        reader.read_path(
            PathRequest {
                credentials: OWNER,
                path: name,
                offset: 0,
            },
            &mut buffer,
            PathScratch {
                extents: &mut [EMPTY_EXTENT; 1],
                index: &mut [None; 2],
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
    let payload_name = match operation {
        Operation::Rename => RENAMED,
        Operation::Unlink if !published => SOURCE,
        Operation::Create | Operation::Mkdir | Operation::Rmdir => SOURCE,
        Operation::Unlink => {
            if !matches!(read(SOURCE), Err(Error::Missing))
                || !matches!(read(RENAMED), Err(Error::Missing))
            {
                return Err("unlinked fixture has an unexpected remaining file");
            }
            return Ok(());
        }
    };
    let missing = if operation == Operation::Rename {
        SOURCE
    } else {
        RENAMED
    };
    if !matches!(read(missing), Err(Error::Missing))
        || !matches!(read(payload_name), Ok(600))
        || !buffer
            .iter()
            .enumerate()
            .all(|(i, &byte)| byte == (i as u8).wrapping_mul(17).wrapping_add(0x42))
    {
        return Err("namespace original payload or missing name changed");
    }
    if operation == Operation::Create {
        let mut eof = [0x23; 16];
        let opened = reader.read_path(
            PathRequest {
                credentials: OWNER,
                path: CREATED,
                offset: 0,
            },
            &mut eof,
            PathScratch {
                extents: &mut [EMPTY_EXTENT; 1],
                index: &mut [None; 2],
                sector: &mut [0; BYTES],
                inode: &mut [0; BYTES],
            },
            Limits {
                directory_blocks: NonZeroU32::MIN,
                index_blocks: NonZeroU32::MIN,
                data_transfer: NonZeroU32::MIN,
            },
        );
        let valid = if published {
            matches!(opened, Ok(0))
        } else {
            matches!(opened, Err(Error::Missing))
        };
        if !valid || eof != [0x23; 16] {
            return Err("create reopen did not preserve empty-file visibility or output");
        }
    }
    if matches!(operation, Operation::Mkdir | Operation::Rmdir) {
        let mut untouched = [0x23; 16];
        let mut lookup = |path| {
            reader.read_path(
                PathRequest {
                    credentials: OWNER,
                    path,
                    offset: 0,
                },
                &mut untouched,
                PathScratch {
                    extents: &mut [EMPTY_EXTENT; 1],
                    index: &mut [None; 2],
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
        let direct = lookup(FOLDER);
        let folder_visible = if operation == Operation::Mkdir {
            matches!(direct, Err(Error::NotFile))
        } else {
            matches!(direct, Err(Error::Missing))
        };
        if !folder_visible
            || !matches!(lookup("folder/missing"), Err(Error::Missing))
            || untouched != [0x23; 16]
        {
            return Err("directory operation did not preserve exact folder visibility");
        }
    }
    Ok(())
}

struct NamespaceDisk<'configuration, 'dma> {
    disk: WritableDisk<'configuration, 'dma>,
    geometry: Geometry,
    order: &'static [Io],
    completed: usize,
}

impl BlockDevice for NamespaceDisk<'_, '_> {
    type Error = ReadError<&'static str>;

    fn geometry(&self) -> Geometry {
        self.geometry
    }

    fn read_blocks(&mut self, lbas: Range<u64>, output: &mut [u8]) -> Result<usize, Self::Error> {
        if lbas.start >= lbas.end || lbas.end > self.geometry.block_count() {
            return Err(ReadError::BufferLength);
        }
        self.disk
            .read_blocks(FIRST + lbas.start..FIRST + lbas.end, output)
    }
}

impl WritableBlockDevice for NamespaceDisk<'_, '_> {
    fn write_block(&mut self, lba: u64, sector: &[u8]) -> Result<usize, Self::Error> {
        if self.order.get(self.completed) != Some(&Io::Write(lba)) {
            return Err(ReadError::BufferLength);
        }
        let count = self.disk.write_sector(FIRST + lba, sector)?;
        self.completed += 1;
        Ok(count)
    }

    fn flush(&mut self) -> Result<(), Self::Error> {
        if self.order.get(self.completed) != Some(&Io::Flush) {
            return Err(ReadError::BufferLength);
        }
        self.disk.flush()?;
        self.completed += 1;
        Ok(())
    }
}
