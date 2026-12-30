//! Generic owner layout and mount preparation. The scheduler supplies the
//! admitted mode. Only the native adapter implements its dispatch trait.

extern crate alloc;

use alloc::vec::Vec;
use bnix_rootfs::{
    file_write::{self, PlannerWorkspace},
    inode_index, inventory,
    publication_guard::Snapshot,
    space::Extent,
    volume_read::{Limits, PathScratch},
    writable_mount::{LookupScratch, MountSectors, WritableMount},
};

use super::{CAPACITY, SECTOR};

const EMPTY: Extent = Extent { start: 0, end: 0 };
// Both fixed-range fixtures admit one shallow BNIXIDX0 page. Its 32-byte
// header and 4-byte checksum leave room for 29 complete 16-byte records
// at this transport's sector width, matching the native inventory bound.
const SHALLOW_NODES: usize = (SECTOR - 32 - 4) / 16;

pub(super) struct FilesystemBuffers {
    pub(super) nodes: Vec<inventory::Node>,
    pub(super) jobs: Vec<inventory::DirectoryJob>,
    pub(super) current_claims: Vec<Extent>,
    pub(super) previous_claims: Vec<Extent>,
    pub(super) root: [u8; SECTOR],
    pub(super) leaf: [u8; SECTOR],
    pub(super) index: [u8; SECTOR],
    pub(super) new_leaf: [u8; SECTOR],
    pub(super) new_index: [u8; SECTOR],
    pub(super) transfer: [u8; SECTOR],
    pub(super) inode: [u8; SECTOR],
    pub(super) stage: [u8; 2 * SECTOR],
}

pub(super) fn filled_buffer<T: Clone>(count: usize, value: T) -> Result<Vec<T>, &'static str> {
    let mut buffer = Vec::new();
    buffer
        .try_reserve_exact(count)
        .map_err(|_| "writable RootFS scratch allocation failed")?;
    buffer.resize(count, value);
    Ok(buffer)
}

impl FilesystemBuffers {
    pub(super) fn new(native: bool, loaned: bool) -> Result<Self, &'static str> {
        // A 512-byte shallow index fits 29 nodes, with at most 28 data
        // extents per file inode. Reserve all owned ranges per snapshot.
        // The two already admitted fixed-range profiles use their native
        // authority's preallocated arrays instead of duplicating them here.
        let (nodes, jobs, claims) = if loaned {
            (0, 0, 0)
        } else if native {
            (SHALLOW_NODES, SHALLOW_NODES, 845)
        } else {
            (2, 1, 12)
        };
        Ok(Self {
            nodes: filled_buffer(nodes, inventory::Node::default())?,
            jobs: filled_buffer(jobs, inventory::DirectoryJob::default())?,
            current_claims: filled_buffer(claims, EMPTY)?,
            previous_claims: filled_buffer(claims, EMPTY)?,
            root: [0; SECTOR],
            leaf: [0; SECTOR],
            index: [0; SECTOR],
            new_leaf: [0; SECTOR],
            new_index: [0; SECTOR],
            transfer: [0; SECTOR],
            inode: [0; SECTOR],
            stage: [0; 2 * SECTOR],
        })
    }
    pub(super) fn stream_sectors(&mut self) -> file_write::StreamSectors<'_> {
        file_write::StreamSectors {
            root: &mut self.root,
            leaf: &mut self.leaf,
            index: &mut self.index,
            inode: &mut self.inode,
            new_index: &mut self.new_index,
            transfer: &mut self.transfer,
            stage: &mut self.stage,
        }
    }

    fn mount_sectors<'a>(&'a mut self, root: &'a mut [u8]) -> MountSectors<'a> {
        MountSectors {
            root,
            inventory_root: &mut self.root,
            inventory_leaf: &mut self.leaf,
            inventory_inode: &mut self.inode,
        }
    }
}

pub(super) struct LookupBuffers<I> {
    pub(super) root: [u8; SECTOR],
    pub(super) sector: [u8; SECTOR],
    pub(super) inode: [u8; SECTOR],
    pub(super) extents: [Extent; 8],
    pub(super) index: I,
}

impl<I: AsMut<[Option<inode_index::Entry>]>> LookupBuffers<I> {
    pub(super) fn new(index: I) -> Self {
        Self {
            root: [0; SECTOR],
            sector: [0; SECTOR],
            inode: [0; SECTOR],
            extents: [EMPTY; 8],
            index,
        }
    }
    pub(super) fn scratch(&mut self, limits: Limits) -> LookupScratch<'_> {
        LookupScratch {
            root: &mut self.root,
            path: PathScratch {
                extents: &mut self.extents,
                index: self.index.as_mut(),
                sector: &mut self.sector,
                inode: &mut self.inode,
            },
            limits,
        }
    }
}

pub(super) struct Backend<'device, D: PlannerWorkspace, I, M> {
    pub(super) volume: WritableMount<'device, D, CAPACITY, CAPACITY>,
    pub(super) lookup: LookupBuffers<I>,
    pub(super) buffers: FilesystemBuffers,
    pub(super) payload: Vec<u8>,
    pub(super) mode: M,
}

pub(super) struct Loan {
    pub(super) lookup: usize,
    pub(super) budget: u32,
}

/// The device owner already selected the profile and bound its banks.
/// Only that profile may choose the fixed lookup and inventory limits.
pub(super) trait LoanPolicy: Copy {
    fn loan(
        self,
        device: &impl PlannerWorkspace,
        identity: ([u8; 16], Snapshot),
    ) -> Result<Loan, &'static str>;
}

pub(super) type Loaned<'a, D, M> = Backend<'a, D, Vec<Option<inode_index::Entry>>, M>;

// Keep the descriptor table out of the scheduler frame. Reserve the real
// owner before validation so an allocation error never strands a mount.
#[inline(never)]
pub(super) fn prepare_loaned<D: PlannerWorkspace, M: LoanPolicy>(
    device: &mut D,
    identity: ([u8; 16], Snapshot),
    mode: M,
) -> Result<Vec<Loaned<'_, D, M>>, &'static str> {
    const {
        assert!(core::mem::size_of::<Loaned<'_, D, M>>() <= 16_384);
    }
    let limits = mode.loan(device, identity)?;
    let mut buffers = FilesystemBuffers::new(true, true)?;
    let index = filled_buffer(limits.lookup, None)?;
    let mut backend = Vec::new();
    backend
        .try_reserve_exact(1)
        .map_err(|_| "writable RootFS owner allocation failed")?;
    let (volume_id, pair) = identity;
    let volume = WritableMount::mount_workspace_snapshot(
        device,
        volume_id,
        pair,
        buffers.mount_sectors(&mut [0; SECTOR]),
        limits.budget,
    )
    .map_err(|_| "writable RootFS mount validation failed")?;
    backend.push(Backend {
        volume,
        lookup: LookupBuffers::new(index),
        buffers,
        payload: Vec::new(),
        mode,
    });
    Ok(backend)
}
