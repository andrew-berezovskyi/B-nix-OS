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
            root_checksum: crc32(&self.blocks[root]),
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
        Err(FormatError::Header)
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
        root_checksum: crc32(&[9; 4096]),
    };
    checkpoint.encode(geometry, &mut sector).unwrap();
    assert_eq!(Checkpoint::decode(geometry, &sector), Ok(checkpoint));
    assert!(sector[usize::from(HEADER)..].iter().all(|&byte| byte == 0));
}
