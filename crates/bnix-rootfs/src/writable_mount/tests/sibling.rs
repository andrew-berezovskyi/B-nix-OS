use super::*;
use namespace_edit::nested::sibling;

fn siblings() -> Disk {
    with_archive(nested_write_disk())
}

fn with_archive<const N: usize>(mut disk: Disk<N>) -> Disk<N> {
    let geometry = disk.geometry();
    let decoded = disk.sectors[5];
    let records = inode_index::Index::parse(geometry, 5, &decoded).unwrap();
    inode_index::encode_entries(
        geometry,
        5,
        records
            .entries()
            .chain(core::iter::once(inode_index::Entry {
                inode: id(6),
                metadata_lba: 15,
            })),
        &mut disk.sectors[5],
    )
    .unwrap();
    directory::encode(
        id(2),
        &[
            Entry {
                inode: id(6),
                kind: Kind::Directory,
                name: "archive",
            },
            Entry {
                inode: id(3),
                kind: Kind::Directory,
                name: "notes",
            },
        ],
        &mut disk.sectors[7],
    )
    .unwrap();
    volume::child::encode(
        geometry,
        15,
        volume::child::Metadata {
            parent: id(2),
            directory: RootDirectory {
                inode: id(6),
                uid: OWNER.uid,
                gid: OWNER.gid,
                mode: 0o700,
            },
        },
        &[],
        &mut disk.sectors[15],
    )
    .unwrap();
    disk
}

struct Buffers {
    sectors: [[u8; WIDTH]; 6],
    claims: [Extent; 24],
    previous: [Extent; 24],
    nodes: [inventory::Node; 8],
    jobs: [inventory::DirectoryJob; 4],
}

impl Buffers {
    fn new() -> Self {
        Self {
            sectors: [[0; WIDTH]; 6],
            claims: [EMPTY; 24],
            previous: [EMPTY; 24],
            nodes: [inventory::Node::default(); 8],
            jobs: [inventory::DirectoryJob::default(); 4],
        }
    }
    fn scratch(&mut self, claims: usize) -> namespace_edit::Scratch<'_> {
        let [root, leaf, index, new_leaf, new_index, transfer] = &mut self.sectors;
        namespace_edit::Scratch {
            nodes: &mut self.nodes,
            jobs: &mut self.jobs,
            current_claims: &mut self.claims[..claims],
            previous_claims: &mut self.previous,
            root,
            leaf,
            index,
            new_leaf,
            new_index,
            transfer,
        }
    }
}

#[test]
fn sibling_plan_encodes_both_parents_and_retains_the_file_without_staging() {
    let mut disk = siblings();
    let original = disk.sectors;
    let mut owner = mount(&mut disk);
    let mut root = [0; WIDTH];
    let mut reader = owner.reader(&mut root).unwrap();
    let mut grant = |path| {
        let mut lookup = Lookup::new();
        let scratch = nested_lookup(&mut lookup);
        reader
            .open_parent_for_edit(path, OWNER, scratch.path, scratch.limits)
            .unwrap()
    };
    let source = grant("docs/notes");
    let destination = grant("docs/archive");
    let checkpoint = owner.checkpoint();
    let request = || sibling::Request {
        checkpoint,
        credentials: OWNER,
        source: &source,
        destination: &destination,
        inode: id(4),
        old_name: "report",
        new_name: "stored",
    };
    let mut buffers = Buffers::new();
    let mut extra = [0; WIDTH];
    assert_eq!(
        sibling::prepare(
            owner.device,
            request(),
            &[extent(16, 40)],
            buffers.scratch(24),
            [&mut extra, &mut []],
            8
        )
        .err(),
        Some(namespace_edit::Error::Full)
    );
    assert_eq!(
        sibling::prepare(
            owner.device,
            request(),
            &[],
            buffers.scratch(24),
            [&mut extra, &mut []],
            3
        )
        .err(),
        Some(namespace_edit::Error::Inventory(inventory::Error::Budget))
    );
    assert_eq!(
        sibling::prepare(
            owner.device,
            request(),
            &[],
            buffers.scratch(24),
            [&mut extra[..WIDTH - 1], &mut []],
            8
        )
        .err(),
        Some(namespace_edit::Error::Scratch)
    );
    let mut stale = request();
    stale.inode = id(5);
    assert_eq!(
        sibling::prepare(
            owner.device,
            stale,
            &[],
            buffers.scratch(24),
            [&mut extra, &mut []],
            8
        )
        .err(),
        Some(namespace_edit::Error::Stale)
    );
    let planned = sibling::prepare(
        owner.device,
        request(),
        &[],
        buffers.scratch(24),
        [&mut extra, &mut []],
        8,
    )
    .unwrap();
    assert_eq!(planned.checkpoint.generation, id(8));
    assert_eq!(planned.previous.generation, id(7));
    assert_eq!(planned.slot, 1);
    assert_eq!(planned.geometry, owner.device.geometry());
    assert_eq!(planned.transfer.len(), WIDTH);
    assert!(planned.source_leaf.is_none());
    assert_eq!(planned.root_lba, 20);
    let [
        destination_leaf,
        source_parent,
        destination_parent,
        new_index,
    ] = planned.following;
    let replacement = volume::Root::parse(planned.geometry, 20, planned.root).unwrap();
    assert!(replacement.index_extents().eq([extent(19, 20)]));
    let records = inode_index::Index::parse(planned.geometry, 19, new_index).unwrap();
    assert_eq!(records.lookup(id(3)), Some(17));
    assert_eq!(records.lookup(id(6)), Some(18));
    assert_eq!(records.lookup(id(4)), Some(10));
    let source_descriptor =
        volume::child::Child::parse(planned.geometry, 17, source_parent).unwrap();
    assert_eq!(source_descriptor.metadata, source.metadata());
    assert_eq!(source_descriptor.leaf_extents().len(), 0);
    let destination_descriptor =
        volume::child::Child::parse(planned.geometry, 18, destination_parent).unwrap();
    assert_eq!(destination_descriptor.metadata, destination.metadata());
    assert!(destination_descriptor.leaf_extents().eq([extent(16, 17)]));
    let target = directory::Directory::parse(destination_leaf).unwrap();
    assert_eq!(target.owner(), id(6));
    assert_eq!(target.lookup("stored").unwrap().inode, id(4));
    assert_eq!((owner.device.writes, owner.device.flushes), (0, 0));
    assert_eq!(owner.device.sectors, original);
}

const SOURCE: &str = "docs/notes";
const DEST: &str = "docs/archive";
const MOVED: &str = "docs/archive/stored";

fn request(descriptor: usize) -> NestedMove<'static> {
    NestedMove {
        descriptor,
        source_parent: SOURCE,
        destination_parent: DEST,
        name: "stored",
    }
}

fn ready<D: WritableBlockDevice>(disk: &mut D) -> (WritableMount<'_, D, 3, 2>, usize)
where
    D::Error: core::fmt::Debug,
{
    let mut owner = mount(disk);
    owner.register(id(1), OWNER).unwrap();
    let descriptor = owner
        .open_path(
            id(1),
            NESTED_PATH,
            Access::ReadOnly,
            nested_lookup(&mut Lookup::new()),
        )
        .unwrap();
    (owner, descriptor)
}

fn relocate<D: WritableBlockDevice>(
    owner: &mut WritableMount<'_, D, 3, 2>,
    request: NestedMove<'_>,
    pins: &[Extent],
    claims: usize,
    budget: u32,
) -> Result<namespace_edit::Outcome, Error<D::Error>> {
    owner.move_file_between(
        id(1),
        request,
        pins,
        nested_lookup(&mut Lookup::new()),
        Buffers::new().scratch(claims),
        budget,
    )
}

#[test]
fn sibling_move_rebinds_descriptors_only_after_one_commit_and_reopens_both_directions() {
    let mut disk = siblings();
    let original = disk.sectors;
    let (mut owner, fd) = ready(&mut disk);
    owner.register(id(2), OWNER).unwrap();
    let peer = owner
        .open_path(
            id(2),
            NESTED_PATH,
            Access::ReadWrite,
            nested_lookup(&mut Lookup::new()),
        )
        .unwrap();
    for (process, descriptor, offset) in [(id(1), fd, 12), (id(2), peer, 98)] {
        owner
            .seek(
                process,
                descriptor,
                Seek::Absolute(offset),
                nested_lookup(&mut Lookup::new()),
            )
            .unwrap();
    }
    let prior = owner.checkpoint();
    // One old and one new leaf in total; claims and walk budget stay exact.
    let result = relocate(&mut owner, request(fd), &[extent(16, 17)], 13, 4).unwrap();
    let namespace_edit::Outcome::Committed(commit) = result else {
        panic!("expected publication")
    };
    assert_eq!(
        (
            commit.slot,
            commit.checkpoint.generation,
            commit.checkpoint.root_lba
        ),
        (0, id(9), 21)
    );
    assert_eq!(owner.checkpoint(), commit.checkpoint);
    assert_eq!((owner.device.writes, owner.device.flushes), (6, 2));
    assert_eq!(&owner.device.sectors[1..17], &original[1..17]);
    for (process, descriptor, access, cursor) in [
        (id(1), fd, Access::ReadOnly, 12),
        (id(2), peer, Access::ReadWrite, 98),
    ] {
        let bound = owner.handle(process, descriptor).unwrap().2;
        assert_eq!(
            (bound.name(), bound.inode, bound.access, bound.cursor),
            (MOVED, id(4), access, cursor)
        );
        let mut data = [0; 1];
        assert_eq!(
            read_nested(&mut owner, process, descriptor, &mut data),
            Ok(1)
        );
        assert_eq!(data[0], (cursor as u8).wrapping_mul(17).wrapping_add(0x42));
    }
    let pair = crate::recover(&mut disk, &mut [0; WIDTH]).unwrap();
    assert_eq!(pair.other, Ok(prior));
    assert_eq!(pair.checkpoint, commit.checkpoint);
    let mut reopened = mount(&mut disk);
    reopened.register(id(1), OWNER).unwrap();
    assert_eq!(
        reopened.open_path(
            id(1),
            NESTED_PATH,
            Access::ReadOnly,
            nested_lookup(&mut Lookup::new())
        ),
        Err(Error::Lookup(volume_read::Error::Missing))
    );
    let fd = reopened
        .open_path(
            id(1),
            MOVED,
            Access::ReadOnly,
            nested_lookup(&mut Lookup::new()),
        )
        .unwrap();
    let mut output = [0; 601];
    assert_eq!(read_nested(&mut reopened, id(1), fd, &mut output), Ok(600));
    assert_eq!(&output[..WIDTH], &original[11]);
    assert_eq!(&output[WIDTH..600], &original[12][..600 - WIDTH]);
    let reverse = NestedMove {
        descriptor: fd,
        source_parent: DEST,
        destination_parent: SOURCE,
        name: "report",
    };
    relocate(&mut reopened, reverse, &[], 13, 4).unwrap();
    let pair = crate::recover(&mut disk, &mut [0; WIDTH]).unwrap();
    assert_eq!(pair.other, Ok(commit.checkpoint));
    assert_eq!(pair.checkpoint.generation, id(10));
    let (owner, fd) = ready(&mut disk);
    assert_eq!(owner.handle(id(1), fd).unwrap().2.inode, id(4));
}

#[test]
fn sibling_move_checks_scope_and_each_parent_before_staging() {
    for (source, destination) in [(0o500, 0o700), (0o700, 0o500), (0o700, 0o200)] {
        let mut disk = siblings();
        let geometry = disk.geometry();
        for (lba, inode, leaf, mode) in [
            (8, 3, Some(extent(9, 10)), source),
            (15, 6, None, destination),
        ] {
            volume::child::encode(
                geometry,
                lba,
                volume::child::Metadata {
                    parent: id(2),
                    directory: RootDirectory {
                        inode: id(inode),
                        uid: OWNER.uid,
                        gid: OWNER.gid,
                        mode,
                    },
                },
                leaf.as_slice(),
                &mut disk.sectors[lba as usize],
            )
            .unwrap();
        }
        let original = disk.sectors;
        let (mut owner, fd) = ready(&mut disk);
        let before = owner.device.reads;
        for invalid in [
            NestedMove {
                source_parent: DEST,
                ..request(fd)
            },
            NestedMove {
                destination_parent: SOURCE,
                ..request(fd)
            },
            NestedMove {
                destination_parent: "docs",
                ..request(fd)
            },
            NestedMove {
                destination_parent: "other/archive",
                ..request(fd)
            },
            NestedMove {
                name: "../outside",
                ..request(fd)
            },
            NestedMove {
                name: "file/leaf",
                ..request(fd)
            },
        ] {
            assert_eq!(
                relocate(&mut owner, invalid, &[], 24, 8),
                Err(Error::InvalidPath)
            );
        }
        assert_eq!(owner.device.reads, before);
        assert_eq!(
            relocate(&mut owner, request(fd), &[], 24, 8),
            Err(Error::Lookup(volume_read::Error::Denied))
        );
        assert!(!owner.requires_recovery());
        assert_eq!(owner.handle(id(1), fd).unwrap().2.name(), NESTED_PATH);
        assert_eq!((disk.writes, disk.flushes), (0, 0));
        assert_eq!(disk.sectors, original);
    }
}

#[test]
fn sibling_move_existing_entries_and_exact_growth_budget() {
    for (claims, budget, fits) in [
        (14, 4, false),
        (15, 4, false),
        (14, 5, false),
        (15, 5, true),
    ] {
        let mut disk = siblings();
        let mut owner = mount(&mut disk);
        owner.register(id(1), OWNER).unwrap();
        create_nested(&mut owner, id(1), SOURCE, "spare", 0o640, &[]).unwrap();
        let fd = owner
            .open_path(
                id(1),
                NESTED_PATH,
                Access::ReadOnly,
                nested_lookup(&mut Lookup::new()),
            )
            .unwrap();
        let prior = owner.checkpoint();
        let original = owner.device.sectors;
        let counts = (owner.device.writes, owner.device.flushes);
        let result = relocate(&mut owner, request(fd), &[], claims, budget);
        if !fits {
            assert_eq!(
                result,
                Err(Error::Namespace(namespace_edit::Error::Inventory(
                    inventory::Error::Budget
                )))
            );
            assert_eq!(owner.checkpoint(), prior);
            assert_eq!(owner.device.sectors, original);
            assert_eq!((owner.device.writes, owner.device.flushes), counts);
            continue;
        }
        result.unwrap();
        assert_eq!(
            (
                owner.device.writes - counts.0,
                owner.device.flushes - counts.1
            ),
            (7, 2)
        );
        let pair = crate::recover(&mut disk, &mut [0; WIDTH]).unwrap();
        assert_eq!(pair.other, Ok(prior));
        assert_eq!(pair.checkpoint.generation, id(10));
        let mut reopened = WritableMount::<_, 3, 2>::mount(
            &mut disk,
            VOLUME,
            &mut [0; WIDTH],
            inventory::Scratch {
                nodes: &mut [inventory::Node::default(); 6],
                jobs: &mut [inventory::DirectoryJob::default(); 3],
                claims: &mut [EMPTY; 15],
                root: &mut [0; WIDTH],
                leaf: &mut [0; WIDTH],
                inode: &mut [0; WIDTH],
            },
            5,
        )
        .unwrap();
        reopened.register(id(1), OWNER).unwrap();
        let spare = reopened
            .open_path(
                id(1),
                "docs/notes/spare",
                Access::ReadOnly,
                nested_lookup(&mut Lookup::new()),
            )
            .unwrap();
        let other = reopened
            .open_path(
                id(1),
                MOVED,
                Access::ReadOnly,
                nested_lookup(&mut Lookup::new()),
            )
            .unwrap();
        assert_eq!(
            relocate(
                &mut reopened,
                NestedMove {
                    name: "stored",
                    ..request(spare)
                },
                &[],
                24,
                8
            ),
            Err(Error::Namespace(namespace_edit::Error::Exists))
        );
        assert!(!reopened.requires_recovery());
        assert_eq!(reopened.handle(id(1), other).unwrap().2.inode, id(4));
        relocate(
            &mut reopened,
            NestedMove {
                name: "copy",
                ..request(spare)
            },
            &[],
            24,
            8,
        )
        .unwrap();
        let check = reopened.checkpoint();
        let mut owner = mount(&mut disk);
        owner.register(id(1), OWNER).unwrap();
        assert_eq!(owner.checkpoint(), check);
        for name in ["docs/archive/copy", MOVED] {
            owner
                .open_path(
                    id(1),
                    name,
                    Access::ReadOnly,
                    nested_lookup(&mut Lookup::new()),
                )
                .unwrap();
        }
    }
}

#[test]
fn sibling_move_stale_live_destination_blocks_all_staging() {
    let mut disk = siblings();
    let original = disk.sectors;
    let (mut owner, fd) = ready(&mut disk);
    let conflict = owner
        .open(id(1), "sibling", Access::ReadOnly, Lookup::new().scratch())
        .unwrap();
    let stale = owner.processes[0].as_mut().unwrap().handles[conflict]
        .as_mut()
        .unwrap();
    stale.name[..MOVED.len()].copy_from_slice(MOVED.as_bytes());
    stale.name_len = MOVED.len() as u8;
    assert_eq!(
        relocate(&mut owner, request(fd), &[], 24, 8),
        Err(Error::Namespace(namespace_edit::Error::Stale))
    );
    assert!(owner.requires_recovery());
    assert_eq!(owner.handle(id(1), fd).unwrap().2.name(), NESTED_PATH);
    assert_eq!(disk.sectors, original);
    assert_eq!((disk.writes, disk.flushes), (0, 0));
}

#[test]
fn sibling_move_short_leaf_requires_recovery_without_path_changes() {
    let mut disk = ShortDisk(siblings());
    let old = disk.0.sectors;
    let (mut owner, fd) = ready(&mut disk);
    let before = owner.checkpoint();
    assert_eq!(
        relocate(&mut owner, request(fd), &[], 24, 8),
        Err(Error::Namespace(
            namespace_edit::Error::UncertainShortWrite {
                lba: 16,
                actual: WIDTH - 1
            }
        ))
    );
    assert!(owner.requires_recovery());
    assert_eq!(owner.checkpoint(), before);
    assert_eq!(owner.handle(id(1), fd).unwrap().2.name(), NESTED_PATH);
    let reads = owner.device.0.reads;
    assert_eq!(
        relocate(&mut owner, request(fd), &[], 24, 8),
        Err(Error::RecoveryRequired)
    );
    assert_eq!(disk.0.reads, reads);
    assert_eq!((disk.0.writes, disk.0.flushes), (1, 0));
    assert_eq!(&disk.0.sectors[..16], &old[..16]);
    assert_eq!(
        crate::recover(&mut disk, &mut [0; WIDTH])
            .unwrap()
            .checkpoint,
        before
    );
}

#[test]
fn sibling_move_durable_restart_keeps_each_complete_tree_at_both_barriers() {
    struct Barriers {
        disk: RestartDisk,
        fail_at: usize,
        ack_lost: bool,
    }
    impl BlockDevice for Barriers {
        type Error = &'static str;
        fn geometry(&self) -> Geometry {
            self.disk.geometry()
        }
        fn read_blocks(
            &mut self,
            lbas: Range<u64>,
            bytes: &mut [u8],
        ) -> Result<usize, Self::Error> {
            self.disk.read_blocks(lbas, bytes)
        }
    }
    impl WritableBlockDevice for Barriers {
        fn write_block(&mut self, lba: u64, bytes: &[u8]) -> Result<usize, Self::Error> {
            self.disk.write_block(lba, bytes)
        }
        fn flush(&mut self) -> Result<(), Self::Error> {
            let fail = self.disk.active.flushes + 1 == self.fail_at;
            if fail && !self.ack_lost {
                self.disk.active.fail_flush = true;
            }
            self.disk.flush()?;
            if fail {
                Err("acknowledgement lost")
            } else {
                Ok(())
            }
        }
    }
    for (split, fail_at, ack_lost) in [
        (false, 1, false),
        (false, 2, false),
        (false, 2, true),
        (true, 1, false),
        (true, 2, false),
        (true, 2, true),
    ] {
        let active = if split {
            split_siblings(false)
        } else {
            siblings()
        };
        let original = active.sectors;
        let mut device = Barriers {
            disk: RestartDisk {
                stable: original,
                active,
            },
            fail_at,
            ack_lost,
        };
        let mut owner = mount(&mut device);
        owner.register(id(1), OWNER).unwrap();
        let fd = owner
            .open_path(
                id(1),
                NESTED_PATH,
                Access::ReadOnly,
                multipage_lookup(&mut Lookup::new()),
            )
            .unwrap();
        let before = owner.checkpoint();
        let outcome = move_across_pages(&mut owner, request(fd), &[], 24, 8);
        let phase = if fail_at == 1 {
            crate::commit::Phase::RootFlush
        } else {
            crate::commit::Phase::CheckpointFlush
        };
        let Err(Error::Namespace(namespace_edit::Error::Publish(crate::commit::Error::Device {
            phase: actual,
            ..
        }))) = outcome
        else {
            panic!("expected a failed publication barrier, got {outcome:?}");
        };
        assert_eq!(actual, phase);
        assert!(owner.requires_recovery());
        assert_eq!(owner.checkpoint(), before);
        assert_eq!(owner.handle(id(1), fd).unwrap().2.name(), NESTED_PATH);
        let active = &mut device.disk.active;
        assert_eq!(
            (active.writes, active.flushes),
            (4 + usize::from(split) + fail_at, fail_at)
        );
        let stop = if split { 19 } else { 16 };
        assert_eq!(&active.sectors[1..stop], &original[1..stop]);
        device.disk.restart();
        let pair = crate::recover(&mut device.disk, &mut [0; WIDTH]).unwrap();
        let (present, absent) = if ack_lost {
            assert_eq!(pair.other, Ok(before));
            assert_eq!(pair.checkpoint.generation, id(9));
            (MOVED, NESTED_PATH)
        } else {
            assert_eq!(pair.checkpoint, before);
            assert_eq!(pair.other.unwrap().generation, id(7));
            (NESTED_PATH, MOVED)
        };
        let mut owner = mount(&mut device.disk);
        owner.register(id(1), OWNER).unwrap();
        let fd = owner
            .open_path(
                id(1),
                present,
                Access::ReadOnly,
                multipage_lookup(&mut Lookup::new()),
            )
            .unwrap();
        assert_eq!(owner.handle(id(1), fd).unwrap().2.inode, id(4));
        assert_eq!(
            owner.open_path(
                id(1),
                absent,
                Access::ReadOnly,
                multipage_lookup(&mut Lookup::new())
            ),
            Err(Error::Lookup(volume_read::Error::Missing))
        );
    }
}

#[test]
fn sibling_move_full_leaf_refuses_before_staging() {
    let mut disk = siblings();
    let geometry = disk.geometry();
    let saved = disk.sectors[5];
    let records = inode_index::Index::parse(geometry, 5, &saved).unwrap();
    let names = [[b'a'; 230], [b'z'; 230]];
    for (key, location) in [(7, 17), (8, 18)] {
        inode::encode(
            geometry,
            location,
            inode::Metadata {
                inode: id(key),
                len_bytes: 0,
                uid: OWNER.uid,
                gid: OWNER.gid,
                mode: 0o600,
            },
            &[],
            &mut disk.sectors[location as usize],
        )
        .unwrap();
    }
    inode_index::encode_entries(
        geometry,
        5,
        records.entries().chain([
            inode_index::Entry {
                inode: id(7),
                metadata_lba: 17,
            },
            inode_index::Entry {
                inode: id(8),
                metadata_lba: 18,
            },
        ]),
        &mut disk.sectors[5],
    )
    .unwrap();
    let descriptor = disk.sectors[15];
    let meta = volume::child::Child::parse(geometry, 15, &descriptor)
        .unwrap()
        .metadata;
    volume::child::encode(geometry, 15, meta, &[extent(16, 17)], &mut disk.sectors[15]).unwrap();
    directory::encode(
        id(6),
        &[
            Entry {
                inode: id(7),
                kind: Kind::File,
                name: core::str::from_utf8(&names[0]).unwrap(),
            },
            Entry {
                inode: id(8),
                kind: Kind::File,
                name: core::str::from_utf8(&names[1]).unwrap(),
            },
        ],
        &mut disk.sectors[16],
    )
    .unwrap();
    let expected = namespace_edit::Error::Directory(directory::Error::Full);
    let before = disk.sectors;
    let (mut owner, fd) = ready(&mut disk);
    assert_eq!(
        relocate(&mut owner, request(fd), &[], 24, 8),
        Err(Error::Namespace(expected))
    );
    assert_eq!((owner.device.writes, owner.device.flushes), (0, 0));
    assert_eq!(owner.device.sectors, before);
    assert_eq!(owner.checkpoint().generation, id(8));
    assert_eq!(owner.handle(id(1), fd).unwrap().2.name(), NESTED_PATH);
}

#[test]
fn sibling_move_short_second_index_or_changed_peer_prevents_publication() {
    struct StageFault {
        disk: Disk,
        staged: usize,
        fault: Fault,
        peer_reads: usize,
    }
    #[derive(Clone, Copy)]
    enum Fault {
        ShortIndex,
        ChangePeer(usize),
    }
    impl BlockDevice for StageFault {
        type Error = &'static str;
        fn geometry(&self) -> Geometry {
            self.disk.geometry()
        }
        fn read_blocks(
            &mut self,
            range: Range<u64>,
            output: &mut [u8],
        ) -> Result<usize, Self::Error> {
            let actual = self.disk.read_blocks(range.clone(), output)?;
            if self.disk.writes == self.staged && range == (0..1) {
                // The first post-stage recovery belongs to Plan::verify_pair.
                // The second belongs to publish_from before its first write.
                self.peer_reads += 1;
            }
            if let Fault::ChangePeer(number) = self.fault
                && range == (0..1)
                && self.peer_reads == number
            {
                // Change only the peer to a different valid generation-7
                // record; the selected checkpoint remains byte-identical.
                Checkpoint {
                    volume: VOLUME,
                    generation: id(7),
                    root_lba: 3,
                    root_checksum: root_checksum(&self.disk.sectors[3]),
                }
                .encode(self.geometry(), output)
                .unwrap();
            }
            Ok(actual)
        }
    }
    impl WritableBlockDevice for StageFault {
        fn write_block(&mut self, lba: u64, bytes: &[u8]) -> Result<usize, Self::Error> {
            let actual = self.disk.write_block(lba, bytes)?;
            Ok(actual
                - usize::from(
                    matches!(self.fault, Fault::ShortIndex) && self.disk.writes == self.staged,
                ))
        }
        fn flush(&mut self) -> Result<(), Self::Error> {
            self.disk.flush()
        }
    }
    for (split, fault) in [
        (false, Fault::ChangePeer(1)),
        (true, Fault::ChangePeer(1)),
        (false, Fault::ChangePeer(2)),
        (true, Fault::ChangePeer(2)),
        (true, Fault::ShortIndex),
    ] {
        let mut disk = StageFault {
            disk: if split {
                split_siblings(false)
            } else {
                siblings()
            },
            staged: 4 + usize::from(split),
            fault,
            peer_reads: 0,
        };
        let before = disk.disk.sectors;
        let mut owner = mount(&mut disk);
        owner.register(id(1), OWNER).unwrap();
        let fd = owner
            .open_path(
                id(1),
                NESTED_PATH,
                Access::ReadOnly,
                multipage_lookup(&mut Lookup::new()),
            )
            .unwrap();
        let (observed, expected) = match fault {
            Fault::ShortIndex => (
                0,
                namespace_edit::Error::UncertainShortWrite {
                    lba: 23,
                    actual: WIDTH - 1,
                },
            ),
            Fault::ChangePeer(1) => (1, namespace_edit::Error::Stale),
            Fault::ChangePeer(count) => (
                count,
                namespace_edit::Error::Publish(crate::commit::Error::SnapshotChanged),
            ),
        };
        let prior = owner.checkpoint();
        assert_eq!(
            move_across_pages(&mut owner, request(fd), &[], 24, 8),
            Err(Error::Namespace(expected))
        );
        assert_eq!(owner.device.peer_reads, observed);
        assert_eq!(owner.checkpoint(), prior);
        assert!(owner.requires_recovery());
        assert_eq!(owner.handle(id(1), fd).unwrap().2.name(), NESTED_PATH);
        let before_retry = owner.device.disk.reads;
        assert_eq!(
            move_across_pages(&mut owner, request(fd), &[], 24, 8),
            Err(Error::RecoveryRequired)
        );
        assert_eq!(owner.device.disk.reads, before_retry);
        assert_eq!((disk.disk.writes, disk.disk.flushes), (disk.staged, 0));
        let first = if split { 19 } else { 16 };
        assert_eq!(disk.disk.sectors[..first], before[..first]);
        assert_eq!(
            disk.disk.sectors[first + disk.staged..],
            before[first + disk.staged..]
        );
    }
}

#[test]
fn sibling_move_live_peer_still_needs_search_permission_at_new_path() {
    let mut disk = siblings();
    volume::child::encode(
        disk.geometry(),
        8,
        volume::child::Metadata {
            parent: id(2),
            directory: RootDirectory {
                inode: id(3),
                uid: OWNER.uid,
                gid: OWNER.gid,
                mode: 0o710,
            },
        },
        &[extent(9, 10)],
        &mut disk.sectors[8],
    )
    .unwrap();
    let (mut owner, fd) = ready(&mut disk);
    owner.register(id(2), GROUP).unwrap();
    let peer = owner
        .open_path(
            id(2),
            NESTED_PATH,
            Access::ReadOnly,
            nested_lookup(&mut Lookup::new()),
        )
        .unwrap();
    relocate(&mut owner, request(fd), &[], 13, 4).unwrap();
    assert_eq!(owner.handle(id(2), peer).unwrap().2.name(), MOVED);
    let mut data = [0x99; 1];
    assert_eq!(
        read_nested(&mut owner, id(2), peer, &mut data),
        Err(Error::Lookup(volume_read::Error::Denied))
    );
    assert_eq!(data, [0x99]);
    assert_eq!(owner.handle(id(2), peer).unwrap().2.cursor, 0);
    assert!(!owner.requires_recovery());
    assert_eq!(read_nested(&mut owner, id(1), fd, &mut data), Ok(1));
}

#[test]
fn sibling_move_mirrored_roots_reserve_the_future_distinct_peer() {
    for claims in [12, 13] {
        let mut disk = siblings();
        disk.sectors[0] = disk.sectors[1];
        let original = disk.sectors;
        let (mut owner, fd) = ready(&mut disk);
        let before = owner.checkpoint();
        let result = relocate(&mut owner, request(fd), &[], claims, 4);
        if claims == 12 {
            assert_eq!(
                result,
                Err(Error::Namespace(namespace_edit::Error::Inventory(
                    inventory::Error::Budget
                )))
            );
            assert_eq!(owner.checkpoint(), before);
            assert_eq!((disk.writes, disk.flushes), (0, 0));
            assert_eq!(disk.sectors, original);
        } else {
            result.unwrap();
            let observed = crate::recover(&mut disk, &mut [0; WIDTH]).unwrap();
            assert_eq!(observed.other, Ok(before));
            assert_eq!(observed.checkpoint.generation, id(9));
            assert_ne!(observed.checkpoint.root_lba, before.root_lba);
            assert_eq!(mount(&mut disk).checkpoint(), observed.checkpoint);
        }
    }
}

fn split_siblings(adjacent: bool) -> Disk {
    let mut disk = siblings();
    let geometry = disk.geometry();
    let saved = disk.sectors[5];
    let records = inode_index::Index::parse(geometry, 5, &saved).unwrap();
    // The file and unrelated sibling are on a separate, retained page
    // between the two parent pages when the index is fragmented.
    let pages: &[Extent] = if adjacent {
        &[extent(17, 19)]
    } else {
        &[extent(5, 6), extent(18, 19), extent(17, 18)]
    };
    let left = pages[0].start;
    inode_index::encode_entries(
        geometry,
        left,
        records.entries().take(2),
        &mut disk.sectors[left as usize],
    )
    .unwrap();
    if !adjacent {
        inode_index::encode_entries(
            geometry,
            18,
            records.entries().skip(2).take(2),
            &mut disk.sectors[18],
        )
        .unwrap();
    }
    let right = if adjacent { 18 } else { 17 };
    inode_index::encode_entries(
        geometry,
        right,
        records.entries().skip(if adjacent { 2 } else { 4 }),
        &mut disk.sectors[right as usize],
    )
    .unwrap();
    publish_initial_index(&mut disk, pages);
    disk
}

fn publish_initial_index<const N: usize>(disk: &mut Disk<N>, pages: &[Extent]) {
    let geometry = disk.geometry();
    for (slot, lba) in [(0, 2), (1, 3)] {
        let root = volume::Root::parse(geometry, lba, &disk.sectors[lba as usize])
            .unwrap()
            .directory;
        volume::encode(
            geometry,
            lba,
            root,
            &[extent(4, 5)],
            pages,
            &mut disk.sectors[lba as usize],
        )
        .unwrap();
        Checkpoint {
            volume: VOLUME,
            generation: id(7 + slot as u64),
            root_lba: lba,
            root_checksum: root_checksum(&disk.sectors[lba as usize]),
        }
        .encode(geometry, &mut disk.sectors[slot])
        .unwrap();
    }
}

fn move_across_pages<D: WritableBlockDevice>(
    owner: &mut WritableMount<'_, D, 3, 2>,
    request: NestedMove<'_>,
    pinned: &[Extent],
    claims: usize,
    budget: u32,
) -> Result<namespace_edit::Outcome, Error<D::Error>> {
    owner.move_file_between(
        id(1),
        request,
        pinned,
        multipage_lookup(&mut Lookup::new()),
        Buffers::new().scratch(claims),
        budget,
    )
}

#[test]
fn sibling_move_distinct_index_pages_preserve_global_order_across_forward_and_reverse_moves() {
    for adjacent in [true, false] {
        let mut disk = split_siblings(adjacent);
        let original = disk.sectors;
        let claims = if adjacent { 14 } else { 15 };
        let budget = if adjacent { 5 } else { 6 };
        let mut owner = mount(&mut disk);
        owner.register(id(1), OWNER).unwrap();
        owner.register(id(2), OWNER).unwrap();
        let mut open = |process| {
            owner
                .open_path(
                    id(process),
                    NESTED_PATH,
                    Access::ReadOnly,
                    multipage_lookup(&mut Lookup::new()),
                )
                .unwrap()
        };
        let source = open(1);
        let peer = open(2);
        let original_pair = owner.checkpoint();
        owner
            .seek(
                id(2),
                peer,
                Seek::Absolute(503),
                multipage_lookup(&mut Lookup::new()),
            )
            .unwrap();
        move_across_pages(
            &mut owner,
            request(source),
            &[extent(16, 17)],
            claims,
            budget,
        )
        .unwrap();
        let committed = owner.checkpoint();
        assert_eq!((committed.generation, committed.root_lba), (id(9), 24));
        assert_eq!((owner.device.writes, owner.device.flushes), (7, 2));
        assert_eq!(&owner.device.sectors[1..19], &original[1..19]);
        for (process, descriptor, cursor) in [(1, source, 0), (2, peer, 503)] {
            let live = owner.handle(id(process), descriptor).unwrap().2;
            assert_eq!(
                (live.name(), live.inode, live.cursor),
                (MOVED, id(4), cursor)
            );
        }
        let snapshot = owner.device.sectors;
        let root = volume::Root::parse(owner.device.geometry(), 24, &snapshot[24]).unwrap();
        assert!(root.directory_extents().eq([extent(4, 5)]));
        let expected = [extent(22, 23), extent(18, 19), extent(23, 24)];
        assert!(
            root.index_extents().eq(expected
                .into_iter()
                .enumerate()
                .filter_map(|(i, r)| (!adjacent || i != 1).then_some(r)))
        );
        let pair = crate::recover(&mut disk, &mut [0; WIDTH]).unwrap();
        assert_eq!(pair.other, Ok(original_pair));
        assert_eq!(pair.checkpoint, committed);

        // The higher-key parent becomes the source. Its replacement is
        // physically first, but remains last in the logical index.
        let mut reopened = mount(&mut disk);
        reopened.register(id(1), OWNER).unwrap();
        assert_eq!(
            reopened.open_path(
                id(1),
                NESTED_PATH,
                Access::ReadOnly,
                multipage_lookup(&mut Lookup::new())
            ),
            Err(Error::Lookup(volume_read::Error::Missing))
        );
        let fd = reopened
            .open_path(
                id(1),
                MOVED,
                Access::ReadOnly,
                multipage_lookup(&mut Lookup::new()),
            )
            .unwrap();
        let back = NestedMove {
            descriptor: fd,
            source_parent: DEST,
            destination_parent: SOURCE,
            name: "report",
        };
        move_across_pages(&mut reopened, back, &[extent(16, 17)], claims, budget).unwrap();
        let newest = reopened.checkpoint();
        assert_eq!(newest.generation, id(10));
        assert_eq!(reopened.handle(id(1), fd).unwrap().2.name(), NESTED_PATH);
        let geometry = disk.geometry();
        let root = volume::Root::parse(
            geometry,
            newest.root_lba,
            &disk.sectors[newest.root_lba as usize],
        )
        .unwrap();
        let new_page = newest.root_lba - 1;
        let expected = [
            extent(new_page, new_page + 1),
            extent(18, 19),
            extent(new_page - 1, new_page),
        ];
        assert!(
            root.index_extents().eq(expected
                .into_iter()
                .enumerate()
                .filter_map(|(i, r)| (!adjacent || i != 1).then_some(r)))
        );
        assert_eq!(&disk.sectors[2..25], &snapshot[2..25]);
        let pair = crate::recover(&mut disk, &mut [0; WIDTH]).unwrap();
        assert_eq!(pair.other, Ok(committed));
        assert_eq!(pair.checkpoint, newest);
        let mut resumed = mount(&mut disk);
        resumed.register(id(1), OWNER).unwrap();
        let fd = resumed
            .open_path(
                id(1),
                NESTED_PATH,
                Access::ReadOnly,
                multipage_lookup(&mut Lookup::new()),
            )
            .unwrap();
        assert_eq!(resumed.handle(id(1), fd).unwrap().2.inode, id(4));
        let mut bytes = [0; 600];
        assert_eq!(
            resumed.read(
                id(1),
                fd,
                &mut bytes,
                multipage_lookup(&mut Lookup::new()),
                ReadScratch {
                    inode: &mut [0; WIDTH],
                    sector: &mut [0; WIDTH],
                    limit: NonZeroU32::MIN
                }
            ),
            Ok(600)
        );
        assert_eq!(&bytes[..WIDTH], &original[11]);
        assert_eq!(&bytes[WIDTH..], &original[12][..600 - WIDTH]);
        assert_eq!(
            resumed.open_path(
                id(1),
                MOVED,
                Access::ReadOnly,
                multipage_lookup(&mut Lookup::new())
            ),
            Err(Error::Lookup(volume_read::Error::Missing))
        );
    }
}

#[test]
fn sibling_move_split_rejects_index_growth_extra_allocation_and_scan_shortages_without_writes() {
    for (claims, budget, pins, expected) in [
        (
            13,
            5,
            &[][..],
            namespace_edit::Error::Inventory(inventory::Error::Budget),
        ),
        (
            14,
            4,
            &[],
            namespace_edit::Error::Inventory(inventory::Error::Budget),
        ),
        (14, 5, &[extent(24, 40)], namespace_edit::Error::Full),
    ] {
        let mut disk = split_siblings(true);
        let original = disk.sectors;
        let mut owner = mount(&mut disk);
        owner.register(id(1), OWNER).unwrap();
        let source = owner
            .open_path(
                id(1),
                NESTED_PATH,
                Access::ReadOnly,
                multipage_lookup(&mut Lookup::new()),
            )
            .unwrap();
        let prior = owner.checkpoint();
        assert_eq!(
            move_across_pages(&mut owner, request(source), pins, claims, budget),
            Err(Error::Namespace(expected))
        );
        assert_eq!(owner.checkpoint(), prior);
        assert_eq!(owner.handle(id(1), source).unwrap().2.name(), NESTED_PATH);
        assert_eq!(owner.device.sectors, original);
        assert_eq!((owner.device.writes, owner.device.flushes), (0, 0));
    }
}

#[test]
fn sibling_move_split_refuses_before_staging_when_the_encoded_root_overflows() {
    // All 28 run descriptors fit exactly. Replacing two pages in the first
    // run needs an additional descriptor before any device stage is legal.
    let mut original = Disk::<80> {
        sectors: [[0; WIDTH]; 80],
        reads: 0,
        writes: 0,
        flushes: 0,
        read_fault: None,
        fail_flush: false,
    };
    populate_nested_fixture(&mut original.sectors, VOLUME, 8);
    let mut disk = with_archive(original);
    let geometry = disk.geometry();
    let saved = disk.sectors[5];
    let records = inode_index::Index::parse(geometry, 5, &saved).unwrap();
    let mut pages = [EMPTY; 27];
    pages[0] = extent(16, 18);
    for (i, run) in pages.iter_mut().enumerate().skip(1) {
        let lba = 39 + i as u64;
        *run = extent(lba, lba + 1);
        inode_index::encode(geometry, lba, &[], &mut disk.sectors[lba as usize]).unwrap();
    }
    inode_index::encode_entries(
        geometry,
        16,
        records.entries().take(2),
        &mut disk.sectors[16],
    )
    .unwrap();
    inode_index::encode_entries(
        geometry,
        17,
        records.entries().skip(2),
        &mut disk.sectors[17],
    )
    .unwrap();
    publish_initial_index(&mut disk, &pages);
    let old = disk.sectors;
    let mut owner = WritableMount::<_, 3, 2>::mount(
        &mut disk,
        VOLUME,
        &mut [0; WIDTH],
        inventory::Scratch {
            nodes: &mut [inventory::Node::default(); 8],
            jobs: &mut [inventory::DirectoryJob::default(); 4],
            claims: &mut [EMPTY; 48],
            root: &mut [0; WIDTH],
            leaf: &mut [0; WIDTH],
            inode: &mut [0; WIDTH],
        },
        31,
    )
    .unwrap();
    owner.register(id(1), OWNER).unwrap();
    let mut lookup = Lookup::new();
    let mut scratch = multipage_lookup(&mut lookup);
    scratch.limits.index_blocks = NonZeroU32::new(28).unwrap();
    let fd = owner
        .open_path(id(1), NESTED_PATH, Access::ReadOnly, scratch)
        .unwrap();
    let mut scratch = multipage_lookup(&mut lookup);
    scratch.limits.index_blocks = NonZeroU32::new(28).unwrap();
    let mut buffers = Buffers::new();
    let mut edit = buffers.scratch(24);
    let mut current = [EMPTY; 48];
    let mut previous = [EMPTY; 48];
    edit.current_claims = &mut current;
    edit.previous_claims = &mut previous;
    let prior = owner.checkpoint();
    assert_eq!(
        owner.move_file_between(id(1), request(fd), &[], scratch, edit, 31),
        Err(Error::Namespace(namespace_edit::Error::Root(
            volume::Error::Full
        )))
    );
    assert_eq!(owner.device.sectors, old);
    assert_eq!((owner.device.writes, owner.device.flushes), (0, 0));
    assert_eq!(owner.checkpoint(), prior);
    assert_eq!(owner.handle(id(1), fd).unwrap().2.name(), NESTED_PATH);
}

#[test]
fn sibling_move_two_parent_pages_in_one_run_count_the_untouched_middle_exactly() {
    for claims in [14, 15] {
        let mut disk = split_siblings(false);
        let geometry = disk.geometry();
        let saved = disk.sectors;
        for (old, new) in [(5, 16), (18, 17), (17, 18)] {
            let records = inode_index::Index::parse(geometry, old, &saved[old as usize]).unwrap();
            inode_index::encode_entries(
                geometry,
                new,
                records.entries(),
                &mut disk.sectors[new as usize],
            )
            .unwrap();
        }
        publish_initial_index(&mut disk, &[extent(16, 19)]);
        let old = disk.sectors;
        let mut owner = mount(&mut disk);
        owner.register(id(1), OWNER).unwrap();
        let fd = owner
            .open_path(
                id(1),
                NESTED_PATH,
                Access::ReadOnly,
                multipage_lookup(&mut Lookup::new()),
            )
            .unwrap();
        let prior = owner.checkpoint();
        let result = move_across_pages(&mut owner, request(fd), &[], claims, 6);
        if claims == 14 {
            assert_eq!(
                result,
                Err(Error::Namespace(namespace_edit::Error::Inventory(
                    inventory::Error::Budget
                )))
            );
            assert_eq!(owner.checkpoint(), prior);
            assert_eq!(owner.device.sectors, old);
            assert_eq!((owner.device.writes, owner.device.flushes), (0, 0));
        } else {
            result.unwrap();
            assert_eq!(&owner.device.sectors[1..19], &old[1..19]);
            let root = volume::Root::parse(geometry, 24, &owner.device.sectors[24]).unwrap();
            assert!(
                root.index_extents()
                    .eq([extent(22, 23), extent(17, 18), extent(23, 24)])
            );
            let committed = owner.checkpoint();
            let mut current = [EMPTY; 15];
            for (checkpoint, peer) in [(committed, prior), (prior, committed)] {
                let inventory = inventory::scan(
                    &mut disk,
                    checkpoint,
                    Some(peer),
                    inventory::Scratch {
                        nodes: &mut [inventory::Node::default(); 5],
                        jobs: &mut [inventory::DirectoryJob::default(); 3],
                        claims: &mut current,
                        root: &mut [0; WIDTH],
                        leaf: &mut [0; WIDTH],
                        inode: &mut [0; WIDTH],
                    },
                    6,
                )
                .unwrap();
                assert_eq!(
                    inventory.extent_count,
                    if checkpoint == committed { 15 } else { 13 }
                );
                assert_eq!(
                    (inventory.files, inventory.directories, inventory.file_bytes),
                    (2, 4, 605)
                );
            }
        }
    }
}
