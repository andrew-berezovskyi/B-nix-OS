//! Bounded admission and complete inventory for the explicit native Q35 fixture.

use alloc::vec::Vec;
use bnix_gpt::{Geometry, block::BlockDevice};
#[cfg(feature = "storage-write-service")]
use bnix_rootfs::file_write::PlannerScratch;
use bnix_rootfs::{
    Checkpoint, inventory, publication_guard::Snapshot, recover, space::Extent, volume,
};
use core::num::NonZeroU64;

use super::{BYTES, storage_fixture, storage_nested};

pub(super) const FIRST: u64 = 64;
pub(super) const LAST: u64 = 2047;
const DISK_BLOCKS: u64 = 4096;
const LARGE_DISK_BLOCKS: u64 = 73_728;
const LARGE_LAST: u64 = 69_695;
pub(super) const LARGE_REPORT_BYTES: u64 = 32 * 1024 * 1024;
const NODES: usize = 29;
const CLAIMS: usize = 4 + NODES * 29;
const EMPTY: Extent = Extent { start: 0, end: 0 };
const OWNER: volume::RootDirectory = volume::RootDirectory {
    inode: NonZeroU64::MIN,
    uid: 1001,
    gid: 2002,
    mode: 0o750,
};

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum Scope {
    General,
    Nested,
    NestedCreate,
    NestedGeneral,
    NestedDirectory,
    NestedFixedRange,
    NestedLargeFixedRange,
}

impl Scope {
    pub(super) const fn guid(self, kind: u8) -> [u8; 16] {
        let tag = match self {
            Self::General => 0x3a,
            Self::Nested => 0x3b,
            Self::NestedCreate => 0x3c,
            Self::NestedGeneral => 0x3d,
            Self::NestedDirectory => 0x3e,
            Self::NestedFixedRange => 0x40,
            Self::NestedLargeFixedRange => 0x42,
        };
        [
            kind, 0, tag, 0xb4, 0x69, 0x6e, 0, 0x40, 0x80, 0, 0, 0, 0, 0, 0, 1,
        ]
    }

    pub(super) const fn disk_blocks(self) -> u64 {
        match self {
            Self::NestedLargeFixedRange => LARGE_DISK_BLOCKS,
            _ => DISK_BLOCKS,
        }
    }

    pub(super) const fn partition_last(self) -> u64 {
        match self {
            Self::NestedLargeFixedRange => LARGE_LAST,
            _ => LAST,
        }
    }

    pub(super) const fn partition_blocks(self) -> u64 {
        self.partition_last() - FIRST + 1
    }

    pub(super) fn geometry(self) -> Geometry {
        Geometry::new(BYTES as u32, self.partition_blocks()).unwrap()
    }

    pub(super) const fn is_nested(self) -> bool {
        !matches!(self, Self::General)
    }

    pub(super) const fn fixed_nested(self) -> bool {
        self.fixed_stage_count().is_some()
    }

    #[cfg(feature = "storage-write-service")]
    pub(super) const fn planner_workspace(self) -> bool {
        matches!(self, Self::NestedFixedRange | Self::NestedLargeFixedRange)
    }

    pub(super) const fn fixed_stage_count(self) -> Option<u64> {
        match self {
            Self::Nested | Self::NestedCreate => Some(5),
            Self::NestedFixedRange | Self::NestedLargeFixedRange => Some(4),
            _ => None,
        }
    }

    pub(super) const fn budget(self) -> u32 {
        match self {
            Self::General => 2,
            Self::Nested
            | Self::NestedCreate
            | Self::NestedGeneral
            | Self::NestedDirectory
            | Self::NestedFixedRange
            | Self::NestedLargeFixedRange => 4,
        }
    }
}

pub(super) struct Inventory {
    nodes: Vec<inventory::Node>,
    jobs: Vec<inventory::DirectoryJob>,
    pub(super) claims: Vec<Extent>,
    root: [u8; BYTES],
    leaf: [u8; BYTES],
    inode: [u8; BYTES],
}

/// The two enrolled fixed-range profiles lend only heap-owned arrays. The
/// driver's fixed scan sectors stay at their existing location throughout.
#[cfg(feature = "storage-write-service")]
pub(super) struct PlannerArrays {
    nodes: Vec<inventory::Node>,
    jobs: Vec<inventory::DirectoryJob>,
    current_claims: Vec<Extent>,
    previous_claims: Vec<Extent>,
}

#[cfg(feature = "storage-write-service")]
impl PlannerArrays {
    pub(super) fn scratch(&mut self) -> PlannerScratch<'_> {
        PlannerScratch {
            nodes: &mut self.nodes,
            jobs: &mut self.jobs,
            current_claims: &mut self.current_claims,
            previous_claims: &mut self.previous_claims,
        }
    }

    // Addresses are compared privately to verify that the same four Vec
    // allocations returned; diagnostic output contains only lengths, capacities
    // and the comparison result.
    pub(super) fn identity(&self) -> [(usize, usize, usize); 4] {
        fn allocation<T>(buffer: &Vec<T>) -> (usize, usize, usize) {
            (buffer.as_ptr() as usize, buffer.len(), buffer.capacity())
        }
        [
            allocation(&self.nodes),
            allocation(&self.jobs),
            allocation(&self.current_claims),
            allocation(&self.previous_claims),
        ]
    }
}

pub(super) fn filled<T: Clone>(length: usize, value: T) -> Result<Vec<T>, &'static str> {
    let mut buffer = Vec::new();
    buffer
        .try_reserve_exact(length)
        .map_err(|_| "native-inventory-allocation")?;
    buffer.resize(length, value);
    Ok(buffer)
}

impl Inventory {
    pub(super) fn new() -> Result<Self, &'static str> {
        Self::with_capacity(NODES, NODES, CLAIMS)
    }

    // Only the explicitly enrolled immutable inventory fixture uses this
    // capacity; the writable publication guard retains its smaller bounds.
    pub(super) fn readonly_inventory() -> Result<Self, &'static str> {
        Self::with_capacity(1040, 40, 1100)
    }

    fn with_capacity(nodes: usize, jobs: usize, claims: usize) -> Result<Self, &'static str> {
        Ok(Self {
            nodes: filled(nodes, inventory::Node::default())?,
            jobs: filled(jobs, inventory::DirectoryJob::default())?,
            claims: filled(claims, EMPTY)?,
            root: [0; BYTES],
            leaf: [0; BYTES],
            inode: [0; BYTES],
        })
    }

    pub(super) fn scratch(&mut self) -> inventory::Scratch<'_> {
        inventory::Scratch {
            nodes: &mut self.nodes,
            jobs: &mut self.jobs,
            claims: &mut self.claims,
            root: &mut self.root,
            leaf: &mut self.leaf,
            inode: &mut self.inode,
        }
    }

    #[cfg(feature = "storage-write-service")]
    pub(super) fn take_planner(&mut self, peer: &mut Vec<Extent>) -> Option<PlannerArrays> {
        if self.nodes.len() != NODES
            || self.jobs.len() != NODES
            || self.claims.len() != CLAIMS
            || peer.len() != CLAIMS
        {
            return None;
        }
        Some(PlannerArrays {
            nodes: core::mem::take(&mut self.nodes),
            jobs: core::mem::take(&mut self.jobs),
            current_claims: core::mem::take(&mut self.claims),
            previous_claims: core::mem::take(peer),
        })
    }

    #[cfg(feature = "storage-write-service")]
    pub(super) fn restore_planner(
        &mut self,
        peer: &mut Vec<Extent>,
        arrays: PlannerArrays,
    ) -> bool {
        let empty = self.nodes.capacity() == 0
            && self.jobs.capacity() == 0
            && self.claims.capacity() == 0
            && peer.capacity() == 0;
        self.nodes = arrays.nodes;
        self.jobs = arrays.jobs;
        self.claims = arrays.current_claims;
        *peer = arrays.previous_claims;
        empty
    }

    pub(super) fn scan(
        &mut self,
        device: &mut impl BlockDevice,
        scope: Scope,
        current: Checkpoint,
        peer: Checkpoint,
    ) -> Result<inventory::Summary, &'static str> {
        // The general profile permits no child directory leaves. The explicit
        // nested fixture adds exactly two bounded directory leaf blocks.
        let summary = inventory::scan(device, current, Some(peer), self.scratch(), scope.budget())
            .map_err(|_| "native-volume-inventory")?;
        let descriptor = volume::Root::parse(device.geometry(), current.root_lba, &self.root)
            .map_err(|_| "native-root-format")?;
        let leaf = single(descriptor.directory_extents()).ok_or("native-root-shape")?;
        let index = single(descriptor.index_extents()).ok_or("native-root-shape")?;
        if descriptor.directory != OWNER {
            return Err("native-root-shape");
        }
        if scope == Scope::NestedGeneral {
            if summary.directories != 3 {
                return Err("native-nested-directory-shape");
            }
            storage_nested::verify_general_tree(device, leaf, index)?;
        }
        if scope == Scope::NestedFixedRange {
            if summary.directories != 3 || summary.files != 2 || summary.file_bytes != 605 {
                return Err("nested-fixed-range-summary");
            }
            // On the prospective scan this proves the exact staged data
            // and all retained bytes before the checkpoint slot is written.
            storage_nested::verify_fixed_range_tree(device, current)?;
        }
        if scope == Scope::NestedLargeFixedRange {
            if summary.directories != 3
                || summary.files != 2
                || summary.file_bytes != LARGE_REPORT_BYTES + 5
            {
                return Err("nested-large-fixed-range-summary");
            }
            storage_nested::verify_large_fixed_range_tree(device, current)?;
        }
        if scope == Scope::NestedDirectory {
            let directories = if current.generation.get() == 13 { 4 } else { 3 };
            if summary.directories != directories || summary.files != 2 || summary.file_bytes != 605
            {
                return Err("nested-directory-summary");
            }
            storage_nested::verify_directory_tree(device, current)?;
        }
        Ok(summary)
    }
}

fn single(mut extents: impl Iterator<Item = Extent>) -> Option<u64> {
    let extent = extents.next()?;
    (extent.end - extent.start == 1 && extents.next().is_none()).then_some(extent.start)
}

#[derive(Debug)]
pub(crate) struct Evidence {
    pub(crate) state: Snapshot,
    pub(crate) directories: usize,
    pub(crate) files: usize,
    pub(crate) file_bytes: u64,
}

impl Evidence {
    pub(super) fn new(state: Snapshot, summary: &inventory::Summary) -> Self {
        Self {
            state,
            directories: summary.directories,
            files: summary.files,
            file_bytes: summary.file_bytes,
        }
    }
}

pub(super) fn snapshot(
    device: &mut impl BlockDevice,
    scope: Scope,
) -> Result<Snapshot, &'static str> {
    if device.geometry() != scope.geometry() {
        return Err("native-geometry");
    }
    let state = recover(device, &mut [0; BYTES]).map_err(|_| "native-recovery")?;
    let previous = state.other.map_err(|_| "native-peer")?;
    let current = state.checkpoint;
    let snapshot = Snapshot {
        slot: state.slot,
        current,
        previous,
    };
    if current.volume != scope.guid(3) || previous.volume != scope.guid(3) {
        return Err("native-checkpoint-identity");
    }
    if scope == Scope::NestedDirectory {
        storage_nested::verify_directory_snapshot(device, snapshot)?;
        return Ok(snapshot);
    }
    if scope.fixed_nested() {
        storage_nested::verify(device, scope, snapshot)?;
        return Ok(snapshot);
    }
    let generation = current.generation.get();
    let initial_root = if scope == Scope::NestedGeneral { 3 } else { 8 };
    if generation < 12
        || state.slot != (1 ^ ((generation - 12) & 1) as u8)
        || current.root_lba == previous.root_lba
        || if generation == 12 {
            current.root_lba != initial_root
                || previous.generation.get() != 7
                || previous.root_lba != 2
        } else {
            previous.generation.get().checked_add(1) != Some(generation)
        }
    {
        return Err("native-checkpoint-identity");
    }
    if generation == 12 {
        if scope == Scope::NestedGeneral {
            storage_nested::verify(device, scope, snapshot)?;
        } else {
            storage_fixture::verify_predecessors(device).map_err(|_| "native-initial-trees")?;
        }
    }
    Ok(Snapshot {
        slot: state.slot,
        current,
        previous,
    })
}
