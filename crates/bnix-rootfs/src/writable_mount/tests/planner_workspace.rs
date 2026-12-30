extern crate std;

use super::*;
use std::{boxed::Box, vec::Vec};

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
enum Event {
    Write(u64),
    Flush,
}

struct Workspace {
    nodes: [inventory::Node; 8],
    jobs: [inventory::DirectoryJob; 2],
    current: [Extent; 24],
    previous: [Extent; 24],
}

impl Workspace {
    fn new() -> Self {
        Self {
            nodes: [inventory::Node::default(); 8],
            jobs: [inventory::DirectoryJob::default(); 2],
            current: [EMPTY; 24],
            previous: [EMPTY; 24],
        }
    }

    fn scratch(&mut self) -> file_write::PlannerScratch<'_> {
        file_write::PlannerScratch {
            nodes: &mut self.nodes,
            jobs: &mut self.jobs,
            current_claims: &mut self.current,
            previous_claims: &mut self.previous,
        }
    }

    fn addresses(&self) -> [usize; 4] {
        [
            self.nodes.as_ptr() as usize,
            self.jobs.as_ptr() as usize,
            self.current.as_ptr() as usize,
            self.previous.as_ptr() as usize,
        ]
    }
}

struct LoanDisk {
    inner: Disk,
    workspace: Option<Box<Workspace>>,
    loan_active: bool,
    unavailable: bool,
    fail_loan_read: bool,
    loan_geometry: Option<Geometry>,
    restored_geometry: Option<(usize, Geometry)>,
    loans: usize,
    restored: usize,
    scans: usize,
    events: Vec<Event>,
    fault: Option<(usize, bool)>,
}

impl LoanDisk {
    fn new() -> Self {
        Self {
            inner: multipage_nested_disk(),
            workspace: Some(Box::new(Workspace::new())),
            loan_active: false,
            unavailable: false,
            fail_loan_read: false,
            loan_geometry: None,
            restored_geometry: None,
            loans: 0,
            restored: 0,
            scans: 0,
            events: Vec::new(),
            fault: None,
        }
    }

    fn check_returned(&self) {
        assert!(!self.loan_active && self.workspace.is_some());
        assert_eq!(self.loans, self.restored);
    }
}

impl BlockDevice for LoanDisk {
    type Error = &'static str;

    fn geometry(&self) -> Geometry {
        if self.loan_active {
            self.loan_geometry.unwrap_or_else(|| self.inner.geometry())
        } else if let Some((after, geometry)) = self.restored_geometry
            && self.restored >= after
        {
            geometry
        } else {
            self.inner.geometry()
        }
    }

    fn read_blocks(&mut self, range: Range<u64>, output: &mut [u8]) -> Result<usize, Self::Error> {
        if self.loan_active && self.fail_loan_read {
            return Err("planner read refused");
        }
        self.inner.read_blocks(range, output)
    }
}

impl WritableBlockDevice for LoanDisk {
    fn write_block(&mut self, lba: u64, bytes: &[u8]) -> Result<usize, Self::Error> {
        self.check_returned();
        self.events.push(Event::Write(lba));
        if lba < 2 {
            // The workspace is already back with the device. Independently
            // inspect the real staged root and index before admitting the
            // inactive slot, without reusing the planner's claims.
            let geometry = self.geometry();
            let candidate = Checkpoint::decode(geometry, bytes).unwrap();
            let current = crate::recover(&mut self.inner, &mut [0; WIDTH])
                .unwrap()
                .checkpoint;
            let workspace = self.workspace.as_mut().unwrap();
            inventory::scan(
                &mut self.inner,
                candidate,
                Some(current),
                inventory::Scratch {
                    nodes: &mut workspace.nodes,
                    jobs: &mut workspace.jobs,
                    claims: &mut workspace.current,
                    root: &mut [0; WIDTH],
                    leaf: &mut [0; WIDTH],
                    inode: &mut [0; WIDTH],
                },
                8,
            )
            .unwrap();
            self.scans += 1;
        }
        if let Some((event, short)) = self.fault
            && self.events.len() == event
        {
            return if short {
                Ok(bytes.len() - 1)
            } else {
                Err("workspace device write refused")
            };
        }
        self.inner.write_block(lba, bytes)
    }

    fn flush(&mut self) -> Result<(), Self::Error> {
        self.check_returned();
        self.events.push(Event::Flush);
        if self
            .fault
            .is_some_and(|(event, _)| self.events.len() == event)
        {
            return Err("workspace device flush refused");
        }
        self.inner.flush()
    }
}

impl file_write::PlannerWorkspace for LoanDisk {
    fn with_planner<R>(
        &mut self,
        run: impl FnOnce(file_write::PlannerRead<'_, Self>, file_write::PlannerScratch<'_>) -> R,
    ) -> Option<R> {
        self.check_returned();
        if self.unavailable {
            return None;
        }
        let mut workspace = self.workspace.take().unwrap();
        let addresses = workspace.addresses();
        self.loan_active = true;
        self.loans += 1;
        let result = run(file_write::PlannerRead::new(self), workspace.scratch());
        // Begun and restored preflight share the same owned allocation.
        // Destroy the preflight claims to demonstrate that the prepared
        // reservation is already owned independently before any write.
        *workspace = Workspace::new();
        assert_eq!(workspace.addresses(), addresses);
        self.workspace = Some(workspace);
        self.loan_active = false;
        self.restored += 1;
        Some(result)
    }
}

fn write_loaned(
    owner: &mut WritableMount<'_, LoanDisk, 3, 2>,
    process: NonZeroU64,
    descriptor: usize,
    bytes: &[u8],
    pins: &[Extent],
) -> Result<usize, Error<&'static str>> {
    owner.write_streaming_range_path_with_workspace(
        process,
        descriptor,
        bytes,
        multipage_lookup(&mut Lookup::new()),
        file_write::StreamSectors {
            root: &mut [0; WIDTH],
            leaf: &mut [0; WIDTH],
            index: &mut [0; WIDTH],
            inode: &mut [0; WIDTH],
            new_index: &mut [0; WIDTH],
            transfer: &mut [0; WIDTH],
            stage: &mut [0; 2 * WIDTH],
        },
        WriteOptions {
            pinned: pins,
            inventory_budget: 8,
            transfer: NonZeroU32::MIN,
        },
    )
}

#[derive(Debug, PartialEq, Eq)]
struct Observed {
    outcomes: Vec<Result<usize, Error<&'static str>>>,
    checkpoint: Checkpoint,
    cursor: u64,
    peer: u64,
    recovery: bool,
}

fn run_writes(disk: &mut LoanDisk, loaned: bool, second: bool) -> Observed {
    let mut owner = mount(disk);
    owner.register(id(1), OWNER).unwrap();
    owner.register(id(2), OWNER).unwrap();
    let writer = owner
        .open_path(
            id(1),
            NESTED_PATH,
            Access::ReadWrite,
            multipage_lookup(&mut Lookup::new()),
        )
        .unwrap();
    let peer = owner
        .open_path(
            id(2),
            NESTED_PATH,
            Access::ReadOnly,
            multipage_lookup(&mut Lookup::new()),
        )
        .unwrap();
    owner
        .seek(
            id(2),
            peer,
            Seek::Absolute(70),
            multipage_lookup(&mut Lookup::new()),
        )
        .unwrap();
    let write = if loaned {
        write_loaned
    } else {
        mounted_range_write
    };
    let mut outcomes = Vec::new();
    for (offset, bytes) in [(75, b"RANGE"), (510, b"AGAIN")] {
        owner
            .seek(
                id(1),
                writer,
                Seek::Absolute(offset),
                multipage_lookup(&mut Lookup::new()),
            )
            .unwrap();
        outcomes.push(write(&mut owner, id(1), writer, bytes, &[]));
        if !second || owner.requires_recovery() {
            break;
        }
    }
    let observed = Observed {
        outcomes,
        checkpoint: owner.checkpoint(),
        cursor: owner.handle(id(1), writer).unwrap().2.cursor,
        peer: owner.handle(id(2), peer).unwrap().2.cursor,
        recovery: owner.requires_recovery(),
    };
    owner.close(id(1), writer).unwrap();
    owner.close(id(2), peer).unwrap();
    owner.remove(id(1)).unwrap();
    owner.remove(id(2)).unwrap();
    owner.finish_release().unwrap();
    observed
}

#[test]
fn planner_workspace_two_commits_match_explicit_scratch_and_reuse_the_exact_storage() {
    let mut explicit = LoanDisk::new();
    let mut loaned = LoanDisk::new();
    let before = loaned.workspace.as_ref().unwrap().addresses();
    let old = run_writes(&mut explicit, false, true);
    let new = run_writes(&mut loaned, true, true);
    assert_eq!(old, new);
    assert_eq!(new.outcomes, [Ok(5), Ok(5)]);
    assert_eq!(
        (new.checkpoint.generation, new.cursor, new.peer),
        (id(10), 515, 70)
    );
    assert!(!new.recovery);
    assert_eq!((loaned.loans, loaned.restored, loaned.scans), (2, 2, 2));
    assert_eq!(loaned.workspace.as_ref().unwrap().addresses(), before);
    assert_eq!(loaned.events, explicit.events);
    assert_eq!(
        &loaned.events[..7],
        &[
            Event::Write(19),
            Event::Write(20),
            Event::Write(21),
            Event::Write(22),
            Event::Flush,
            Event::Write(0),
            Event::Flush
        ]
    );
    assert_eq!(loaned.inner.sectors, explicit.inner.sectors);
    assert_eq!(loaned.inner.reads, explicit.inner.reads);
    let recovered = crate::recover(&mut loaned.inner, &mut [0; WIDTH]).unwrap();
    assert_eq!(recovered.checkpoint, new.checkpoint);
    assert_eq!(recovered.other.unwrap().generation, id(9));
}

#[test]
fn planner_workspace_exact_publication_failures_match_explicit_scratch() {
    for event in 1..=7 {
        for short in [false, true] {
            if short && matches!(event, 5 | 7) {
                continue;
            }
            let mut explicit = LoanDisk::new();
            let mut loaned = LoanDisk::new();
            let initial = crate::recover(&mut loaned.inner, &mut [0; WIDTH])
                .unwrap()
                .checkpoint;
            // Equalize the one independent recovery read before comparison.
            crate::recover(&mut explicit.inner, &mut [0; WIDTH]).unwrap();
            explicit.fault = Some((event, short));
            loaned.fault = explicit.fault;
            let addresses = loaned.workspace.as_ref().unwrap().addresses();
            let old = run_writes(&mut explicit, false, false);
            let new = run_writes(&mut loaned, true, false);
            assert_eq!(new, old, "event {event}, short {short}");
            assert!(new.outcomes[0].is_err() && new.recovery);
            assert_eq!((new.checkpoint, new.cursor, new.peer), (initial, 75, 70));
            assert_eq!((loaned.loans, loaned.restored), (1, 1));
            assert_eq!(loaned.workspace.as_ref().unwrap().addresses(), addresses);
            assert_eq!(loaned.events, explicit.events);
            assert_eq!(loaned.inner.sectors, explicit.inner.sectors);
            assert_eq!(loaned.inner.reads, explicit.inner.reads);
        }
    }
}

#[test]
fn planner_workspace_preflight_refusals_restore_before_return_and_no_loan_poison_is_terminal() {
    for failure in 0..3 {
        let mut disk = LoanDisk::new();
        let original = disk.inner.sectors;
        let mut owner = mount(&mut disk);
        let initial = owner.checkpoint();
        owner.register(id(1), OWNER).unwrap();
        owner.register(id(2), OWNER).unwrap();
        let descriptor = owner
            .open_path(
                id(1),
                NESTED_PATH,
                Access::ReadWrite,
                multipage_lookup(&mut Lookup::new()),
            )
            .unwrap();
        let peer = owner
            .open_path(
                id(2),
                NESTED_PATH,
                Access::ReadOnly,
                multipage_lookup(&mut Lookup::new()),
            )
            .unwrap();
        let before = owner.device.inner.reads;
        assert_eq!(
            write_loaned(&mut owner, id(2), peer, b"deny", &[]),
            Err(Error::Access)
        );
        assert_eq!(
            write_loaned(&mut owner, id(9), descriptor, b"deny", &[]),
            Err(Error::UnknownProcess)
        );
        assert_eq!((owner.device.loans, owner.device.inner.reads), (0, before));
        owner
            .seek(
                id(1),
                descriptor,
                Seek::Absolute(900),
                multipage_lookup(&mut Lookup::new()),
            )
            .unwrap();
        assert_eq!(write_loaned(&mut owner, id(1), descriptor, &[], &[]), Ok(0));
        assert_eq!(owner.device.loans, 1);
        assert_eq!(
            write_loaned(&mut owner, id(1), descriptor, b"out", &[]),
            Err(Error::Write(file_write::Error::RangeOutsideFile))
        );
        owner
            .seek(
                id(1),
                descriptor,
                Seek::Absolute(75),
                multipage_lookup(&mut Lookup::new()),
            )
            .unwrap();
        assert_eq!(
            write_loaned(
                &mut owner,
                id(1),
                descriptor,
                b"RANGE",
                &[extent(5, 6), extent(19, 40)]
            ),
            Err(Error::Write(file_write::Error::Full))
        );
        owner.device.check_returned();
        assert_eq!(owner.device.loans, 3);
        match failure {
            0 => {
                owner.device.unavailable = true;
                assert_eq!(
                    write_loaned(&mut owner, id(1), descriptor, b"RANGE", &[]),
                    Err(Error::RecoveryRequired)
                );
                assert_eq!(owner.device.loans, 3);
            }
            1 => {
                owner.device.fail_loan_read = true;
                assert!(matches!(
                    write_loaned(&mut owner, id(1), descriptor, b"RANGE", &[]),
                    Err(Error::Write(file_write::Error::Recovery(_)))
                ));
                assert_eq!(owner.device.loans, 4);
            }
            _ => {
                // A complete stale checkpoint is denied before another loan.
                let replacement = Checkpoint {
                    root_lba: 2,
                    root_checksum: root_checksum(&owner.device.inner.sectors[2]),
                    ..initial
                };
                replacement
                    .encode(owner.geometry, &mut owner.device.inner.sectors[1])
                    .unwrap();
                assert_eq!(
                    write_loaned(&mut owner, id(1), descriptor, b"RANGE", &[]),
                    Err(Error::Stale)
                );
                assert_eq!(owner.device.loans, 3);
            }
        }
        assert!(owner.requires_recovery());
        assert_eq!(owner.checkpoint(), initial);
        assert_eq!(owner.handle(id(1), descriptor).unwrap().2.cursor, 75);
        owner.device.check_returned();
        let before = owner.device.inner.reads;
        assert_eq!(
            write_loaned(&mut owner, id(1), descriptor, b"again", &[]),
            Err(Error::RecoveryRequired)
        );
        assert_eq!(owner.device.inner.reads, before);
        assert!(owner.device.events.is_empty());
        if failure != 2 {
            assert_eq!(owner.device.inner.sectors, original);
        } else {
            assert_eq!(&owner.device.inner.sectors[2..], &original[2..]);
        }
        owner.close(id(1), descriptor).unwrap();
        owner.close(id(2), peer).unwrap();
        owner.remove(id(1)).unwrap();
        owner.remove(id(2)).unwrap();
        assert!(owner.finish_release().unwrap().recovery_required);
    }
}

fn mount_explicit(
    disk: &mut LoanDisk,
    volume: [u8; 16],
    budget: u32,
) -> Result<WritableMount<'_, LoanDisk, 3, 2>, Error<&'static str>> {
    WritableMount::mount(
        disk,
        volume,
        &mut [0; WIDTH],
        inventory::Scratch {
            nodes: &mut [inventory::Node::default(); 8],
            jobs: &mut [inventory::DirectoryJob::default(); 2],
            claims: &mut [EMPTY; 24],
            root: &mut [0; WIDTH],
            leaf: &mut [0; WIDTH],
            inode: &mut [0; WIDTH],
        },
        budget,
    )
}

fn mount_loaned(
    disk: &mut LoanDisk,
    volume: [u8; 16],
    budget: u32,
) -> Result<WritableMount<'_, LoanDisk, 3, 2>, Error<&'static str>> {
    WritableMount::mount_with_workspace(
        disk,
        volume,
        MountSectors {
            root: &mut [0; WIDTH],
            inventory_root: &mut [0; WIDTH],
            inventory_leaf: &mut [0; WIDTH],
            inventory_inode: &mut [0; WIDTH],
        },
        budget,
    )
}

fn release_empty(mut owner: WritableMount<'_, LoanDisk, 3, 2>) -> ReleaseEvidence {
    assert_eq!(owner.ownership(), OwnershipSummary::default());
    assert!(!owner.requires_recovery());
    owner.finish_release().unwrap()
}

#[test]
fn pre_scanned_writable_admission_rejects_a_new_pair_before_opening_the_owner() {
    for loaned in [false, true] {
        for case in 0..=4 {
            let mut disk = LoanDisk::new();
            let addresses = disk.workspace.as_ref().unwrap().addresses();
            let state = crate::recover(&mut disk, &mut [0; WIDTH]).unwrap();
            let mut pair = Snapshot {
                slot: state.slot,
                current: state.checkpoint,
                previous: state.other.unwrap(),
            };
            let volume = match case {
                1 => {
                    disk.inner.sectors.swap(0, 1);
                    VOLUME
                }
                2 => {
                    pair.previous.root_checksum ^= 1;
                    VOLUME
                }
                3 => {
                    pair.current.root_checksum ^= 1;
                    VOLUME
                }
                4 => [0xab; 16],
                _ => VOLUME,
            };
            let original = disk.inner.sectors;
            let before = disk.inner.reads;
            let attempt = if loaned {
                WritableMount::<_, 3, 2>::mount_workspace_snapshot(
                    &mut disk,
                    volume,
                    pair,
                    MountSectors {
                        root: &mut [0; WIDTH],
                        inventory_root: &mut [0; WIDTH],
                        inventory_leaf: &mut [0; WIDTH],
                        inventory_inode: &mut [0; WIDTH],
                    },
                    8,
                )
            } else {
                WritableMount::<_, 3, 2>::mount_snapshot(
                    &mut disk,
                    volume,
                    pair,
                    &mut [0; WIDTH],
                    inventory::Scratch {
                        nodes: &mut [inventory::Node::default(); 8],
                        jobs: &mut [inventory::DirectoryJob::default(); 2],
                        claims: &mut [EMPTY; 24],
                        root: &mut [0; WIDTH],
                        leaf: &mut [0; WIDTH],
                        inode: &mut [0; WIDTH],
                    },
                    8,
                )
            }
            .map(release_empty);
            match case {
                0 => assert_eq!(attempt.unwrap().last_verified_checkpoint, pair.current),
                4 => assert_eq!(attempt, Err(Error::Mount(MountError::VolumeMismatch))),
                _ => assert_eq!(attempt, Err(Error::Mount(MountError::SnapshotChanged))),
            }
            if case != 0 {
                assert_eq!(disk.inner.reads - before, 4);
            }
            disk.check_returned();
            assert_eq!(disk.loans, usize::from(loaned));
            assert_eq!(disk.workspace.as_ref().unwrap().addresses(), addresses);
            assert!(disk.events.is_empty());
            assert_eq!(disk.inner.sectors, original);
        }
    }
}

#[test]
fn planner_workspace_mount_matches_explicit_admission_and_restores_on_errors() {
    // The exact old mount result and read count are the independent control
    // for ordinary validated media and failures at each admission phase.
    for case in 0..6 {
        let mut explicit = LoanDisk::new();
        let mut loaned = LoanDisk::new();
        let addresses = loaned.workspace.as_ref().unwrap().addresses();
        let (volume, budget) = match case {
            1 => ([0x12; 16], 8),
            2 => (VOLUME, 1),
            _ => (VOLUME, 8),
        };
        match case {
            3 => {
                explicit.inner.read_fault = Some((0, false));
                loaned.inner.read_fault = explicit.inner.read_fault;
            }
            4 => {
                explicit.inner.read_fault = Some((4, false));
                loaned.inner.read_fault = explicit.inner.read_fault;
            }
            5 => {
                explicit.inner.read_fault = Some((4, true));
                loaned.inner.read_fault = explicit.inner.read_fault;
            }
            _ => {}
        }
        let original = loaned.inner.sectors;
        let old = mount_explicit(&mut explicit, volume, budget).map(release_empty);
        let new = mount_loaned(&mut loaned, volume, budget).map(release_empty);
        assert_eq!(new, old, "admission case {case}");
        assert_eq!(new.is_ok(), case == 0);
        assert_eq!(loaned.inner.reads, explicit.inner.reads);
        assert_eq!((loaned.loans, loaned.restored), (1, 1));
        loaned.check_returned();
        assert_eq!(loaned.workspace.as_ref().unwrap().addresses(), addresses);
        assert_eq!(loaned.inner.sectors, original);
        assert!(loaned.events.is_empty());
        assert!(explicit.events.is_empty());
    }
}

#[test]
fn planner_workspace_mount_unavailable_or_geometry_mismatch_creates_no_owner() {
    let mut disk = LoanDisk::new();
    let original = disk.inner.sectors;
    let addresses = disk.workspace.as_ref().unwrap().addresses();
    let changed = Geometry::new(WIDTH as u32, 39).unwrap();

    disk.unavailable = true;
    assert!(matches!(
        mount_loaned(&mut disk, VOLUME, 8),
        Err(Error::RecoveryRequired)
    ));
    assert_eq!((disk.loans, disk.restored, disk.inner.reads), (0, 0, 0));
    disk.unavailable = false;
    disk.loan_geometry = Some(changed);
    assert!(matches!(
        mount_loaned(&mut disk, VOLUME, 8),
        Err(Error::Mount(MountError::SnapshotChanged))
    ));
    assert_eq!((disk.loans, disk.restored, disk.inner.reads), (1, 1, 0));
    disk.loan_geometry = None;
    disk.restored_geometry = Some((disk.restored + 1, changed));
    assert!(matches!(
        mount_loaned(&mut disk, VOLUME, 8),
        Err(Error::Mount(MountError::SnapshotChanged))
    ));
    assert_eq!((disk.loans, disk.restored), (2, 2));
    assert!(disk.inner.reads > 0);
    disk.check_returned();
    assert_eq!(disk.workspace.as_ref().unwrap().addresses(), addresses);
    assert!(disk.events.is_empty());
    assert_eq!(disk.inner.sectors, original);
}
