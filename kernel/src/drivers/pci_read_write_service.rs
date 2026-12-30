//! Scoped writable admission for explicitly authorized range and namespace fixtures.

use alloc::vec::Vec;
use bnix_gpt::{
    Geometry,
    block::{BlockDevice, Copies},
};
use bnix_rootfs::{
    Checkpoint,
    commit::WritableBlockDevice,
    file::Credentials,
    file_write::{PlannerRead, PlannerScratch, PlannerWorkspace},
    inventory,
    publication_guard::{Counts, FlushKind, HeapError, HeapGuard, Snapshot as AdmittedPair},
    recover,
    space::Extent,
    volume_read::{self, Limits, PathRequest, PathScratch, Reader},
};
use bnix_virtio_pci::{block::BlockConfiguration, read::Error as ReadError};
use core::{num::NonZeroU32, ops::Range};

use super::{
    BYTES, FrameAllocator, ReadBus, Tables,
    blocks::GptScratch,
    storage_fixture::{self, CreationFixture, WriteProfile},
    storage_native::{self, Inventory, Scope},
    storage_nested,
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
            Self::Native
            | Self::Nested
            | Self::NestedCreate
            | Self::NestedGeneral
            | Self::NestedDirectory
            | Self::NestedFixedRange
            | Self::NestedLargeFixedRange => &[],
        }
    }
    pub(super) fn root(self) -> u64 {
        match self {
            Self::Range => 18,
            Self::Rename => 15,
            Self::Unlink => 16,
            Self::Create | Self::Mkdir => 17,
            Self::Rmdir => 4,
            Self::Native
            | Self::Nested
            | Self::NestedCreate
            | Self::NestedGeneral
            | Self::NestedDirectory
            | Self::NestedFixedRange
            | Self::NestedLargeFixedRange => 0,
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
    initial: Option<(Snapshot, AdmittedPair)>,
    next: usize,
    poisoned: bool,
    planner_loan_active: bool,
    native: Option<Vec<NativeAuthority>>,
}

impl StorageWritable<'_, '_> {
    /// Exact volume identity already verified by the admission path.
    pub(crate) fn volume_id(&self) -> [u8; 16] {
        match self.profile {
            WriteProfile::Native => Scope::General.guid(3),
            WriteProfile::Nested => Scope::Nested.guid(3),
            WriteProfile::NestedCreate => Scope::NestedCreate.guid(3),
            WriteProfile::NestedGeneral => Scope::NestedGeneral.guid(3),
            WriteProfile::NestedDirectory => Scope::NestedDirectory.guid(3),
            WriteProfile::NestedFixedRange => Scope::NestedFixedRange.guid(3),
            WriteProfile::NestedLargeFixedRange => Scope::NestedLargeFixedRange.guid(3),
            _ => guid(3),
        }
    }

    /// Return the exact two records already checked by the physical owner.
    /// Never derive a new admission from a later read by the filesystem.
    pub(crate) fn mount_identity(&self) -> Result<([u8; 16], AdmittedPair), &'static str> {
        if self.poisoned || self.next != 0 || self.planner_loan_active {
            return Err("writable-mount-state");
        }
        let volume = self.volume_id();
        let pair = match (self.native_profile(), self.native.as_deref(), self.initial) {
            (true, Some([owner]), None)
                if owner.scope.guid(3) == volume
                    && owner.guard.finish() == Ok(Counts::default()) =>
            {
                owner.guard.snapshot()
            }
            (false, None, Some((_, pair))) => pair,
            _ => return Err("writable-mount-owner"),
        };
        if pair.current.volume != volume || pair.previous.volume != volume {
            return Err("writable-mount-volume");
        }
        Ok((volume, pair))
    }

    pub(crate) fn native_profile(&self) -> bool {
        self.profile == WriteProfile::Native || self.nested_profile()
    }

    pub(crate) fn nested_profile(&self) -> bool {
        self.profile == WriteProfile::Nested
            || self.nested_create_profile()
            || self.nested_general_profile()
            || self.nested_directory_profile()
            || self.nested_fixed_range_profile()
    }

    pub(crate) fn nested_create_profile(&self) -> bool {
        self.profile == WriteProfile::NestedCreate
    }

    pub(crate) fn nested_general_profile(&self) -> bool {
        self.profile == WriteProfile::NestedGeneral
    }

    pub(crate) fn nested_directory_profile(&self) -> bool {
        self.profile == WriteProfile::NestedDirectory
    }

    pub(crate) fn nested_fixed_range_profile(&self) -> bool {
        matches!(
            self.profile,
            WriteProfile::NestedFixedRange | WriteProfile::NestedLargeFixedRange
        )
    }

    // A missing enrollment must stop boot before the mount callback. Never
    // fall through to the less restrictive generic nested mode.
    pub(crate) fn fixed_range_policy(
        &self,
    ) -> Result<storage_native::FixedRangePolicy, &'static str> {
        let Some([authority]) = self.native.as_deref() else {
            return Err("native-fixed-range-owner");
        };
        if self.poisoned
            || self.planner_loan_active
            || !self.nested_fixed_range_profile()
            || authority.scope.guid(3) != self.volume_id()
            || authority.planner.is_none()
        {
            return Err("native-fixed-range-owner");
        }
        authority
            .scope
            .fixed_range_policy()
            .ok_or("native-fixed-range-owner")
    }

    // Extraction requires a temporary authority value. Keep its frame off
    // the suspended ordinary userspace owner stack until the callback exits.
    #[inline(never)]
    fn release_native_authority(&mut self) {
        let mut owner = self.native.take().expect("native authority owner");
        owner.pop().expect("native authority").release();
    }

    fn poison_planner_loan(&mut self) {
        self.poisoned = true;
        if let Some(authority) = self.native.as_mut().and_then(|owners| owners.first_mut()) {
            authority.guard.poison();
        }
    }

    fn begin(&mut self, event: Mutation) -> Result<(), DeviceError> {
        if self.poisoned
            || !matches!(self.initial, Some((Snapshot::Initial, _)))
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
        if range.start >= range.end || range.end > self.geometry.block_count() {
            return Err(ReadError::BufferLength);
        }
        let blocks = FIRST + range.start..FIRST + range.end;
        if self.native_profile() {
            let Some([authority]) = self.native.as_deref_mut() else {
                self.poison_planner_loan();
                return Err(ReadError::Bus("native storage poisoned"));
            };
            let expected = usize::try_from(range.end - range.start)
                .ok()
                .and_then(|blocks| blocks.checked_mul(BYTES));
            return storage_native::guarded_read(
                &mut self.poisoned,
                &mut authority.guard,
                expected,
                super::blocks::GPT_ARRAY_BYTES,
                data,
                ReadError::BufferLength,
                |output| self.disk.read_blocks(blocks, output),
            );
        }
        if self.poisoned {
            return Err(ReadError::BufferLength);
        }
        self.disk.read_blocks(blocks, data)
    }
}

impl PlannerWorkspace for StorageWritable<'_, '_> {
    fn with_planner<R>(
        &mut self,
        run: impl FnOnce(PlannerRead<'_, Self>, PlannerScratch<'_>) -> R,
    ) -> Option<R> {
        if !self.nested_fixed_range_profile() || self.poisoned || self.planner_loan_active {
            self.poison_planner_loan();
            return None;
        }
        let volume = self.volume_id();
        self.planner_loan_active = true;
        #[cfg(not(feature = "vm-test"))]
        let before_heap = crate::memory::heap::usage();
        let loan = storage_native::Enrollment::with_scratch(
            self,
            |device| {
                let authority = device.native.as_mut()?.first_mut()?;
                if authority.scope.guid(3) != volume {
                    return None;
                }
                Some((
                    authority.planner.as_ref()?,
                    authority
                        .inventory
                        .banks(&mut authority.planner_peer_claims),
                ))
            },
            run,
        );
        self.planner_loan_active = false;
        let Some((result, _sizes)) = loan else {
            self.poison_planner_loan();
            return None;
        };
        #[cfg(not(feature = "vm-test"))]
        {
            let after_heap = crate::memory::heap::usage();
            let [
                (nodes, node_capacity),
                (jobs, job_capacity),
                (current, current_capacity),
                (previous, previous_capacity),
            ] = _sizes;
            crate::arch::serial::line(format_args!(
                "BNIX_STORAGE_PLANNER_LOAN nodes={nodes} jobs={jobs} current_claims={current} previous_claims={previous} node_capacity={node_capacity} job_capacity={job_capacity} current_capacity={current_capacity} previous_capacity={previous_capacity} same_storage=1 restored=1 poisoned={} live_before={} live_after={} allocations_before={} allocations_after={}",
                u8::from(self.poisoned),
                before_heap.live_bytes,
                after_heap.live_bytes,
                before_heap.allocations,
                after_heap.allocations,
            ));
        }
        Some(result)
    }
}

impl WritableBlockDevice for StorageWritable<'_, '_> {
    fn write_block(&mut self, lba: u64, sector: &[u8]) -> Result<usize, Self::Error> {
        if self.planner_loan_active {
            self.poison_planner_loan();
            return Err(ReadError::Bus("native storage poisoned"));
        }
        if let Some(native) = self.native.as_mut() {
            if self.poisoned {
                return Err(ReadError::Bus("native storage poisoned"));
            }
            let result = native[0].write(&mut self.disk, lba, sector);
            if result.is_err() {
                self.poisoned = true;
                native[0].guard.poison();
            }
            return result;
        }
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
        let count = match self.disk.write_sector(FIRST + lba, sector) {
            Ok(count) => count,
            Err(error) => {
                let completed = &self.profile.order()[..self.next];
                let flushes = completed
                    .iter()
                    .filter(|&&event| event == Mutation::Flush)
                    .count();
                crate::arch::serial::line(format_args!(
                    "BNIX_STORAGE_SCOPED_WRITE_FAILURE lba={lba} completed_writes={} completed_flushes={} attempted_writes={} poisoned={} error={error:?}",
                    completed.len() - flushes,
                    flushes,
                    completed.len() - flushes + 1,
                    u8::from(self.poisoned),
                ));
                return Err(error);
            }
        };
        if count != BYTES {
            return Err(ReadError::BufferLength);
        }
        self.complete();
        Ok(count)
    }

    fn flush(&mut self) -> Result<(), Self::Error> {
        if self.planner_loan_active {
            self.poison_planner_loan();
            return Err(ReadError::Bus("native storage poisoned"));
        }
        if let Some(native) = self.native.as_mut() {
            if self.poisoned {
                return Err(ReadError::Bus("native storage poisoned"));
            }
            let result = native[0].flush(&mut self.disk);
            if result.is_err() {
                self.poisoned = true;
                native[0].guard.poison();
            }
            return result;
        }
        self.begin(Mutation::Flush)?;
        if let Err(error) = self.disk.flush() {
            let completed = &self.profile.order()[..self.next];
            let flushes = completed
                .iter()
                .filter(|&&event| event == Mutation::Flush)
                .count();
            let phase = if flushes == 0 { "root" } else { "checkpoint" };
            crate::arch::serial::line(format_args!(
                "BNIX_STORAGE_SCOPED_FLUSH_FAILURE phase={} completed_writes={} completed_flushes={} attempted_flushes={} poisoned={} error={:?}",
                phase,
                completed.len() - flushes,
                flushes,
                flushes + 1,
                u8::from(self.poisoned),
                error,
            ));
            return Err(error);
        }
        self.complete();
        Ok(())
    }
}

pub(crate) struct Evidence {
    pub(crate) published: bool,
    pub(crate) writes: usize,
    pub(crate) flushes: usize,
    pub(crate) native: Option<NativeEvidence>,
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
    let scope = match profile {
        WriteProfile::Native => Some(Scope::General),
        WriteProfile::Nested => Some(Scope::Nested),
        WriteProfile::NestedCreate => Some(Scope::NestedCreate),
        WriteProfile::NestedGeneral => Some(Scope::NestedGeneral),
        WriteProfile::NestedDirectory => Some(Scope::NestedDirectory),
        WriteProfile::NestedFixedRange => Some(Scope::NestedFixedRange),
        WriteProfile::NestedLargeFixedRange => Some(Scope::NestedLargeFixedRange),
        _ => None,
    };
    let identity = |kind| scope.map_or_else(|| guid(kind), |scope| scope.guid(kind));
    let last = scope.map_or(LAST, Scope::partition_last);
    let blocks = scope.map_or(BLOCKS, Scope::disk_blocks);
    let mut disk = WritableDisk::new(adapter, blocks).map_err(|_| "writable-init")?;
    let mut gpt = GptScratch::new().map_err(|_| "gpt-scratch")?;
    let table = gpt.discover(&mut disk).map_err(|_| "gpt-invalid")?;
    if !matches!(table.copies, Copies::Matched)
        || table.header.disk_guid() != identity(0)
        || table.header.usable_lbas() != (34..=blocks - 34)
    {
        return Err("gpt-identity");
    }
    let mut entries = table.table.iter();
    let partition = entries.next().ok_or("partition-missing")?;
    if partition.slot != 1
        || partition.type_guid != identity(2)
        || partition.unique_guid != identity(1)
        || partition.lbas() != (FIRST..=last)
        || partition.attributes != 0
        || entries.next().is_some()
    {
        return Err("partition-identity");
    }
    let geometry =
        Geometry::new(BYTES as u32, last - FIRST + 1).map_err(|_| "partition-geometry")?;
    let mut volume = StorageWritable {
        disk,
        geometry,
        profile,
        initial: None,
        next: 0,
        poisoned: false,
        planner_loan_active: false,
        native: None,
    };
    if let Some(scope) = scope {
        volume.native = Some(NativeAuthority::prepare(&mut volume.disk, scope)?);
        let result = operation(&mut volume, tables, frames);
        let outcome = result.and_then(|result| {
            if volume.poisoned || volume.planner_loan_active {
                return Err("native-write-uncertain");
            }
            let evidence = volume.native.as_mut().unwrap()[0].finish(&mut volume.disk)?;
            Ok((
                result,
                Evidence {
                    published: evidence.counts.commits != 0,
                    writes: usize::try_from(evidence.counts.writes)
                        .map_err(|_| "native-write-count")?,
                    flushes: usize::try_from(evidence.counts.flushes)
                        .map_err(|_| "native-flush-count")?,
                    native: Some(evidence),
                },
            ))
        });
        // Retire the guard while all other owner allocations still exist on
        // both callback outcomes. The outer transport lease performs reset.
        volume.release_native_authority();
        return outcome;
    }
    let initial = validate(&mut volume, profile)?;
    volume.initial = Some(initial);
    if profile != WriteProfile::Range && initial.0 != Snapshot::Initial {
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
            WriteProfile::Native
            | WriteProfile::Nested
            | WriteProfile::NestedCreate
            | WriteProfile::NestedGeneral
            | WriteProfile::NestedDirectory
            | WriteProfile::NestedFixedRange
            | WriteProfile::NestedLargeFixedRange => {
                return Err("native-profile-dispatch");
            }
        }
    }
    let expected = if published {
        Snapshot::Published
    } else {
        initial.0
    };
    let (observed, pair) = validate(&mut volume, profile)?;
    if observed != expected || !storage_native::retains_scoped_pair(&initial.1, &pair, published) {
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
            native: None,
        },
    ))
}

fn validate(
    device: &mut impl BlockDevice,
    profile: WriteProfile,
) -> Result<(Snapshot, AdmittedPair), &'static str> {
    let recovered = recover(device, &mut [0; BYTES]).map_err(|_| "checkpoint-recovery")?;
    let previous = recovered.other.map_err(|_| "checkpoint-peer")?;
    let current = recovered.checkpoint;
    let pair = AdmittedPair {
        slot: recovered.slot,
        current,
        previous,
    };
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
        return Ok((snapshot, pair));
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
    Ok((snapshot, pair))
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

/// Only the native authorization uses the independent dynamic publication
/// guard. Its transport is the same exclusive checked writable lease.
struct NativeAuthority {
    scope: Scope,
    guard: HeapGuard,
    inventory: Inventory,
    planner_peer_claims: Vec<Extent>,
    planner: Option<storage_native::Enrollment>,
    initial_generation: u64,
}

pub(crate) struct NativeEvidence {
    pub(crate) initial_generation: u64,
    pub(crate) counts: Counts,
    pub(crate) volume: storage_native::Evidence,
}

struct NativePartition<'disk, 'configuration, 'dma>(
    &'disk mut WritableDisk<'configuration, 'dma>,
    Scope,
);

impl NativePartition<'_, '_, '_> {
    fn snapshot(&mut self) -> Result<bnix_rootfs::publication_guard::Snapshot, &'static str> {
        let scope = self.1;
        storage_native::snapshot(&mut storage_native::SnapshotReads::new(self), scope)
    }
}

impl BlockDevice for NativePartition<'_, '_, '_> {
    type Error = DeviceError;

    fn geometry(&self) -> Geometry {
        self.1.geometry()
    }

    fn read_blocks(&mut self, range: Range<u64>, data: &mut [u8]) -> Result<usize, Self::Error> {
        if range.start >= range.end || range.end > self.geometry().block_count() {
            return Err(ReadError::BufferLength);
        }
        self.0.read_blocks(
            storage_native::FIRST + range.start..storage_native::FIRST + range.end,
            data,
        )
    }
}

#[cfg(not(feature = "vm-test"))]
fn report_guard_heap(phase: &'static str, before: bnix_memory::heap::Usage) {
    let after = crate::memory::heap::usage();
    crate::arch::serial::line(format_args!(
        "BNIX_STORAGE_GUARD_HEAP phase={phase} live_before={} live_after={} allocations_before={} allocations_after={}",
        before.live_bytes, after.live_bytes, before.allocations, after.allocations,
    ));
}

impl NativeAuthority {
    #[inline(never)]
    fn prepare(disk: &mut WritableDisk<'_, '_>, scope: Scope) -> Result<Vec<Self>, &'static str> {
        let mut partition = NativePartition(disk, scope);
        let state = partition.snapshot()?;
        if (scope.fixed_nested() || scope == Scope::NestedDirectory)
            && state.current.generation.get() != 12
        {
            return Err("nested-initial-generation");
        }
        let capacity = scope.planner_capacity()?;
        let mut inventory = match capacity {
            Some(limits) => Inventory::with_capacity(limits.nodes, limits.jobs, limits.claims)?,
            None => Inventory::new()?,
        };
        let current = inventory.scan(&mut partition, scope, state.current, state.previous)?;
        let mut current_claims = Vec::new();
        let claim_capacity = capacity.map_or(current.extent_count, |limits| limits.claims);
        current_claims
            .try_reserve_exact(claim_capacity)
            .map_err(|_| "native-claims-allocation")?;
        current_claims.extend_from_slice(&inventory.claims[..current.extent_count]);
        current_claims.resize(claim_capacity, EMPTY);
        let previous = inventory.scan(&mut partition, scope, state.previous, state.current)?;
        if scope == Scope::NestedLargeFixedRange {
            storage_nested::verify_large_media(&mut partition, state)?;
        }
        // Bind only after both complete scans and the exact profile checks.
        // A failed enrollment still precedes guard allocation and the callback.
        let planner = match capacity {
            Some(limits) => Some(
                storage_native::Enrollment::bind(limits, inventory.banks(&mut current_claims))
                    .ok_or("native-planner-capacity")?,
            ),
            None => None,
        };
        // Reserve the sole owner before measuring guard creation so a logged
        // successful creation has no remaining fallible admission step.
        let mut owner = Vec::new();
        owner
            .try_reserve_exact(1)
            .map_err(|_| "native-authority-allocation")?;
        #[cfg(not(feature = "vm-test"))]
        let before = crate::memory::heap::usage();
        let guard = HeapGuard::new_heap(
            partition.geometry(),
            state,
            &current_claims[..current.extent_count],
            &inventory.claims[..previous.extent_count],
            scope.partition_blocks(),
        );
        #[cfg(not(feature = "vm-test"))]
        report_guard_heap(
            if guard.is_ok() {
                "allocate"
            } else {
                "allocation-refused"
            },
            before,
        );
        let guard = guard.map_err(|error| match error {
            HeapError::Guard(_) => "native-retained-inventory",
            HeapError::Allocation => "native-guard-allocation",
        })?;
        // All four planner arrays are already allocated before admission.
        // Keep the former temporary current-claim bank for the two fixed
        // range profiles; other native scopes keep the existing scratch path.
        let planner_peer_claims = if planner.is_some() {
            current_claims
        } else {
            Vec::new()
        };
        owner.push(Self {
            scope,
            guard,
            inventory,
            planner_peer_claims,
            planner,
            initial_generation: state.current.generation.get(),
        });
        Ok(owner)
    }

    fn release(self) {
        let Self {
            guard,
            inventory,
            planner_peer_claims,
            ..
        } = self;
        #[cfg(not(feature = "vm-test"))]
        let before = crate::memory::heap::usage();
        drop(guard);
        #[cfg(not(feature = "vm-test"))]
        report_guard_heap("retire", before);
        drop(inventory);
        drop(planner_peer_claims);
    }

    fn write(
        &mut self,
        disk: &mut WritableDisk<'_, '_>,
        lba: u64,
        sector: &[u8],
    ) -> Result<usize, DeviceError> {
        if sector.len() != BYTES {
            return Err(ReadError::BufferLength);
        }
        if self.scope.fixed_nested() {
            storage_nested::authorize_write(
                self.scope.geometry(),
                self.scope,
                self.guard.counts(),
                lba,
                sector,
            )
            .map_err(ReadError::Bus)?;
        }
        if self.scope == Scope::NestedDirectory {
            storage_nested::authorize_directory_write(
                self.scope.geometry(),
                self.guard.counts(),
                lba,
                sector,
            )
            .map_err(ReadError::Bus)?;
        }
        if lba < 2 {
            let candidate = self
                .guard
                .checkpoint_candidate(lba, sector)
                .map_err(|_| ReadError::Bus("native-checkpoint-candidate"))?;
            let summary = self
                .inventory
                .scan(
                    &mut NativePartition(disk, self.scope),
                    self.scope,
                    candidate,
                    self.guard.snapshot().current,
                )
                .map_err(ReadError::Bus)?;
            // The portable preflight ran before the root write. A successful
            // FLUSH and valid candidate inventory alone do not prove the old
            // physical pair survived staging. The outer owner poisons both
            // paths on error, before a checkpoint write can be submitted.
            storage_native::SnapshotReads::new(&mut NativePartition(disk, self.scope))
                .verify_pair(self.guard.snapshot())
                .map_err(ReadError::Bus)?;
            self.guard
                .begin_checkpoint(lba, sector, &self.inventory.claims[..summary.extent_count])
                .map_err(|_| ReadError::Bus("native-checkpoint-admission"))?;
        } else {
            self.guard
                .begin_stage(lba)
                .map_err(|_| ReadError::Bus("native-stage-admission"))?;
        }
        let count = disk.write_sector(storage_native::FIRST + lba, sector)?;
        if count != BYTES {
            return Err(ReadError::BufferLength);
        }
        self.guard
            .ack_write(lba)
            .map_err(|_| ReadError::Bus("native-write-ack"))?;
        Ok(count)
    }

    fn flush(&mut self, disk: &mut WritableDisk<'_, '_>) -> Result<(), DeviceError> {
        let expected = if self.scope.fixed_nested() {
            Some(
                storage_nested::authorize_flush(self.scope, self.guard.counts())
                    .map_err(ReadError::Bus)?,
            )
        } else if self.scope == Scope::NestedDirectory {
            Some(
                storage_nested::authorize_directory_flush(self.guard.counts())
                    .map_err(ReadError::Bus)?,
            )
        } else {
            None
        };
        let kind = self
            .guard
            .begin_flush()
            .map_err(|_| ReadError::Bus("native-flush-order"))?;
        if expected.is_some_and(|phase| phase != kind) {
            self.guard.poison();
            return Err(ReadError::Bus("native-flush-phase"));
        }
        if let Err(error) = disk.flush() {
            // The in-flight barrier has no acknowledgement. Report only prior
            // completions, then propagate the original error for poisoning.
            let phase = match kind {
                FlushKind::Root => "root",
                FlushKind::Checkpoint => "checkpoint",
            };
            let completed = self.guard.counts();
            crate::arch::serial::line(format_args!(
                "BNIX_STORAGE_NATIVE_FLUSH_FAILURE phase={} completed_writes={} completed_flushes={} completed_commits={} error={:?}",
                phase, completed.writes, completed.flushes, completed.commits, error,
            ));
            return Err(error);
        }
        match kind {
            FlushKind::Root => self
                .guard
                .ack_root_flush()
                .map_err(|_| ReadError::Bus("native-root-flush-ack")),
            FlushKind::Checkpoint => storage_native::acknowledge_pair(
                &mut NativePartition(disk, self.scope),
                &mut self.guard,
                self.scope.geometry(),
                |reader, state| storage_native::verify_pair_profile(reader, self.scope, state),
            )
            .map_err(|failure| {
                let error = match failure {
                    storage_native::PairError::Device(cause) => cause,
                    storage_native::PairError::Rejected(reason) => ReadError::Bus(reason),
                };
                let completed = self.guard.counts();
                crate::arch::serial::line(format_args!(
                    "BNIX_STORAGE_NATIVE_READBACK_FAILURE phase=checkpoint completed_writes={} completed_flushes={} completed_commits={} error={:?}",
                    completed.writes, completed.flushes, completed.commits, error,
                ));
                error
            }),
        }
    }

    fn finish(&mut self, disk: &mut WritableDisk<'_, '_>) -> Result<NativeEvidence, &'static str> {
        let counts = self
            .guard
            .finish()
            .map_err(|_| "native-publication-incomplete")?;
        if let Some(stage_count) = self.scope.fixed_stage_count()
            && counts
                != (Counts {
                    writes: stage_count + 1,
                    flushes: 2,
                    commits: 1,
                })
        {
            return Err("nested-publication-incomplete");
        }
        if self.scope == Scope::NestedDirectory
            && counts
                != (Counts {
                    writes: 11,
                    flushes: 4,
                    commits: 2,
                })
        {
            return Err("nested-directory-publication-incomplete");
        }
        let mut partition = NativePartition(disk, self.scope);
        let state = partition.snapshot()?;
        if state != self.guard.snapshot()
            || self.initial_generation.checked_add(counts.commits)
                != Some(state.current.generation.get())
            || counts.commits.checked_mul(2) != Some(counts.flushes)
        {
            return Err("native-final-snapshot");
        }
        self.inventory
            .scan(&mut partition, self.scope, state.previous, state.current)?;
        let summary =
            self.inventory
                .scan(&mut partition, self.scope, state.current, state.previous)?;
        Ok(NativeEvidence {
            initial_generation: self.initial_generation,
            counts,
            volume: storage_native::Evidence::new(state, &summary),
        })
    }
}
