use super::*;

fn open(disk: &mut Disk, [nodes, jobs, claims]: [usize; 3]) -> Owner<'_> {
    WritableMount::mount(
        disk,
        VOLUME,
        &mut [0; WIDTH],
        inventory::Scratch {
            nodes: &mut [inventory::Node::default(); 2][..nodes],
            jobs: &mut [inventory::DirectoryJob::default(); 1][..jobs],
            claims: &mut [EMPTY; 7][..claims],
            root: &mut [0; WIDTH],
            leaf: &mut [0; WIDTH],
            inode: &mut [0; WIDTH],
        },
        2,
    )
    .unwrap()
}

fn fixture(mirrored: bool) -> Disk {
    let mut disk = disk(0o640);
    if mirrored {
        Checkpoint {
            volume: VOLUME,
            generation: id(7),
            root_lba: 3,
            root_checksum: root_checksum(&disk.sectors[3]),
        }
        .encode(disk.geometry(), &mut disk.sectors[0])
        .unwrap();
    }
    disk
}

fn check(creation: Creation, mirrored: bool, limits: [usize; 3]) {
    let mut disk = fixture(mirrored);
    let original = disk.sectors;
    let [nodes, jobs, claims] = limits;
    let mut owner = open(&mut disk, limits);
    owner.register(id(1), OWNER).unwrap();
    let result = owner.create_name(
        id(1),
        "fresh",
        creation,
        &[],
        namespace_edit::Scratch {
            nodes: &mut [inventory::Node::default(); 2][..nodes],
            jobs: &mut [inventory::DirectoryJob::default(); 1][..jobs],
            current_claims: &mut [EMPTY; 7][..claims],
            previous_claims: &mut [EMPTY; 6][..6 - usize::from(mirrored)],
            root: &mut [0; WIDTH],
            leaf: &mut [0; WIDTH],
            index: &mut [0; WIDTH],
            new_leaf: &mut [0; WIDTH],
            new_index: &mut [0; WIDTH],
            transfer: &mut [0; WIDTH],
        },
        2,
    );
    if nodes == 2 && claims == 7 && (jobs == 1 || matches!(creation, Creation::File { .. })) {
        assert!(matches!(result, Ok(namespace_edit::Outcome::Committed(_))));
        let checkpoint = open(&mut disk, limits).checkpoint();
        assert_eq!(checkpoint.generation, id(9));
        assert_eq!(named_inode(&disk, checkpoint, "fresh"), native_id(9));
    } else {
        assert_eq!(
            result,
            Err(Error::Namespace(namespace_edit::Error::Inventory(
                inventory::Error::Budget
            )))
        );
        assert_eq!((disk.writes, disk.flushes), (0, 0));
        assert_eq!(disk.sectors, original);
        assert_eq!(open(&mut disk, limits).checkpoint().generation, id(8));
    }
}

#[test]
fn mirrored_single_rename_reserves_a_second_physical_root() {
    for claims in [5, 6] {
        let mut disk = fixture(true);
        let original = disk.sectors;
        let limits = [1, 0, claims];
        let mut owner = open(&mut disk, limits);
        owner.register(id(1), OWNER).unwrap();
        let fd = owner
            .open(id(1), "report", Access::ReadOnly, Lookup::new().scratch())
            .unwrap();
        let result = owner.rename_open(
            id(1),
            fd,
            "renamed",
            &[],
            namespace_edit::Scratch {
                nodes: &mut [inventory::Node::default(); 1],
                jobs: &mut [],
                current_claims: &mut [EMPTY; 6][..claims],
                previous_claims: &mut [EMPTY; 5],
                root: &mut [0; WIDTH],
                leaf: &mut [0; WIDTH],
                index: &mut [0; WIDTH],
                new_leaf: &mut [0; WIDTH],
                new_index: &mut [0; WIDTH],
                transfer: &mut [0; WIDTH],
            },
            2,
        );
        if claims == 5 {
            assert_eq!(
                result,
                Err(Error::Namespace(namespace_edit::Error::Inventory(
                    inventory::Error::Budget
                )))
            );
            assert_eq!((disk.writes, disk.flushes), (0, 0));
            assert_eq!(disk.sectors, original);
            assert_eq!(open(&mut disk, limits).checkpoint().generation, id(8));
        } else {
            assert!(matches!(result, Ok(namespace_edit::Outcome::Committed(_))));
            let next = open(&mut disk, limits).checkpoint();
            assert_eq!(next.generation, id(9));
            assert_eq!(named_inode(&disk, next, "renamed"), id(9));
        }
    }
}

#[test]
fn single_page_file_create_reserves_reopen_nodes_and_claims() {
    for mirrored in [false, true] {
        for limits in [[1, 0, 7], [2, 0, 6], [2, 0, 7]] {
            check(Creation::File { mode: 0o640 }, mirrored, limits);
        }
    }
}

#[test]
fn single_page_mkdir_reserves_reopen_nodes_jobs_and_claims() {
    for mirrored in [false, true] {
        for limits in [[1, 1, 7], [2, 0, 7], [2, 1, 6], [2, 1, 7]] {
            check(Creation::Directory { mode: 0o750 }, mirrored, limits);
        }
    }
}
