//! Bounded copy-on-write writes to an existing regular file, replacing one global-index page.

use bnix_gpt::{Geometry, block::BlockDevice};
use core::num::{NonZeroU32, NonZeroU64};

use crate::{
    RecoveryError,
    commit::{self, Committed, WritableBlockDevice},
    directory::{self, Directory, Kind},
    file::{self, Credentials},
    inode::{self, Inode},
    inode_index::{self, Index},
    inventory::{self, DirectoryJob, Node},
    recover,
    replacement::{self, OccupiedGeneration, Placement, Plan, Snapshot, Staged, StreamStageError},
    root_checksum,
    space::Extent,
    volume::{self, Root},
    volume_read::{self, OpenFile},
};

pub struct Request<'a> {
    pub volume: [u8; 16],
    pub generation: NonZeroU64,
    pub credentials: Credentials,
    pub name: &'a str,
    pub inode: NonZeroU64,
    pub offset: u64,
    pub bytes: &'a [u8],
}

/// All buffers belong exclusively to the trusted filesystem owner. In
/// particular, payload, transfer and stage must be kernel-owned, never a
/// user mapping. A write-only caller may not access preserved old bytes.
pub struct Scratch<'a> {
    pub nodes: &'a mut [Node],
    pub jobs: &'a mut [DirectoryJob],
    pub current_claims: &'a mut [Extent],
    pub previous_claims: &'a mut [Extent],
    pub root: &'a mut [u8],
    pub leaf: &'a mut [u8],
    pub index: &'a mut [u8],
    pub inode: &'a mut [u8],
    pub new_index: &'a mut [u8],
    pub transfer: &'a mut [u8],
    /// Two complete logical sectors for the existing replacement stage.
    pub stage: &'a mut [u8],
    /// The entire new logical file, bounded by the replacement plan limit.
    pub payload: &'a mut [u8],
}

/// Streaming range and target identity. During canonical path preflight,
/// `name` contains the complete path relative to the volume root.
#[derive(Clone, Copy)]
pub struct StreamRequest<'a> {
    pub volume: [u8; 16],
    pub generation: NonZeroU64,
    pub credentials: Credentials,
    pub name: &'a str,
    pub inode: NonZeroU64,
    pub offset: u64,
    pub length: u64,
}

pub(crate) struct WriteTarget<'a> {
    pub(crate) request: StreamRequest<'a>,
    pub(crate) authorized: Option<&'a OpenFile>,
}

/// A trusted source writes exactly the requested private span. Each span is
/// at most one logical sector. No device or preserved old bytes are exposed.
pub trait Source {
    type Error;

    fn read_at(&mut self, offset: u64, output: &mut [u8]) -> Result<usize, Self::Error>;
}

/// The streaming operation needs the same metadata buffers, one logical
/// sector for old data reads and two logical sectors for staging. All scratch
/// is private to the trusted filesystem owner.
pub struct StreamScratch<'a> {
    pub nodes: &'a mut [Node],
    pub jobs: &'a mut [DirectoryJob],
    pub current_claims: &'a mut [Extent],
    pub previous_claims: &'a mut [Extent],
    pub root: &'a mut [u8],
    pub leaf: &'a mut [u8],
    pub index: &'a mut [u8],
    pub inode: &'a mut [u8],
    pub new_index: &'a mut [u8],
    pub transfer: &'a mut [u8],
    pub stage: &'a mut [u8],
}

/// Reusable inventory arrays. The planner borrows them only during preflight;
/// no prepared operation retains these references.
pub struct PlannerScratch<'a> {
    pub nodes: &'a mut [Node],
    pub jobs: &'a mut [DirectoryJob],
    pub current_claims: &'a mut [Extent],
    pub previous_claims: &'a mut [Extent],
}

/// Fixed sector buffers retained through preparation, staging and publication.
pub struct StreamSectors<'a> {
    pub root: &'a mut [u8],
    pub leaf: &'a mut [u8],
    pub index: &'a mut [u8],
    pub inode: &'a mut [u8],
    pub new_index: &'a mut [u8],
    pub transfer: &'a mut [u8],
    pub stage: &'a mut [u8],
}

impl<'a> StreamScratch<'a> {
    fn split(self) -> (PlannerScratch<'a>, StreamSectors<'a>) {
        (
            PlannerScratch {
                nodes: self.nodes,
                jobs: self.jobs,
                current_claims: self.current_claims,
                previous_claims: self.previous_claims,
            },
            StreamSectors {
                root: self.root,
                leaf: self.leaf,
                index: self.index,
                inode: self.inode,
                new_index: self.new_index,
                transfer: self.transfer,
                stage: self.stage,
            },
        )
    }
}

/// A provider lends its already exclusive device solely for planner reads.
/// The private inner reference cannot be recovered through this view.
pub struct PlannerRead<'a, D>(&'a mut D);

impl<'a, D: BlockDevice> PlannerRead<'a, D> {
    pub fn new(device: &'a mut D) -> Self {
        Self(device)
    }
}

impl<D: BlockDevice> BlockDevice for PlannerRead<'_, D> {
    type Error = D::Error;

    fn geometry(&self) -> Geometry {
        self.0.geometry()
    }

    fn read_blocks(
        &mut self,
        range: core::ops::Range<u64>,
        output: &mut [u8],
    ) -> Result<usize, Self::Error> {
        self.0.read_blocks(range, output)
    }
}

/// Opt-in trusted owner of exclusive reusable inventory storage. Supply a
/// read view of this same device and its complete workspace. Restore that
/// workspace before returning, including when `run` returns an error.
/// The callback cannot retain the borrowed device or arrays in its result.
/// `None` reports an unavailable workspace; no device mutation is allowed
/// while acquiring or restoring the loan. This grants no write authority.
pub trait PlannerWorkspace: WritableBlockDevice {
    fn with_planner<R>(
        &mut self,
        run: impl FnOnce(PlannerRead<'_, Self>, PlannerScratch<'_>) -> R,
    ) -> Option<R>
    where
        Self: Sized;
}

#[derive(Debug, Eq, PartialEq)]
pub enum StreamError<E, S> {
    File(Error<E>),
    Stage {
        error: replacement::StageError<E>,
        completed_data_blocks: u64,
    },
    AfterStage {
        error: Error<E>,
        completed_data_blocks: u64,
    },
    Source {
        offset: u64,
        completed_data_blocks: u64,
        error: S,
    },
    ShortSource {
        offset: u64,
        completed_data_blocks: u64,
        expected: usize,
        actual: usize,
    },
    OldRead {
        logical_offset: u64,
        completed_data_blocks: u64,
        error: file::Error<E>,
    },
    ShortOldRead {
        logical_offset: u64,
        completed_data_blocks: u64,
        expected: usize,
        actual: usize,
    },
}

#[derive(Debug, Eq, PartialEq)]
pub enum Error<E> {
    BadName,
    Missing,
    NotFile,
    Denied,
    Stale,
    AlternateUnverified,
    Layout,
    Geometry,
    OffsetOverflow,
    RangeOutsideFile,
    Scratch,
    Full,
    TooLarge,
    RootChecksum,
    Recovery(RecoveryError<E>),
    Root(volume::Error),
    Directory(directory::Error),
    Index(inode_index::Error),
    Inode(inode::Error),
    Inventory(inventory::Error<E>),
    Plan(replacement::PlanError),
    Read { lba: u64, error: E },
    ShortRead { lba: u64, actual: usize },
    OldPayload(file::Error<E>),
    OldPayloadLength,
    Stage(replacement::StageError<E>),
    UncertainStagedIdentity,
    UncertainGeometry,
    UncertainIndexWrite { lba: u64, error: E },
    UncertainIndexTransfer { lba: u64, actual: usize },
    Publish(commit::Error<E>),
}

#[derive(Debug, Eq, PartialEq)]
pub enum Outcome {
    Unchanged {
        length: u64,
    },
    Committed {
        commit: Committed,
        bytes: usize,
        length: u64,
    },
}

/// Preserve the unchanged prefix/suffix and zero-fill a dense extension.
///
/// The caller serializes the writable device and maintains the complete pins
/// of open snapshots and other reservations. Both checkpoint inventories
/// are validated before mutation. No success is returned before both ordered
/// flushes complete. An uncertain stage/index/publication requires recovery
/// before reuse or retry. The bounded replacement planner permits at most
/// 128 data blocks; this slice modifies existing files in a single-leaf root.
///
/// An empty authorized write leaves the length unchanged even beyond EOF.
/// Nonempty identical writes still publish, so a write-only caller cannot
/// infer old contents from an unchanged result. Private byte scratch is
/// cleared after every data-attempt result, including uncertain failures.
pub fn write_at<D: WritableBlockDevice>(
    device: &mut D,
    request: Request<'_>,
    pinned: &[Extent],
    scratch: Scratch<'_>,
    inventory_budget: u32,
    max_blocks_per_transfer: NonZeroU32,
) -> Result<Outcome, Error<D::Error>> {
    let Scratch {
        nodes,
        jobs,
        current_claims,
        previous_claims,
        root,
        leaf,
        index,
        inode,
        new_index,
        transfer,
        stage,
        payload,
    } = scratch;
    directory::validate_name(request.name).map_err(|_| Error::BadName)?;
    let length = u64::try_from(request.bytes.len()).map_err(|_| Error::OffsetOverflow)?;
    let stream = StreamRequest {
        volume: request.volume,
        generation: request.generation,
        credentials: request.credentials,
        name: request.name,
        inode: request.inode,
        offset: request.offset,
        length,
    };
    let preparation = prepare(
        device,
        WriteTarget {
            request: stream,
            authorized: None,
        },
        pinned,
        PlannerScratch {
            nodes,
            jobs,
            current_claims,
            previous_claims,
        },
        StreamSectors {
            root,
            leaf,
            index,
            inode,
            new_index,
            transfer,
            stage,
        },
        inventory_budget,
        WriteMode::Buffered(payload.len()),
    )?;
    let Prepared {
        plan,
        old_inode,
        stage,
        mut publication,
    } = match preparation {
        Preparation::Unchanged(length) => return Ok(Outcome::Unchanged { length }),
        Preparation::Ready(prepared) => prepared,
    };
    let payload = &mut payload[..publication.length_usize];
    let old_length = old_inode.metadata().len_bytes as usize;
    let offset = request.offset as usize;

    let result = (|| {
        // Preserve the original bounded API and its full private staging.
        payload.fill(0);
        let old_read = file::read_at_authorized(
            device,
            &old_inode,
            0,
            &mut payload[..old_length],
            publication.transfer,
            max_blocks_per_transfer,
        )
        .map_err(Error::OldPayload)?;
        if old_read != old_length {
            return Err(Error::OldPayloadLength);
        }
        payload[offset..offset + request.bytes.len()].copy_from_slice(request.bytes);
        let staged = plan.stage(device, payload, stage).map_err(Error::Stage)?;
        publication.publish(device, staged)
    })();
    payload.fill(0);
    publication.transfer.fill(0);
    stage.fill(0);
    result
}

/// Write a bounded range while streaming the full resulting file one sector
/// at a time. The resulting logical file may be at most 32 MiB. Empty writes
/// retain the existing no-op policy. Nonempty writes always publish.
/// Source offsets are relative to the supplied range; input is never a
/// borrowed view of preserved file contents or a device authority.
///
/// As for the bounded writer, the device and all snapshot/pin reservations
/// remain exclusively owned through publication or recovery. After a staging
/// failure with possible mutations, no reuse or retry is valid until recovery.
/// Completed data block counts exclude the next attempted or uncertain write;
/// device errors retain its exact LBA. No full-file scratch is required.
pub fn write_at_streaming<D: WritableBlockDevice, S: Source>(
    device: &mut D,
    request: StreamRequest<'_>,
    source: &mut S,
    pinned: &[Extent],
    scratch: StreamScratch<'_>,
    inventory_budget: u32,
    max_blocks_per_transfer: NonZeroU32,
) -> Result<Outcome, StreamError<D::Error, S::Error>> {
    write_at_streaming_target(
        device,
        WriteTarget {
            request,
            authorized: None,
        },
        source,
        pinned,
        scratch,
        inventory_budget,
        max_blocks_per_transfer,
    )
}

/// Fixed-length bounded COW replacement of only touched logical sectors.
/// Unmodified extent slices remain immutable under both retained trees.
/// Nonempty writes must fit the old file length, at most 32 MiB, and span
/// at most 128 sectors. If v1 extent capacity cannot represent the result,
/// the inode encoder refuses before the first write. Empty authorized
/// writes retain the existing no-op policy. The caller exclusively owns
/// the device and both complete retained snapshots throughout.
pub fn write_at_streaming_range<D: WritableBlockDevice, S: Source>(
    device: &mut D,
    request: StreamRequest<'_>,
    source: &mut S,
    pinned: &[Extent],
    scratch: StreamScratch<'_>,
    inventory_budget: u32,
    max_blocks_per_transfer: NonZeroU32,
) -> Result<Outcome, StreamError<D::Error, S::Error>> {
    write_at_streaming_range_target(
        device,
        WriteTarget {
            request,
            authorized: None,
        },
        source,
        pinned,
        scratch,
        inventory_budget,
        max_blocks_per_transfer,
    )
}

pub(crate) fn write_at_streaming_range_target<D: WritableBlockDevice, S: Source>(
    device: &mut D,
    target: WriteTarget<'_>,
    source: &mut S,
    pinned: &[Extent],
    scratch: StreamScratch<'_>,
    inventory_budget: u32,
    max_blocks_per_transfer: NonZeroU32,
) -> Result<Outcome, StreamError<D::Error, S::Error>> {
    write_stream(
        device,
        target,
        source,
        pinned,
        scratch,
        inventory_budget,
        max_blocks_per_transfer,
        WriteMode::FixedRange,
    )
}

pub(crate) fn write_at_streaming_target<D: WritableBlockDevice, S: Source>(
    device: &mut D,
    target: WriteTarget<'_>,
    source: &mut S,
    pinned: &[Extent],
    scratch: StreamScratch<'_>,
    inventory_budget: u32,
    max_blocks_per_transfer: NonZeroU32,
) -> Result<Outcome, StreamError<D::Error, S::Error>> {
    write_stream(
        device,
        target,
        source,
        pinned,
        scratch,
        inventory_budget,
        max_blocks_per_transfer,
        WriteMode::Streaming,
    )
}

#[derive(Clone, Copy)]
enum WriteMode {
    Buffered(usize),
    Streaming,
    FixedRange,
}

#[allow(
    clippy::too_many_arguments,
    reason = "Shared bounded stream entry preserves caller scratch, budget and transfer policy."
)]
fn write_stream<D: WritableBlockDevice, S: Source>(
    device: &mut D,
    target: WriteTarget<'_>,
    source: &mut S,
    pinned: &[Extent],
    scratch: StreamScratch<'_>,
    inventory_budget: u32,
    max_blocks_per_transfer: NonZeroU32,
    mode: WriteMode,
) -> Result<Outcome, StreamError<D::Error, S::Error>> {
    let request = target.request;
    let (planner, sectors) = scratch.split();
    let preparation = prepare(
        device,
        target,
        pinned,
        planner,
        sectors,
        inventory_budget,
        mode,
    )
    .map_err(StreamError::File)?;
    execute_stream(
        device,
        request,
        source,
        preparation,
        max_blocks_per_transfer,
    )
}

type WorkspaceResult<E, S> = Option<Result<Outcome, StreamError<E, S>>>;

/// Use the provider's preallocated planner arrays only during preflight.
/// Restoring them precedes every source callback, stage write and barrier.
/// The mounted owner handles an unavailable loan as a terminal state.
pub(crate) fn write_at_streaming_range_with_workspace<D: PlannerWorkspace, S: Source>(
    device: &mut D,
    target: WriteTarget<'_>,
    source: &mut S,
    pinned: &[Extent],
    sectors: StreamSectors<'_>,
    inventory_budget: u32,
    max_blocks_per_transfer: NonZeroU32,
) -> WorkspaceResult<D::Error, S::Error> {
    let request = target.request;
    let preparation = device.with_planner(|mut reader, planner| {
        prepare(
            &mut reader,
            target,
            pinned,
            planner,
            sectors,
            inventory_budget,
            WriteMode::FixedRange,
        )
    })?;
    Some(preparation.map_err(StreamError::File).and_then(|prepared| {
        execute_stream(device, request, source, prepared, max_blocks_per_transfer)
    }))
}

fn execute_stream<D: WritableBlockDevice, S: Source>(
    device: &mut D,
    request: StreamRequest<'_>,
    source: &mut S,
    preparation: Preparation<'_>,
    max_blocks_per_transfer: NonZeroU32,
) -> Result<Outcome, StreamError<D::Error, S::Error>> {
    let Prepared {
        plan,
        old_inode,
        stage,
        mut publication,
    } = match preparation {
        Preparation::Unchanged(length) => return Ok(Outcome::Unchanged { length }),
        Preparation::Ready(prepared) => prepared,
    };
    let result = (|| {
        let mut overlay = StreamOverlay {
            request,
            old_inode: &old_inode,
            transfer: publication.transfer,
            max_blocks_per_transfer,
        };
        let staged = plan
            .stage_from(
                device,
                stage,
                Some(&old_inode),
                |device, logical_offset, output| {
                    overlay.fill(device, logical_offset, output, |offset, input| {
                        source.read_at(offset, input)
                    })
                },
            )
            .map_err(stream_stage_error)?;
        let completed_data_blocks = publication
            .placement
            .data
            .map_or(0, |extent| extent.end - extent.start);
        publication
            .publish(device, staged)
            .map_err(|error| StreamError::AfterStage {
                error,
                completed_data_blocks,
            })
    })();
    publication.transfer.fill(0);
    stage.fill(0);
    result
}

// One implementation of old-fragment reads and range overlay. Both callers
// supply a zeroed sector and the logical byte count below EOF. Only the overlap
// is lent to the byte source; preserved bytes stay with the trusted owner.
struct StreamOverlay<'a> {
    request: StreamRequest<'a>,
    old_inode: &'a Inode<'a>,
    transfer: &'a mut [u8],
    max_blocks_per_transfer: NonZeroU32,
}

impl StreamOverlay<'_> {
    fn fill<D: BlockDevice, E>(
        &mut self,
        device: &mut D,
        logical_offset: u64,
        output: &mut [u8],
        supply: impl FnOnce(u64, &mut [u8]) -> Result<usize, E>,
    ) -> Result<(), StreamFillError<D::Error, E>> {
        let block_end = logical_offset + output.len() as u64;
        let overlap_start = self.request.offset.max(logical_offset);
        let overlap_end = (self.request.offset + self.request.length).min(block_end);
        // Preserve the old logical prefix and suffix in trusted scratch.
        // The independently zeroed sector handles bytes beyond old EOF.
        let old_count = self
            .old_inode
            .metadata()
            .len_bytes
            .saturating_sub(logical_offset)
            .min(output.len() as u64) as usize;
        let old_fully_replaced =
            overlap_start == logical_offset && overlap_end >= logical_offset + old_count as u64;
        if old_count != 0 && !old_fully_replaced {
            let count = file::read_at_authorized(
                device,
                self.old_inode,
                logical_offset,
                &mut output[..old_count],
                self.transfer,
                self.max_blocks_per_transfer,
            )
            .map_err(StreamFillError::Old)?;
            if count != old_count {
                return Err(StreamFillError::ShortOld {
                    expected: old_count,
                    actual: count,
                });
            }
        }
        if overlap_start < overlap_end {
            let offset = overlap_start - self.request.offset;
            let start = (overlap_start - logical_offset) as usize;
            let count = (overlap_end - overlap_start) as usize;
            // Source may see only its own range, never preserved old bytes.
            let input = &mut output[start..start + count];
            input.fill(0);
            let actual =
                supply(offset, input).map_err(|error| StreamFillError::Source { offset, error })?;
            if actual != count {
                return Err(StreamFillError::ShortSource {
                    offset,
                    expected: count,
                    actual,
                });
            }
        }
        Ok(())
    }
}

enum StreamFillError<E, S> {
    Old(file::Error<E>),
    ShortOld {
        expected: usize,
        actual: usize,
    },
    Source {
        offset: u64,
        error: S,
    },
    ShortSource {
        offset: u64,
        expected: usize,
        actual: usize,
    },
}

fn stream_stage_error<E, S>(
    error: StreamStageError<E, StreamFillError<E, S>>,
) -> StreamError<E, S> {
    match error {
        StreamStageError::Stage {
            error,
            completed_data_blocks,
        } => StreamError::Stage {
            error,
            completed_data_blocks,
        },
        StreamStageError::Source {
            logical_offset,
            completed_data_blocks,
            error,
        } => match error {
            StreamFillError::Old(error) => StreamError::OldRead {
                logical_offset,
                completed_data_blocks,
                error,
            },
            StreamFillError::ShortOld { expected, actual } => StreamError::ShortOldRead {
                logical_offset,
                completed_data_blocks,
                expected,
                actual,
            },
            StreamFillError::Source { offset, error } => StreamError::Source {
                offset,
                completed_data_blocks,
                error,
            },
            StreamFillError::ShortSource {
                offset,
                expected,
                actual,
            } => StreamError::ShortSource {
                offset,
                completed_data_blocks,
                expected,
                actual,
            },
        },
    }
}

#[allow(
    clippy::large_enum_variant,
    reason = "The bounded prepared state remains on the stack; RootFS does not require heap allocation."
)]
enum Preparation<'a> {
    Unchanged(u64),
    Ready(Prepared<'a>),
}

struct Prepared<'a> {
    plan: Plan,
    old_inode: Inode<'a>,
    stage: &'a mut [u8],
    publication: Publication<'a>,
}

struct Publication<'a> {
    geometry: Geometry,
    snapshot: crate::publication_guard::Snapshot,
    placement: Placement,
    root: &'a mut [u8],
    index: &'a mut [u8],
    transfer: &'a mut [u8],
    count: usize,
    length: u64,
    length_usize: usize,
}

impl Publication<'_> {
    fn publish<D: WritableBlockDevice>(
        &mut self,
        device: &mut D,
        staged: Staged,
    ) -> Result<Outcome, Error<D::Error>> {
        if staged.placement() != self.placement
            || staged.inactive_slot() != (self.snapshot.slot ^ 1)
        {
            return Err(Error::UncertainStagedIdentity);
        }
        if device.geometry() != self.geometry {
            return Err(Error::UncertainGeometry);
        }
        let written = device
            .write_block(self.placement.index_lba, self.index)
            .map_err(|error| Error::UncertainIndexWrite {
                lba: self.placement.index_lba,
                error,
            })?;
        if written != self.index.len() {
            return Err(Error::UncertainIndexTransfer {
                lba: self.placement.index_lba,
                actual: written,
            });
        }
        let commit = commit::publish_from(
            device,
            self.geometry,
            self.snapshot,
            self.placement.root_lba,
            self.root,
            self.transfer,
        )
        .map_err(Error::Publish)?;
        Ok(Outcome::Committed {
            commit,
            bytes: self.count,
            length: self.length,
        })
    }
}

/// Preserve path-resolution failures separately from fixed-range planning.
#[derive(Debug, Eq, PartialEq)]
pub enum PreflightError<E> {
    Lookup(volume_read::Error<E>),
    Plan(Error<E>),
}

/// Preview the ordinary fixed-range placement on an exclusive stable snapshot.
/// `request.name` is a canonical relative path. The resolver checks the supplied
/// credentials for write access and preparation rechecks the exact target.
/// The caller must supply every external pin, just as for the real operation.
///
/// This accepts a read-only device and never stages data or publishes a root.
/// A successful empty request returns `None`. For a placement the sector scratch
/// also contains the prospective root, new index page and second stage sector
/// (inode). These bytes are transient; the result conveys no reservation or
/// handle. An actual writer must independently authorize and prepare again.
pub fn preflight_range_path<D: BlockDevice>(
    device: &mut D,
    request: StreamRequest<'_>,
    path: volume_read::PathScratch<'_>,
    limits: volume_read::Limits,
    pinned: &[Extent],
    scratch: StreamScratch<'_>,
    inventory_budget: u32,
) -> Result<Option<Placement>, PreflightError<D::Error>> {
    match prepare_range_path(
        device,
        request,
        (path, limits),
        file::Access::WriteOnly,
        pinned,
        scratch,
        inventory_budget,
    )? {
        Preparation::Ready(prepared) => Ok(Some(prepared.plan.placement())),
        Preparation::Unchanged(_) => Ok(None),
    }
}

fn prepare_range_path<'a, D: BlockDevice>(
    device: &mut D,
    request: StreamRequest<'_>,
    lookup: (volume_read::PathScratch<'_>, volume_read::Limits),
    access: file::Access,
    pinned: &[Extent],
    scratch: StreamScratch<'a>,
    inventory_budget: u32,
) -> Result<Preparation<'a>, PreflightError<D::Error>> {
    let (path, limits) = lookup;
    let (planner, sectors) = scratch.split();
    let handle = volume_read::Reader::open(device, request.volume, sectors.root)
        .and_then(|mut reader| {
            reader.open_path_access(request.name, request.credentials, access, path, limits)
        })
        .map_err(PreflightError::Lookup)?;
    let target = WriteTarget {
        request,
        authorized: Some(&handle),
    };
    prepare(
        device,
        target,
        pinned,
        planner,
        sectors,
        inventory_budget,
        WriteMode::FixedRange,
    )
    .map_err(PreflightError::Plan)
}

/// A read-only range inspection cannot stage or publish a file. Each page
/// delivered to the trusted observer is tentative until the whole call succeeds.
#[derive(Debug, Eq, PartialEq)]
pub enum PreviewError<E> {
    Prepare(PreflightError<E>),
    OldRead(file::Error<E>),
    ShortOldRead { expected: usize, actual: usize },
    Rejected,
}

/// Inspect the exact prospective physical pages of the fixed-range planner.
/// The trusted observer sees the private, full zero-padded replacement sector
/// and its proposed partition LBA. Preserved old bytes require both canonical
/// read and write permissions. A false return aborts before the next page.
/// The caller must keep the same snapshot stable and supply all external pins.
/// No writable device, stage handle or publication authority is requested.
#[allow(
    clippy::too_many_arguments,
    reason = "Explicit bounded buffers and observer share the existing fixed-range path contract."
)]
pub fn preview_range_path<D: BlockDevice>(
    device: &mut D,
    request: Request<'_>,
    path: volume_read::PathScratch<'_>,
    limits: volume_read::Limits,
    pinned: &[Extent],
    scratch: StreamScratch<'_>,
    inventory_budget: u32,
    mut inspect: impl FnMut(u64, &[u8]) -> bool,
) -> Result<Option<Placement>, PreviewError<D::Error>> {
    let max_blocks_per_transfer = limits.data_transfer;
    let stream = StreamRequest {
        volume: request.volume,
        generation: request.generation,
        credentials: request.credentials,
        name: request.name,
        inode: request.inode,
        offset: request.offset,
        length: u64::try_from(request.bytes.len())
            .map_err(|_| PreviewError::Prepare(PreflightError::Plan(Error::OffsetOverflow)))?,
    };
    let Preparation::Ready(Prepared {
        plan,
        old_inode,
        stage,
        publication,
    }) = prepare_range_path(
        device,
        stream,
        (path, limits),
        file::Access::ReadWrite,
        pinned,
        scratch,
        inventory_budget,
    )
    .map_err(PreviewError::Prepare)?
    else {
        return Ok(None);
    };
    let placement = plan.placement();
    let data = placement.data.ok_or(PreviewError::Rejected)?;
    let width = publication.geometry.block_bytes() as usize;
    let sector = &mut stage[..width];
    let mut overlay = StreamOverlay {
        request: stream,
        old_inode: &old_inode,
        transfer: publication.transfer,
        max_blocks_per_transfer,
    };
    let mut position = plan.first_offset();
    let result = (|| {
        for block in data.start..data.end {
            let count = (old_inode.metadata().len_bytes - position).min(width as u64) as usize;
            sector.fill(0);
            overlay
                .fill(device, position, &mut sector[..count], |offset, output| {
                    let start = usize::try_from(offset).map_err(|_| ())?;
                    let end = start.checked_add(output.len()).ok_or(())?;
                    output.copy_from_slice(request.bytes.get(start..end).ok_or(())?);
                    Ok::<_, ()>(output.len())
                })
                .map_err(|error| match error {
                    StreamFillError::Old(error) => PreviewError::OldRead(error),
                    StreamFillError::ShortOld { expected, actual } => {
                        PreviewError::ShortOldRead { expected, actual }
                    }
                    StreamFillError::Source { .. } | StreamFillError::ShortSource { .. } => {
                        PreviewError::Rejected
                    }
                })?;
            if !inspect(block, sector) {
                return Err(PreviewError::Rejected);
            }
            position += count as u64;
        }
        Ok(Some(placement))
    })();
    sector.fill(0);
    publication.transfer.fill(0);
    result
}

fn prepare<'a, D: BlockDevice>(
    device: &mut D,
    target: WriteTarget<'_>,
    pinned: &[Extent],
    planner: PlannerScratch<'_>,
    scratch: StreamSectors<'a>,
    inventory_budget: u32,
    mode: WriteMode,
) -> Result<Preparation<'a>, Error<D::Error>> {
    let request = target.request;
    if target.authorized.is_none() {
        directory::validate_name(request.name).map_err(|_| Error::BadName)?;
    }
    let count = request.length;
    let end = request
        .offset
        .checked_add(count)
        .ok_or(Error::OffsetOverflow)?;
    let geometry = device.geometry();
    let width = geometry.block_bytes() as usize;
    let root_sector = sector(scratch.root, width)?;
    let leaf_sector = sector(scratch.leaf, width)?;
    let index_sector = sector(scratch.index, width)?;
    let inode_sector = sector(scratch.inode, width)?;
    let state = recover(device, root_sector).map_err(Error::Recovery)?;
    let checkpoint = state.checkpoint;
    if checkpoint.volume != request.volume || checkpoint.generation != request.generation {
        return Err(Error::Stale);
    }
    let previous = state.other.map_err(|_| Error::AlternateUnverified)?;
    read_sector(device, geometry, checkpoint.root_lba, root_sector)?;
    if root_checksum(root_sector) != checkpoint.root_checksum {
        return Err(Error::RootChecksum);
    }
    let root = Root::parse(geometry, checkpoint.root_lba, root_sector).map_err(Error::Root)?;
    let directory = root.directory;
    if !directory.searchable(request.credentials) {
        return Err(Error::Denied);
    }
    let legacy_leaf = single_block(root.directory_extents());
    let legacy_index = single_block(root.index_extents());
    let old_index_runs = root.index_extents().len();
    if target.authorized.is_none() {
        let leaf = legacy_leaf.ok_or(Error::Layout)?;
        read_sector(device, geometry, leaf, leaf_sector)?;
        let entries = Directory::parse(leaf_sector).map_err(Error::Directory)?;
        if entries.owner() != directory.inode {
            return Err(Error::Layout);
        }
        let entry = entries.lookup(request.name).ok_or(Error::Missing)?;
        if entry.inode != request.inode {
            return Err(Error::Stale);
        }
        if entry.kind != Kind::File {
            return Err(Error::NotFile);
        }
    }
    let (index, location) = if let Some(index) = legacy_index {
        read_sector(device, geometry, index, index_sector)?;
        let old_index = Index::parse(geometry, index, index_sector).map_err(Error::Index)?;
        (index, old_index.lookup(request.inode).ok_or(Error::Layout)?)
    } else {
        let mut remaining = inventory_budget;
        let mut selected = None;
        for lba in root
            .index_extents()
            .flat_map(|extent| extent.start..extent.end)
        {
            remaining = remaining
                .checked_sub(1)
                .ok_or(Error::Inventory(inventory::Error::Budget))?;
            read_sector(device, geometry, lba, index_sector)?;
            let page = Index::parse(geometry, lba, index_sector).map_err(Error::Index)?;
            if let Some(location) = page.lookup(request.inode)
                && selected.replace((lba, location)).is_some()
            {
                return Err(Error::Layout);
            }
        }
        selected.ok_or(Error::Layout)?
    };
    read_sector(device, geometry, location, inode_sector)?;
    let old_inode = Inode::parse(geometry, location, inode_sector).map_err(Error::Inode)?;
    let metadata = old_inode.metadata();
    let old_checksum = old_inode.checksum();
    if metadata.inode != request.inode {
        return Err(Error::Layout);
    }
    if target.authorized.is_some_and(|authorized| {
        !authorized.matches_write_target(
            checkpoint,
            geometry,
            request.credentials,
            location,
            &old_inode,
        )
    }) {
        return Err(Error::Stale);
    }
    if !file::may_write(metadata, request.credentials) {
        return Err(Error::Denied);
    }
    if count == 0 {
        return Ok(Preparation::Unchanged(metadata.len_bytes));
    }
    let length = if matches!(mode, WriteMode::FixedRange) {
        if end > metadata.len_bytes {
            return Err(Error::RangeOutsideFile);
        }
        metadata.len_bytes
    } else {
        metadata.len_bytes.max(end)
    };
    let new_index = sector(scratch.new_index, width)?;
    let transfer = sector(scratch.transfer, width)?;
    let stage = scratch.stage.get_mut(..2 * width).ok_or(Error::Scratch)?;

    let mut scan = |selected, peer, claims| {
        inventory::scan(
            device,
            selected,
            Some(peer),
            inventory::Scratch {
                nodes: planner.nodes,
                jobs: planner.jobs,
                claims,
                root: root_sector,
                leaf: leaf_sector,
                inode: index_sector,
            },
            inventory_budget,
        )
        .map_err(Error::Inventory)
    };
    let current = scan(checkpoint, previous, planner.current_claims)?;
    let retained = scan(previous, checkpoint, planner.previous_claims)?;
    let snapshot = Snapshot {
        current_slot: state.slot,
        current: OccupiedGeneration {
            checkpoint,
            reachable: &planner.current_claims[..current.extent_count],
        },
        previous: OccupiedGeneration {
            checkpoint: previous,
            reachable: &planner.previous_claims[..retained.extent_count],
        },
        pinned,
    };
    let new_metadata = inode::Metadata {
        len_bytes: length,
        ..metadata
    };
    let plan = match mode {
        WriteMode::Buffered(_) => Plan::new(geometry, snapshot, new_metadata),
        WriteMode::Streaming => Plan::new_streaming(geometry, snapshot, new_metadata),
        WriteMode::FixedRange => {
            Plan::new_range(geometry, snapshot, new_metadata, request.offset, end)
        }
    }
    .map_err(|error| match error {
        replacement::PlanError::Full => Error::Full,
        replacement::PlanError::FileTooLarge => Error::TooLarge,
        replacement::PlanError::RangeOutsideFile => Error::RangeOutsideFile,
        _ => Error::Plan(error),
    })?;
    let placement = plan.placement();
    let length_usize = usize::try_from(length).map_err(|_| Error::TooLarge)?;
    let _ = usize::try_from(metadata.len_bytes).map_err(|_| Error::TooLarge)?;
    let _ = usize::try_from(request.offset).map_err(|_| Error::TooLarge)?;
    let count = usize::try_from(count).map_err(|_| Error::TooLarge)?;
    if matches!(mode, WriteMode::Buffered(capacity) if capacity < length_usize) {
        return Err(Error::Scratch);
    }

    // Finalize the new metadata and revalidate the exact old file before any
    // byte reaches the device. The exclusive snapshot remains borrowed.
    read_sector(device, geometry, index, index_sector)?;
    let old_index = Index::parse(geometry, index, index_sector).map_err(Error::Index)?;
    if old_index.lookup(request.inode) != Some(location) {
        return Err(Error::Stale);
    }
    inode_index::encode_entries(
        geometry,
        placement.index_lba,
        old_index.entries().map(|entry| {
            if entry.inode == request.inode {
                inode_index::Entry {
                    metadata_lba: placement.inode_lba,
                    ..entry
                }
            } else {
                entry
            }
        }),
        new_index,
    )
    .map_err(Error::Index)?;
    if let (Some(leaf), Some(_)) = (legacy_leaf, legacy_index) {
        volume::encode(
            geometry,
            placement.root_lba,
            directory,
            &[one_block(leaf)],
            &[one_block(placement.index_lba)],
            root_sector,
        )
        .map_err(Error::Root)?;
    } else {
        // Inventory scans used the old root scratch for both generations.
        // Re-read the exact selected descriptor before deriving the new one.
        read_sector(device, geometry, checkpoint.root_lba, leaf_sector)?;
        if root_checksum(leaf_sector) != checkpoint.root_checksum {
            return Err(Error::RootChecksum);
        }
        let old_root =
            Root::parse(geometry, checkpoint.root_lba, leaf_sector).map_err(Error::Root)?;
        old_root
            .encode_replaced_index_page(
                geometry,
                placement.root_lba,
                index,
                placement.index_lba,
                root_sector,
            )
            .map_err(Error::Root)?;
    }
    read_sector(device, geometry, location, inode_sector)?;
    let old_inode = Inode::parse(geometry, location, inode_sector).map_err(Error::Inode)?;
    if old_inode.metadata() != metadata || old_inode.checksum() != old_checksum {
        return Err(Error::Stale);
    }
    let data_runs = if matches!(mode, WriteMode::FixedRange) {
        // Refuse an unrepresentable extent split before either the source
        // is called or a data sector is submitted.
        plan.encode_inode(Some(&old_inode), &mut stage[width..])
            .map_err(Error::Inode)?;
        Inode::parse(geometry, placement.inode_lba, &stage[width..])
            .map_err(Error::Inode)?
            .extents()
            .len()
    } else {
        // Buffered and streaming whole-file rewrites both encode the
        // allocator's single data reservation as the entire extent list.
        placement.data.as_slice().len()
    };

    // Replacing one index page can split an existing run. The file and
    // index retain their block counts in a fixed-range write, not their
    // extent counts. Finish admission before reading payload or calling Source.
    let next = Root::parse(geometry, placement.root_lba, root_sector).map_err(Error::Root)?;
    let required = current
        .projected_claims(
            checkpoint,
            previous,
            old_index_runs + old_inode.extents().len(),
            next.index_extents().len() + data_runs,
        )
        .ok_or(Error::Stale)?;
    if required > planner.current_claims.len() {
        return Err(Error::Inventory(inventory::Error::Budget));
    }

    Ok(Preparation::Ready(Prepared {
        plan,
        old_inode,
        stage,
        publication: Publication {
            geometry,
            snapshot: crate::publication_guard::Snapshot {
                slot: state.slot,
                current: checkpoint,
                previous,
            },
            placement,
            root: root_sector,
            index: new_index,
            transfer,
            count,
            length,
            length_usize,
        },
    }))
}

fn single_block(mut extents: impl ExactSizeIterator<Item = Extent>) -> Option<u64> {
    if extents.len() != 1 {
        return None;
    }
    let extent = extents.next()?;
    (extent.end - extent.start == 1).then_some(extent.start)
}

fn one_block(start: u64) -> Extent {
    Extent {
        start,
        end: start + 1,
    }
}

fn sector<E>(scratch: &mut [u8], width: usize) -> Result<&mut [u8], Error<E>> {
    scratch.get_mut(..width).ok_or(Error::Scratch)
}

fn read_sector<D: BlockDevice>(
    device: &mut D,
    geometry: Geometry,
    lba: u64,
    sector: &mut [u8],
) -> Result<(), Error<D::Error>> {
    if device.geometry() != geometry {
        return Err(Error::Geometry);
    }
    let actual = device
        .read_blocks(lba..lba + 1, sector)
        .map_err(|error| Error::Read { lba, error })?;
    if actual != sector.len() {
        return Err(Error::ShortRead { lba, actual });
    }
    if device.geometry() != geometry {
        return Err(Error::Geometry);
    }
    Ok(())
}

#[cfg(test)]
mod tests;
