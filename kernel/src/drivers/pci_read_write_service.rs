//! Scoped writable admission for explicitly authorized range and namespace fixtures.

use bnix_gpt::{
    Geometry,
    block::{BlockDevice, Copies},
};
use bnix_rootfs::{
    Checkpoint,
    commit::WritableBlockDevice,
    file::Credentials,
    inventory, recover,
    space::Extent,
    volume_read::{self, Limits, PathRequest, PathScratch, Reader},
};
use bnix_virtio_pci::{block::BlockConfiguration, read::Error as ReadError};
use core::{num::NonZeroU32, ops::Range};

use super::{
    BYTES, FrameAllocator, ReadBus, Tables,
    blocks::GptScratch,
    storage_fixture::{self, CreationFixture, WriteProfile},
    write_blocks::WritableDisk,
};

const BLOCKS: u64 = 4096;
const FIRST: u64 = 64;
const LAST: u64 = 255;
const EMPTY: Extent = Extent { start: 0, end: 0 };
const OWNER: Credentials = Credentials {
    uid: 1001,
    gid: 2002,
};
const PATCH: &[u8; 10] = b"BNIX-RANGE";

type DeviceError = ReadError<&'static str>;

const fn guid(kind: u8) -> [u8; 16] {
    [
        kind, 0, 0x38, 0xb4, 0x69, 0x6e, 0, 0x40, 0x80, 0, 0, 0, 0, 0, 0, 1,
    ]
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Snapshot {
    Initial,
    Published,
}

impl Snapshot {
    fn matches(
        self,
        profile: WriteProfile,
        slot: u8,
        current: Checkpoint,
        previous: Checkpoint,
    ) -> bool {
        let expected = match (profile, self) {
            (WriteProfile::Rmdir, Self::Initial) => (0, 13, 17, 12, 8),
            (WriteProfile::Rmdir, Self::Published) => (1, 14, 4, 13, 17),
            (_, Self::Initial) => (1, 12, 8, 7, 2),
            (_, Self::Published) => (0, 13, profile.root(), 12, 8),
        };
        current.volume == guid(3)
            && previous.volume == guid(3)
            && (
                slot,
                current.generation.get(),
                current.root_lba,
                previous.generation.get(),
                previous.root_lba,
            ) == expected
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum Mutation {
    Block(u64),
    Flush,
}
const RANGE_ORDER: &[Mutation] = &[
    Mutation::Block(14),
    Mutation::Block(15),
    Mutation::Block(16),
    Mutation::Block(17),
    Mutation::Block(18),
    Mutation::Flush,
    Mutation::Block(0),
    Mutation::Flush,
];
const RENAME_ORDER: &[Mutation] = &[
    Mutation::Block(14),
    Mutation::Block(15),
    Mutation::Flush,
    Mutation::Block(0),
    Mutation::Flush,
];
const UNLINK_ORDER: &[Mutation] = &[
    Mutation::Block(14),
    Mutation::Block(15),
    Mutation::Block(16),
    Mutation::Flush,
    Mutation::Block(0),
    Mutation::Flush,
];
const CREATION_ORDER: &[Mutation] = &[
    Mutation::Block(16),
    Mutation::Block(14),
    Mutation::Block(15),
    Mutation::Block(17),
    Mutation::Flush,
    Mutation::Block(0),
    Mutation::Flush,
];
const RMDIR_ORDER: &[Mutation] = &[
    Mutation::Block(2),
    Mutation::Block(3),
    Mutation::Block(4),
    Mutation::Flush,
    Mutation::Block(1),
    Mutation::Flush,
];

impl WriteProfile {
    fn order(self) -> &'static [Mutation] {
        match self {
            Self::Range => RANGE_ORDER,
            Self::Rename => RENAME_ORDER,
            Self::Unlink => UNLINK_ORDER,
            Self::Create | Self::Mkdir => CREATION_ORDER,
            Self::Rmdir => RMDIR_ORDER,
        }
    }
    pub(super) fn root(self) -> u64 {
        match self {
            Self::Range => 18,
            Self::Rename => 15,
            Self::Unlink => 16,
            Self::Create | Self::Mkdir => 17,
            Self::Rmdir => 4,
        }
    }
}

/// The trusted kernel workload may read only the checked partition and stage
/// only the approved first COW publication. The adapter cannot outlive its
/// exclusive transport, bypass barriers, or write retained tree sectors.
pub(crate) struct StorageWritable<'configuration, 'dma> {
    disk: WritableDisk<'configuration, 'dma>,
    geometry: Geometry,
    profile: WriteProfile,
    initial: Snapshot,
    next: usize,
    poisoned: bool,
}

impl StorageWritable<'_, '_> {
    /// Exact volume identity already verified by the admission path.
    pub(crate) fn volume_id(&self) -> [u8; 16] {
        guid(3)
    }

    fn begin(&mut self, event: Mutation) -> Result<(), DeviceError> {
        if self.poisoned
            || self.initial != Snapshot::Initial
            || self.profile.order().get(self.next) != Some(&event)
        {
            self.poisoned = true;
            return Err(ReadError::Bus("unapproved scoped storage mutation"));
        }
        // Until exact completion, no future request may be submitted.
        self.poisoned = true;
        Ok(())
    }

    fn complete(&mut self) {
        self.next += 1;
        self.poisoned = false;
    }
}

impl BlockDevice for StorageWritable<'_, '_> {
    type Error = DeviceError;
    fn geometry(&self) -> Geometry {
        self.geometry
    }
    fn read_blocks(&mut self, range: Range<u64>, data: &mut [u8]) -> Result<usize, Self::Error> {
        if self.poisoned || range.start >= range.end || range.end > self.geometry.block_count() {
            return Err(ReadError::BufferLength);
        }
        self.disk
            .read_blocks(FIRST + range.start..FIRST + range.end, data)
    }
}

impl WritableBlockDevice for StorageWritable<'_, '_> {
    fn write_block(&mut self, lba: u64, sector: &[u8]) -> Result<usize, Self::Error> {
        self.begin(Mutation::Block(lba))?;
        // The checked profile order grants this exact LBA. Namespace profiles
        // additionally admit only the exact authorized v1 metadata bytes.
        if self.profile == WriteProfile::Rename {
            let mut expected = [0; BYTES];
            storage_fixture::rename_sector(self.geometry, lba, &mut expected)
                .map_err(ReadError::Bus)?;
            if sector != expected {
                return Err(ReadError::Bus("unapproved rename sector contents"));
            }
        }
        if self.profile == WriteProfile::Unlink {
            let mut expected = [0; BYTES];
            storage_fixture::unlink_sector(self.geometry, lba, &mut expected)
                .map_err(ReadError::Bus)?;
            if sector != expected {
                return Err(ReadError::Bus("unapproved unlink sector contents"));
            }
        }
        if let Some(fixture) = self.profile.creation() {
            let mut expected = [0; BYTES];
            storage_fixture::creation_sector(self.geometry, fixture, lba, &mut expected)
                .map_err(ReadError::Bus)?;
            if sector != expected {
                return Err(ReadError::Bus("unapproved creation sector contents"));
            }
        }
        if self.profile == WriteProfile::Rmdir {
            let mut expected = [0; BYTES];
            storage_fixture::rmdir_sector(self.geometry, lba, &mut expected)
                .map_err(ReadError::Bus)?;
            if sector != expected {
                return Err(ReadError::Bus("unapproved rmdir sector contents"));
            }
        }
        let count = self.disk.write_sector(FIRST + lba, sector)?;
        if count != BYTES {
            return Err(ReadError::BufferLength);
        }
        self.complete();
        Ok(count)
    }

    fn flush(&mut self) -> Result<(), Self::Error> {
        self.begin(Mutation::Flush)?;
        self.disk.flush()?;
        self.complete();
        Ok(())
    }
}

pub(crate) struct Evidence {
    pub(crate) published: bool,
    pub(crate) writes: usize,
    pub(crate) flushes: usize,
}

/// The write queue is already within the exclusive BAR/MMIO/DMA lease. The
/// callback starts only after exact GPT and both complete tree inventories.
/// A failed callback or postcheck leaves no usable storage owner; the outer
/// lease must still reset before releasing device-visible resources.
pub(super) fn mount_and_write<T>(
    adapter: &mut BlockConfiguration<ReadBus<'_>>,
    tables: &Tables,
    frames: &mut FrameAllocator<'_>,
    profile: WriteProfile,
    operation: impl FnOnce(
        &mut StorageWritable<'_, '_>,
        &Tables,
        &mut FrameAllocator<'_>,
    ) -> Result<T, &'static str>,
) -> Result<(T, Evidence), &'static str> {
    let mut disk = WritableDisk::new(adapter, BLOCKS).map_err(|_| "writable-init")?;
    let mut gpt = GptScratch::new().map_err(|_| "gpt-scratch")?;
    let table = gpt.discover(&mut disk).map_err(|_| "gpt-invalid")?;
    if !matches!(table.copies, Copies::Matched)
        || table.header.disk_guid() != guid(0)
        || table.header.usable_lbas() != (34..=4062)
    {
        return Err("gpt-identity");
    }
    let mut entries = table.table.iter();
    let partition = entries.next().ok_or("partition-missing")?;
    if partition.slot != 1
        || partition.type_guid != guid(2)
        || partition.unique_guid != guid(1)
        || partition.lbas() != (FIRST..=LAST)
        || partition.attributes != 0
        || entries.next().is_some()
    {
        return Err("partition-identity");
    }
    let geometry =
        Geometry::new(BYTES as u32, LAST - FIRST + 1).map_err(|_| "partition-geometry")?;
    let mut volume = StorageWritable {
        disk,
        geometry,
        profile,
        initial: Snapshot::Published,
        next: 0,
        poisoned: false,
    };
    volume.initial = validate(&mut volume, profile)?;
    if profile != WriteProfile::Range && volume.initial != Snapshot::Initial {
        return Err("checkpoint-identity");
    }
    let result = operation(&mut volume, tables, frames)?;
    if volume.poisoned || (volume.next != 0 && volume.next != profile.order().len()) {
        return Err("write-sequence-uncertain");
    }
    let published = volume.next == profile.order().len();
    if !published {
        match profile {
            WriteProfile::Range => {}
            WriteProfile::Rename => return Err("rename-not-published"),
            WriteProfile::Unlink => return Err("unlink-not-published"),
            WriteProfile::Create => return Err("create-not-published"),
            WriteProfile::Mkdir => return Err("mkdir-not-published"),
            WriteProfile::Rmdir => return Err("rmdir-not-published"),
        }
    }
    let expected = if published {
        Snapshot::Published
    } else {
        volume.initial
    };
    if validate(&mut volume, profile)? != expected {
        return Err("post-checkpoint-identity");
    }
    Ok((
        result,
        Evidence {
            published: expected == Snapshot::Published,
            writes: if published {
                profile.order().len() - 2
            } else {
                0
            },
            flushes: if published { 2 } else { 0 },
        },
    ))
}

fn validate(
    device: &mut impl BlockDevice,
    profile: WriteProfile,
) -> Result<Snapshot, &'static str> {
    let recovered = recover(device, &mut [0; BYTES]).map_err(|_| "checkpoint-recovery")?;
    let previous = recovered.other.map_err(|_| "checkpoint-peer")?;
    let current = recovered.checkpoint;
    let snapshot = [Snapshot::Initial, Snapshot::Published]
        .into_iter()
        .find(|snapshot| snapshot.matches(profile, recovered.slot, current, previous))
        .ok_or("checkpoint-identity")?;
    for (tree, peer) in [(current, previous), (previous, current)] {
        let summary = inventory::scan(
            device,
            tree,
            Some(peer),
            inventory::Scratch {
                nodes: &mut [inventory::Node::default(); 2],
                jobs: &mut [inventory::DirectoryJob::default(); 1],
                claims: &mut [EMPTY; 12],
                root: &mut [0; BYTES],
                leaf: &mut [0; BYTES],
                inode: &mut [0; BYTES],
            },
            4,
        )
        .map_err(|_| "volume-inventory")?;
        let retained_mkdir = profile == WriteProfile::Rmdir
            && ((snapshot == Snapshot::Initial && tree == current)
                || (snapshot == Snapshot::Published && tree == previous));
        let (directories, files, bytes, owned_blocks) = if retained_mkdir {
            (2, 1, 600, 10)
        } else if snapshot == Snapshot::Published && tree == current {
            if profile == WriteProfile::Unlink {
                (1, 0, 0, 6)
            } else if let Some(fixture) = profile.creation() {
                let (directories, files) = fixture.counts();
                (directories, files, 600, 10)
            } else {
                (1, 1, 600, 9)
            }
        } else {
            (1, 1, 600, 9)
        };
        if summary.directories != directories
            || summary.files != files
            || summary.file_bytes != bytes
            || summary.owned_blocks != owned_blocks
        {
            return Err("volume-summary");
        }
    }
    if profile == WriteProfile::Rename {
        storage_fixture::verify_predecessors(device)?;
        match snapshot {
            Snapshot::Initial => storage_fixture::verify_unpublished(device)?,
            Snapshot::Published => storage_fixture::verify_publication(device)?,
        }
    }
    if profile == WriteProfile::Unlink {
        storage_fixture::verify_predecessors(device).map_err(|_| "unlink-predecessor-bytes")?;
        match snapshot {
            Snapshot::Initial => storage_fixture::verify_unlink_unpublished(device)?,
            Snapshot::Published => storage_fixture::verify_unlink_publication(device)?,
        }
    }
    if let Some(fixture) = profile.creation() {
        storage_fixture::verify_predecessors(device).map_err(|_| "creation-predecessor-bytes")?;
        match snapshot {
            Snapshot::Initial => storage_fixture::verify_creation_unpublished(device)?,
            Snapshot::Published => storage_fixture::verify_creation_publication(device, fixture)?,
        }
    }
    if profile == WriteProfile::Rmdir {
        match snapshot {
            Snapshot::Initial => storage_fixture::verify_rmdir_initial(device)?,
            Snapshot::Published => {
                storage_fixture::verify_rmdir_retained(device)?;
                storage_fixture::verify_rmdir_publication(device)?;
            }
        }
    }
    // Verify the selected file name and complete expected content before
    // admitting an operation or acknowledging its durable publication.
    let mut root = [0; BYTES];
    let mut reader = Reader::open(device, guid(3), &mut root).map_err(|_| "file-volume")?;
    if profile == WriteProfile::Unlink && snapshot == Snapshot::Published {
        let mut untouched = [0x23];
        if !matches!(
            reader.read_path(
                PathRequest {
                    credentials: OWNER,
                    path: "report",
                    offset: 0
                },
                &mut untouched,
                PathScratch {
                    extents: &mut [EMPTY; 1],
                    index: &mut [None; 2],
                    sector: &mut [0; BYTES],
                    inode: &mut [0; BYTES]
                },
                Limits {
                    directory_blocks: NonZeroU32::MIN,
                    index_blocks: NonZeroU32::MIN,
                    data_transfer: NonZeroU32::MIN
                },
            ),
            Err(volume_read::Error::Missing)
        ) || untouched != [0x23]
        {
            return Err("unlink-source-visibility");
        }
        return Ok(snapshot);
    }
    let mut payload = [0x23; 601];
    let name = if profile == WriteProfile::Rename && snapshot == Snapshot::Published {
        "renamed"
    } else {
        "report"
    };
    let count = reader
        .read_path(
            PathRequest {
                credentials: OWNER,
                path: name,
                offset: 0,
            },
            &mut payload,
            PathScratch {
                extents: &mut [EMPTY; 1],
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
        .map_err(|_| "file-read")?;
    if count != 600
        || payload[600] != 0x23
        || !payload[..count].iter().enumerate().all(|(i, &byte)| {
            let expected = if profile == WriteProfile::Range
                && snapshot == Snapshot::Published
                && (509..519).contains(&i)
            {
                PATCH[i - 509]
            } else {
                (i as u8).wrapping_mul(17).wrapping_add(0x42)
            };
            byte == expected
        })
    {
        return Err("file-payload");
    }
    if profile == WriteProfile::Rename {
        let absent = if snapshot == Snapshot::Published {
            "report"
        } else {
            "renamed"
        };
        if !matches!(
            reader.read_path(
                PathRequest {
                    credentials: OWNER,
                    path: absent,
                    offset: 0
                },
                &mut [],
                PathScratch {
                    extents: &mut [EMPTY; 1],
                    index: &mut [None; 2],
                    sector: &mut [0; BYTES],
                    inode: &mut [0; BYTES]
                },
                Limits {
                    directory_blocks: NonZeroU32::MIN,
                    index_blocks: NonZeroU32::MIN,
                    data_transfer: NonZeroU32::MIN
                },
            ),
            Err(volume_read::Error::Missing)
        ) {
            return Err("rename-source-visibility");
        }
    }
    if let Some(fixture) = profile.creation() {
        verify_creation_visibility(&mut reader, fixture, snapshot == Snapshot::Published)?;
    }
    if profile == WriteProfile::Rmdir {
        match snapshot {
            Snapshot::Initial => {
                verify_creation_visibility(&mut reader, CreationFixture::Directory, true)?
            }
            Snapshot::Published => verify_removed_directory(&mut reader)?,
        }
    }
    Ok(snapshot)
}

fn verify_creation_visibility<D: BlockDevice>(
    reader: &mut Reader<'_, '_, D>,
    fixture: CreationFixture,
    published: bool,
) -> Result<(), &'static str> {
    let mut output = [0x23];
    let mut read = |name| {
        reader.read_path(
            PathRequest {
                credentials: OWNER,
                path: name,
                offset: 0,
            },
            &mut output,
            PathScratch {
                extents: &mut [EMPTY; 2],
                index: &mut [None; 2],
                sector: &mut [0; BYTES],
                inode: &mut [0; BYTES],
            },
            Limits {
                directory_blocks: NonZeroU32::new(2).unwrap(),
                index_blocks: NonZeroU32::MIN,
                data_transfer: NonZeroU32::MIN,
            },
        )
    };
    let valid = if !published {
        matches!(read(fixture.name()), Err(volume_read::Error::Missing))
    } else if fixture == CreationFixture::File {
        matches!(read(fixture.name()), Ok(0))
    } else {
        matches!(read(fixture.name()), Err(volume_read::Error::NotFile))
            && matches!(read("folder/missing"), Err(volume_read::Error::Missing))
    };
    if !valid || output != [0x23] {
        return Err("creation-entry-visibility");
    }
    Ok(())
}

fn verify_removed_directory<D: BlockDevice>(
    reader: &mut Reader<'_, '_, D>,
) -> Result<(), &'static str> {
    for path in ["folder", "folder/missing"] {
        let mut output = [0x23];
        if !matches!(
            reader.read_path(
                PathRequest {
                    credentials: OWNER,
                    path,
                    offset: 0
                },
                &mut output,
                PathScratch {
                    extents: &mut [EMPTY; 2],
                    index: &mut [None; 2],
                    sector: &mut [0; BYTES],
                    inode: &mut [0; BYTES]
                },
                Limits {
                    directory_blocks: NonZeroU32::new(2).unwrap(),
                    index_blocks: NonZeroU32::MIN,
                    data_transfer: NonZeroU32::MIN
                },
            ),
            Err(volume_read::Error::Missing)
        ) || output != [0x23]
        {
            return Err("rmdir-directory-visibility");
        }
    }
    Ok(())
}
