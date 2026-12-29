use super::*;

fn open_current<'a>(disk: &'a mut Disk, name: &str) -> (Owner<'a>, usize) {
    let mut owner = WritableMount::<_, 3, 2>::mount(
        disk,
        VOLUME,
        &mut [0; WIDTH],
        inventory::Scratch {
            nodes: &mut [inventory::Node::default(); 1],
            jobs: &mut [],
            claims: &mut [EMPTY; 6],
            root: &mut [0; WIDTH],
            leaf: &mut [0; WIDTH],
            inode: &mut [0; WIDTH],
        },
        2,
    )
    .unwrap();
    owner.register(id(1), OWNER).unwrap();
    let fd = owner
        .open(id(1), name, Access::ReadOnly, Lookup::new().scratch())
        .unwrap();
    (owner, fd)
}

fn rename(
    owner: &mut Owner<'_>,
    descriptor: usize,
    name: &str,
    previous: &mut [Extent],
) -> Result<namespace_edit::Outcome, Error<&'static str>> {
    owner.rename_open(
        id(1),
        descriptor,
        name,
        &[],
        namespace_edit::Scratch {
            nodes: &mut [inventory::Node::default(); 1],
            jobs: &mut [],
            current_claims: &mut [EMPTY; 6],
            previous_claims: previous,
            root: &mut [0; WIDTH],
            leaf: &mut [0; WIDTH],
            index: &mut [0; WIDTH],
            new_leaf: &mut [0; WIDTH],
            new_index: &mut [0; WIDTH],
            transfer: &mut [0; WIDTH],
        },
        2,
    )
}

#[test]
fn rotated_peer_needs_a_distinct_root_claim_on_the_next_change() {
    let mut disk = disk(0o640);
    // Both generations share root 3, one leaf, an index, an inode and a
    // single data extent. The first rename separates the two physical roots.
    Checkpoint {
        volume: VOLUME,
        generation: id(7),
        root_lba: 3,
        root_checksum: root_checksum(&disk.sectors[3]),
    }
    .encode(disk.geometry(), &mut disk.sectors[0])
    .unwrap();
    let mut previous = [EMPTY; 6];
    let first = {
        let (mut owner, fd) = open_current(&mut disk, "report");
        let outcome = rename(&mut owner, fd, "draft", &mut previous[..5]).unwrap();
        assert!(matches!(outcome, namespace_edit::Outcome::Committed(_)));
        assert_eq!(owner.checkpoint().generation, id(9));
        assert_eq!(owner.handle(id(1), fd).unwrap().2.name(), "draft");
        owner.remove(id(1)).unwrap();
        owner.finish_release().unwrap().last_verified_checkpoint
    };
    let original = disk.sectors;
    let counters = (disk.writes, disk.flushes);
    {
        // The selected inventory reopens in six slots. The new peer now
        // also needs six, although five sufficed when planning generation 9.
        let (mut owner, fd) = open_current(&mut disk, "draft");
        assert_eq!(owner.checkpoint(), first);
        assert_eq!(
            rename(&mut owner, fd, "final", &mut previous[..5]),
            Err(Error::Namespace(namespace_edit::Error::Inventory(
                inventory::Error::Budget
            )))
        );
        assert_eq!(owner.checkpoint(), first);
        assert_eq!(owner.handle(id(1), fd).unwrap().2.name(), "draft");
        assert!(owner.requires_recovery());
        owner.remove(id(1)).unwrap();
        assert_eq!(
            owner.finish_release(),
            Ok(ReleaseEvidence {
                last_verified_checkpoint: first,
                recovery_required: true,
            })
        );
    }
    assert_eq!((disk.writes, disk.flushes), counters);
    assert_eq!(disk.sectors, original);

    // Retry the very same rename after recovery with a full peer bank.
    let (mut owner, fd) = open_current(&mut disk, "draft");
    assert_eq!(owner.checkpoint(), first);
    let outcome = rename(&mut owner, fd, "final", &mut previous).unwrap();
    assert!(matches!(outcome, namespace_edit::Outcome::Committed(_)));
    owner.remove(id(1)).unwrap();
    assert!(!owner.finish_release().unwrap().recovery_required);
    let pair = crate::recover(&mut disk, &mut [0; WIDTH]).unwrap();
    assert_eq!(pair.checkpoint.generation, id(10));
    assert_eq!(pair.other, Ok(first));
    let (owner, fd) = open_current(&mut disk, "final");
    assert_eq!(owner.checkpoint(), pair.checkpoint);
    assert_eq!(owner.handle(id(1), fd).unwrap().2.inode, id(9));
}
