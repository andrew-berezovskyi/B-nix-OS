//! Exercise real checkpoint recovery with an in-memory native partition trace.

use super::SnapshotReads;
use super::{Geometry, WIDTH, checkpoint, extent, root};
use bnix_gpt::block::BlockDevice;
use bnix_rootfs::{CopyError, RecoveryError, recover};
use core::ops::Range;

struct Partition {
    geometry: Geometry,
    sectors: [[u8; WIDTH]; 4],
    submitted: Vec<u64>,
    fault: Option<(u64, Result<usize, &'static str>)>,
}

impl Partition {
    fn new(blocks: u64) -> Self {
        let geometry = Geometry::new(WIDTH as u32, blocks).unwrap();
        let mut sectors = [[0; WIDTH]; 4];
        for (slot, generation) in [(0, 7), (1, 12)] {
            let lba = slot + 2;
            let sector = root(geometry, lba, &[extent(4, 5)], &[extent(8, 9)]);
            checkpoint(lba, generation, &sector)
                .encode(geometry, &mut sectors[slot as usize])
                .unwrap();
            sectors[lba as usize] = sector;
        }
        Self {
            geometry,
            sectors,
            submitted: Vec::new(),
            fault: None,
        }
    }
}

impl BlockDevice for Partition {
    type Error = &'static str;

    fn geometry(&self) -> Geometry {
        self.geometry
    }

    fn read_blocks(&mut self, range: Range<u64>, output: &mut [u8]) -> Result<usize, Self::Error> {
        assert_eq!(range.end, range.start + 1);
        self.submitted.push(range.start);
        output.copy_from_slice(&self.sectors[range.start as usize]);
        if let Some((lba, completion)) = self.fault
            && range.start == lba
        {
            return completion;
        }
        Ok(output.len())
    }
}

#[test]
fn native_snapshot_stops_physical_fallback_after_checkpoint_or_root_io_failure() {
    for blocks in [1984, 69_632] {
        for lba in [0, 2] {
            for completion in [Err("transport"), Ok(WIDTH - 1)] {
                let mut partition = Partition::new(blocks);
                partition.fault = Some((lba, completion));
                let first = match completion {
                    Err(error) => CopyError::Device(Some(error)),
                    Ok(actual) => CopyError::TransferLength {
                        expected: WIDTH,
                        actual,
                    },
                };
                assert_eq!(
                    recover(&mut SnapshotReads::new(&mut partition), &mut [0; WIDTH]),
                    Err(RecoveryError::BothInvalid(first, CopyError::Device(None)))
                );
                assert_eq!(
                    partition.submitted,
                    if lba == 0 { &[0][..] } else { &[0, 2] }
                );
            }
        }
    }
}

#[test]
fn native_snapshot_complete_bad_root_checksum_still_reads_peer() {
    for blocks in [1984, 69_632] {
        let mut partition = Partition::new(blocks);
        partition.sectors[2][0] ^= 1;
        let state = recover(&mut SnapshotReads::new(&mut partition), &mut [0; WIDTH]).unwrap();
        assert_eq!(state.slot, 1);
        assert_eq!(state.checkpoint, checkpoint(3, 12, &partition.sectors[3]));
        assert_eq!(state.other, Err(CopyError::RootChecksum));
        assert_eq!(partition.submitted, [0, 2, 1, 3]);
    }
}
