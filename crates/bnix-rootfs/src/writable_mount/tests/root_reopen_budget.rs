use super::*;

fn open(disk: &mut Disk<80>, nodes: usize, claims: usize) -> WritableMount<'_, Disk<80>, 3, 2> {
    WritableMount::mount(
        disk,
        VOLUME,
        &mut [0; WIDTH],
        inventory::Scratch {
            nodes: &mut [inventory::Node::default(); 31][..nodes],
            jobs: &mut [],
            claims: &mut [EMPTY; 37][..claims],
            root: &mut [0; WIDTH],
            leaf: &mut [0; WIDTH],
            inode: &mut [0; WIDTH],
        },
        5,
    )
    .unwrap()
}

#[test]
fn root_create_reserves_the_reopened_tree_before_staging() {
    // The current tree owns two roots, two metadata extents and 30 inodes.
    // Relocation splits both extents and adds one empty inode. The index
    // gets a fifth metadata sector only when no empty tail is available.
    for (trailing, mirrored) in [(false, false), (true, false), (false, true), (true, true)] {
        for (nodes, claims) in [(30, 37), (31, 36), (31, 37)] {
            let mut disk = wide_root_create_disk(trailing);
            if mirrored {
                // Both slots initially charge a single physical root. The
                // freshly published pair must instead charge two roots.
                Checkpoint {
                    volume: VOLUME,
                    generation: id(7),
                    root_lba: 3,
                    root_checksum: root_checksum(&disk.sectors[3]),
                }
                .encode(disk.geometry(), &mut disk.sectors[0])
                .unwrap();
            }
            let original = disk.sectors;
            let mut owner = open(&mut disk, nodes, claims);
            owner.register(id(1), OWNER).unwrap();
            let result = owner.create_name(
                id(1),
                "zzzz",
                Creation::File { mode: 0o640 },
                &[],
                namespace_edit::Scratch {
                    nodes: &mut [inventory::Node::default(); 31][..nodes],
                    jobs: &mut [],
                    current_claims: &mut [EMPTY; 37][..claims],
                    previous_claims: &mut [EMPTY; 34],
                    root: &mut [0; WIDTH],
                    leaf: &mut [0; WIDTH],
                    index: &mut [0; WIDTH],
                    new_leaf: &mut [0; WIDTH],
                    new_index: &mut [0; WIDTH],
                    transfer: &mut [0; WIDTH],
                },
                5,
            );
            if nodes == 31 && claims == 37 {
                assert!(matches!(result, Ok(namespace_edit::Outcome::Committed(_))));
                assert_eq!(
                    open(&mut disk, nodes, claims).checkpoint().generation,
                    id(9)
                );
            } else {
                assert_eq!(
                    result,
                    Err(Error::Namespace(namespace_edit::Error::Inventory(
                        inventory::Error::Budget
                    )))
                );
                assert_eq!((disk.writes, disk.flushes), (0, 0));
                assert_eq!(disk.sectors, original);
                assert_eq!(
                    open(&mut disk, nodes, claims).checkpoint().generation,
                    id(8)
                );
            }
        }
    }
}

#[test]
fn root_rename_reserves_the_encoded_leaf_runs_before_publication() {
    fn lookup<'a>(
        buffers: &'a mut Lookup,
        index: &'a mut [Option<inode_index::Entry>; 30],
    ) -> LookupScratch<'a> {
        let mut scratch = buffers.scratch();
        scratch.path.index = index;
        scratch.limits.directory_blocks = NonZeroU32::new(2).unwrap();
        scratch.limits.index_blocks = NonZeroU32::new(2).unwrap();
        scratch
    }
    for destination in ["zzzz", "aaaa"] {
        for claims in [34, 35] {
            let mut disk = wide_root_create_disk(false);
            let original = disk.sectors;
            let mut owner = open(&mut disk, 30, claims);
            owner.register(id(1), OWNER).unwrap();
            let fd = owner
                .open(
                    id(1),
                    "f029",
                    Access::ReadOnly,
                    lookup(&mut Lookup::new(), &mut [None; 30]),
                )
                .unwrap();
            let result = owner.rename_open(
                id(1),
                fd,
                destination,
                &[],
                namespace_edit::Scratch {
                    nodes: &mut [inventory::Node::default(); 30],
                    jobs: &mut [],
                    current_claims: &mut [EMPTY; 35][..claims],
                    previous_claims: &mut [EMPTY; 34],
                    root: &mut [0; WIDTH],
                    leaf: &mut [0; WIDTH],
                    index: &mut [0; WIDTH],
                    new_leaf: &mut [0; WIDTH],
                    new_index: &mut [0; WIDTH],
                    transfer: &mut [0; WIDTH],
                },
                5,
            );
            if claims == 34 {
                assert_eq!(
                    result,
                    Err(Error::Namespace(namespace_edit::Error::Inventory(
                        inventory::Error::Budget
                    )))
                );
                assert_eq!((disk.writes, disk.flushes), (0, 0));
                assert_eq!(disk.sectors, original);
                assert_eq!(open(&mut disk, 30, claims).checkpoint().generation, id(8));
            } else {
                assert!(matches!(result, Ok(namespace_edit::Outcome::Committed(_))));
                let mut reopened = open(&mut disk, 30, claims);
                assert_eq!(reopened.checkpoint().generation, id(9));
                reopened.register(id(1), OWNER).unwrap();
                reopened
                    .open(
                        id(1),
                        destination,
                        Access::ReadOnly,
                        lookup(&mut Lookup::new(), &mut [None; 30]),
                    )
                    .unwrap();
            }
        }
    }
}

#[test]
fn root_unlink_must_fit_the_reopened_tree_even_when_relocation_fragments_it() {
    for (data, claims) in [(false, 34), (false, 35), (true, 35)] {
        let mut disk = wide_root_create_disk(false);
        if data {
            inode::encode(
                disk.geometry(),
                39,
                inode::Metadata {
                    inode: id(39),
                    len_bytes: 1,
                    uid: OWNER.uid,
                    gid: OWNER.gid,
                    mode: 0o640,
                },
                &[extent(78, 79)],
                &mut disk.sectors[39],
            )
            .unwrap();
        }
        let original = disk.sectors;
        let mut owner = open(&mut disk, 30, claims);
        owner.register(id(1), OWNER).unwrap();
        let result = owner.remove_name(
            id(1),
            "f029",
            Removal::Unlink,
            &[],
            namespace_edit::Scratch {
                nodes: &mut [inventory::Node::default(); 30],
                jobs: &mut [],
                current_claims: &mut [EMPTY; 35][..claims],
                previous_claims: &mut [EMPTY; 35],
                root: &mut [0; WIDTH],
                leaf: &mut [0; WIDTH],
                index: &mut [0; WIDTH],
                new_leaf: &mut [0; WIDTH],
                new_index: &mut [0; WIDTH],
                transfer: &mut [0; WIDTH],
            },
            5,
        );
        if claims == 34 {
            assert_eq!(
                result,
                Err(Error::Namespace(namespace_edit::Error::Inventory(
                    inventory::Error::Budget
                )))
            );
            assert_eq!((disk.writes, disk.flushes), (0, 0));
            assert_eq!(disk.sectors, original);
            assert_eq!(open(&mut disk, 30, claims).checkpoint().generation, id(8));
        } else {
            assert!(matches!(result, Ok(namespace_edit::Outcome::Committed(_))));
            assert_eq!(open(&mut disk, 30, claims).checkpoint().generation, id(9));
        }
    }
}
