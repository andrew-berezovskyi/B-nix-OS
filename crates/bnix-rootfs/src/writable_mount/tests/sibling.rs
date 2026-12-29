use super::*;
use namespace_edit::nested::sibling;

fn siblings() -> Disk {
    let mut disk = nested_write_disk();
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
            &mut extra,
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
            &mut extra,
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
            &mut extra[..WIDTH - 1],
            8
        )
        .err(),
        Some(namespace_edit::Error::Scratch)
    );
    let mut stale = request();
    stale.inode = id(5);
    assert_eq!(
        sibling::prepare(owner.device, stale, &[], buffers.scratch(24), &mut extra, 8).err(),
        Some(namespace_edit::Error::Stale)
    );
    let planned = sibling::prepare(
        owner.device,
        request(),
        &[],
        buffers.scratch(24),
        &mut extra,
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
    for (fail_at, ack_lost) in [(1, false), (2, false), (2, true)] {
        let active = siblings();
        let original = active.sectors;
        let mut device = Barriers {
            disk: RestartDisk {
                stable: original,
                active,
            },
            fail_at,
            ack_lost,
        };
        let (mut owner, fd) = ready(&mut device);
        let before = owner.checkpoint();
        let outcome = relocate(&mut owner, request(fd), &[], 24, 8);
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
        assert_eq!((active.writes, active.flushes), (4 + fail_at, fail_at));
        assert_eq!(&active.sectors[1..16], &original[1..16]);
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
                nested_lookup(&mut Lookup::new()),
            )
            .unwrap();
        assert_eq!(owner.handle(id(1), fd).unwrap().2.inode, id(4));
        assert_eq!(
            owner.open_path(
                id(1),
                absent,
                Access::ReadOnly,
                nested_lookup(&mut Lookup::new())
            ),
            Err(Error::Lookup(volume_read::Error::Missing))
        );
    }
}

#[test]
fn sibling_move_cross_index_parent_records_and_full_leaf_refuse_before_staging() {
    for split in [true, false] {
        let mut disk = siblings();
        let geometry = disk.geometry();
        let saved = disk.sectors[5];
        let records = inode_index::Index::parse(geometry, 5, &saved).unwrap();
        let expected = if split {
            inode_index::encode_entries(
                geometry,
                5,
                records.entries().take(2),
                &mut disk.sectors[5],
            )
            .unwrap();
            inode_index::encode_entries(
                geometry,
                18,
                records.entries().skip(2),
                &mut disk.sectors[18],
            )
            .unwrap();
            for (slot, lba) in [(0, 2), (1, 3)] {
                let root = volume::Root::parse(geometry, lba, &disk.sectors[lba as usize])
                    .unwrap()
                    .directory;
                volume::encode(
                    geometry,
                    lba,
                    root,
                    &[extent(4, 5)],
                    &[extent(5, 6), extent(18, 19)],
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
            namespace_edit::Error::Layout
        } else {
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
            volume::child::encode(geometry, 15, meta, &[extent(16, 17)], &mut disk.sectors[15])
                .unwrap();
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
            namespace_edit::Error::Directory(directory::Error::Full)
        };
        let before = disk.sectors;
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
        assert_eq!(
            owner.move_file_between(
                id(1),
                request(fd),
                &[],
                multipage_lookup(&mut Lookup::new()),
                Buffers::new().scratch(24),
                8
            ),
            Err(Error::Namespace(expected))
        );
        assert_eq!((owner.device.writes, owner.device.flushes), (0, 0));
        assert_eq!(owner.device.sectors, before);
        assert_eq!(owner.checkpoint().generation, id(8));
        assert_eq!(owner.handle(id(1), fd).unwrap().2.name(), NESTED_PATH);
    }
}

#[test]
fn sibling_move_changed_retained_slot_after_staging_prevents_root_publication() {
    struct ChangedPeer(Disk);
    impl BlockDevice for ChangedPeer {
        type Error = &'static str;
        fn geometry(&self) -> Geometry {
            self.0.geometry()
        }
        fn read_blocks(
            &mut self,
            range: Range<u64>,
            output: &mut [u8],
        ) -> Result<usize, Self::Error> {
            let actual = self.0.read_blocks(range.clone(), output)?;
            // Return a different valid generation-7 descriptor. The selected
            // record and both retained roots still have their original CRCs.
            if self.0.writes == 4 && range == (0..1) {
                Checkpoint {
                    volume: VOLUME,
                    generation: id(7),
                    root_lba: 3,
                    root_checksum: root_checksum(&self.0.sectors[3]),
                }
                .encode(self.geometry(), output)
                .unwrap();
            }
            Ok(actual)
        }
    }
    impl WritableBlockDevice for ChangedPeer {
        fn write_block(&mut self, lba: u64, bytes: &[u8]) -> Result<usize, Self::Error> {
            self.0.write_block(lba, bytes)
        }
        fn flush(&mut self) -> Result<(), Self::Error> {
            self.0.flush()
        }
    }
    let mut disk = ChangedPeer(siblings());
    let before = disk.0.sectors;
    let (mut owner, fd) = ready(&mut disk);
    assert_eq!(
        relocate(&mut owner, request(fd), &[], 24, 8),
        Err(Error::Namespace(namespace_edit::Error::Stale))
    );
    assert!(owner.requires_recovery());
    assert_eq!(owner.handle(id(1), fd).unwrap().2.name(), NESTED_PATH);
    assert_eq!(owner.checkpoint().generation, id(8));
    assert_eq!((disk.0.writes, disk.0.flushes), (4, 0));
    assert_eq!(disk.0.sectors[..16], before[..16]);
    assert_eq!(disk.0.sectors[20..], before[20..]);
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
