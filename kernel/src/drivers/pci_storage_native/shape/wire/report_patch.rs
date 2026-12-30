//! Link each proposed report page to the original 8/7 physical contents.
//! All LBAs are partition-relative. Only the two boundary sectors are in
//! scope; prior independent metadata and full-payload checks remain necessary.

#[cfg(test)]
use super::verify;
use super::{BlockDevice, WIDTH};

const BAD: &str = "combined-report-source";

const HALF: usize = 16 * 1024 * 1024;
const PATCH: &[u8; 5] = b"RANGE";

// The logical first half is above the second on disk. The last sector of
// [70000, 102768) precedes the first sector of [2000, 34768) in file order.
fn mapping(destination: u64) -> Result<(u64, usize), &'static str> {
    match destination {
        1105 => Ok((102767, HALF - WIDTH)),
        1106 => Ok((2000, HALF)),
        _ => Err(BAD),
    }
}

fn original(position: usize) -> u8 {
    (position * 31 + position / 257 * 17 + position / 1_048_576 * 113) as u8
}

fn overlay(start: usize, sector: &mut [u8; WIDTH]) {
    if start < HALF {
        sector[WIDTH - 2..].copy_from_slice(&PATCH[..2]);
    } else {
        sector[..3].copy_from_slice(&PATCH[2..]);
    }
}

/// Independent canonical admission of a proposed page, without media access.
pub(in super::super) fn expected(
    destination: u64,
    sector: &mut [u8; WIDTH],
) -> Result<(), &'static str> {
    let (_, start) = mapping(destination)?;
    for (offset, byte) in sector.iter_mut().enumerate() {
        *byte = original(start + offset);
    }
    overlay(start, sector);
    Ok(())
}

/// Read the retained physical page and check all original bytes, including
/// those about to be replaced. Only then overlay the edit in caller scratch.
/// This is also usable on a clean pre-staging device with no candidate pages.
pub(super) fn project(
    device: &mut impl BlockDevice,
    destination: u64,
    sector: &mut [u8; WIDTH],
) -> Result<(), &'static str> {
    let (source, start) = mapping(destination)?;
    if device
        .read_blocks(source..source + 1, sector)
        .map_err(|_| "combined-read")?
        != WIDTH
    {
        return Err("combined-read");
    }
    if sector
        .iter()
        .enumerate()
        .any(|(offset, &byte)| byte != original(start + offset))
    {
        return Err(BAD);
    }
    overlay(start, sector);
    Ok(())
}

/// Check both immutable inputs on a clean tree. Only the two report sectors
/// are read. The projected boundary is compared in scratch and discarded.
/// A caller must first establish the exact generation-eight report mapping.
#[inline(never)]
pub(in super::super) fn preflight(device: &mut impl BlockDevice) -> Result<(), &'static str> {
    let mut projected = [0; WIDTH];
    let mut oracle = [0; WIDTH];
    for destination in [1105, 1106] {
        project(device, destination, &mut projected)?;
        expected(destination, &mut oracle)?;
        if projected != oracle {
            return Err(BAD);
        }
    }
    Ok(())
}

/// Compare actual staged bytes with the projections just before slot zero is
/// considered. No writable transport, slot reservation or acknowledgement.
#[cfg(test)]
pub(super) fn verify_staged(
    device: &mut impl BlockDevice,
    sector: &mut [u8; WIDTH],
) -> Result<(), &'static str> {
    for destination in [1105, 1106] {
        project(device, destination, sector)?;
        verify(device, destination, sector)?;
    }
    Ok(())
}

// The original and staged images below are tiny read-only windows. The
// separate mounted fixture exercises this same comparison on real planner
// output after the first sync.
#[cfg(test)]
mod tests {
    use super::*;
    use core::ops::Range;

    const SEQUENCE: [u64; 4] = [102767, 1105, 2000, 1106];

    struct Pages {
        bytes: [[u8; WIDTH]; 4],
        reads: Vec<u64>,
        short: Option<u64>,
    }

    impl Pages {
        fn clean() -> Self {
            let mut bytes = [[0; WIDTH]; 4];
            for (side, offset) in [HALF - WIDTH, HALF].into_iter().enumerate() {
                for (i, byte) in bytes[side * 2].iter_mut().enumerate() {
                    *byte = original(offset + i);
                }
                expected(1105 + side as u64, &mut bytes[side * 2 + 1]).unwrap();
            }
            Self {
                bytes,
                reads: Vec::new(),
                short: None,
            }
        }
    }

    impl BlockDevice for Pages {
        type Error = ();

        fn geometry(&self) -> bnix_gpt::Geometry {
            super::super::geometry()
        }

        fn read_blocks(&mut self, range: Range<u64>, output: &mut [u8]) -> Result<usize, ()> {
            let lba = range.start;
            assert_eq!(range.end, lba + 1);
            assert_eq!(output.len(), WIDTH);
            self.reads.push(lba);
            let index = SEQUENCE.iter().position(|&page| page == lba).ok_or(())?;
            output.copy_from_slice(&self.bytes[index]);
            // Even a correct-looking scratch sector cannot prove a complete
            // transfer if the callback reported fewer bytes.
            Ok(if self.short == Some(lba) {
                WIDTH - 1
            } else {
                WIDTH
            })
        }
    }

    #[test]
    fn combined_scale_report_source_projection_needs_only_the_two_physical_inputs() {
        let mut media = Pages::clean();
        let mut sector = [0; WIDTH];
        project(&mut media, 1105, &mut sector).unwrap();
        assert_eq!(sector, media.bytes[1]);
        assert_eq!(&sector[WIDTH - 2..], b"RA");
        project(&mut media, 1106, &mut sector).unwrap();
        assert_eq!(sector, media.bytes[3]);
        assert_eq!(&sector[..3], b"NGE");
        assert!(project(&mut media, 1107, &mut sector).is_err());
        assert_eq!(media.reads, [102767, 2000]);
        media.reads.clear();
        // A clean generation-eight image has no staged payload. Neither
        // candidate content nor bytes from the checkpoint slots are inputs.
        let saved = media.bytes;
        media.bytes[1].fill(0);
        media.bytes[3].fill(0);
        preflight(&mut media).unwrap();
        assert_eq!(media.reads, [102767, 2000]);
        media.bytes = saved;
        media.reads.clear();
        verify_staged(&mut media, &mut sector).unwrap();
        assert_eq!(media.reads, SEQUENCE);
    }

    #[test]
    fn combined_scale_report_source_must_match_even_under_the_replaced_bytes() {
        for (page, overlap) in [(0, WIDTH - 2..WIDTH), (2, 0..3)] {
            for offset in overlap {
                let mut media = Pages::clean();
                // The published file and its CRC would be identical. The
                // retained report must still recover its original bytes.
                media.bytes[page][offset] ^= 1;
                assert_eq!(preflight(&mut media), Err("combined-report-source"));
                assert_eq!(media.reads, [102767, 2000][..=page / 2]);
                media.reads.clear();
                assert_eq!(verify_staged(&mut media, &mut [0; WIDTH]), Err(BAD));
                assert_eq!(media.reads.last(), Some(&SEQUENCE[page]));
            }
            let mut media = Pages::clean();
            // A naive "copy then overlay" policy would accept these two
            // matching errors outside the five changed bytes.
            for side in [page, page + 1] {
                media.bytes[side][9] ^= 1;
            }
            assert_eq!(verify_staged(&mut media, &mut [0; WIDTH]), Err(BAD));
        }
    }

    #[test]
    fn combined_scale_report_binding_rejects_every_short_read_and_off_patch_byte() {
        for (position, lba) in SEQUENCE.into_iter().enumerate() {
            let mut media = Pages::clean();
            media.short = Some(lba);
            if position % 2 == 0 {
                assert_eq!(preflight(&mut media), Err("combined-read"));
                media.reads.clear();
            }
            let reason = if position % 2 == 0 {
                "combined-read"
            } else {
                super::super::BAD
            };
            assert_eq!(verify_staged(&mut media, &mut [0; WIDTH]), Err(reason));
            assert_eq!(media.reads, SEQUENCE[..=position]);
        }
        for page in [1, 3] {
            for offset in [0, 1, 2, 9, WIDTH - 3, WIDTH - 2, WIDTH - 1] {
                let mut media = Pages::clean();
                media.bytes[page][offset] ^= 1;
                assert_eq!(
                    verify_staged(&mut media, &mut [0; WIDTH]),
                    Err(super::super::BAD)
                );
                assert_eq!(media.reads.last(), Some(&SEQUENCE[page]));
            }
        }
    }
}
