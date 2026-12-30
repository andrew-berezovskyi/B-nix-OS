//! Run the portable mounted planner against the actual independently encoded
//! GPT fixture. The loan uses the driver's actual enrollment implementation.
//! The mounted writer uses the fallible heap guard. An inline control shares
//! the same publication path. Neither host file sync nor host allocations
//! exercise native admission, the kernel allocator or transport durability.

extern crate alloc;

use super::{layout::Demand, wire::report_patch};
#[path = "../../../../../kernel/src/drivers/pci_storage_native/shape/readback/capture.rs"]
mod capture;
#[path = "../../../../../kernel/src/drivers/pci_storage_native/shape/patch/heap.rs"]
mod heap;
#[path = "../../../../../kernel/src/process/native_mount/writable/owner.rs"]
mod owner;
#[path = "../../../../../kernel/src/drivers/pci_storage_native/shape/patch.rs"]
mod patch;
#[path = "../../../../../kernel/src/drivers/pci_storage_native/shape/planner/owner.rs"]
mod planner;
#[path = "../../../../../kernel/src/drivers/pci_read_combined/preflight.rs"]
mod preflight;
#[path = "../../../../../kernel/src/drivers/pci_read_combined/preflight/slot.rs"]
mod slot;
use slot::{recovered, verify_owner};
use snapshot_reads::{PairError, SnapshotReads};
#[path = "../../../../../kernel/src/drivers/pci_storage_native/shape/planner/workspace.rs"]
mod workspace;

use super::*;
use bnix_rootfs::{
    Checkpoint,
    commit::{self, Phase, WritableBlockDevice},
    file::Access,
    file_write::{self, PlannerWorkspace},
    mounted::ReadScratch,
    publication_guard::{Counts, FlushKind, Guard, GuardCore, HeapError, HeapGuard, Snapshot},
    writable_mount::{Error as MountError, WriteOptions},
};

struct Banks {
    nodes: Vec<inventory::Node>,
    jobs: Vec<inventory::DirectoryJob>,
    current: Vec<Extent>,
    previous: Vec<Extent>,
}

fn allocation<T>(v: &Vec<T>) -> (usize, usize, usize) {
    (v.as_ptr() as usize, v.len(), v.capacity())
}

impl Banks {
    fn new(limits: Demand) -> Self {
        Self {
            nodes: vec![inventory::Node::default(); limits.nodes],
            jobs: vec![inventory::DirectoryJob::default(); limits.jobs],
            current: vec![EMPTY; limits.claims],
            previous: vec![EMPTY; limits.claims],
        }
    }

    fn binding(&mut self) -> planner::Banks<'_> {
        planner::Banks {
            nodes: &mut self.nodes,
            jobs: &mut self.jobs,
            current: &mut self.current,
            previous: &mut self.previous,
        }
    }

    fn identity(&self) -> [(usize, usize, usize); 4] {
        [
            allocation(&self.nodes),
            allocation(&self.jobs),
            allocation(&self.current),
            allocation(&self.previous),
        ]
    }

    // Scan the prospective pair from the actual device after the first
    // barrier, while slot zero still contains generation seven. Generation
    // eight must be rescanned with its *new* peer, not its old root claim.
    fn check(
        &mut self,
        media: &mut impl BlockDevice,
        pair: Snapshot,
    ) -> core::result::Result<(usize, usize), &'static str> {
        self.scan(media, pair, &mut [[0; WIDTH]; 4])
            .map(|[active, retained]| (active.extent_count, retained.extent_count))
    }

    fn scan(
        &mut self,
        media: &mut impl BlockDevice,
        pair: Snapshot,
        pages: &mut [[u8; WIDTH]; 4],
    ) -> core::result::Result<[inventory::Summary; 2], &'static str> {
        preflight::scan_pair(
            media,
            pair,
            &mut file_write::PlannerScratch {
                nodes: &mut self.nodes,
                jobs: &mut self.jobs,
                current_claims: &mut self.current,
                previous_claims: &mut self.previous,
            },
            &mut pages.each_mut(),
        )
    }
}

// Return a different observation of one real file read only. The transport
// still writes the planner's exact five proposals to a fresh regular file.
// No alternate reader participates in recovery or ordinary I/O.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Observation {
    Different(u64, usize),
    Short(u64),
    Unavailable(u64),
}

impl Observation {
    // Barrier probes sit below the partition translator, unlike the ordinary
    // relative observations used by the planner and inventory controls.
    fn absolute(self) -> Self {
        match self {
            Self::Different(block, offset) => Self::Different(FIRST + block, offset),
            Self::Short(block) => Self::Short(FIRST + block),
            Self::Unavailable(block) => Self::Unavailable(FIRST + block),
        }
    }
}

struct Readback<'a> {
    source: &'a mut Media,
    observation: Option<Observation>,
}

impl BlockDevice for Readback<'_> {
    type Error = io::Error;

    fn geometry(&self) -> Geometry {
        self.source.geometry()
    }

    fn read_blocks(&mut self, range: Range<u64>, out: &mut [u8]) -> io::Result<usize> {
        let lba = range.start;
        let transferred = self.source.read_blocks(range, out)?;
        match self.observation {
            Some(Observation::Different(block, offset)) if lba == block => out[offset] ^= 1,
            Some(Observation::Short(block)) if lba == block => return Ok(transferred - 1),
            Some(Observation::Unavailable(block)) if lba == block => {
                return Err(io::Error::new(
                    io::ErrorKind::NotConnected,
                    "combined-host-no-readback",
                ));
            }
            _ => {}
        }
        Ok(transferred)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum BarrierBackend {
    Normal,
    Readback(Observation),
    SlotPrefix(Observation),
    PairScan(Observation),
    LastPair(Observation),
    PostSync(FlushKind, Observation),
    WithholdReply(FlushKind),
    Refuse(FlushKind),
}

impl BarrierBackend {
    fn rejected_phase(self) -> Option<Phase> {
        match self {
            Self::Normal => None,
            Self::Readback(_) => Some(Phase::RootFlush),
            Self::SlotPrefix(_) | Self::PairScan(_) | Self::LastPair(_) => {
                Some(Phase::CheckpointWrite)
            }
            Self::PostSync(kind, _) | Self::WithholdReply(kind) | Self::Refuse(kind) => {
                Some(match kind {
                    FlushKind::Root => Phase::RootFlush,
                    FlushKind::Checkpoint => Phase::CheckpointFlush,
                })
            }
        }
    }

    fn sync(self, file: &File, kind: FlushKind) -> io::Result<()> {
        if self == Self::Refuse(kind) {
            return Err(io::Error::other("combined-host-barrier-refused"));
        }
        file.sync_all()?;
        // Model a lost reply after ordinary file sync. The bytes are stable
        // in this host test, but neither owner may infer an acknowledgement.
        if self == Self::WithholdReply(kind) {
            return Err(io::Error::other("combined-host-unacknowledged-flush"));
        }
        Ok(())
    }
}

// Scope a test observation to its original physical pass on the *same*
// descriptor. The index (1108) ends the staged byte check, and the next
// physical slot-zero read after both inventories starts the last pair.
struct SlotReader<'a> {
    reader: Readback<'a>,
    backend: BarrierBackend,
    scanned_wire: bool,
    final_pair: bool,
    stopped: bool,
}

impl BlockDevice for SlotReader<'_> {
    type Error = io::Error;

    fn geometry(&self) -> Geometry {
        self.reader.geometry()
    }

    fn read_blocks(&mut self, range: Range<u64>, out: &mut [u8]) -> io::Result<usize> {
        assert!(
            !self.stopped,
            "physical read after an unsuccessful transfer"
        );
        self.final_pair |= self.scanned_wire && range.start == 0;
        self.reader.observation = match self.backend {
            BarrierBackend::SlotPrefix(change) if !self.scanned_wire => Some(change),
            BarrierBackend::PairScan(change) if self.scanned_wire && !self.final_pair => {
                Some(change)
            }
            BarrierBackend::LastPair(change) if self.final_pair => Some(change),
            _ => None,
        };
        self.scanned_wire |= range.start == 1108;
        let result = self.reader.read_blocks(range, out);
        self.stopped = !matches!(&result, Ok(count) if *count == out.len());
        result
    }
}

struct Fixture<'a, B> {
    media: Media,
    partition: bnix_gpt::Partition,
    expected: &'a mut [u8],
    banks: Banks,
    enrollment: planner::Enrollment,
    identity: [(usize, usize, usize); 4],
    loans: usize,
    guard: GuardCore<B>,
    backend: BarrierBackend,
    transport_writes: usize,
    transport_barriers: usize,
}

impl<B: AsRef<[u64]> + AsMut<[u64]>> BlockDevice for Fixture<'_, B> {
    type Error = io::Error;

    fn geometry(&self) -> Geometry {
        self.media.geometry()
    }

    fn read_blocks(&mut self, range: Range<u64>, bytes: &mut [u8]) -> io::Result<usize> {
        self.media.read_blocks(range, bytes)
    }
}

impl<B: AsRef<[u64]> + AsMut<[u64]>> PlannerWorkspace for Fixture<'_, B> {
    fn with_planner<R>(
        &mut self,
        run: impl FnOnce(file_write::PlannerRead<'_, Self>, file_write::PlannerScratch<'_>) -> R,
    ) -> Option<R> {
        let identity = self.identity;
        let (result, sizes) = planner::Enrollment::with_scratch(
            self,
            |device| {
                if device.banks.nodes.is_empty() {
                    assert_eq!(
                        device.banks.identity().map(|(_, len, cap)| (len, cap)),
                        [(0, 0); 4]
                    );
                } else {
                    assert_eq!(device.banks.identity(), identity);
                }
                Some((&device.enrollment, device.banks.binding()))
            },
            |reader, scratch| {
                let result = run(
                    reader,
                    file_write::PlannerScratch {
                        nodes: scratch.nodes,
                        jobs: scratch.jobs,
                        current_claims: scratch.current_claims,
                        previous_claims: scratch.previous_claims,
                    },
                );
                // Publication must rescan the actual tree after the planner
                // has relinquished every scratch value.
                scratch.nodes.fill(inventory::Node::default());
                scratch.jobs.fill(inventory::DirectoryJob::default());
                scratch.current_claims.fill(EMPTY);
                scratch.previous_claims.fill(EMPTY);
                result
            },
        )?;
        assert_eq!(sizes, identity.map(|(_, len, cap)| (len, cap)));
        assert_eq!(self.banks.identity(), self.identity);
        self.loans += 1;
        Some(result)
    }
}

// Only the actual fixture owner supplies completed transport counts. The
// shared projection itself cannot advance or acknowledge any operation.
fn authorize_stage(
    counts: Counts,
    lba: u64,
    proposed: &[u8],
) -> core::result::Result<(), &'static str> {
    if counts.flushes != 0 || counts.commits != 0 {
        return Err("combined-wire");
    }
    preflight::check_stage(counts.writes, lba, proposed, &mut [0; WIDTH])
}

impl<B: AsRef<[u64]> + AsMut<[u64]>> Fixture<'_, B> {
    // A fresh GPT partition view exposes reads only. It borrows neither the
    // guard nor publication scratch and is dropped before acknowledgement.
    fn physical_pair(&self, kind: FlushKind) -> io::Result<Snapshot> {
        use bnix_gpt::block::{
            TransferError,
            partition::{Error, PartitionDevice},
        };
        let mut whole = Media {
            file: self.media.file.try_clone()?,
            first: 0,
            geometry: Geometry::new(WIDTH as u32, DISK_BLOCKS as u64).unwrap(),
        };
        let mut reader = Readback {
            source: &mut whole,
            observation: match self.backend {
                BarrierBackend::PostSync(phase, change) if phase == kind => Some(change.absolute()),
                _ => None,
            },
        };
        let mut partition = PartitionDevice::new(&mut reader, self.partition)
            .map_err(|_| io::Error::other("combined-host-partition"))?;
        wire::after_patch_flush(
            &mut partition,
            self.guard.snapshot(),
            self.guard.counts(),
            kind,
        )
        .map_err(|error| match error {
            PairError::Device(Error::Transfer(TransferError::Read(cause))) => cause,
            PairError::Device(Error::Transfer(TransferError::ReadLength { .. })) => {
                io::Error::new(io::ErrorKind::UnexpectedEof, "combined-host-short-pair")
            }
            PairError::Device(_) => io::Error::other("combined-host-partition"),
            PairError::Rejected(reason) => io::Error::other(reason),
        })
    }

    fn validate_slot(&mut self, lba: u64, bytes: &[u8; WIDTH]) -> io::Result<()> {
        let mut reader = SlotReader {
            reader: Readback {
                source: &mut self.media,
                observation: None,
            },
            backend: self.backend,
            scanned_wire: false,
            final_pair: false,
            stopped: false,
        };
        let claims = slot::candidate_claims(
            &mut reader,
            &mut self.guard,
            lba,
            bytes,
            file_write::PlannerScratch {
                nodes: &mut self.banks.nodes,
                jobs: &mut self.banks.jobs,
                current_claims: &mut self.banks.current,
                previous_claims: &mut self.banks.previous,
            },
            &mut [[0; WIDTH]; 4].each_mut(),
        )
        .map_err(|error| match error {
            PairError::Device(cause) => cause,
            PairError::Rejected(reason) => io::Error::other(reason),
        })?;
        self.guard
            .begin_checkpoint(lba, bytes, claims)
            .map_err(|_| io::Error::other("combined-host-checkpoint-inventory"))
    }
}

impl<B: AsRef<[u64]> + AsMut<[u64]>> WritableBlockDevice for Fixture<'_, B> {
    fn write_block(&mut self, lba: u64, bytes: &[u8]) -> io::Result<usize> {
        let bytes: &[u8; WIDTH] = bytes.try_into().map_err(|_| {
            self.guard.poison();
            io::Error::other("combined-host-sector-size")
        })?;
        assert_eq!(self.banks.identity(), self.identity);
        assert_eq!(self.loans, 2);
        let counts = self.guard.counts();
        let stages = [1105, 1106, 1107, 1108, 1109];
        if lba == 0 {
            self.validate_slot(lba, bytes)
                .inspect_err(|_| self.guard.poison())?;
        } else {
            assert_eq!(counts.flushes, 0);
            authorize_stage(counts, lba, bytes).unwrap();
            assert_eq!(stages.get(counts.writes as usize), Some(&lba));
            self.guard.begin_stage(lba).unwrap();
        }
        assert_eq!(bytes, sector(self.expected, lba));
        self.media
            .file
            .seek(SeekFrom::Start((FIRST + lba) * WIDTH as u64))?;
        self.transport_writes += 1;
        self.media.file.write_all(bytes)?;
        self.guard.ack_write(lba).unwrap();
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        assert_eq!(self.banks.identity(), self.identity);
        let expected = wire::authorize_patch_flush(self.guard.counts()).map_err(|reason| {
            self.guard.poison();
            io::Error::other(reason)
        })?;
        if expected == FlushKind::Root {
            let mut reader = Readback {
                source: &mut self.media,
                observation: match self.backend {
                    BarrierBackend::Readback(change) => Some(change),
                    _ => None,
                },
            };
            wire::before_patch_root(&mut reader, &self.guard).map_err(|reason| {
                self.guard.poison();
                io::Error::other(reason)
            })?;
        }
        let barrier = self.guard.begin_flush().unwrap();
        assert_eq!(barrier, expected);
        assert_eq!(self.guard.snapshot().current.generation.get(), 8);
        self.transport_barriers += 1;
        self.backend
            .sync(&self.media.file, barrier)
            .inspect_err(|_| self.guard.poison())?;
        let observed = self
            .physical_pair(barrier)
            .inspect_err(|_| self.guard.poison())?;
        match barrier {
            FlushKind::Root => self.guard.ack_root_flush(),
            FlushKind::Checkpoint => self.guard.ack_final_flush(observed),
        }
        .map_err(|_| io::Error::other("combined-host-barrier-state"))?;
        Ok(())
    }
}

#[test]
fn combined_scale_stage_requires_exact_position_bytes_and_no_prior_barrier() {
    let mut image = initial_image(TAG);
    expected_patch(&mut image);
    for writes in 0..5 {
        let counts = Counts {
            writes,
            flushes: 0,
            commits: 0,
        };
        let block = 1105 + writes;
        let page = sector(&mut image, block);
        assert_eq!(authorize_stage(counts, block, page), Ok(()));
        for wrong in [0, 1, block - 1, block + 1, 70000, u64::MAX] {
            assert!(authorize_stage(counts, wrong, page).is_err());
        }
        for wrong in [
            Counts {
                flushes: 1,
                ..counts
            },
            Counts {
                commits: 1,
                ..counts
            },
            Counts {
                writes: u64::MAX,
                ..counts
            },
        ] {
            assert!(authorize_stage(wrong, block, page).is_err());
        }
        // An exact sector can still be out of order.
        let later = Counts {
            writes: writes + 1,
            ..counts
        };
        assert!(authorize_stage(later, block, page).is_err());
        // An aligned ordinal and LBA cannot extend the five sector prefix.
        assert!(
            authorize_stage(
                Counts {
                    writes: 5,
                    ..counts
                },
                1110,
                page
            )
            .is_err()
        );
        assert!(authorize_stage(counts, block, &[0; WIDTH + 1]).is_err());
        assert!(authorize_stage(counts, block, &page[..WIDTH - 1]).is_err());
        for offset in [0, 1, 2, WIDTH - 2, WIDTH - 1] {
            page[offset] ^= 1;
            assert!(authorize_stage(counts, block, page).is_err());
            page[offset] ^= 1;
        }
    }
}

#[test]
fn combined_scale_exact_flush_policy_rejects_partial_extra_and_late_barriers() {
    let mut accepted = Vec::new();
    for writes in (0..=7).chain([u64::MAX]) {
        for flushes in [0, 1, 2, u64::MAX] {
            for commits in [0, 1, u64::MAX] {
                let counts = Counts {
                    writes,
                    flushes,
                    commits,
                };
                if let Ok(kind) = wire::authorize_patch_flush(counts) {
                    accepted.push(((writes, flushes, commits), kind));
                }
            }
        }
    }
    assert_eq!(
        accepted,
        [
            ((5, 0, 0), FlushKind::Root),
            ((6, 1, 0), FlushKind::Checkpoint)
        ]
    );
}

// Match the real scheduler owner. The private test policy below only binds
// trusted fixture limits to the already audited file and checkpoint pair;
// no native driver or boot selector constructs this token.
const SECTOR: usize = WIDTH;
const CAPACITY: usize = 8;

#[derive(Clone, Copy)]
struct ReportInput(u8);

impl owner::LoanPolicy for ReportInput {
    fn loan(
        self,
        device: &impl PlannerWorkspace,
        (volume, pair): ([u8; 16], Snapshot),
    ) -> core::result::Result<owner::Loan, &'static str> {
        if self.0 != TAG || volume != contract::VOLUME || device.geometry() != contract::geometry()
        {
            return Err("combined-input-identity");
        }
        wire::check_patch_owner(pair)?;
        let limits = contract::resources(9);
        Ok(owner::Loan {
            lookup: limits.lookup,
            budget: limits.scan,
        })
    }
}

fn reject_workspace<B: AsRef<[u64]> + AsMut<[u64]>>(
    device: &mut Fixture<'_, B>,
    initial: Snapshot,
) {
    let volume_id = contract::VOLUME;
    // A plausible neighboring tag and a changed retained identity must
    // both fail before the workspace is lent or any staging occurs.
    assert_eq!(
        owner::prepare_loaned(device, (guid(0x42, 3), initial), ReportInput(TAG)).err(),
        Some("combined-input-identity")
    );
    assert_eq!(
        owner::prepare_loaned(device, (volume_id, initial), ReportInput(0x42)).err(),
        Some("combined-input-identity")
    );
    let mut changed = initial;
    changed.previous.root_checksum ^= 1;
    assert_eq!(
        owner::prepare_loaned(device, (volume_id, changed), ReportInput(TAG)).err(),
        Some("combined-wire")
    );
    assert_eq!(
        (
            device.loans,
            device.transport_writes,
            device.transport_barriers
        ),
        (0, 0, 0)
    );

    // Keep the physical bank order fixed at mount. A token issued for
    // reversed roles must fail even though each array has the right size.
    core::mem::swap(&mut device.banks.current, &mut device.banks.previous);
    let other = planner::Enrollment::bind(prospective_limits(), device.banks.binding()).unwrap();
    core::mem::swap(&mut device.banks.current, &mut device.banks.previous);
    let enrolled = core::mem::replace(&mut device.enrollment, other);
    let refusal = owner::prepare_loaned(device, (volume_id, initial), ReportInput(TAG)).err();
    device.enrollment = enrolled;
    assert_eq!(refusal, Some("writable RootFS mount validation failed"));
    assert_eq!(device.banks.identity(), device.identity);
    assert_eq!(
        (
            device.loans,
            device.transport_writes,
            device.transport_barriers
        ),
        (0, 0, 0)
    );
}

fn patch<B: AsRef<[u64]> + AsMut<[u64]>>(device: &mut Fixture<'_, B>) -> Checkpoint {
    let backend = device.backend;
    let withheld = backend.rejected_phase();
    let initial = device.guard.snapshot();
    let volume_id = contract::VOLUME;
    if backend == BarrierBackend::Normal {
        reject_workspace(device, initial);
    }
    let mut owners = owner::prepare_loaned(device, (volume_id, initial), ReportInput(TAG)).unwrap();
    assert_eq!((owners.len(), owners.capacity()), (1, 1));
    let entry = &mut owners[0];
    let layout = core::alloc::Layout::for_value(entry);
    // The kernel reservation replay includes a 16,352-byte request.
    // Check the actual 8-by-8 owner and the 16 KiB buddy class together.
    assert_eq!((layout.size(), layout.align()), (16_352, 8));
    assert_eq!(layout.size().next_power_of_two(), 16_384);
    assert!(
        entry.payload.capacity() == 0
            && entry.buffers.nodes.capacity() == 0
            && entry.buffers.jobs.capacity() == 0
            && entry.buffers.current_claims.capacity() == 0
            && entry.buffers.previous_claims.capacity() == 0
    );
    assert_eq!(entry.mode.0, TAG);
    assert_eq!(entry.buffers.new_leaf, [0; SECTOR]);
    let owner = &mut entry.volume;
    let lookup = &mut entry.lookup;
    let limits = contract::resources(9);
    let index = allocation(&lookup.index);
    assert_eq!((index.1, index.2), (limits.lookup, limits.lookup));
    assert_eq!(core::mem::size_of_val(lookup.index.as_slice()), 16_240);
    assert_eq!(owner.checkpoint().generation.get(), 8);
    owner.register(id(1), OWNER).unwrap();
    let fd = owner
        .open_path(
            id(1),
            "report",
            Access::ReadWrite,
            lookup.scratch(contract::resources(9).path),
        )
        .unwrap();
    // Advance the descriptor with bounded reads, checking the whole prefix.
    let mut buffer = [0; 32 * WIDTH];
    let mut at = 0;
    while at < OFFSET {
        let length = (OFFSET - at).min(buffer.len());
        let count = owner
            .read(
                id(1),
                fd,
                &mut buffer[..length],
                lookup.scratch(contract::resources(9).path),
                ReadScratch {
                    inode: &mut [0; WIDTH],
                    sector: &mut [0; WIDTH],
                    limit: limits.path.data_transfer,
                },
            )
            .unwrap();
        assert!(count > 0 && count <= length);
        for (i, &byte) in buffer[..count].iter().enumerate() {
            assert_eq!(byte, fixture_byte(at + i, false));
        }
        at += count;
    }
    let outcome = owner.write_streaming_range_path_with_workspace(
        id(1),
        fd,
        PATCH,
        lookup.scratch(contract::resources(9).path),
        entry.buffers.stream_sectors(),
        WriteOptions {
            pinned: &[],
            inventory_budget: limits.scan,
            transfer: limits.path.data_transfer,
        },
    );
    if let Some(missing) = withheld {
        let Err(MountError::StreamWrite(file_write::StreamError::AfterStage {
            error: file_write::Error::Publish(commit::Error::Device { phase, error }),
            completed_data_blocks: 2,
        })) = outcome
        else {
            panic!("unexpected report publication verdict: {outcome:?}");
        };
        assert_eq!(phase, missing);
        let expected = match backend {
            BarrierBackend::Refuse(_) => "combined-host-barrier-refused",
            BarrierBackend::WithholdReply(_) => "combined-host-unacknowledged-flush",
            BarrierBackend::Readback(Observation::Unavailable(_)) => "combined-read",
            BarrierBackend::Readback(Observation::Different(102767 | 2000, _)) => {
                "combined-report-source"
            }
            BarrierBackend::PostSync(_, Observation::Unavailable(_)) => "combined-host-no-readback",
            BarrierBackend::PostSync(_, Observation::Short(_)) => {
                assert_eq!(error.kind(), io::ErrorKind::UnexpectedEof);
                "combined-host-short-pair"
            }
            BarrierBackend::PostSync(_, Observation::Different(_, _)) => {
                "native-precommit-snapshot"
            }
            BarrierBackend::SlotPrefix(Observation::Unavailable(_))
            | BarrierBackend::PairScan(Observation::Unavailable(_))
            | BarrierBackend::LastPair(Observation::Unavailable(_)) => {
                assert_eq!(error.kind(), io::ErrorKind::NotConnected);
                "combined-host-no-readback"
            }
            BarrierBackend::SlotPrefix(
                Observation::Short(1105) | Observation::Different(1105, _),
            ) => {
                assert_eq!(error.kind(), io::ErrorKind::Other);
                "combined-wire"
            }
            BarrierBackend::SlotPrefix(_) => unreachable!(),
            BarrierBackend::PairScan(_) => "combined-preview-inventory",
            BarrierBackend::LastPair(Observation::Different(_, _)) => "native-precommit-snapshot",
            BarrierBackend::LastPair(_) => "native-precommit-read",
            BarrierBackend::Readback(_) => "combined-wire",
            BarrierBackend::Normal => unreachable!(),
        };
        assert_eq!(error.to_string(), expected);
        assert!(owner.requires_recovery());
        assert_eq!(owner.checkpoint().generation.get(), 8);
        assert!(matches!(
            owner.open_path(
                id(1),
                "report",
                Access::ReadOnly,
                lookup.scratch(contract::resources(9).path)
            ),
            Err(MountError::RecoveryRequired)
        ));
        assert!(matches!(
            owner.register(id(2), OWNER),
            Err(MountError::RecoveryRequired)
        ));
    } else {
        assert_eq!(outcome.unwrap(), PATCH.len());
    }
    owner.remove(id(1)).unwrap();
    let release = owner.finish_release().unwrap();
    assert_eq!(release.recovery_required, withheld.is_some());
    assert_eq!(allocation(&lookup.index), index);
    release.last_verified_checkpoint
}

fn prospective_limits() -> Demand {
    let mounted = contract::resources(8);
    let patched = contract::resources(9);
    let limits = planner::publication_demand(
        [mounted.planner, mounted.planner, patched.planner],
        mounted.lookup,
    )
    .unwrap();
    assert_eq!(limits, patched.planner);
    assert_eq!((limits.nodes, limits.jobs, limits.claims), (1015, 1, 1023));
    limits
}

#[test]
fn combined_scale_enrollment_requires_both_full_banks_before_either_loan() {
    let limits = prospective_limits();
    let mounted = contract::resources(8);
    let phases = [mounted.planner, mounted.planner, limits];
    assert!(planner::publication_demand(phases, mounted.lookup - 1).is_err());
    let mut banks = Banks::new(limits);
    let identity = banks.identity();
    let enrollment = planner::Enrollment::bind(limits, banks.binding()).unwrap();
    for count in [mounted.planner.claims, limits.claims - 1] {
        for previous in [false, true] {
            let trim = |banks: &mut Banks, length| {
                if previous {
                    banks.previous.resize(length, EMPTY);
                } else {
                    banks.current.resize(length, EMPTY);
                }
            };
            trim(&mut banks, count);
            let short = banks.identity();
            assert!(planner::Enrollment::bind(limits, banks.binding()).is_none());
            assert!(enrollment.take(banks.binding()).is_none());
            assert_eq!(short, banks.identity());
            trim(&mut banks, limits.claims);
            assert_eq!(identity, banks.identity());
        }
    }
    std::mem::swap(&mut banks.previous, &mut banks.current);
    let swapped = banks.identity();
    assert!(enrollment.take(banks.binding()).is_none());
    assert_eq!(swapped, banks.identity());
    std::mem::swap(&mut banks.previous, &mut banks.current);
    let returned = enrollment.take(banks.binding()).unwrap();
    assert_eq!(returned.identity(), identity);
    assert!(enrollment.restore(banks.binding(), returned));
    assert_eq!(banks.identity(), identity);
}

// The retained slot must still be accessed through the real reader. The
// planner never reads either unallocated destination from the underlying file.
struct PeerReader<'a> {
    media: &'a mut Media,
    requests: Vec<u64>,
    short: Option<u64>,
}

impl BlockDevice for PeerReader<'_> {
    type Error = io::Error;

    fn geometry(&self) -> Geometry {
        self.media.geometry()
    }

    fn read_blocks(&mut self, range: Range<u64>, output: &mut [u8]) -> io::Result<usize> {
        let lba = range.start;
        assert_eq!(range.end, lba + 1);
        assert!(matches!(lba, 1 | 3));
        self.requests.push(lba);
        let count = self.media.read_blocks(range, output)?;
        Ok(if Some(lba) == self.short {
            count - 1
        } else {
            count
        })
    }
}

fn check_projected_pair(
    media: &mut Media,
    old: Snapshot,
    record: &[u8; WIDTH],
    root: &[u8; WIDTH],
) -> Checkpoint {
    let mut reader = PeerReader {
        media,
        requests: Vec::new(),
        short: None,
    };
    let mut scratch = [0; WIDTH];
    let next = Checkpoint::decode(geometry(), record).unwrap();
    assert_eq!((next.generation.get(), next.root_lba), (9, 1109));
    assert_eq!(next.root_checksum, bnix_rootfs::root_checksum(root));
    preflight::verify_pair(&mut reader, old, record, root, &mut scratch).unwrap();
    // A fresh checksum and a matching, valid checkpoint cannot turn
    // different root bytes into the exact enrolled publication.
    let mut alternate_root = *root;
    alternate_root[WIDTH - 1] ^= 1;
    let mut alternate_slot = [0; WIDTH];
    Checkpoint {
        root_checksum: bnix_rootfs::root_checksum(&alternate_root),
        ..next
    }
    .encode(geometry(), &mut alternate_slot)
    .unwrap();
    assert_eq!(
        preflight::verify_pair(
            &mut reader,
            old,
            &alternate_slot,
            &alternate_root,
            &mut scratch
        ),
        Err("combined-preview-checkpoint")
    );
    assert_eq!(reader.requests, [1, 3]);

    // Valid separately encoded records cannot substitute a different point
    // or bind the new root to the old peer checksum.
    for other in [
        old.current,
        Checkpoint {
            generation: core::num::NonZeroU64::new(10).unwrap(),
            ..next
        },
        Checkpoint {
            root_lba: 1108,
            ..next
        },
        Checkpoint {
            root_checksum: old.current.root_checksum,
            ..next
        },
        Checkpoint {
            volume: guid(TAG, 2),
            ..next
        },
    ] {
        let mut displaced = [0; WIDTH];
        other.encode(geometry(), &mut displaced).unwrap();
        assert_eq!(
            preflight::verify_pair(&mut reader, old, &displaced, root, &mut scratch),
            Err("combined-preview-checkpoint")
        );
    }
    assert_eq!(reader.requests, [1, 3]);
    let mut different = old;
    different.current.root_checksum = old.previous.root_checksum;
    assert_eq!(
        preflight::verify_pair(&mut reader, different, record, root, &mut scratch),
        Err("combined-preview-peer")
    );
    let wrong_slot = Snapshot { slot: 0, ..old };
    assert_eq!(
        preflight::verify_pair(&mut reader, wrong_slot, record, root, &mut scratch),
        Err("combined-preview-retained")
    );
    // Ordinary recovery allows just one good slot; the projection requires
    // both. Even a correct-looking sector with a short count cannot qualify.
    for lba in [1, 3] {
        reader.short = Some(lba);
        assert_eq!(
            preflight::verify_pair(&mut reader, old, record, root, &mut scratch),
            Err("combined-preview-peer")
        );
    }
    next
}

#[test]
fn combined_scale_mounted_inline_control_publishes_the_same_wire_oracle() {
    exercise_with(BarrierBackend::Normal, |verified| {
        Guard::<2048>::new(
            geometry(),
            verified.state,
            verified.current,
            verified.previous,
        )
        .unwrap()
    });
}

#[test]
fn combined_scale_mounted_range_uses_exact_banks_and_publishes_the_wire_oracle() {
    exercise_patch(BarrierBackend::Normal);
}

#[test]
fn combined_scale_mounted_patch_requires_recovery_after_either_unacknowledged_barrier() {
    for kind in [FlushKind::Root, FlushKind::Checkpoint] {
        exercise_patch(BarrierBackend::WithholdReply(kind));
    }
}

#[test]
fn combined_scale_physical_pair_gates_both_real_barrier_replies() {
    // The slot and staged sectors are physically unchanged by these read
    // observations. Only a fresh descriptor may decide the outcome afterwards.
    for (kind, fault) in [
        (FlushKind::Root, Observation::Unavailable(2)),
        (FlushKind::Root, Observation::Different(1, 56)),
        (FlushKind::Checkpoint, Observation::Short(1109)),
        (FlushKind::Checkpoint, Observation::Unavailable(3)),
    ] {
        exercise_patch(BarrierBackend::PostSync(kind, fault));
    }
}

#[test]
fn combined_scale_mounted_patch_poison_on_barrier_backend_error() {
    for kind in [FlushKind::Root, FlushKind::Checkpoint] {
        exercise_patch(BarrierBackend::Refuse(kind));
    }
}

#[test]
fn combined_scale_mounted_patch_requires_readback_before_any_sync() {
    for change in [
        Observation::Different(1105, WIDTH - 1),
        Observation::Different(1106, 0),
        Observation::Different(1107, 32),
        Observation::Different(1108, 31),
        Observation::Different(1109, WIDTH - 1),
        Observation::Different(102767, WIDTH - 1),
        Observation::Different(2000, 0),
        Observation::Different(0, 60),
        Observation::Different(1, 60),
        Observation::Short(1109),
        Observation::Unavailable(1108),
    ] {
        exercise_patch(BarrierBackend::Readback(change));
    }
}

#[test]
fn combined_scale_mounted_slot_keeps_first_cause_during_owner_and_staged_reads() {
    for block in [0, 3, 1105] {
        exercise_patch(BarrierBackend::SlotPrefix(Observation::Unavailable(block)));
    }
    // After the root sync, a short transfer and a complete but altered
    // staged sector must both prevent the first checkpoint submission.
    for change in [
        Observation::Short(1105),
        Observation::Different(1105, WIDTH - 1),
    ] {
        exercise_patch(BarrierBackend::SlotPrefix(change));
    }
}

#[test]
fn combined_scale_mounted_slot_requires_real_candidate_and_retained_rescans() {
    // The wire gate and exclusive recovery have already read unmodified
    // sectors. Only the publication inventory observes these alternate reads.
    // 1107 is exclusive to generation nine and 90 belongs to generation eight.
    for change in [
        Observation::Short(1109),
        Observation::Unavailable(1107),
        Observation::Different(90, 0),
        Observation::Short(3),
    ] {
        exercise_patch(BarrierBackend::PairScan(change));
    }
}

#[test]
fn combined_scale_refuses_last_pair_drift_after_both_inventory_scans() {
    // Physical slot zero still names generation seven (root two). Slot one
    // must still name generation eight (root three) until slot zero commits.
    for change in [
        Observation::Different(0, 56),
        Observation::Unavailable(2),
        Observation::Different(1, 56),
        Observation::Short(3),
    ] {
        exercise_patch(BarrierBackend::LastPair(change));
    }
}

// Enroll a second, independent read-only control using the two real scan
// prefixes. None of the rejected command states may reach a sector read.
fn refuse_unbound_prefix(media: &mut Media, pair: Snapshot, current: &[Extent], peer: &[Extent]) {
    let make = || heap_owner(pair, current, peer);
    let mut other = make();
    let mut exact = make();
    for block in 1105..=1109 {
        let alternate = if block == 1109 { 1110 } else { block };
        other.begin_stage(alternate).unwrap();
        other.ack_write(alternate).unwrap();
        exact.begin_stage(block).unwrap();
        exact.ack_write(block).unwrap();
    }
    assert_eq!(other.counts(), exact.counts());
    let unchanged = media.file.stream_position().unwrap();
    assert!(wire::before_patch_root(media, &other).is_err());
    exact.begin_flush().unwrap();
    assert!(wire::before_patch_root(media, &exact).is_err());
    other.poison();
    assert!(wire::before_patch_root(media, &other).is_err());
    assert_eq!(media.file.stream_position().unwrap(), unchanged);

    // A missing acknowledgement, wrong phase or stale owner must not
    // provoke a recovery probe, even if the file contains the original pair.
    let counts = exact.counts();
    for (candidate, prefix, kind) in [
        (pair, Counts::default(), FlushKind::Root),
        (pair, counts, FlushKind::Checkpoint),
        (Snapshot { slot: 0, ..pair }, counts, FlushKind::Root),
    ] {
        assert!(wire::after_patch_flush(media, candidate, prefix, kind).is_err());
    }
    assert_eq!(media.file.stream_position().unwrap(), unchanged);
    verify_owner(media, pair).unwrap();
    // A failed peer still permits recovery of the selected point. It must
    // not qualify as the original pair, even on the unchanged regular file.
    for lba in [0, 2] {
        let mut incomplete = Readback {
            source: media,
            observation: Some(Observation::Short(lba)),
        };
        assert!(verify_owner(&mut incomplete, pair).is_err());
    }
    for alternate in [
        Snapshot { slot: 0, ..pair },
        Snapshot {
            current: pair.previous,
            previous: pair.current,
            ..pair
        },
        Snapshot {
            current: Checkpoint {
                root_checksum: pair.current.root_checksum ^ 1,
                ..pair.current
            },
            ..pair
        },
        Snapshot {
            previous: Checkpoint {
                root_checksum: pair.previous.root_checksum ^ 1,
                ..pair.previous
            },
            ..pair
        },
    ] {
        assert!(matches!(
            verify_owner(media, alternate),
            Err(PairError::Rejected("combined-host-owner"))
        ));
        assert!(wire::check_patch_owner(alternate).is_err());
    }
}

// A one-block-short cap fails before allocation. Invalid current/peer
// inventories fail after the four vectors exist. A fresh owner must admit
// only the actual scan prefixes despite spare records in the same arrays.
fn refuse_spare_claims(pair: Snapshot, banks: &Banks, counts: (usize, usize)) {
    use bnix_rootfs::publication_guard::Error as GuardError;
    let current = &banks.current[..counts.0];
    let previous = &banks.previous[..counts.1];
    assert_eq!((banks.current.len(), banks.previous.len()), (1023, 1023));
    assert!(matches!(
        HeapGuard::new_heap(geometry(), pair, current, previous, PARTITION_BLOCKS - 1),
        Err(HeapError::Guard(GuardError::Geometry))
    ));
    for (active, peer) in [
        (&banks.current[..], previous),
        (current, &banks.previous[..]),
    ] {
        assert!(matches!(
            HeapGuard::new_heap(geometry(), pair, active, peer, PARTITION_BLOCKS),
            Err(HeapError::Guard(GuardError::Inventory))
        ));
    }
    // The retired fixture does not retain ownership of either claim vector.
    let mut retired = heap_owner(pair, current, previous);
    retired.poison();
    assert_eq!(retired.finish(), Err(GuardError::Poisoned));
    drop(retired);
    let rebound = heap_owner(pair, current, previous);
    assert_eq!(rebound.snapshot(), pair);
    assert_eq!(rebound.finish(), Ok(Counts::default()));
    for root in [pair.current.root_lba, pair.previous.root_lba] {
        assert_eq!(rebound.check_stage(root), Err(GuardError::Protected));
    }
}

fn heap_owner(state: Snapshot, current: &[Extent], previous: &[Extent]) -> HeapGuard {
    HeapGuard::new_heap(geometry(), state, current, previous, PARTITION_BLOCKS).unwrap()
}

fn exercise_patch(backend: BarrierBackend) {
    exercise_with(backend, |verified| verified.heap_guard().unwrap());
}

fn exercise_with<B: AsRef<[u64]> + AsMut<[u64]>>(
    backend: BarrierBackend,
    enroll: impl FnOnce(&patch::Verified<'_>) -> GuardCore<B>,
) {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let directory =
        std::env::temp_dir().join(format!("bnix-combined-plan-{}-{nonce}", std::process::id()));
    fs::create_dir(&directory).unwrap();
    let path = directory.join("pair.raw");
    let mut image = initial_image(TAG);
    let mut file = OpenOptions::new()
        .create_new(true)
        .read(true)
        .write(true)
        .open(&path)
        .unwrap();
    assert!(file.metadata().unwrap().is_file());
    file.write_all(&image).unwrap();
    file.sync_all().unwrap();
    assert_eq!(full_compare(&path, &image), INITIAL_SHA256);
    let mut media = Media {
        file,
        first: FIRST,
        geometry: geometry(),
    };
    let old = recovered(&mut media).unwrap();
    let limits = prospective_limits();
    let mut banks = Banks::new(limits);
    let identity = banks.identity();
    let mut sectors = [[0; WIDTH]; 4];
    let [active, retained] = banks.scan(&mut media, old, &mut sectors).unwrap();
    let counts = (active.extent_count, retained.extent_count);
    let scans = [(&sectors[0][..], &active), (&sectors[1][..], &retained)];
    let capacity = contract::resources(9).lookup;
    assert_eq!(counts, (1021, 1021));
    wire::inspect(&mut media, 8).unwrap();
    if backend == BarrierBackend::Normal {
        refuse_spare_claims(old, &banks, counts);
        refuse_unbound_prefix(
            &mut media,
            old,
            &banks.current[..counts.0],
            &banks.previous[..counts.1],
        );
        // Equal inventory counts cannot authorize a different peer or an
        // owner whose banks fit only the original trees.
        assert_eq!(
            patch::validate(
                media.geometry(),
                old,
                [scans[0], (&sectors[0], &retained)],
                banks.binding(),
                capacity,
            )
            .err(),
            Some("native-root-format")
        );
        let last = banks.previous.pop().unwrap();
        assert_eq!(
            patch::validate(media.geometry(), old, scans, banks.binding(), capacity).err(),
            Some("combined-bank-capacity")
        );
        banks.previous.push(last);
        assert_eq!(banks.identity(), identity);
    }
    // Bind the original pair once. Later prospective scans must not replace
    // this enrollment or repurpose either prefix before its map is copied.
    let verified =
        patch::validate(media.geometry(), old, scans, banks.binding(), capacity).unwrap();
    let guard = enroll(&verified);
    verified
        .check_stages(&guard, &patch::REPORT_STAGES)
        .unwrap();
    let enrollment = verified.enrollment;
    assert_eq!(guard.snapshot(), old);
    assert_eq!(guard.finish(), Ok(Counts::default()));
    // Exercise the same reader-only planner as the pre-mount guard on a
    // separate, read-only descriptor. No source or publication can run here.
    let mut preview_device = Media {
        file: File::open(&path).unwrap(),
        first: FIRST,
        geometry: geometry(),
    };
    let mut lookup = vec![None; capacity];
    let mut pages = vec![[0; WIDTH]; preflight::SECTORS];
    let mut preview = |lookup: &mut [Option<inode_index::Entry>], pages: &mut [[u8; WIDTH]]| {
        let mut arrays = enrollment.take(banks.binding()).unwrap();
        assert_eq!(arrays.identity(), identity);
        let result = preflight::check(
            &mut preview_device,
            old,
            arrays.scratch(),
            PathScratch {
                index: lookup,
                extents: &mut [EMPTY; 8],
                sector: &mut [0; WIDTH],
                inode: &mut [0; WIDTH],
            },
            pages,
        );
        assert_eq!(arrays.identity(), identity);
        assert!(enrollment.restore(banks.binding(), arrays));
        result
    };
    let short = lookup.len() - 1;
    assert_eq!(
        preview(&mut lookup[..short], &mut pages).err(),
        Some("combined-preview-capacity")
    );
    assert_eq!(
        preview(&mut lookup, &mut pages[..preflight::SECTORS - 1]).err(),
        Some("combined-preview-capacity")
    );
    let view = preview(&mut lookup, &mut pages).unwrap();
    assert_eq!(
        patch::mount_budget(banks.binding(), lookup.len()),
        Ok((1023, 1026))
    );
    assert_eq!(view.stages, patch::REPORT_STAGES);
    let current =
        contract::TreeView::from_scan(old.current, &sectors[0], &active, &banks.current).unwrap();
    let peer = contract::TreeView::from_scan(old.previous, &sectors[1], &retained, &banks.previous)
        .unwrap();
    contract::check_views(
        media.geometry(),
        old.slot,
        &current,
        &peer,
        &contract::resources(9),
    )
    .unwrap();
    assert_eq!(view.data_checked, 2);
    assert_eq!(view.stages, [1105, 1106, 1107, 1108, 1109]);
    assert_eq!(
        (view.inode, view.offset, view.length, view.scan),
        (2, OFFSET as u64, PATCH.len() as u64, 86)
    );
    let projected_slot = pages[5];
    let projected_root = pages[0];
    let next = check_projected_pair(&mut preview_device, old, &projected_slot, &projected_root);
    assert_eq!(banks.identity(), identity);
    assert_eq!(banks.check(&mut preview_device, old), Ok(counts));
    drop(preview_device);
    assert_eq!(full_compare(&path, &image), INITIAL_SHA256);
    // From here on only the mounted writer changes the fixture.
    let inactive: [u8; WIDTH] = sector(&mut image, 0).try_into().unwrap();
    expected_patch(&mut image);
    assert_eq!(sector(&mut image, 0), projected_slot);
    assert_eq!(sector(&mut image, 1109), projected_root);
    let partition = verify_gpt(&path);
    let mut disk = Fixture {
        media,
        partition,
        expected: &mut image,
        enrollment,
        banks,
        identity,
        loans: 0,
        guard,
        backend,
        transport_writes: 0,
        transport_barriers: 0,
    };
    let checkpoint = patch(&mut disk);
    assert_eq!(disk.loans, 2);
    assert_eq!(disk.banks.identity(), identity);
    let missing = backend.rejected_phase();
    let root_only = matches!(missing, Some(Phase::RootFlush | Phase::CheckpointWrite));
    if missing.is_some() {
        use bnix_rootfs::publication_guard::Error as GuardError;
        assert_eq!(checkpoint, old.current);
        assert_eq!(disk.guard.finish(), Err(GuardError::Poisoned));
        assert_eq!(disk.guard.snapshot(), old);
        assert_eq!(
            disk.guard.counts(),
            Counts {
                writes: if root_only { 5 } else { 6 },
                flushes: u64::from(missing != Some(Phase::RootFlush)),
                commits: 0,
            }
        );
        assert_eq!(disk.guard.begin_flush(), Err(GuardError::Poisoned));
    } else {
        assert_eq!(
            disk.guard.finish().unwrap(),
            Counts {
                writes: 6,
                flushes: 2,
                commits: 1
            }
        );
        assert_eq!(recovered(&mut disk.media), Ok(disk.guard.snapshot()));
        assert_eq!(checkpoint, next);
    }
    if let BarrierBackend::PostSync(kind, _) = backend {
        let expected = if kind == FlushKind::Root {
            (5, 1)
        } else {
            (6, 2)
        };
        assert_eq!((disk.transport_writes, disk.transport_barriers), expected);
    }
    if matches!(backend, BarrierBackend::Readback(_)) {
        assert_eq!((disk.transport_writes, disk.transport_barriers), (5, 0));
        // No durability inference or second transaction from this owner.
        // Compare only the current host bytes against the exact staged prefix.
        drop(disk);
        sector(&mut image, 0).copy_from_slice(&inactive);
        full_compare(&path, &image);
        fs::remove_file(path).unwrap();
        fs::remove_dir(directory).unwrap();
        return;
    }
    if matches!(
        backend,
        BarrierBackend::SlotPrefix(_) | BarrierBackend::PairScan(_) | BarrierBackend::LastPair(_)
    ) {
        assert_eq!((disk.transport_writes, disk.transport_barriers), (5, 1));
    }
    // The failed owner is terminal. Only a fresh read-only descriptor can
    // determine which of the two complete pairs is actually on this file.
    drop(disk);
    if matches!(backend, BarrierBackend::Refuse(_)) {
        // A failed sync provides no durability observation. Check only the
        // precise owner/guard evidence above and retire the private fixture.
        fs::remove_file(path).unwrap();
        fs::remove_dir(directory).unwrap();
        return;
    }
    let observed = recovered(&mut open_media(&path, false)).unwrap();
    let published = Snapshot {
        slot: old.slot ^ 1,
        current: next,
        previous: old.current,
    };
    assert_eq!(observed, if root_only { old } else { published });
    if root_only {
        // The first barrier covers all five staged blocks, no slot change.
        sector(&mut image, 0).copy_from_slice(&inactive);
    }
    let reopened = ExpectedTree {
        generation: observed.current.generation.get(),
        root: observed.current.root_lba,
        files: FILES,
        claims: if root_only { 1021 } else { 1023 },
    };
    let retained = ExpectedTree {
        generation: observed.previous.generation.get(),
        root: observed.previous.root_lba,
        files: FILES,
        claims: 1021,
    };
    let scratch = verify_pair(&path, reopened, retained);
    let report_crc = logical_crc(&path, &scratch, !root_only, false);
    assert_eq!(
        report_crc,
        if root_only {
            INITIAL_CRC
        } else {
            PUBLISHED_CRC
        }
    );
    let digest = full_compare(&path, &image);
    if !root_only {
        assert_eq!(digest, PATCHED_SHA256);
    }
    println!(
        "combined retained barrier={missing:?} selected={} peer={} crc={report_crc:08x} raw={digest}",
        observed.current.generation.get(),
        observed.previous.generation.get()
    );
    fs::remove_file(path).unwrap();
    fs::remove_dir(directory).unwrap();
}
