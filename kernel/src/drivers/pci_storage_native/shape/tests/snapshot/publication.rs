//! In-memory completions drive the same final readback and ownership gate.
//! The successful physical FLUSH is an input, not a durability claim.

use super::super::super::{PairError, acknowledge_pair};
use super::{
    BlockDevice, CopyError, Partition, SnapshotReads, WIDTH, checkpoint, extent, observed, recover,
    root,
};
use bnix_rootfs::publication_guard::{Counts, Error, FlushKind, Snapshot};

#[cfg(not(feature = "storage-write-service"))]
type Owner = bnix_rootfs::publication_guard::Guard<31>;
#[cfg(feature = "storage-write-service")]
type Owner = bnix_rootfs::publication_guard::HeapGuard;

const BEFORE: Counts = Counts {
    writes: 2,
    flushes: 1,
    commits: 0,
};
const BLOCKS: u64 = 1984;

fn owner_geometry() -> super::Geometry {
    super::Geometry::new(WIDTH as u32, BLOCKS).unwrap()
}

#[path = "publication/precommit.rs"]
mod precommit;

// Stage a new root and flush it, retaining the original ownership maps.
// The proposal is still separate from the two original on-device slots.
fn staged() -> (Partition, Owner, Snapshot, [u8; WIDTH]) {
    let mut disk = Partition::new(BLOCKS);
    let old = observed(&mut disk);
    let retained = [extent(2, 5), extent(8, 9)];
    #[cfg(not(feature = "storage-write-service"))]
    let mut owner = Owner::new(disk.geometry, old, &retained, &retained).unwrap();
    #[cfg(feature = "storage-write-service")]
    let mut owner = Owner::new_heap(disk.geometry, old, &retained, &retained, BLOCKS).unwrap();
    disk.sectors[5] = root(disk.geometry, 5, &[extent(4, 5)], &[extent(8, 9)]);
    let next = checkpoint(5, 13, &disk.sectors[5]);
    owner.begin_stage(5).unwrap();
    owner.ack_write(5).unwrap();
    assert_eq!(owner.begin_flush(), Ok(FlushKind::Root));
    owner.ack_root_flush().unwrap();
    let mut proposal = [0; WIDTH];
    next.encode(disk.geometry, &mut proposal).unwrap();
    (disk, owner, old, proposal)
}

fn pending() -> (Partition, Owner, Snapshot) {
    let (mut disk, mut owner, old, proposal) = staged();
    disk.sectors[0] = proposal;
    owner
        .begin_checkpoint(0, &disk.sectors[0], &[extent(3, 6), extent(8, 9)])
        .unwrap();
    owner.ack_write(0).unwrap();
    assert_eq!(owner.begin_flush(), Ok(FlushKind::Checkpoint));
    assert_eq!(owner.counts(), BEFORE);
    assert_eq!(owner.snapshot(), old);
    (disk, owner, old)
}

fn stopped(owner: &mut Owner, old: Snapshot) {
    assert_eq!(owner.counts(), BEFORE);
    assert_eq!(owner.snapshot(), old);
    assert_eq!(owner.finish(), Err(Error::Poisoned));
    assert_eq!(owner.begin_stage(6), Err(Error::Poisoned));
}

#[test]
fn final_flush_rotates_once_only_for_the_exact_candidate_and_retained_pair() {
    for change in 0..=5 {
        let (mut disk, mut owner, old) = pending();
        match change {
            0 => (),
            1 => disk.sectors.swap(0, 1),
            2 | 3 => {
                // Same generation and address, with a valid different root.
                let slot = change - 2;
                let lba = [5, 3][slot];
                let replaced = root(disk.geometry, lba, &[extent(4, 5)], &[extent(9, 10)]);
                disk.sectors[lba as usize] = replaced;
                checkpoint(lba, [13, 12][slot], &replaced)
                    .encode(disk.geometry, &mut disk.sectors[slot])
                    .unwrap();
            }
            4 => disk.sectors[3][0] ^= 1,
            5 => disk.sectors[5][0] ^= 1,
            _ => unreachable!(),
        }
        let media = disk.sectors;
        let result = acknowledge_pair(&mut disk, &mut owner, owner_geometry(), |_, _| Ok(()));
        assert_eq!(
            disk.submitted,
            if change == 1 {
                [0, 3, 1, 5]
            } else {
                [0, 5, 1, 3]
            }
        );
        assert_eq!(disk.sectors, media);
        if change == 0 {
            assert_eq!(result, Ok(()));
            assert_eq!(
                owner.snapshot(),
                Snapshot {
                    slot: 0,
                    current: checkpoint(5, 13, &disk.sectors[5]),
                    previous: old.current,
                }
            );
            assert_eq!(
                owner.finish(),
                Ok(Counts {
                    writes: 2,
                    flushes: 2,
                    commits: 1
                })
            );
        } else {
            if change >= 4 {
                assert_eq!(result, Err(PairError::Rejected("native-peer")));
                let surviving =
                    recover(&mut SnapshotReads::new(&mut disk), &mut [0; WIDTH]).unwrap();
                assert_eq!(surviving.slot, (change - 4) as u8);
                assert_eq!(surviving.other, Err(CopyError::RootChecksum));
            } else {
                assert_eq!(result, Err(PairError::Rejected("native-final-flush-ack")));
            }
            stopped(&mut owner, old);
        }
    }
}

#[test]
fn final_flush_retains_the_first_transport_fault_and_stops_at_each_transfer() {
    // Enrolled nested profiles also inspect payload after both roots.
    let order = [0, 5, 1, 3, 4];
    for (position, &block) in order.iter().enumerate() {
        for transfer in [Err("transport-cause"), Ok(WIDTH - 1)] {
            let (mut disk, mut owner, old) = pending();
            let media = disk.sectors;
            disk.fault = Some((block, transfer));
            let result = acknowledge_pair(&mut disk, &mut owner, owner_geometry(), |device, _| {
                device
                    .read_blocks(4..5, &mut [0; WIDTH])
                    .map_err(|_| "profile-sector")?;
                Ok(())
            });
            assert_eq!(
                result,
                Err(match transfer {
                    Err(cause) => PairError::Device(cause),
                    Ok(_) => PairError::Rejected("native-final-read"),
                })
            );
            assert_eq!(disk.submitted, order[..=position]);
            assert_eq!(disk.sectors, media);
            stopped(&mut owner, old);
        }
    }
}

#[test]
fn final_flush_requires_profile_validation_even_for_an_exact_pair() {
    let (mut disk, mut owner, old) = pending();
    let result = acknowledge_pair(&mut disk, &mut owner, owner_geometry(), |_, _| {
        Err("native-checkpoint-identity")
    });
    assert_eq!(
        result,
        Err(PairError::Rejected("native-checkpoint-identity"))
    );
    assert_eq!(disk.submitted, [0, 5, 1, 3]);
    stopped(&mut owner, old);
}

#[test]
fn final_flush_checks_geometry_before_submitting_the_first_read() {
    let (mut disk, mut owner, old) = pending();
    let wrong = super::Geometry::new(WIDTH as u32, BLOCKS + 1).unwrap();
    let result = acknowledge_pair(&mut disk, &mut owner, wrong, |_, _| unreachable!());
    assert_eq!(result, Err(PairError::Rejected("native-geometry")));
    assert!(disk.submitted.is_empty());
    stopped(&mut owner, old);
}
