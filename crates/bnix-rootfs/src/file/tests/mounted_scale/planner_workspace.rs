use super::*;
use crate::commit::WritableBlockDevice;
use std::ops::Range;

struct ScaleWorkspace {
    nodes: Vec<inventory::Node>,
    jobs: [inventory::DirectoryJob; 1],
    current: Vec<Extent>,
    previous: Vec<Extent>,
}

impl ScaleWorkspace {
    fn new(claims: usize) -> Self {
        Self {
            nodes: vec![inventory::Node::default(); FILES],
            jobs: [inventory::DirectoryJob::default(); 1],
            current: vec![EMPTY; claims],
            previous: vec![EMPTY; claims],
        }
    }

    fn addresses(&self) -> [usize; 3] {
        [
            self.nodes.as_ptr() as usize,
            self.current.as_ptr() as usize,
            self.previous.as_ptr() as usize,
        ]
    }
}

struct ScaleDisk {
    raw: RawImage,
    workspace: Option<ScaleWorkspace>,
    loans: u32,
    scans: u32,
}

impl BlockDevice for ScaleDisk {
    type Error = io::Error;

    fn geometry(&self) -> Geometry {
        self.raw.geometry()
    }

    fn read_blocks(&mut self, range: Range<u64>, output: &mut [u8]) -> io::Result<usize> {
        self.raw.read_blocks(range, output)
    }
}

impl WritableBlockDevice for ScaleDisk {
    fn write_block(&mut self, lba: u64, input: &[u8]) -> io::Result<usize> {
        let workspace = self
            .workspace
            .as_mut()
            .expect("workspace restored before write");
        if lba < 2 {
            let candidate = Checkpoint::decode(self.raw.geometry(), input).unwrap();
            let peer = recover(&mut self.raw, &mut [0; WIDTH]).unwrap().checkpoint;
            let summary = inventory::scan(
                &mut self.raw,
                candidate,
                Some(peer),
                inventory::Scratch {
                    nodes: &mut workspace.nodes,
                    jobs: &mut workspace.jobs,
                    claims: &mut workspace.current,
                    root: &mut [0; WIDTH],
                    leaf: &mut [0; WIDTH],
                    inode: &mut [0; WIDTH],
                },
                PATCH_BUDGET,
            )
            .unwrap();
            assert_eq!(
                (summary.files, summary.file_bytes, summary.extent_count),
                (FILES, LENGTH as u64, 1023)
            );
            self.scans += 1;
        }
        self.raw.write_block(lba, input)
    }

    fn flush(&mut self) -> io::Result<()> {
        assert!(self.workspace.is_some());
        self.raw.flush()
    }
}

impl file_write::PlannerWorkspace for ScaleDisk {
    fn with_planner<R>(
        &mut self,
        run: impl FnOnce(file_write::PlannerRead<'_, Self>, file_write::PlannerScratch<'_>) -> R,
    ) -> Option<R> {
        let mut storage = self.workspace.take()?;
        let result = run(
            file_write::PlannerRead::new(self),
            file_write::PlannerScratch {
                nodes: &mut storage.nodes,
                jobs: &mut storage.jobs,
                current_claims: &mut storage.current,
                previous_claims: &mut storage.previous,
            },
        );
        storage.nodes.fill(inventory::Node::default());
        storage.jobs.fill(inventory::DirectoryJob::default());
        storage.current.fill(EMPTY);
        storage.previous.fill(EMPTY);
        self.workspace = Some(storage);
        self.loans += 1;
        Some(result)
    }
}

const PATCH_BUDGET: u32 = (LEAVES + INDEX_PAGES) as u32;
const PATCH_CLAIMS: usize = 1023;

#[test]
fn planner_workspace_regular_file_patch_at_32_mib_and_1015_entries_reopens() {
    run_patch(1024);
}

#[test]
fn planner_workspace_exact_reservation_covers_both_generations_and_candidate() {
    run_patch(PATCH_CLAIMS);
}

fn patch_lookup(lookup: &mut Lookup) -> LookupScratch<'_> {
    let mut path = lookup.writable();
    path.limits.index_blocks = limit(INDEX_PAGES as u32);
    path.limits.data_transfer = limit(1);
    path
}

#[test]
fn fixed_range_preflight_uses_a_read_only_reopen_and_the_real_split_placement() {
    use file_write::{Error, PreflightError, StreamRequest};
    let image = initial_image();
    let mut disk = reopen(&image, false);
    let prior = verify_inventory(&mut disk, 8, FILES, FILES).state;
    let mut lookup = Lookup::bounded(FILES);
    let mut scratch = Buffers::new();
    scratch.current.truncate(PATCH_CLAIMS);
    scratch.previous.truncate(PATCH_CLAIMS);
    let request = StreamRequest {
        volume: VOLUME,
        generation: id(8),
        credentials: OWNER,
        name: "report",
        inode: id(2),
        offset: OFFSET,
        length: PATCH.len() as u64,
    };
    // Both retained trees fit in 1021 slots. Splitting the payload
    // and relocating the first index page together require 1023.
    let path = patch_lookup(&mut lookup);
    let mut short = scratch.streaming();
    short.current_claims = &mut short.current_claims[..PATCH_CLAIMS - 1];
    assert!(matches!(
        file_write::preflight_range_path(
            &mut disk,
            request,
            path.path,
            path.limits,
            &PINS,
            short,
            PATCH_BUDGET,
        ),
        Err(PreflightError::Plan(Error::Inventory(
            inventory::Error::Budget
        )))
    ));
    let mut check = |request, budget| {
        let path = patch_lookup(&mut lookup);
        file_write::preflight_range_path(
            &mut disk,
            request,
            path.path,
            path.limits,
            &PINS,
            scratch.streaming(),
            budget,
        )
    };
    assert!(matches!(
        check(
            StreamRequest {
                credentials: MEMBER,
                ..request
            },
            PATCH_BUDGET
        ),
        Err(PreflightError::Lookup(volume_read::Error::Denied))
    ));
    for stale in [
        StreamRequest {
            generation: id(7),
            ..request
        },
        StreamRequest {
            inode: id(10),
            ..request
        },
    ] {
        assert!(matches!(
            check(stale, PATCH_BUDGET),
            Err(PreflightError::Plan(Error::Stale))
        ));
    }
    assert!(matches!(
        check(
            StreamRequest {
                offset: u64::MAX,
                ..request
            },
            PATCH_BUDGET
        ),
        Err(PreflightError::Plan(Error::OffsetOverflow))
    ));
    assert!(matches!(
        check(
            StreamRequest {
                offset: LENGTH as u64,
                ..request
            },
            PATCH_BUDGET
        ),
        Err(PreflightError::Plan(Error::RangeOutsideFile))
    ));
    assert!(matches!(
        check(request, PATCH_BUDGET - 1),
        Err(PreflightError::Plan(Error::Inventory(
            inventory::Error::Budget
        )))
    ));
    assert_eq!(
        check(
            StreamRequest {
                length: 0,
                ..request
            },
            PATCH_BUDGET
        )
        .unwrap(),
        None
    );
    assert_eq!(
        check(request, PATCH_BUDGET).unwrap(),
        Some(crate::replacement::Placement {
            data: Some(extent(FIRST_FREE, FIRST_FREE + 2)),
            inode_lba: FIRST_FREE + 2,
            index_lba: FIRST_FREE + 3,
            root_lba: FIRST_FREE + 4,
        })
    );
    assert!(disk.actions.is_empty());
    assert_eq!(verify_inventory(&mut disk, 8, FILES, FILES).state, prior);
}

#[test]
fn report_page_preview_requires_both_rights_and_stops_on_declined_sector() {
    use file_write::{PreflightError, PreviewError, Request};
    let mut lookup = Lookup::bounded(FILES);
    let mut scratch = Buffers::new();
    for (mode, accept) in [(0o200, true), (0o400, true), (0o600, false), (0o600, true)] {
        let request = Request {
            volume: VOLUME,
            generation: id(8),
            credentials: OWNER,
            name: "report",
            inode: id(2),
            offset: OFFSET,
            bytes: PATCH,
        };
        let image = report_mode_image(mode);
        let mut disk = reopen(&image, false);
        let path = patch_lookup(&mut lookup);
        let mut observed = Vec::new();
        let preview = file_write::preview_range_path(
            &mut file_write::PlannerRead::new(&mut disk),
            request,
            path.path,
            path.limits,
            &PINS,
            scratch.streaming(),
            PATCH_BUDGET,
            |lba, sector| {
                observed.push(lba);
                assert_eq!(sector.len(), WIDTH);
                for (index, &actual) in sector.iter().enumerate() {
                    let at = HALF - WIDTH + index + (observed.len() - 1) * WIDTH;
                    let expected = at
                        .checked_sub(OFFSET as usize)
                        .and_then(|index| PATCH.get(index))
                        .copied()
                        .unwrap_or_else(|| fixture_byte(at));
                    assert_eq!(actual, expected);
                }
                accept
            },
        );
        assert!(disk.actions.is_empty());
        if mode != 0o600 {
            assert!(matches!(
                preview,
                Err(PreviewError::Prepare(PreflightError::Lookup(
                    volume_read::Error::Denied
                )))
            ));
            assert!(observed.is_empty());
            assert!(!disk.requests.iter().any(|io| {
                OLD_DATA
                    .iter()
                    .any(|data| (data.start..data.end).contains(&io.start))
            }));
        } else {
            let first = OLD_DATA[0].end - 1;
            let second = OLD_DATA[1].start;
            let reads: Vec<_> = disk
                .requests
                .iter()
                .filter(|range| range.start == first || range.start == second)
                .cloned()
                .collect();
            if accept {
                assert_eq!(
                    preview.unwrap().unwrap().data,
                    Some(extent(FIRST_FREE, FIRST_FREE + 2))
                );
                assert_eq!(observed, [FIRST_FREE, FIRST_FREE + 1]);
                assert_eq!(reads, [first..first + 1, second..second + 1]);
            } else {
                assert!(matches!(preview, Err(PreviewError::Rejected)));
                assert_eq!(observed, [FIRST_FREE]);
                assert_eq!(reads.len(), 1);
                assert_eq!(reads[0], first..first + 1);
            }
            assert_eq!(scratch.stage[..WIDTH], [0; WIDTH]);
            assert_eq!(scratch.transfer, [0; WIDTH]);
        }
    }
}

fn run_patch(claims: usize) {
    let image = initial_image();
    let mut disk = ScaleDisk {
        raw: reopen(&image, true),
        workspace: Some(ScaleWorkspace::new(claims)),
        loans: 0,
        scans: 0,
    };
    let addresses = disk.workspace.as_ref().unwrap().addresses();
    let mut shadow = vec![0; BLOCKS as usize * WIDTH];
    read_media(&mut disk.raw, &mut shadow);
    let before = verify_inventory(&mut disk.raw, 8, FILES, FILES);
    assert_eq!((before.current.len(), before.previous.len()), (1021, 1021));
    let mut lookup = Lookup::bounded(FILES);
    let lookup_identity = (
        lookup.index.as_ptr(),
        lookup.index.len(),
        lookup.index.capacity(),
    );
    let published;
    {
        // Mount admission and fixed-range planning share the same bounded
        // owned arrays; only fixed sectors remain external to the provider.
        let mut owner = WritableMount::<_, 3, 2>::mount_with_workspace(
            &mut disk,
            VOLUME,
            crate::writable_mount::MountSectors {
                root: &mut [0; WIDTH],
                inventory_root: &mut [0; WIDTH],
                inventory_leaf: &mut [0; WIDTH],
                inventory_inode: &mut [0; WIDTH],
            },
            PATCH_BUDGET,
        )
        .unwrap();
        owner.register(id(1), OWNER).unwrap();
        owner.register(id(2), MEMBER).unwrap();
        let writer = owner
            .open(
                id(1),
                "report",
                Access::ReadWrite,
                patch_lookup(&mut lookup),
            )
            .unwrap();
        let peer = owner
            .open(id(2), "report", Access::ReadOnly, patch_lookup(&mut lookup))
            .unwrap();
        owner
            .seek(
                id(1),
                writer,
                FileSeek::Absolute(OFFSET),
                patch_lookup(&mut lookup),
            )
            .unwrap();
        owner
            .seek(
                id(2),
                peer,
                FileSeek::Absolute(OFFSET),
                patch_lookup(&mut lookup),
            )
            .unwrap();
        assert_eq!(
            owner
                .write_streaming_range_path_with_workspace(
                    id(1),
                    writer,
                    PATCH,
                    patch_lookup(&mut lookup),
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
                        pinned: &PINS,
                        inventory_budget: PATCH_BUDGET,
                        transfer: limit(1)
                    }
                )
                .unwrap(),
            PATCH.len()
        );
        assert_eq!(
            owner
                .seek(
                    id(1),
                    writer,
                    FileSeek::Current(0),
                    patch_lookup(&mut lookup)
                )
                .unwrap(),
            OFFSET + PATCH.len() as u64
        );
        assert_eq!(
            owner
                .seek(id(2), peer, FileSeek::Current(0), patch_lookup(&mut lookup))
                .unwrap(),
            OFFSET
        );
        owner.remove(id(1)).unwrap();
        owner.remove(id(2)).unwrap();
        let evidence = owner.finish_release().unwrap();
        assert!(!evidence.recovery_required);
        published = evidence.last_verified_checkpoint;
    }
    assert_eq!((disk.loans, disk.scans), (2, 1));
    assert_eq!(disk.workspace.as_ref().unwrap().addresses(), addresses);
    assert_eq!(
        verify_publication(
            &mut disk.raw,
            &mut shadow,
            before,
            &[
                FIRST_FREE,
                FIRST_FREE + 1,
                FIRST_FREE + 2,
                FIRST_FREE + 3,
                FIRST_FREE + 4
            ],
            FILES,
            FILES
        ),
        published
    );
    let mut banks = disk.workspace.take().unwrap();
    drop(disk);
    let mut disk = reopen(&image, false);
    let state = verify_inventory(&mut disk, 9, FILES, FILES);
    assert_eq!(state.state.current, published);
    assert_eq!(
        (state.current.len(), state.previous.len()),
        (PATCH_CLAIMS, 1021)
    );
    // Probe the exact boundary on a fresh read-only reopen. A short bank
    // must fail the complete prospective scan, independently of the summary
    // measured by the larger oracle above. This is not a failed write.
    let mut scan_with = |point, peer, claims: &mut [Extent]| {
        inventory::scan(
            &mut disk,
            point,
            Some(peer),
            inventory::Scratch {
                nodes: &mut banks.nodes,
                jobs: &mut banks.jobs,
                claims,
                root: &mut [0; WIDTH],
                leaf: &mut [0; WIDTH],
                inode: &mut [0; WIDTH],
            },
            PATCH_BUDGET,
        )
    };
    assert!(matches!(
        scan_with(
            state.state.current,
            state.state.previous,
            &mut banks.current[..PATCH_CLAIMS - 1]
        ),
        Err(inventory::Error::Budget)
    ));
    for (selected, other, bank, expected) in [
        (
            state.state.current,
            state.state.previous,
            &mut banks.current,
            &state.current,
        ),
        (
            state.state.previous,
            state.state.current,
            &mut banks.previous,
            &state.previous,
        ),
    ] {
        let summary = scan_with(selected, other, bank).unwrap();
        assert_eq!(&bank[..summary.extent_count], expected);
    }
    assert_eq!(banks.addresses(), addresses);
    assert_eq!(
        lookup_identity,
        (
            lookup.index.as_ptr(),
            lookup.index.len(),
            lookup.index.capacity()
        )
    );
    assert_eq!(
        (banks.current.len(), banks.previous.len()),
        (claims, claims)
    );
    let mut data = vec![0; LENGTH];
    for (position, extent) in OLD_DATA.into_iter().enumerate() {
        disk.read_blocks(
            extent.start..extent.end,
            &mut data[position * HALF..(position + 1) * HALF],
        )
        .unwrap();
    }
    verify_payload(&data, false);
    {
        let mut reader =
            crate::volume_read::Reader::open(&mut disk, VOLUME, &mut lookup.root).unwrap();
        let mut path = Lookup::bounded(FILES);
        let mut reopen_limits = limits();
        reopen_limits.index_blocks = limit(INDEX_PAGES as u32);
        let opened = reader
            .open_path("report", OWNER, path.path(), reopen_limits)
            .unwrap();
        assert_eq!(
            reader
                .read_open(
                    &opened,
                    0,
                    &mut data,
                    &mut [0; WIDTH],
                    &mut [0; WIDTH],
                    limit(32)
                )
                .unwrap(),
            LENGTH
        );
        verify_payload(&data, true);
        let mut eof = [0xa5];
        assert_eq!(
            reader
                .read_open(
                    &opened,
                    LENGTH as u64,
                    &mut eof,
                    &mut [0; WIDTH],
                    &mut [0; WIDTH],
                    limit(32)
                )
                .unwrap(),
            0
        );
        assert_eq!(eof, [0xa5]);
    }
    disk.file.seek(SeekFrom::Start(0)).unwrap();
    let mut observed = [0; 64 * 1024];
    for expected in shadow.chunks_exact(observed.len()) {
        disk.file.read_exact(&mut observed).unwrap();
        assert_eq!(&observed, expected);
    }
    assert_eq!(disk.file.read(&mut observed[..1]).unwrap(), 0);
}
