//! Descriptor layout shared by AP provisioning and masked idle verification.
//! The caller chooses the existing boot profile. Observation never loads a
//! descriptor, enables user entry, or authenticates a CPU by itself.

pub(super) type Table = [u64; 7];
pub(super) const LIMIT: u16 = (core::mem::size_of::<Table>() - 1) as u16;
pub(super) const TSS_BYTES: usize = 104;
pub(super) const TSS_SELECTOR: u16 = 0x28;

const KERNEL_CS: u16 = 0x08;
const KERNEL_SS: u16 = 0x10;
const TSS_INDEX: usize = TSS_SELECTOR as usize / 8;
const BUSY: u64 = 1 << 41;

/// Code and data are pre-accessed. Hardware loading a segment therefore
/// never needs to change the prefix. LTR sets Busy on the available TSS.
pub(super) fn provision(tss: u64, user_fixture: bool) -> Table {
    let low = (TSS_BYTES as u64 - 1)
        | ((tss & 0x00ff_ffff) << 16)
        | 0x0000_8900_0000_0000
        | ((tss & 0xff00_0000) << 32);
    [
        0,
        0x00af_9b00_0000_ffff,
        0x00cf_9300_0000_ffff,
        if user_fixture {
            0x00cf_f300_0000_ffff
        } else {
            0
        },
        if user_fixture {
            0x00af_fb00_0000_ffff
        } else {
            0
        },
        low,
        tss >> 32,
    ]
}

/// Only at the masked supervisor rendezvous or after its complete return.
/// During a live interrupt or privilege transition SS can legitimately be
/// null, so this is deliberately not a predicate for a running frame.
pub(super) fn parked(
    actual: Table,
    tss: u64,
    user_fixture: bool,
    limit: u16,
    selectors: [u16; 3],
) -> bool {
    let mut expected = provision(tss, user_fixture);
    expected[TSS_INDEX] |= BUSY;
    limit == LIMIT && selectors == [KERNEL_CS, KERNEL_SS, TSS_SELECTOR] && actual == expected
}

#[cfg(test)]
mod tests {
    use super::*;

    const ADDRESS: u64 = 0xffff_8123_4567_89a0;
    const LOCAL: [u16; 3] = [0x08, 0x10, 0x28];

    fn loaded(fixture: bool) -> Table {
        let mut table = provision(ADDRESS, fixture);
        table[5] |= 0x0000_0200_0000_0000;
        table
    }

    #[test]
    fn bootstrap_bytes_and_hardware_busy_transition_are_exact() {
        let table = provision(ADDRESS, false);
        assert_eq!(LIMIT, 55);
        assert_eq!(
            table,
            [
                0,
                0x00af_9b00_0000_ffff,
                0x00cf_9300_0000_ffff,
                0,
                0,
                0x4500_8967_89a0_0067,
                0xffff_8123,
            ]
        );
        assert!(!parked(table, ADDRESS, false, LIMIT, LOCAL));
        assert!(parked(loaded(false), ADDRESS, false, LIMIT, LOCAL));
    }

    #[test]
    fn fixture_slots_and_supervisor_only_slots_are_distinct() {
        let fixture = loaded(true);
        assert_eq!(fixture[3], 0x00cf_f300_0000_ffff);
        assert_eq!(fixture[4], 0x00af_fb00_0000_ffff);
        assert!(parked(fixture, ADDRESS, true, LIMIT, LOCAL));
        assert!(!parked(fixture, ADDRESS, false, LIMIT, LOCAL));
        assert!(!parked(loaded(false), ADDRESS, true, LIMIT, LOCAL));
    }

    #[test]
    fn exact_table_extent_tss_and_idle_selectors_are_required() {
        let table = loaded(false);
        for limit in [0, LIMIT - 1, LIMIT + 1, u16::MAX] {
            assert!(!parked(table, ADDRESS, false, limit, LOCAL));
        }
        for base in [ADDRESS + 64, ADDRESS + (1 << 32), ADDRESS + (1 << 24)] {
            assert!(!parked(table, base, false, LIMIT, LOCAL));
        }
        for selectors in [[0, 0x10, 0x28], [8, 0, 0x28], [8, 0x10, 0], [8, 0x10, 0x2b]] {
            assert!(!parked(table, ADDRESS, false, LIMIT, selectors));
        }
        for index in 0..table.len() {
            let mut changed = table;
            changed[index] ^= 1;
            assert!(!parked(changed, ADDRESS, false, LIMIT, LOCAL));
        }
    }
}
