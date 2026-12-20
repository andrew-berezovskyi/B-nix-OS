//! Bounded native write-at fixtures on exclusively owned disposable media.

use bnix_gpt::{
    Geometry,
    block::{BlockDevice, partition::PartitionDevice},
};
use bnix_rootfs::{
    commit::WritableBlockDevice,
    file::Credentials,
    file_write::{self, Outcome, Request},
    inventory::{DirectoryJob, Node},
    recover,
    space::Extent,
    volume_read::{Limits, PathRequest, PathScratch, Reader as Volume},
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
const EMPTY_EXTENT: Extent = Extent { start: 0, end: 0 };

#[derive(Clone, Copy, Eq, PartialEq)]
enum Io {
    Write(u64),
    Flush,
}
const PARTIAL: &[Io] = &[
    Io::Write(14),
    Io::Write(15),
    Io::Write(16),
    Io::Write(17),
    Io::Write(18),
    Io::Flush,
    Io::Write(0),
    Io::Flush,
];
const GAP: &[Io] = &[
    Io::Write(14),
    Io::Write(15),
    Io::Write(16),
    Io::Write(17),
    Io::Write(18),
    Io::Write(19),
    Io::Flush,
    Io::Write(0),
    Io::Flush,
];

#[derive(Clone, Copy)]
enum Operation {
    Partial,
    Gap,
}

impl Operation {
    fn offset(self) -> u64 {
        match self {
            Self::Partial => 509,
            Self::Gap => 1025,
        }
    }
    fn payload(self) -> &'static [u8] {
        match self {
            Self::Partial => b"BNIX-RANGE",
            Self::Gap => b"GAP!",
        }
    }
    fn length(self) -> usize {
        match self {
            Self::Partial => 600,
            Self::Gap => 1029,
        }
    }
    fn gap(self) -> usize {
        match self {
            Self::Partial => 0,
            Self::Gap => 425,
        }
    }
    fn root(self) -> u64 {
        match self {
            Self::Partial => 18,
            Self::Gap => 19,
        }
    }
    fn order(self) -> &'static [Io] {
        match self {
            Self::Partial => PARTIAL,
            Self::Gap => GAP,
        }
    }
}

/// # Safety
/// The caller owns the exclusive late-added QEMU device, one BSP and fresh
/// disposable regular-file image. Reopen requires read-only backing.
pub(crate) unsafe fn probe_hotplug_virtio_write_at(
    tables: &mut Tables,
    frames: &mut FrameAllocator<'_>,
    phase: &str,
) {
    let (operation, reopen) = match phase {
        "partial" => (Operation::Partial, false),
        "partial-reopen" => (Operation::Partial, true),
        "gap" => (Operation::Gap, false),
        "gap-reopen" => (Operation::Gap, true),
        _ => panic!("unknown VirtIO write-at phase"),
    };
    let (bus, result) = if reopen {
        // SAFETY: Only the paired read-only fixture can reach this path.
        unsafe { probe(tables, frames, |reader| reopen_fixture(reader, operation)) }
    } else {
        // SAFETY: The authorized exclusive fixture owns the DMA and mutable disk.
        unsafe {
            probe_device(tables, frames, Access::BusMaster, |adapter| {
                edit_fixture(adapter, operation)
            })
        }
    };
    if result.is_none() {
        serial::line(format_args!(
            "BNIX_VIRTIO_WRITE_AT target=absent phase={phase} bus={bus:02x}"
        ));
        return;
    }
    let root = operation.root();
    let file_bytes = operation.length();
    let range_bytes = operation.payload().len();
    let gap_bytes = operation.gap();
    let controls = if reopen {
        ""
    } else {
        " denied=1 full=1 noop=1"
    };
    let writes = if reopen {
        0
    } else {
        operation.order().len() - 2
    };
    let flushes = if reopen { 0 } else { 2 };
    serial::line(format_args!(
        "BNIX_VIRTIO_WRITE_AT bdf={bus:02x}:00.0 phase={phase} slot=0 generation=13 root_lba={root} previous_generation=12 previous_root=8 file_bytes={file_bytes} range_bytes={range_bytes} gap_bytes={gap_bytes} old_trees_match=1 file_match=1{controls} writes={writes} flushes={flushes} status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1"
    ));
}

fn edit_fixture(
    adapter: &mut BlockConfiguration<ReadBus<'_>>,
    operation: Operation,
) -> Result<(), &'static str> {
    let mut disk = WritableDisk::new(adapter, BLOCKS)?;
    let partition = fixture_partition(&mut disk)?;
    let geometry = Geometry::new(BYTES as u32, partition.last_lba - partition.first_lba + 1)
        .map_err(|_| "write-at partition geometry")?;
    let order = operation.order();
    let mut volume = OrderedDisk {
        disk,
        geometry,
        order,
        attempted: 0,
        completed: 0,
    };
    verify(&mut volume, operation, false)?;
    let request = Request {
        volume: VOLUME,
        generation: NonZeroU64::new(12).unwrap(),
        credentials: OWNER,
        name: "report",
        inode: FILE,
        offset: operation.offset(),
        bytes: operation.payload(),
    };
    if !matches!(
        apply(
            &mut volume,
            Request {
                credentials: Credentials {
                    uid: 1002,
                    gid: OWNER.gid
                },
                ..request
            },
            &[]
        ),
        Err(file_write::Error::Denied)
    ) || !matches!(
        apply(
            &mut volume,
            Request {
                offset: u64::MAX,
                bytes: &[],
                ..request
            },
            &[]
        ),
        Ok(Outcome::Unchanged { length: 600 })
    ) || !matches!(
        apply(
            &mut volume,
            Request { ..request },
            &[Extent {
                start: 14,
                end: 192
            }]
        ),
        Err(file_write::Error::Full)
    ) || volume.attempted != 0
        || volume.completed != 0
    {
        return Err("write-at controls issued an unexpected mutation or result");
    }
    verify(&mut volume, operation, false)?;
    let outcome = apply(&mut volume, request, &[]).map_err(|error| {
        serial::line(format_args!("Write-at: {error:?}"));
        "write-at publication refused"
    })?;
    if !matches!(outcome, Outcome::Committed { commit, bytes, length } if commit.slot == 0 && commit.checkpoint.generation.get() == 13 && commit.checkpoint.root_lba == operation.root() && bytes == operation.payload().len() && length == operation.length() as u64)
        || volume.attempted != order.len()
        || volume.completed != order.len()
    {
        return Err("write-at did not complete the exact publication sequence");
    }
    verify(&mut volume, operation, true)
}

fn apply<D: WritableBlockDevice>(
    volume: &mut D,
    request: Request<'_>,
    pinned: &[Extent],
) -> Result<Outcome, file_write::Error<D::Error>> {
    file_write::write_at(
        volume,
        request,
        pinned,
        file_write::Scratch {
            nodes: &mut [Node::default(); 2],
            jobs: &mut [DirectoryJob::default(); 1],
            current_claims: &mut [EMPTY_EXTENT; 12],
            previous_claims: &mut [EMPTY_EXTENT; 12],
            root: &mut [0; BYTES],
            leaf: &mut [0; BYTES],
            index: &mut [0; BYTES],
            inode: &mut [0; BYTES],
            new_index: &mut [0; BYTES],
            transfer: &mut [0; BYTES],
            stage: &mut [0; BYTES * 2],
            payload: &mut [0; 1029],
        },
        4,
        NonZeroU32::MIN,
    )
}

fn reopen_fixture(
    reader: &mut Reader<'_, ReadBus<'_>>,
    operation: Operation,
) -> Result<(), &'static str> {
    let mut disk = NativeBlocks::new(reader, BLOCKS)?;
    let entry = fixture_partition(&mut disk)?;
    let mut partition =
        PartitionDevice::new(&mut disk, entry).map_err(|_| "write-at reopen bounds")?;
    verify(&mut partition, operation, true)
}

fn verify<D: BlockDevice>(
    device: &mut D,
    operation: Operation,
    published: bool,
) -> Result<(), &'static str> {
    let state =
        recover(device, &mut [0; BYTES]).map_err(|_| "write-at checkpoint recovery failed")?;
    let (slot, generation, root, previous_generation, previous_root) = if published {
        (0, 13, operation.root(), 12, 8)
    } else {
        (1, 12, 8, 7, 2)
    };
    if state.slot != slot
        || state.checkpoint.volume != VOLUME
        || state.checkpoint.generation.get() != generation
        || state.checkpoint.root_lba != root
        || !state.other.is_ok_and(|old| {
            old.volume == VOLUME
                && old.generation.get() == previous_generation
                && old.root_lba == previous_root
        })
    {
        return Err("write-at checkpoint identity differed");
    }
    verify_predecessor_trees(device)?;
    let mut root = [0; BYTES];
    let mut reader =
        Volume::open(device, VOLUME, &mut root).map_err(|_| "write-at volume open refused")?;
    let mut buffer = [0x23; 1030];
    let count = reader
        .read_path(
            PathRequest {
                credentials: OWNER,
                path: "report",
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
        .map_err(|_| "write-at final file read failed")?;
    let length = if published { operation.length() } else { 600 };
    if count != length
        || !buffer[..count].iter().enumerate().all(|(i, &byte)| {
            let offset = operation.offset() as usize;
            let expected = if published && (offset..offset + operation.payload().len()).contains(&i)
            {
                operation.payload()[i - offset]
            } else if i < 600 {
                (i as u8).wrapping_mul(17).wrapping_add(0x42)
            } else {
                0
            };
            byte == expected
        })
        || buffer[count..].iter().any(|&byte| byte != 0x23)
    {
        return Err("write-at file bytes or EOF differed");
    }
    Ok(())
}

struct OrderedDisk<'configuration, 'dma> {
    disk: WritableDisk<'configuration, 'dma>,
    geometry: Geometry,
    order: &'static [Io],
    attempted: usize,
    completed: usize,
}
impl BlockDevice for OrderedDisk<'_, '_> {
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
impl WritableBlockDevice for OrderedDisk<'_, '_> {
    fn write_block(&mut self, lba: u64, sector: &[u8]) -> Result<usize, Self::Error> {
        self.attempted += 1;
        if self.order.get(self.completed) != Some(&Io::Write(lba)) {
            return Err(ReadError::BufferLength);
        }
        let count = self.disk.write_sector(FIRST + lba, sector)?;
        self.completed += 1;
        Ok(count)
    }
    fn flush(&mut self) -> Result<(), Self::Error> {
        self.attempted += 1;
        if self.order.get(self.completed) != Some(&Io::Flush) {
            return Err(ReadError::BufferLength);
        }
        self.disk.flush()?;
        self.completed += 1;
        Ok(())
    }
}
