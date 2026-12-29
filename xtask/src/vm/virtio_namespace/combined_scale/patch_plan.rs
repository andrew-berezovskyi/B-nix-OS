//! Run the portable mounted planner against the actual independently encoded
//! GPT fixture. The host uses inline guard bitmaps and file sync, not a native
//! enrollment, device allocation or transport acknowledgement.

use super::*;
use bnix_rootfs::{
    Checkpoint,
    commit::WritableBlockDevice,
    file::Access,
    file_write::{self, PlannerWorkspace},
    mounted::ReadScratch,
    publication_guard::{Counts, FlushKind, Guard, Snapshot},
    writable_mount::{LookupScratch, MountSectors, WritableMount, WriteOptions},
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
    fn check(&mut self, media: &mut Media, pair: Snapshot) -> (usize, usize) {
        let limits = contract::resources(9);
        let mut scan = |point: Checkpoint, other, claims: &mut [Extent]| {
            let mut root = [0; WIDTH];
            let summary = inventory::scan(
                media,
                point,
                Some(other),
                inventory::Scratch {
                    nodes: &mut self.nodes,
                    jobs: &mut self.jobs,
                    claims,
                    root: &mut root,
                    leaf: &mut [0; WIDTH],
                    inode: &mut [0; WIDTH],
                },
                limits.scan,
            )
            .unwrap();
            (root, summary)
        };
        let (root, summary) = scan(pair.current, pair.previous, &mut self.current);
        let (peer_root, peer) = scan(pair.previous, pair.current, &mut self.previous);
        let active =
            contract::TreeView::from_scan(pair.current, &root, &summary, &self.current).unwrap();
        let retained =
            contract::TreeView::from_scan(pair.previous, &peer_root, &peer, &self.previous)
                .unwrap();
        contract::check_views(media.geometry(), pair.slot, &active, &retained, &limits).unwrap();
        (summary.extent_count, peer.extent_count)
    }
}

fn recovered(media: &mut Media) -> Snapshot {
    let state = recover(media, &mut [0; WIDTH]).unwrap();
    Snapshot {
        slot: state.slot,
        current: state.checkpoint,
        previous: state.other.unwrap(),
    }
}

struct Fixture<'a> {
    media: Media,
    expected: &'a mut [u8],
    banks: Option<Banks>,
    identity: [(usize, usize, usize); 4],
    loans: usize,
    guard: Guard<2048>,
}

impl BlockDevice for Fixture<'_> {
    type Error = io::Error;

    fn geometry(&self) -> Geometry {
        self.media.geometry()
    }

    fn read_blocks(&mut self, range: Range<u64>, bytes: &mut [u8]) -> io::Result<usize> {
        self.media.read_blocks(range, bytes)
    }
}

impl PlannerWorkspace for Fixture<'_> {
    fn with_planner<R>(
        &mut self,
        run: impl FnOnce(file_write::PlannerRead<'_, Self>, file_write::PlannerScratch<'_>) -> R,
    ) -> Option<R> {
        let mut banks = self.banks.take()?;
        assert_eq!(banks.identity(), self.identity);
        let result = run(
            file_write::PlannerRead::new(self),
            file_write::PlannerScratch {
                nodes: &mut banks.nodes,
                jobs: &mut banks.jobs,
                current_claims: &mut banks.current,
                previous_claims: &mut banks.previous,
            },
        );
        // The plan must survive the destruction of every scratch value.
        // Publication must not treat planner claims as verified scan results.
        banks.nodes.fill(inventory::Node::default());
        banks.jobs.fill(inventory::DirectoryJob::default());
        banks.current.fill(EMPTY);
        banks.previous.fill(EMPTY);
        assert!(self.banks.is_none());
        assert_eq!(banks.identity(), self.identity);
        self.banks = Some(banks);
        self.loans += 1;
        Some(result)
    }
}

impl WritableBlockDevice for Fixture<'_> {
    fn write_block(&mut self, lba: u64, bytes: &[u8]) -> io::Result<usize> {
        let bytes: &[u8; WIDTH] = bytes.try_into().unwrap();
        let banks = self.banks.as_mut().unwrap();
        assert_eq!(banks.identity(), self.identity);
        assert_eq!(self.loans, 2);
        let counts = self.guard.counts();
        let stages = [1105, 1106, 1107, 1108, 1109];
        if lba == 0 {
            assert_eq!((counts.writes, counts.flushes), (5, 1));
            assert_eq!(recovered(&mut self.media), self.guard.snapshot());
            wire::before_patch_commit(&mut self.media, lba, bytes).unwrap();
            let point = self.guard.checkpoint_candidate(lba, bytes).unwrap();
            let candidate = Snapshot {
                slot: 0,
                current: point,
                previous: self.guard.snapshot().current,
            };
            let counts = banks.check(&mut self.media, candidate);
            assert_eq!(counts, (1023, 1021));
            self.guard
                .begin_checkpoint(lba, bytes, &banks.current[..counts.0])
                .unwrap();
        } else {
            assert_eq!(counts.flushes, 0);
            assert_eq!(stages[counts.writes as usize], lba);
            self.guard.begin_stage(lba).unwrap();
        }
        assert_eq!(bytes, sector(self.expected, lba));
        self.media
            .file
            .seek(SeekFrom::Start((FIRST + lba) * WIDTH as u64))?;
        self.media.file.write_all(bytes)?;
        self.guard.ack_write(lba).unwrap();
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        assert_eq!(self.banks.as_ref().unwrap().identity(), self.identity);
        let barrier = self.guard.begin_flush().unwrap();
        assert_eq!(self.guard.snapshot().current.generation.get(), 8);
        self.media.file.sync_all()?;
        match barrier {
            FlushKind::Root => {
                assert_eq!(self.guard.counts().writes, 5);
                assert_eq!(recovered(&mut self.media), self.guard.snapshot());
                self.guard.ack_root_flush().unwrap();
            }
            FlushKind::Checkpoint => {
                assert_eq!(self.guard.counts().writes, 6);
                let observed = recovered(&mut self.media);
                self.guard.ack_final_flush(observed).unwrap();
            }
        }
        Ok(())
    }
}

struct Lookup {
    index: Vec<Option<inode_index::Entry>>,
    root: [u8; WIDTH],
    sector: [u8; WIDTH],
    inode: [u8; WIDTH],
    extents: [Extent; 8],
}

impl Lookup {
    fn scratch(&mut self) -> LookupScratch<'_> {
        LookupScratch {
            root: &mut self.root,
            path: PathScratch {
                extents: &mut self.extents,
                index: &mut self.index,
                sector: &mut self.sector,
                inode: &mut self.inode,
            },
            limits: contract::resources(9).path,
        }
    }
}

fn patch(device: &mut Fixture<'_>) -> Checkpoint {
    let mut lookup = Lookup {
        index: vec![None; contract::resources(9).lookup],
        root: [0; WIDTH],
        sector: [0; WIDTH],
        inode: [0; WIDTH],
        extents: [EMPTY; 8],
    };
    let index = allocation(&lookup.index);
    let limits = contract::resources(9);
    let mut owner = WritableMount::<_, 1, 1>::mount_with_workspace(
        device,
        guid(TAG, 3),
        MountSectors {
            root: &mut [0; WIDTH],
            inventory_root: &mut [0; WIDTH],
            inventory_leaf: &mut [0; WIDTH],
            inventory_inode: &mut [0; WIDTH],
        },
        limits.scan,
    )
    .unwrap();
    assert_eq!(owner.checkpoint().generation.get(), 8);
    owner.register(id(1), OWNER).unwrap();
    let fd = owner
        .open_path(id(1), "report", Access::ReadWrite, lookup.scratch())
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
                lookup.scratch(),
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
    assert_eq!(
        owner
            .write_streaming_range_path_with_workspace(
                id(1),
                fd,
                PATCH,
                lookup.scratch(),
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
                    pinned: &[],
                    inventory_budget: limits.scan,
                    transfer: limits.path.data_transfer,
                },
            )
            .unwrap(),
        PATCH.len()
    );
    owner.remove(id(1)).unwrap();
    let release = owner.finish_release().unwrap();
    assert!(!release.recovery_required);
    assert_eq!(allocation(&lookup.index), index);
    release.last_verified_checkpoint
}

#[test]
fn combined_scale_mounted_range_uses_exact_banks_and_publishes_the_wire_oracle() {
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
    // From here on only the planner writes the file. The oracle is memory-only.
    expected_patch(&mut image);
    let mut media = Media {
        file,
        first: FIRST,
        geometry: geometry(),
    };
    let old = recovered(&mut media);
    let limits = contract::resources(9);
    let mut banks = Banks {
        nodes: vec![inventory::Node::default(); limits.planner.nodes],
        jobs: vec![inventory::DirectoryJob::default(); limits.planner.jobs],
        current: vec![EMPTY; limits.planner.claims],
        previous: vec![EMPTY; limits.previous_claims],
    };
    let identity = banks.identity();
    let counts = banks.check(&mut media, old);
    assert_eq!(counts, (1021, 1021));
    wire::inspect(&mut media, 8).unwrap();
    let guard = Guard::new(
        geometry(),
        old,
        &banks.current[..counts.0],
        &banks.previous[..counts.1],
    )
    .unwrap();
    let mut disk = Fixture {
        media,
        expected: &mut image,
        banks: Some(banks),
        identity,
        loans: 0,
        guard,
    };
    let checkpoint = patch(&mut disk);
    assert_eq!(disk.loans, 2);
    assert_eq!(disk.banks.as_ref().unwrap().identity(), identity);
    assert_eq!(
        disk.guard.finish().unwrap(),
        Counts {
            writes: 6,
            flushes: 2,
            commits: 1
        }
    );
    let observed = recovered(&mut disk.media);
    assert_eq!(observed, disk.guard.snapshot());
    assert_eq!(observed.current, checkpoint);
    assert_eq!(
        disk.banks
            .as_mut()
            .unwrap()
            .check(&mut disk.media, observed),
        (1023, 1021)
    );
    drop(disk);
    let reopened = ExpectedTree {
        generation: 9,
        root: 1109,
        files: FILES,
        claims: 1023,
    };
    let retained = ExpectedTree {
        generation: 8,
        root: 3,
        files: FILES,
        claims: 1021,
    };
    let scratch = verify_pair(&path, reopened, retained);
    assert_eq!(logical_crc(&path, &scratch, true, false), PUBLISHED_CRC);
    assert_eq!(full_compare(&path, &image), PATCHED_SHA256);
    fs::remove_file(path).unwrap();
    fs::remove_dir(directory).unwrap();
}
