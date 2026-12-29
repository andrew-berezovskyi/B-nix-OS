extern crate std;

use super::*;
use bnix_initramfs::crc32;
use std::vec::Vec;

const BYTES: usize = 512;
const SECTORS: usize = 8;
const VOLUME: [u8; 16] = [0xa8; 16];
const NEW: [u8; BYTES] = [0x7a; BYTES];
const NEW_LBA: u64 = 4;

fn planned_pair(disk: &mut Disk) -> crate::publication_guard::Snapshot {
    let recovered = recover(disk, &mut [0; BYTES]).unwrap();
    crate::publication_guard::Snapshot {
        slot: recovered.slot,
        current: recovered.checkpoint,
        previous: recovered.other.unwrap(),
    }
}

#[test]
fn staged_publication_refuses_changed_geometry_before_recovery() {
    let mut disk = Disk::new(8);
    let pair = planned_pair(&mut disk);
    let expected = Geometry::new(BYTES as u32, SECTORS as u64 + 1).unwrap();
    let mut scratch = [0xa5; BYTES];
    assert_eq!(
        publish_from(&mut disk, expected, pair, NEW_LBA, &NEW, &mut scratch),
        Err(Error::GeometryChanged)
    );
    assert_eq!(scratch, [0xa5; BYTES]);
    assert!(disk.mutation.is_empty());
    assert_eq!(disk.volatile, disk.stable);
}

#[test]
fn staged_publication_preserves_uncertain_peer_read_errors() {
    let mut disk = Disk::new(8);
    let geometry = disk.geometry();
    let pair = planned_pair(&mut disk);
    for (lba, short, error) in [
        (
            u64::from(pair.slot ^ 1),
            false,
            CopyError::Device("read interrupted"),
        ),
        (
            pair.previous.root_lba,
            true,
            CopyError::TransferLength {
                expected: BYTES,
                actual: BYTES - 1,
            },
        ),
    ] {
        disk.read_fault = Some((lba, short));
        assert_eq!(
            publish_from(&mut disk, geometry, pair, NEW_LBA, &NEW, &mut [0; BYTES]),
            Err(Error::AlternateUncertain(error))
        );
        assert!(disk.mutation.is_empty());
        assert_eq!(disk.volatile, disk.stable);
    }
}

#[test]
fn staged_publication_requires_the_exact_planned_pair() {
    let mut disk = Disk::new(8);
    let geometry = disk.geometry();
    let mut scratch = [0; BYTES];
    let pair = planned_pair(&mut disk);
    for change in 0..5 {
        disk.volatile = disk.stable;
        match change {
            0 => disk.volatile.swap(0, 1),
            1 => disk.volatile[1] = Disk::new(9).stable[1],
            2 => disk.volatile[0] = Disk::new(7).stable[0],
            3 => disk.volatile[0][0] ^= 1,
            _ => disk.volatile[3][0] ^= 1,
        }
        let before = disk.volatile;
        assert_eq!(
            publish_from(&mut disk, geometry, pair, NEW_LBA, &NEW, &mut scratch),
            Err(Error::SnapshotChanged)
        );
        assert!(disk.mutation.is_empty());
        assert_eq!(disk.volatile, before);
    }
    disk.volatile = disk.stable;
    let result = publish_from(&mut disk, geometry, pair, NEW_LBA, &NEW, &mut scratch).unwrap();
    assert_eq!(result.slot, 0);
    assert_eq!(result.checkpoint.generation.get(), 9);
    assert_eq!(
        disk.mutation,
        [Op::Write(NEW_LBA), Op::Flush, Op::Write(0), Op::Flush]
    );
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Op {
    Write(u64),
    Flush,
}

#[derive(Clone, Copy)]
enum Cut {
    Before,
    After,
    PersistPrefix(usize),
    Short,
}

struct Disk {
    stable: [[u8; BYTES]; SECTORS],
    volatile: [[u8; BYTES]; SECTORS],
    mutation: Vec<Op>,
    cut: Option<(usize, Cut)>,
    read_fault: Option<(u64, bool)>,
}

impl Disk {
    fn new(newest: u64) -> Self {
        let mut stable = [[0; BYTES]; SECTORS];
        stable[2].fill(0x42);
        stable[3].fill(0x63);
        for (slot, generation) in [newest - 1, newest].into_iter().enumerate() {
            let root_index = slot + 2;
            let checkpoint = Checkpoint {
                volume: VOLUME,
                generation: generation.try_into().unwrap(),
                root_lba: root_index as u64,
                root_checksum: root_checksum(&stable[root_index]),
            };
            checkpoint
                .encode(
                    Geometry::new(BYTES as u32, SECTORS as u64).unwrap(),
                    &mut stable[slot],
                )
                .unwrap();
        }
        Self {
            volatile: stable,
            stable,
            mutation: Vec::new(),
            cut: None,
            read_fault: None,
        }
    }

    fn step(&mut self, op: Op) -> Option<Cut> {
        let index = self.mutation.len();
        self.mutation.push(op);
        self.cut
            .filter(|&(wanted, _)| index == wanted)
            .map(|(_, cut)| cut)
    }

    fn reopen(&mut self) {
        self.volatile = self.stable;
        self.cut = None;
        self.read_fault = None;
        self.mutation.clear();
    }
}

impl BlockDevice for Disk {
    type Error = &'static str;

    fn geometry(&self) -> Geometry {
        Geometry::new(BYTES as u32, SECTORS as u64).unwrap()
    }

    fn read_blocks(
        &mut self,
        lbas: core::ops::Range<u64>,
        sector: &mut [u8],
    ) -> Result<usize, Self::Error> {
        assert_eq!(sector.len(), BYTES);
        assert_eq!(lbas.end, lbas.start + 1);
        assert!(lbas.end <= SECTORS as u64);
        match self.read_fault {
            Some((lba, false)) if lba == lbas.start => Err("read interrupted"),
            Some((lba, true)) if lba == lbas.start => {
                sector[..BYTES - 1]
                    .copy_from_slice(&self.volatile[lbas.start as usize][..BYTES - 1]);
                Ok(BYTES - 1)
            }
            _ => {
                sector.copy_from_slice(&self.volatile[lbas.start as usize]);
                Ok(BYTES)
            }
        }
    }
}

impl WritableBlockDevice for Disk {
    fn write_block(&mut self, lba: u64, sector: &[u8]) -> Result<usize, Self::Error> {
        assert_eq!(sector.len(), BYTES);
        let cut = self.step(Op::Write(lba));
        let index = lba as usize;
        match cut {
            Some(Cut::Before) => Err("cut"),
            Some(Cut::PersistPrefix(bytes)) => {
                self.stable[index][..bytes].copy_from_slice(&sector[..bytes]);
                self.volatile[index][..bytes].copy_from_slice(&sector[..bytes]);
                Err("cut")
            }
            Some(Cut::Short) => {
                self.volatile[index][..BYTES - 1].copy_from_slice(&sector[..BYTES - 1]);
                Ok(BYTES - 1)
            }
            Some(Cut::After) => {
                self.volatile[index].copy_from_slice(sector);
                Err("cut")
            }
            None => {
                self.volatile[index].copy_from_slice(sector);
                Ok(BYTES)
            }
        }
    }

    fn flush(&mut self) -> Result<(), Self::Error> {
        match self.step(Op::Flush) {
            Some(Cut::Before) => Err("cut"),
            Some(Cut::After) => {
                self.stable = self.volatile;
                Err("cut")
            }
            Some(Cut::PersistPrefix(_) | Cut::Short) => unreachable!("write-only fault"),
            None => {
                self.stable = self.volatile;
                Ok(())
            }
        }
    }
}

const OPS: [Op; 4] = [Op::Write(NEW_LBA), Op::Flush, Op::Write(0), Op::Flush];

#[test]
fn refuses_alternate_records_that_cannot_be_interpreted() {
    let mut versioned = Disk::new(7);
    versioned.stable[0][8..10].copy_from_slice(&2_u16.to_le_bytes());
    let checksum = crc32(&versioned.stable[0][..60]);
    versioned.stable[0][60..64].copy_from_slice(&checksum.to_le_bytes());
    versioned.reopen();
    assert_eq!(
        publish(&mut versioned, NEW_LBA, &NEW, &mut [0; BYTES]),
        Err(Error::AlternateUncertain(CopyError::Format(
            FormatError::UnsupportedVersion(2)
        )))
    );
    assert!(versioned.mutation.is_empty());

    let mut resized = Disk::new(7);
    resized.stable[0][16..24].copy_from_slice(&((SECTORS as u64) + 1).to_le_bytes());
    let checksum = crc32(&resized.stable[0][..60]);
    resized.stable[0][60..64].copy_from_slice(&checksum.to_le_bytes());
    resized.reopen();
    assert_eq!(
        publish(&mut resized, NEW_LBA, &NEW, &mut [0; BYTES]),
        Err(Error::AlternateUncertain(CopyError::Format(
            FormatError::Geometry
        )))
    );
    assert!(resized.mutation.is_empty());
}

#[test]
fn mixed_legacy_and_current_records_cannot_publish() {
    let mut disk = Disk::new(2);
    let legacy_root = disk.stable[2];
    crate::tests::encode_legacy_checksum(&mut disk.stable[0], &legacy_root);
    disk.reopen();
    let before = disk.stable;
    let recovered = recover(&mut disk, &mut [0; BYTES]).unwrap();
    assert_eq!(recovered.slot, 1);
    assert_eq!(
        recovered.other,
        Err(CopyError::Format(FormatError::UnsupportedVersion(0)))
    );
    assert_eq!(
        publish(&mut disk, NEW_LBA, &NEW, &mut [0; BYTES]),
        Err(Error::AlternateUncertain(CopyError::Format(
            FormatError::UnsupportedVersion(0)
        )))
    );
    assert!(disk.mutation.is_empty());
    assert_eq!(disk.stable, before);
}

#[test]
fn publishes_exact_sequence_and_retains_both_old_roots() {
    let mut disk = Disk::new(2);
    let old = disk.stable;
    let mut scratch = [0; BYTES];
    let published = publish(&mut disk, NEW_LBA, &NEW, &mut scratch).unwrap();
    assert_eq!(disk.mutation, OPS);
    assert_eq!(disk.stable[1..4], old[1..4]);
    assert_eq!(disk.stable[NEW_LBA as usize], NEW);
    assert_eq!(disk.stable[5..], old[5..]);
    assert_eq!(published.slot, 0);
    assert_eq!(published.checkpoint.generation.get(), 3);
    assert_eq!(published.checkpoint.volume, VOLUME);
    assert_eq!(published.checkpoint.root_checksum, root_checksum(&NEW));
    disk.reopen();
    let recovered = recover(&mut disk, &mut scratch).unwrap();
    assert_eq!(recovered.checkpoint, published.checkpoint);
    assert_eq!(recovered.other.unwrap().root_lba, 3);
}

#[test]
fn cuts_before_and_after_each_operation_only_select_a_durable_root() {
    let phases = [
        Phase::RootWrite,
        Phase::RootFlush,
        Phase::CheckpointWrite,
        Phase::CheckpointFlush,
    ];
    for (index, phase) in phases.into_iter().enumerate() {
        for cut in [Cut::Before, Cut::After] {
            let mut disk = Disk::new(2);
            let old = disk.stable;
            disk.cut = Some((index, cut));
            let mut scratch = [0; BYTES];
            assert_eq!(
                publish(&mut disk, NEW_LBA, &NEW, &mut scratch),
                Err(Error::Device {
                    phase,
                    error: "cut"
                }),
            );
            assert_eq!(disk.mutation, OPS[..=index]);
            assert_eq!(disk.stable[1..4], old[1..4]);
            disk.reopen();
            let recovered = recover(&mut disk, &mut scratch).unwrap();
            if index == 3 && matches!(cut, Cut::After) {
                assert_eq!(
                    (recovered.slot, recovered.checkpoint.generation.get()),
                    (0, 3)
                );
                assert_eq!(disk.stable[NEW_LBA as usize], NEW);
            } else {
                assert_eq!(
                    (recovered.slot, recovered.checkpoint.generation.get()),
                    (1, 2)
                );
                assert_eq!(recovered.checkpoint.root_lba, 3);
            }
        }
    }
}

#[test]
fn partial_or_complete_unacknowledged_writes_recover_old_or_new() {
    let mut scratch = [0; BYTES];
    for (index, phase) in [(0, Phase::RootWrite), (2, Phase::CheckpointWrite)] {
        // Sweep every prefix length, including a write that landed in full
        // before its transport returned an ambiguous error.
        for bytes in 0..=BYTES {
            let mut disk = Disk::new(2);
            disk.cut = Some((index, Cut::PersistPrefix(bytes)));
            assert_eq!(
                publish(&mut disk, NEW_LBA, &NEW, &mut scratch),
                Err(Error::Device {
                    phase,
                    error: "cut"
                })
            );
            assert_eq!(disk.mutation, OPS[..=index]);
            disk.reopen();
            let recovered = recover(&mut disk, &mut scratch).unwrap();
            match recovered.checkpoint.generation.get() {
                2 => assert_eq!(recovered.checkpoint.root_lba, 3),
                3 if index == 2 => {
                    assert_eq!(recovered.checkpoint.root_lba, NEW_LBA);
                    assert_eq!(disk.stable[NEW_LBA as usize], NEW);
                }
                other => panic!("unexpected generation {other}"),
            }
        }
        let mut disk = Disk::new(2);
        disk.cut = Some((index, Cut::Short));
        assert_eq!(
            publish(&mut disk, NEW_LBA, &NEW, &mut scratch),
            Err(Error::TransferLength {
                phase,
                expected: BYTES,
                actual: BYTES - 1
            })
        );
        assert_eq!(disk.mutation, OPS[..=index]);
        disk.reopen();
        assert_eq!(
            recover(&mut disk, &mut scratch)
                .unwrap()
                .checkpoint
                .generation
                .get(),
            2
        );
    }
}

#[test]
fn corruption_of_new_active_checkpoint_recovers_the_preserved_former_root() {
    let mut disk = Disk::new(2);
    let mut scratch = [0; BYTES];
    let published = publish(&mut disk, NEW_LBA, &NEW, &mut scratch).unwrap();
    disk.stable[usize::from(published.slot)][60] ^= 1;
    disk.reopen();
    let old = recover(&mut disk, &mut scratch).unwrap();
    assert_eq!((old.slot, old.checkpoint.generation.get()), (1, 2));
    assert_eq!(old.checkpoint.root_lba, 3);
    assert_eq!(old.other, Err(CopyError::Format(FormatError::Checksum)));
    let repaired = publish(&mut disk, 5, &NEW, &mut scratch).unwrap();
    assert_eq!((repaired.slot, repaired.checkpoint.root_lba), (0, 5));
    assert_eq!(disk.stable[3], [0x63; BYTES]);
}

#[test]
fn invalid_extent_overflow_and_ambiguous_reads_make_no_writes() {
    let mut disk = Disk::new(2);
    let mut scratch = [0; BYTES];
    for protected in [2, 3] {
        assert_eq!(
            publish(&mut disk, protected, &NEW, &mut scratch),
            Err(Error::RootInUse)
        );
    }
    for invalid in [0, 1, SECTORS as u64, u64::MAX] {
        assert_eq!(
            publish(&mut disk, invalid, &NEW, &mut scratch),
            Err(Error::Format(FormatError::RootLba))
        );
    }
    assert_eq!(
        publish(&mut disk, NEW_LBA, &NEW[..BYTES - 1], &mut scratch),
        Err(Error::RootSize)
    );
    assert_eq!(
        publish(&mut disk, NEW_LBA, &NEW, &mut scratch[..BYTES - 1]),
        Err(Error::ScratchSize)
    );
    assert!(disk.mutation.is_empty());

    for (lba, short) in [(0, false), (1, false), (2, true), (3, true)] {
        disk.read_fault = Some((lba, short));
        let error = if short {
            CopyError::TransferLength {
                expected: BYTES,
                actual: BYTES - 1,
            }
        } else {
            CopyError::Device("read interrupted")
        };
        assert_eq!(
            publish(&mut disk, NEW_LBA, &NEW, &mut scratch),
            Err(Error::AlternateUncertain(error))
        );
        assert!(disk.mutation.is_empty());
    }
    let mut exhausted = Disk::new(u64::MAX);
    assert_eq!(
        publish(&mut exhausted, NEW_LBA, &NEW, &mut scratch),
        Err(Error::GenerationExhausted)
    );
    assert!(exhausted.mutation.is_empty());
}

#[test]
fn conflicting_or_unrecoverable_checkpoint_pair_cannot_start_writing() {
    let mut scratch = [0; BYTES];
    let mut disk = Disk::new(2);
    let geometry = disk.geometry();
    let foreign = Checkpoint {
        volume: [0xa9; 16],
        generation: 2.try_into().unwrap(),
        root_lba: 3,
        root_checksum: root_checksum(&disk.stable[3]),
    };
    foreign.encode(geometry, &mut disk.stable[1]).unwrap();
    disk.reopen();
    assert_eq!(
        publish(&mut disk, NEW_LBA, &NEW, &mut scratch),
        Err(Error::Recovery(RecoveryError::Conflict))
    );
    assert!(disk.mutation.is_empty());

    disk.stable[0][0] = 0;
    disk.stable[1][0] = 0;
    disk.reopen();
    assert_eq!(
        publish(&mut disk, NEW_LBA, &NEW, &mut scratch),
        Err(Error::Recovery(RecoveryError::BothInvalid(
            CopyError::Format(FormatError::Header),
            CopyError::Format(FormatError::Header),
        )))
    );
    assert!(disk.mutation.is_empty());
}
