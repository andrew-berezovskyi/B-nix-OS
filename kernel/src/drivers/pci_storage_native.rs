//! Bounded admission and complete inventory for the explicit native Q35 fixture.

use alloc::vec::Vec;
use bnix_gpt::{Geometry, block::BlockDevice};
use bnix_rootfs::{
    Checkpoint, inventory, publication_guard::Snapshot, recover, space::Extent, volume,
};
use core::num::NonZeroU64;

use super::{BYTES, storage_fixture, storage_nested};

#[path = "pci_storage_native/shape.rs"]
mod shape;

#[cfg(any(feature = "storage-write-service", feature = "storage-read-guard"))]
pub(super) use shape::SnapshotReads;
pub(in crate::drivers::pci) use shape::contract;
pub(super) use shape::filled;
#[cfg(feature = "storage-read-guard")]
pub(super) use shape::patch;
#[cfg(feature = "storage-write-service")]
pub(super) use shape::{guarded_read, planner::Enrollment, retains_scoped_pair};

pub(super) const FIRST: u64 = 64;
pub(super) const LAST: u64 = 2047;
const DISK_BLOCKS: u64 = 4096;
const LARGE_DISK_BLOCKS: u64 = 73_728;
const LARGE_LAST: u64 = 69_695;
pub(super) const LARGE_REPORT_BYTES: u64 = 32 * 1024 * 1024;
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
    pub(super) fn fixed_range_policy(self) -> Option<FixedRangePolicy> {
        match self {
            Self::NestedFixedRange | Self::NestedLargeFixedRange => Some(FixedRangePolicy(())),
            _ => None,
        }
    }

    #[cfg(feature = "storage-write-service")]
    pub(super) fn planner_capacity(self) -> Result<Option<shape::Demand>, &'static str> {
        self.fixed_range_policy()
            .map(|policy| {
                shape::planner::publication_demand([shape::SINGLE_PAGE; 3], policy.lookup())
            })
            .transpose()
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

/// A fixed-range mount can only carry the shallow policy selected by its
/// enrolled authority. The driver checks each tree separately with Scope::budget.
/// The mounted reader and planner retain their existing conservative ceilings.
#[cfg(feature = "storage-write-service")]
#[derive(Clone, Copy, Eq, PartialEq)]
pub(crate) struct FixedRangePolicy(());

#[cfg(feature = "storage-write-service")]
impl FixedRangePolicy {
    pub(crate) fn lookup(self) -> usize {
        shape::SINGLE_PAGE.nodes
    }

    pub(crate) fn inventory_budget(self) -> u32 {
        8
    }

    pub(crate) fn path(self) -> bnix_rootfs::volume_read::Limits {
        use core::num::NonZeroU32;
        bnix_rootfs::volume_read::Limits {
            directory_blocks: NonZeroU32::new(4).unwrap(),
            index_blocks: NonZeroU32::new(38).unwrap(),
            data_transfer: NonZeroU32::MIN,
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

impl Inventory {
    pub(super) fn new() -> Result<Self, &'static str> {
        let limits = shape::SINGLE_PAGE;
        Self::with_capacity(limits.nodes, limits.jobs, limits.claims)
    }

    // Only the explicitly enrolled immutable inventory fixture uses this
    // capacity; the writable publication guard retains its smaller bounds.
    pub(super) fn readonly_inventory() -> Result<Self, &'static str> {
        Self::with_capacity(1040, 40, 1100)
    }

    pub(super) fn with_capacity(
        nodes: usize,
        jobs: usize,
        claims: usize,
    ) -> Result<Self, &'static str> {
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

    #[cfg(any(feature = "storage-write-service", feature = "storage-read-guard"))]
    pub(super) fn banks<'a>(&'a mut self, peer: &'a mut Vec<Extent>) -> shape::planner::Banks<'a> {
        shape::planner::Banks {
            nodes: &mut self.nodes,
            jobs: &mut self.jobs,
            current: &mut self.claims,
            previous: peer,
        }
    }

    pub(super) fn scan(
        &mut self,
        device: &mut impl BlockDevice,
        scope: Scope,
        current: Checkpoint,
        peer: Checkpoint,
    ) -> Result<inventory::Summary, &'static str> {
        let pair = shape::Pair::admit(
            device.geometry(),
            scope.geometry(),
            scope.guid(3),
            current,
            peer,
        )?;
        // The general profile permits no child directory leaves. The explicit
        // nested fixture adds exactly two bounded directory leaf blocks.
        let summary = inventory::scan(device, current, Some(peer), self.scratch(), scope.budget())
            .map_err(|_| "native-volume-inventory")?;
        // Every enrolled profile still requires one root leaf and one index
        // page. Never pass only the first block of a longer map to a verifier.
        let layout = pair.inspect(device.geometry(), &self.root, OWNER, scope.budget())?;
        let demand = layout.demand(&summary)?;
        demand.require_capacity(
            self.nodes.len(),
            self.jobs.len(),
            self.claims.len(),
            shape::SINGLE_PAGE.nodes,
        )?;
        let (leaf, index) = layout.single_pages()?;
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

#[derive(Debug)]
pub(crate) struct Evidence {
    pub(crate) state: Snapshot,
    pub(crate) directories: usize,
    pub(crate) files: usize,
    pub(crate) file_bytes: u64,
    pub(crate) owned_blocks: u64,
}

impl Evidence {
    pub(super) fn new(state: Snapshot, summary: &inventory::Summary) -> Self {
        Self {
            state,
            directories: summary.directories,
            files: summary.files,
            file_bytes: summary.file_bytes,
            owned_blocks: summary.owned_blocks,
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
