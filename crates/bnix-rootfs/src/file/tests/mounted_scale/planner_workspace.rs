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
    fn new() -> Self {
        // The independent inventory oracle measures 1021 initial and 1023
        // patched claims. Both fit this bounded power-of-two reservation.
        Self {
            nodes: vec![inventory::Node::default(); FILES],
            jobs: [inventory::DirectoryJob::default(); 1],
            current: vec![EMPTY; 1024],
            previous: vec![EMPTY; 1024],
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
                BUDGET,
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

#[test]
fn planner_workspace_regular_file_patch_at_32_mib_and_1015_entries_reopens() {
    let image = initial_image();
    let mut disk = ScaleDisk {
        raw: reopen(&image, true),
        workspace: Some(ScaleWorkspace::new()),
        loans: 0,
        scans: 0,
    };
    let addresses = disk.workspace.as_ref().unwrap().addresses();
    let mut shadow = vec![0; BLOCKS as usize * WIDTH];
    read_media(&mut disk.raw, &mut shadow);
    let before = verify_inventory(&mut disk.raw, 8, FILES, FILES);
    let mut lookup = Lookup::new();
    let published;
    {
        // Existing mount API still needs transient external admission scratch.
        // This test frees those arrays before the actual mounted write.
        let mut owner = WritableMount::<_, 3, 2>::mount(
            &mut disk,
            VOLUME,
            &mut [0; WIDTH],
            inventory::Scratch {
                nodes: &mut vec![inventory::Node::default(); FILES],
                jobs: &mut [inventory::DirectoryJob::default(); 1],
                claims: &mut vec![EMPTY; 1024],
                root: &mut [0; WIDTH],
                leaf: &mut [0; WIDTH],
                inode: &mut [0; WIDTH],
            },
            BUDGET,
        )
        .unwrap();
        owner.register(id(1), OWNER).unwrap();
        owner.register(id(2), MEMBER).unwrap();
        let writer = owner
            .open(id(1), "report", Access::ReadWrite, lookup.writable())
            .unwrap();
        let peer = owner
            .open(id(2), "report", Access::ReadOnly, lookup.writable())
            .unwrap();
        owner
            .seek(id(1), writer, FileSeek::Absolute(OFFSET), lookup.writable())
            .unwrap();
        owner
            .seek(id(2), peer, FileSeek::Absolute(OFFSET), lookup.writable())
            .unwrap();
        assert_eq!(
            owner
                .write_streaming_range_path_with_workspace(
                    id(1),
                    writer,
                    PATCH,
                    lookup.writable(),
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
                        inventory_budget: BUDGET,
                        transfer: limit(1)
                    }
                )
                .unwrap(),
            PATCH.len()
        );
        assert_eq!(
            owner
                .seek(id(1), writer, FileSeek::Current(0), lookup.writable())
                .unwrap(),
            OFFSET + PATCH.len() as u64
        );
        assert_eq!(
            owner
                .seek(id(2), peer, FileSeek::Current(0), lookup.writable())
                .unwrap(),
            OFFSET
        );
        owner.remove(id(1)).unwrap();
        owner.remove(id(2)).unwrap();
        let evidence = owner.finish_release().unwrap();
        assert!(!evidence.recovery_required);
        published = evidence.last_verified_checkpoint;
    }
    assert_eq!((disk.loans, disk.scans), (1, 1));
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
    drop(disk);
    let mut disk = reopen(&image, false);
    let state = verify_inventory(&mut disk, 9, FILES, FILES);
    assert_eq!(state.state.current, published);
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
        let mut path = Lookup::new();
        let opened = reader
            .open_path("report", OWNER, path.path(), limits())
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
