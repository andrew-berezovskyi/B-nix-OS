use super::*;
use core::ops::Range;

const SECTOR: usize = 512;

struct Disk {
    blocks: [[u8; SECTOR]; 8],
    short_lba: Option<u64>,
}

impl Disk {
    fn new() -> Self {
        Self {
            blocks: [[0; SECTOR]; 8],
            short_lba: None,
        }
    }

    fn install(
        &mut self,
        slot: usize,
        generation: u64,
        root: usize,
        volume: [u8; 16],
    ) -> Checkpoint {
        self.blocks[root].fill(root as u8);
        let checkpoint = Checkpoint {
            volume,
            generation: generation.try_into().unwrap(),
            root_lba: root as u64,
            root_checksum: root_checksum(&self.blocks[root]),
        };
        checkpoint
            .encode(self.geometry(), &mut self.blocks[slot])
            .unwrap();
        checkpoint
    }
}

impl BlockDevice for Disk {
    type Error = ();

    fn geometry(&self) -> Geometry {
        Geometry::new(SECTOR as u32, self.blocks.len() as u64).unwrap()
    }

    fn read_blocks(&mut self, lbas: Range<u64>, data: &mut [u8]) -> Result<usize, Self::Error> {
        assert_eq!(lbas.end - lbas.start, 1);
        assert_eq!(data.len(), SECTOR);
        data.copy_from_slice(&self.blocks[lbas.start as usize]);
        if self.short_lba == Some(lbas.start) {
            Ok(SECTOR - 1)
        } else {
            Ok(SECTOR)
        }
    }
}

#[test]
fn later_generation_wins_only_after_its_root_sector_passes() {
    let mut disk = Disk::new();
    let first = disk.install(0, 1, 2, [1; 16]);
    let next = disk.install(1, 2, 3, [1; 16]);
    let mut scratch = [0; SECTOR];
    assert_eq!(
        recover(&mut disk, &mut scratch),
        Ok(Recovered {
            slot: 1,
            checkpoint: next,
            other: Ok(first)
        })
    );
    disk.blocks[3][248] = 0;
    assert_eq!(
        recover(&mut disk, &mut scratch),
        Ok(Recovered {
            slot: 0,
            checkpoint: first,
            other: Err(CopyError::RootChecksum)
        })
    );
}

#[test]
fn torn_header_and_short_root_reads_remain_distinct() {
    let mut disk = Disk::new();
    disk.install(0, 1, 2, [1; 16]);
    disk.install(1, 2, 3, [1; 16]);
    disk.blocks[1][51] ^= 1;
    disk.short_lba = Some(2);
    assert_eq!(
        recover(&mut disk, &mut [0; SECTOR]),
        Err(RecoveryError::BothInvalid(
            CopyError::TransferLength {
                expected: SECTOR,
                actual: SECTOR - 1
            },
            CopyError::Format(FormatError::Checksum)
        ))
    );
    assert_eq!(
        recover(&mut disk, &mut [0; SECTOR - 1]),
        Err(RecoveryError::ScratchSize)
    );
}

#[test]
fn rejects_disagreeing_volume_and_equal_generation_with_different_root() {
    let mut disk = Disk::new();
    let mut scratch = [0; SECTOR];
    disk.install(0, 1, 2, [1; 16]);
    disk.install(1, 2, 3, [2; 16]);
    assert_eq!(
        recover(&mut disk, &mut scratch),
        Err(RecoveryError::Conflict)
    );
    disk.install(1, 1, 3, [1; 16]);
    assert_eq!(
        recover(&mut disk, &mut scratch),
        Err(RecoveryError::Conflict)
    );
}

#[test]
fn rejects_wrong_geometry_checkpoint_area_and_padding() {
    let mut disk = Disk::new();
    let checkpoint = disk.install(0, 9, 7, [1; 16]);
    let bytes = &mut [0; SECTOR];
    assert_eq!(
        Checkpoint {
            root_lba: 1,
            ..checkpoint
        }
        .encode(disk.geometry(), bytes),
        Err(FormatError::RootLba)
    );
    assert_eq!(
        Checkpoint::decode(Geometry::new(SECTOR as u32, 9).unwrap(), &disk.blocks[0]),
        Err(FormatError::Geometry)
    );
    disk.blocks[0][SECTOR - 1] = 1;
    assert_eq!(
        Checkpoint::decode(disk.geometry(), &disk.blocks[0]),
        Err(FormatError::Layout)
    );
}

#[test]
fn round_trips_a_4096_byte_checkpoint_sector() {
    let geometry = Geometry::new(4096, 24).unwrap();
    let mut sector = [0xff; 4096];
    let checkpoint = Checkpoint {
        volume: [3; 16],
        generation: NonZeroU64::new(5).unwrap(),
        root_lba: 23,
        root_checksum: root_checksum(&[9; 4096]),
    };
    checkpoint.encode(geometry, &mut sector).unwrap();
    assert_eq!(Checkpoint::decode(geometry, &sector), Ok(checkpoint));
    assert!(sector[usize::from(HEADER)..].iter().all(|&byte| byte == 0));
}

#[test]
fn crc32c_standard_vector() {
    assert_eq!(root_checksum(b"123456789"), 0xe306_9283);
    assert_eq!(root_checksum(b""), 0);
}

#[test]
fn same_layout_typed_root_change_recovers_older_checkpoint() {
    use crate::{space::Extent, volume};

    let mut disk = Disk::new();
    let earlier = disk.install(0, 1, 2, [1; 16]);
    let later = disk.install(1, 2, 3, [1; 16]);
    let root = volume::RootDirectory {
        inode: NonZeroU64::MIN,
        uid: 1001,
        gid: 2002,
        mode: 0o750,
    };
    let geometry = disk.geometry();
    let leaves = [Extent { start: 4, end: 5 }];
    let expected_index = [Extent { start: 5, end: 6 }];
    let other_index = [Extent { start: 6, end: 7 }];
    let mut expected = [0; SECTOR];
    volume::encode(geometry, 3, root, &leaves, &expected_index, &mut expected).unwrap();
    volume::encode(
        geometry,
        3,
        root,
        &leaves,
        &other_index,
        &mut disk.blocks[3],
    )
    .unwrap();
    assert!(volume::Root::parse(geometry, 3, &expected).is_ok());
    assert!(volume::Root::parse(geometry, 3, &disk.blocks[3]).is_ok());
    assert_ne!(expected, disk.blocks[3]);
    assert_eq!(crc32(&expected), crc32(&disk.blocks[3]));
    assert_ne!(root_checksum(&expected), root_checksum(&disk.blocks[3]));

    Checkpoint {
        root_checksum: root_checksum(&expected),
        ..later
    }
    .encode(geometry, &mut disk.blocks[1])
    .unwrap();
    assert_eq!(
        recover(&mut disk, &mut [0; SECTOR]),
        Ok(Recovered {
            slot: 0,
            checkpoint: earlier,
            other: Err(CopyError::RootChecksum)
        })
    );
}

pub(crate) fn encode_legacy_checksum(record: &mut [u8], root: &[u8]) {
    record[8..10].copy_from_slice(&0_u16.to_le_bytes());
    record[56..60].copy_from_slice(&crc32(root).to_le_bytes());
    let header = crc32(&record[..60]);
    record[60..64].copy_from_slice(&header.to_le_bytes());
}

#[test]
fn recognizable_legacy_pair_is_not_recovered() {
    let mut disk = Disk::new();
    disk.install(0, 1, 2, [1; 16]);
    disk.install(1, 2, 3, [1; 16]);
    let first_root = disk.blocks[2];
    let second_root = disk.blocks[3];
    encode_legacy_checksum(&mut disk.blocks[0], &first_root);
    encode_legacy_checksum(&mut disk.blocks[1], &second_root);
    assert_eq!(
        recover(&mut disk, &mut [0; SECTOR]),
        Err(RecoveryError::BothInvalid(
            CopyError::Format(FormatError::UnsupportedVersion(0)),
            CopyError::Format(FormatError::UnsupportedVersion(0)),
        ))
    );
}
