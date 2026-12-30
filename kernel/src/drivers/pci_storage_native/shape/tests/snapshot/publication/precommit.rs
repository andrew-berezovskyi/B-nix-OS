//! One prospective inventory followed by the two pre-existing physical
//! records. A refused candidate must never reserve a checkpoint write.

use super::super::super::super::reserve_checkpoint;
use super::super::super::OWNER;
use super::{BlockDevice, Counts, Error, Owner, PairError, Partition, Snapshot, WIDTH, staged};
use bnix_rootfs::{directory, inode_index, inventory, space::Extent};

const STAGED: Counts = Counts {
    writes: 1,
    flushes: 1,
    commits: 0,
};
const ORDER: [u64; 7] = [5, 8, 4, 0, 2, 1, 3];

fn ready() -> (Partition, Owner, Snapshot, [u8; WIDTH]) {
    let (mut disk, guard, old, proposal) = staged();
    inode_index::encode(disk.geometry, 8, &[], &mut disk.sectors[8]).unwrap();
    directory::encode(OWNER.inode, &[], &mut disk.sectors[4]).unwrap();
    (disk, guard, old, proposal)
}

fn reserve(
    disk: &mut Partition,
    guard: &mut Owner,
    proposal: &[u8; WIDTH],
) -> Result<(), PairError<&'static str>> {
    let mut claims = [Extent { start: 0, end: 0 }; 6];
    reserve_checkpoint(disk, guard, 0, proposal, |reader, candidate, peer| {
        let summary = inventory::scan(
            reader,
            candidate,
            Some(peer),
            inventory::Scratch {
                nodes: &mut [],
                jobs: &mut [],
                claims: &mut claims,
                root: &mut [0; WIDTH],
                leaf: &mut [0; WIDTH],
                inode: &mut [0; WIDTH],
            },
            2,
        )
        .map_err(|_| "native-volume-inventory")?;
        Ok(&claims[..summary.extent_count])
    })
}

fn blocked(owner: &mut Owner, old: Snapshot) {
    assert_eq!(owner.counts(), STAGED);
    assert_eq!(owner.snapshot(), old);
    assert_eq!(owner.finish(), Err(Error::Poisoned));
    assert_eq!(owner.ack_write(0), Err(Error::Poisoned));
    assert_eq!(owner.begin_flush(), Err(Error::Poisoned));
}

#[test]
fn precommit_reserves_once_after_inventory_then_exact_pair_without_rereads() {
    let (mut disk, mut guard, old, sector) = ready();
    let unchanged = disk.sectors;
    assert_eq!(reserve(&mut disk, &mut guard, &sector), Ok(()));
    assert_eq!(disk.submitted, ORDER);
    assert_eq!(disk.sectors, unchanged);
    assert_eq!(guard.counts(), STAGED);
    assert_eq!(guard.snapshot(), old);
    guard.ack_write(0).unwrap();
    assert_eq!(guard.counts().writes, 2);
}

#[test]
fn precommit_preserves_first_inventory_or_pair_cause_and_retires_the_owner() {
    for (index, &block) in ORDER.iter().enumerate() {
        for completion in [Err("transport-io"), Ok(WIDTH - 1)] {
            let (mut disk, mut guard, old, sector) = ready();
            disk.fault = Some((block, completion));
            let unchanged = disk.sectors;
            assert_eq!(
                reserve(&mut disk, &mut guard, &sector),
                Err(match completion {
                    Err(error) => PairError::Device(error),
                    Ok(_) => PairError::Rejected("native-precommit-read"),
                })
            );
            assert_eq!(disk.submitted, ORDER[..=index]);
            assert_eq!(disk.sectors, unchanged);
            blocked(&mut guard, old);
        }
    }
}

#[test]
fn precommit_refuses_invalid_inventory_and_stale_pair_with_stable_metadata_reasons() {
    for corrupt in [5, 3] {
        let (mut disk, mut guard, old, sector) = ready();
        disk.sectors[corrupt][0] ^= 1;
        let (reason, reads) = if corrupt == 5 {
            ("native-volume-inventory", &ORDER[..1])
        } else {
            ("native-precommit-snapshot", &ORDER[..])
        };
        assert_eq!(
            reserve(&mut disk, &mut guard, &sector),
            Err(PairError::Rejected(reason))
        );
        assert_eq!(disk.submitted, reads);
        blocked(&mut guard, old);
    }
}

#[test]
fn precommit_cause_survives_a_profile_callback_that_maps_and_attempts_to_continue() {
    let (mut disk, mut guard, old, sector) = ready();
    disk.fault = Some((4, Err("first-sector-cause")));
    let result = reserve_checkpoint(&mut disk, &mut guard, 0, &sector, |reader, _, _| {
        assert!(reader.read_blocks(4..5, &mut [0; WIDTH]).is_err());
        assert!(reader.read_blocks(5..6, &mut [0; WIDTH]).is_err());
        Err("later-profile-reason")
    });
    assert_eq!(result, Err(PairError::Device("first-sector-cause")));
    assert_eq!(disk.submitted, [4]);
    blocked(&mut guard, old);
}

#[test]
fn precommit_refuses_candidate_before_scan_and_admission_before_write() {
    let (mut disk, mut guard, old, mut proposal) = ready();
    proposal[0] ^= 1;
    assert_eq!(
        reserve(&mut disk, &mut guard, &proposal),
        Err(PairError::Rejected("native-checkpoint-candidate"))
    );
    assert!(disk.submitted.is_empty());
    blocked(&mut guard, old);

    let (mut disk, mut guard, old, proposal) = ready();
    let result = reserve_checkpoint(&mut disk, &mut guard, 0, &proposal, |_, _, _| Ok(&[]));
    assert_eq!(
        result,
        Err(PairError::Rejected("native-checkpoint-admission"))
    );
    assert_eq!(disk.submitted, ORDER[3..]);
    blocked(&mut guard, old);
}
