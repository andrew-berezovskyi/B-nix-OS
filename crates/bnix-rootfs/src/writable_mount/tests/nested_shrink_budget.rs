//! Reopen admission for claim growth without any new namespace record.

use super::*;

// The parent and report share the middle page. Replacing it turns one
// logical index run into three. The spare file keeps the parent leaf live.
fn middle_page(directory: bool, with_extent: bool) -> Disk {
    let mut disk = multipage_rename_disk();
    let geometry = disk.geometry();
    let record = |inode, metadata_lba| inode_index::Entry {
        inode: id(inode),
        metadata_lba,
    };
    inode_index::encode(geometry, 15, &[record(2, 6)], &mut disk.sectors[15]).unwrap();
    inode_index::encode(
        geometry,
        16,
        &[record(3, 8), record(4, 10)],
        &mut disk.sectors[16],
    )
    .unwrap();
    if directory {
        directory::encode(
            id(3),
            &[
                Entry {
                    name: "report",
                    kind: Kind::Directory,
                    inode: id(4),
                },
                Entry {
                    name: "spare",
                    kind: Kind::File,
                    inode: id(6),
                },
            ],
            &mut disk.sectors[9],
        )
        .unwrap();
        let leaves = with_extent.then(|| extent(11, 13));
        volume::child::encode(
            geometry,
            10,
            volume::child::Metadata {
                directory: RootDirectory {
                    inode: id(4),
                    uid: OWNER.uid,
                    gid: OWNER.gid,
                    mode: 0o700,
                },
                parent: id(3),
            },
            leaves.as_slice(),
            &mut disk.sectors[10],
        )
        .unwrap();
        if with_extent {
            // Two empty leaf sectors, but one encoded claim.
            for lba in [11, 12] {
                directory::encode(id(4), &[], &mut disk.sectors[lba]).unwrap();
            }
        }
    } else if !with_extent {
        encode_empty_report(&mut disk);
    }
    disk
}

fn encode_empty_report(disk: &mut Disk) {
    inode::encode(
        disk.geometry(),
        10,
        inode::Metadata {
            inode: id(4),
            len_bytes: 0,
            uid: OWNER.uid,
            gid: OWNER.gid,
            mode: 0o600,
        },
        &[],
        &mut disk.sectors[10],
    )
    .unwrap();
}

fn rename(
    owner: &mut Owner<'_>,
    claims: usize,
) -> Result<namespace_edit::Outcome, Error<&'static str>> {
    let fd = owner
        .open_path(
            id(1),
            NESTED_PATH,
            Access::ReadOnly,
            multipage_lookup(&mut Lookup::new()),
        )
        .unwrap();
    owner.rename_file_in(
        id(1),
        NestedRename {
            descriptor: fd,
            name: "moved",
        },
        &[],
        multipage_lookup(&mut Lookup::new()),
        namespace_edit::Scratch {
            nodes: &mut [inventory::Node::default(); 8],
            jobs: &mut [inventory::DirectoryJob::default(); 4],
            current_claims: &mut [EMPTY; 24][..claims],
            previous_claims: &mut [EMPTY; 24],
            root: &mut [0; WIDTH],
            leaf: &mut [0; WIDTH],
            index: &mut [0; WIDTH],
            new_leaf: &mut [0; WIDTH],
            new_index: &mut [0; WIDTH],
            transfer: &mut [0; WIDTH],
        },
        8,
    )
}

#[test]
fn nested_shrink_budget_rename_and_removal_reopen_exact_inventory_or_refuse_before_staging() {
    // The plain 13-claim rename tree moves the first of three pages. The
    // 13-claim middle-page removal trees release an inode but keep a leaf.
    // With a two-sector data/leaf run, the original tree needs 14 claims;
    // mirrored roots reduce its initial charge by one, never the new pair.
    for (operation, with_extent, mirrored, original_claims, exact) in [
        (Change::Rename("moved"), true, false, 13, 14),
        (Change::Rename("moved"), true, true, 12, 14),
        (Change::Unlink, false, false, 13, 14),
        (Change::Unlink, true, true, 13, 14),
        (Change::Rmdir, false, false, 13, 14),
        (Change::Rmdir, true, true, 13, 14),
    ] {
        for claims in [exact - 1, exact] {
            let mut disk = if matches!(operation, Change::Rename(_)) {
                multipage_nested_disk()
            } else {
                middle_page(matches!(operation, Change::Rmdir), with_extent)
            };
            if mirrored {
                disk.sectors[0] = disk.sectors[1];
            }
            let original = disk.sectors;
            let mut owner = admit_nested(&mut disk, 8, 4, claims, 9).unwrap();
            let prior = owner.checkpoint();
            assert_eq!(prior.generation, id(8));
            owner.register(id(1), OWNER).unwrap();
            let result = if matches!(operation, Change::Rename(_)) {
                rename(&mut owner, claims)
            } else {
                multipage_child_edit(&mut owner, "report", operation, 9, claims)
            };
            let selected = owner.checkpoint();
            if claims == exact {
                result.unwrap();
                assert_eq!(selected.generation, id(9));
                assert_eq!((disk.writes, disk.flushes), (5, 2));
                let pair = crate::recover(&mut disk, &mut [0; WIDTH]).unwrap();
                assert_eq!(pair.other, Ok(prior));
                assert_eq!(pair.checkpoint, selected);
                assert_eq!(&disk.sectors[2..19], &original[2..19]);
                let mut reopened = admit_nested(&mut disk, 8, 4, claims, 9).unwrap();
                reopened.register(id(1), OWNER).unwrap();
                assert_eq!(reopened.checkpoint(), selected);
                let path = if matches!(operation, Change::Rename(_)) {
                    "docs/notes/moved"
                } else {
                    "docs/notes/spare"
                };
                reopened
                    .open_path(
                        id(1),
                        path,
                        Access::ReadOnly,
                        multipage_lookup(&mut Lookup::new()),
                    )
                    .unwrap();
                assert_eq!(
                    reopened.open_path(
                        id(1),
                        NESTED_PATH,
                        Access::ReadOnly,
                        multipage_lookup(&mut Lookup::new())
                    ),
                    Err(Error::Lookup(volume_read::Error::Missing))
                );
            } else {
                assert_eq!(
                    result,
                    Err(Error::Namespace(namespace_edit::Error::Inventory(
                        inventory::Error::Budget
                    )))
                );
                assert_eq!(selected, prior);
                assert!(owner.requires_recovery());
                assert_eq!((disk.writes, disk.flushes), (0, 0));
                assert_eq!(disk.sectors, original);
                assert_eq!(
                    admit_nested(&mut disk, 8, 4, claims, 9)
                        .unwrap()
                        .checkpoint(),
                    prior
                );
            }
            let smaller = admit_nested(&mut disk, 8, 4, claims - 1, 9).map(|m| m.checkpoint());
            let smaller_fits = claims != exact && claims > original_claims;
            assert_eq!(
                smaller.is_ok(),
                smaller_fits,
                "rename={} directory={} extent={with_extent} mirrored={mirrored} claims={claims} smaller={smaller:?}",
                matches!(operation, Change::Rename(_)),
                matches!(operation, Change::Rmdir)
            );
        }
    }
}

#[test]
fn nested_shrink_budget_unlink_last_entry_releases_the_parent_leaf() {
    for claims in [11, 12] {
        let mut disk = same_index_nested_disk(native_id(100));
        let geometry = disk.geometry();
        let source = disk.sectors[17];
        let entries = inode_index::Index::parse(geometry, 17, &source).unwrap();
        inode_index::encode_entries(geometry, 16, entries.entries(), &mut disk.sectors[16])
            .unwrap();
        inode_index::encode(geometry, 17, &[], &mut disk.sectors[17]).unwrap();
        encode_empty_report(&mut disk);
        disk.sectors[0] = disk.sectors[1];
        let original = disk.sectors;
        let mut owner = admit_nested(&mut disk, 8, 4, claims, 8).unwrap();
        owner.register(id(1), OWNER).unwrap();
        let result = multipage_child_edit(&mut owner, "report", Change::Unlink, 8, claims);
        if claims == 11 {
            assert_eq!(
                result,
                Err(Error::Namespace(namespace_edit::Error::Inventory(
                    inventory::Error::Budget
                )))
            );
            assert_eq!((disk.writes, disk.flushes), (0, 0));
            assert_eq!(disk.sectors, original);
        } else {
            result.unwrap();
            assert_eq!((disk.writes, disk.flushes), (4, 2));
            let mut root = [0; WIDTH];
            let mut reader = Reader::open(&mut disk, VOLUME, &mut root).unwrap();
            let mut lookup = Lookup::new();
            let path = multipage_lookup(&mut lookup);
            let parent = reader
                .open_parent_for_edit("docs/notes", OWNER, path.path, path.limits)
                .unwrap();
            assert_eq!(parent.leaf(), None);
        }
        assert_eq!(
            admit_nested(&mut disk, 8, 4, claims, 8)
                .unwrap()
                .checkpoint()
                .generation,
            id(if claims == 11 { 8 } else { 9 })
        );
    }
}

#[test]
fn nested_shrink_budget_reads_removed_file_only_if_its_extents_can_decide_admission() {
    struct Tracked {
        disk: Disk,
        target_reads: usize,
        short: Option<bool>,
    }
    impl BlockDevice for Tracked {
        type Error = &'static str;
        fn geometry(&self) -> Geometry {
            self.disk.geometry()
        }
        fn read_blocks(
            &mut self,
            range: Range<u64>,
            output: &mut [u8],
        ) -> Result<usize, Self::Error> {
            if range.contains(&10) {
                self.target_reads += 1;
                if self.target_reads == 3 {
                    self.disk.read_fault = self.short.map(|short| (10, short));
                }
            }
            self.disk.read_blocks(range, output)
        }
    }
    impl WritableBlockDevice for Tracked {
        fn write_block(&mut self, lba: u64, bytes: &[u8]) -> Result<usize, Self::Error> {
            self.disk.write_block(lba, bytes)
        }
        fn flush(&mut self) -> Result<(), Self::Error> {
            self.disk.flush()
        }
    }
    // Both inventories visit sector 10. The emptiness check already reads
    // it again for rmdir. Only a tight unlink needs another metadata read.
    for (operation, claims, target_reads, short) in [
        (Change::Unlink, 15, 2, None),
        (Change::Unlink, 14, 3, None),
        (Change::Rmdir, 14, 3, None),
        (Change::Unlink, 14, 3, Some(false)),
        (Change::Unlink, 14, 3, Some(true)),
    ] {
        let mut device = Tracked {
            disk: middle_page(matches!(operation, Change::Rmdir), true),
            target_reads: 0,
            short,
        };
        let original = device.disk.sectors;
        let mut owner = WritableMount::<_, 3, 2>::mount(
            &mut device,
            VOLUME,
            &mut [0; WIDTH],
            inventory::Scratch {
                nodes: &mut [inventory::Node::default(); 8],
                jobs: &mut [inventory::DirectoryJob::default(); 4],
                claims: &mut [EMPTY; 24][..claims],
                root: &mut [0; WIDTH],
                leaf: &mut [0; WIDTH],
                inode: &mut [0; WIDTH],
            },
            9,
        )
        .unwrap();
        owner.register(id(1), OWNER).unwrap();
        owner.device.target_reads = 0;
        let prior = owner.checkpoint();
        let result = multipage_child_edit(&mut owner, "report", operation, 9, claims);
        assert_eq!(owner.device.target_reads, target_reads);
        if let Some(short) = short {
            let failure = if short {
                namespace_edit::Error::ShortRead {
                    lba: 10,
                    actual: WIDTH - 1,
                }
            } else {
                namespace_edit::Error::Read {
                    lba: 10,
                    error: "read refused",
                }
            };
            assert_eq!(result, Err(Error::Namespace(failure)));
            assert!(owner.requires_recovery());
            assert_eq!(owner.checkpoint(), prior);
            let reads = owner.device.disk.reads;
            assert_eq!(
                multipage_child_edit(&mut owner, "report", operation, 9, claims),
                Err(Error::RecoveryRequired)
            );
            assert_eq!(device.disk.reads, reads);
            assert_eq!((device.disk.writes, device.disk.flushes), (0, 0));
            assert_eq!(device.disk.sectors, original);
        } else {
            result.unwrap();
            assert_eq!(owner.checkpoint().generation, id(9));
            assert_eq!((device.disk.writes, device.disk.flushes), (5, 2));
            assert_eq!(
                admit_nested(&mut device.disk, 8, 4, 14, 9)
                    .unwrap()
                    .checkpoint()
                    .generation,
                id(9)
            );
        }
    }
}
