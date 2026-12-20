//! Native copy-on-write namespace edits on freshly created virtual media.

use bnix_gpt::{
    Geometry,
    block::{BlockDevice, partition::PartitionDevice},
};
use bnix_rootfs::{
    commit::WritableBlockDevice,
    file::Credentials,
    inventory::Node,
    namespace_edit::{self, Change, Outcome, Request},
    recover,
    space::Extent,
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

/// # Safety
/// The one-BSP fixture owns the exclusive late-inserted QEMU function and its
/// fresh regular-file image. Reopen phases require read-only backing.
pub(crate) unsafe fn probe_hotplug_virtio_namespace_edit(
    tables: &mut Tables,
    frames: &mut FrameAllocator<'_>,
    phase: &str,
) {
    let (unlink, reopen) = match phase {
        "rename" => (false, false),
        "rename-reopen" => (false, true),
        "unlink" => (true, false),
        "unlink-reopen" => (true, true),
        _ => panic!("unknown VirtIO namespace edit phase"),
    };
    let (bus, result) = if reopen {
        // SAFETY: Only the authorized read-only fixture can reach this path.
        unsafe { probe(tables, frames, |reader| reopen_fixture(reader, unlink)) }
    } else {
        // SAFETY: Commit owns the new writable fixture and the isolated DMA.
        unsafe {
            probe_device(tables, frames, Access::BusMaster, |adapter| {
                edit_fixture(adapter, unlink)
            })
        }
    };
    if result.is_none() {
        serial::line(format_args!(
            "BNIX_VIRTIO_NAMESPACE_EDIT target=absent phase={phase} bus={bus:02x}"
        ));
        return;
    }
    let root = if unlink { 16 } else { 15 };
    let name = if unlink {
        "unlinked"
    } else {
        "renamed payload=600"
    };
    let writes = if reopen {
        0
    } else if unlink {
        4
    } else {
        3
    };
    let flushes = if reopen { 0 } else { 2 };
    serial::line(format_args!(
        "BNIX_VIRTIO_NAMESPACE_EDIT bdf={bus:02x}:00.0 phase={phase} slot=0 generation=13 root_lba={root} previous_generation=12 previous_root=8 outcome={name} old_trees_match=1 writes={writes} flushes={flushes} status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1"
    ));
}

fn edit_fixture(
    adapter: &mut BlockConfiguration<ReadBus<'_>>,
    unlink: bool,
) -> Result<(), &'static str> {
    let mut disk = WritableDisk::new(adapter, BLOCKS)?;
    let partition = fixture_partition(&mut disk)?;
    let geometry = Geometry::new(BYTES as u32, partition.last_lba - partition.first_lba + 1)
        .map_err(|_| "namespace fixture partition geometry")?;
    let order = if unlink { UNLINK } else { RENAME };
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
        edit(&mut volume, denied, unlink),
        Err(namespace_edit::Error::Denied)
    ) || volume.completed != 0
    {
        return Err("namespace edit permission denial issued a mutation");
    }
    let result = edit(&mut volume, OWNER, unlink).map_err(|error| {
        serial::line(format_args!("Namespace edit: {error:?}"));
        "namespace edit refused"
    })?;
    if !matches!(result, Outcome::Committed(committed) if committed.slot == 0 && committed.checkpoint.generation.get() == 13)
        || volume.completed != order.len()
    {
        return Err("namespace edit did not complete exact publication order");
    }
    verify(&mut volume, unlink)
}

fn edit<D: WritableBlockDevice>(
    volume: &mut D,
    credentials: Credentials,
    unlink: bool,
) -> Result<Outcome, namespace_edit::Error<D::Error>> {
    namespace_edit::apply(
        volume,
        Request {
            volume: VOLUME,
            generation: NonZeroU64::new(12).unwrap(),
            credentials,
            name: SOURCE,
            inode: FILE,
            change: if unlink {
                Change::Unlink
            } else {
                Change::Rename(RENAMED)
            },
        },
        &[],
        namespace_edit::Scratch {
            nodes: &mut [Node::default(); 2],
            jobs: &mut [],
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

fn reopen_fixture(reader: &mut Reader<'_, ReadBus<'_>>, unlink: bool) -> Result<(), &'static str> {
    let mut disk = NativeBlocks::new(reader, BLOCKS)?;
    let entry = fixture_partition(&mut disk)?;
    let mut partition =
        PartitionDevice::new(&mut disk, entry).map_err(|_| "namespace reopen bounds")?;
    verify(&mut partition, unlink)
}

fn verify<D: BlockDevice>(device: &mut D, unlink: bool) -> Result<(), &'static str> {
    let state =
        recover(device, &mut [0; BYTES]).map_err(|_| "namespace checkpoint recovery failed")?;
    if state.slot != 0
        || state.checkpoint.volume != VOLUME
        || state.checkpoint.generation.get() != 13
        || state.checkpoint.root_lba != if unlink { 16 } else { 15 }
        || !state
            .other
            .is_ok_and(|old| old.generation.get() == 12 && old.root_lba == 8)
    {
        return Err("unexpected namespace checkpoints");
    }
    verify_predecessor_trees(device)?;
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
                index: &mut [None; 1],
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
    if !matches!(read(SOURCE), Err(Error::Missing)) {
        return Err("removed name remains available in published namespace");
    }
    let renamed = read(RENAMED);
    if unlink {
        if !matches!(renamed, Err(Error::Missing)) {
            return Err("unlinked fixture has an unexpected remaining file");
        }
    } else if !matches!(renamed, Ok(600))
        || !buffer
            .iter()
            .enumerate()
            .all(|(i, &byte)| byte == (i as u8).wrapping_mul(17).wrapping_add(0x42))
    {
        return Err("renamed file payload changed");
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
