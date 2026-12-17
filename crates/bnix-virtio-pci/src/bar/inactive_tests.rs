extern crate std;

use super::{assignment::with_temporary, *};

const ASSIGNED: [u32; BAR_COUNT] = [0, 0x8000_0000, 0, 0, 0x2000_000c, 1];
const FRESH: [u32; BAR_COUNT] = [0, 0, 0, 0, 12, 0];
const SAVED: u16 = 0x400;

struct Fixture {
    command: u16,
    command_writes: usize,
    words: [u32; BAR_COUNT],
    masks: [u32; BAR_COUNT],
    writes: std::vec::Vec<(u8, u32)>,
    broken_restore: Option<u8>,
    activity_after: Option<usize>,
}

impl Fixture {
    fn new(words: [u32; BAR_COUNT]) -> Self {
        Self {
            command: SAVED,
            command_writes: 0,
            words,
            masks: [0, 0xffff_f000, 0, 0, 0xffff_c00c, u32::MAX],
            writes: std::vec::Vec::new(),
            broken_restore: None,
            activity_after: None,
        }
    }
}

impl SizingIo for Fixture {
    fn command(&mut self) -> u16 {
        if self.activity_after == Some(self.writes.len()) {
            self.activity_after = None;
            return self.command | BUS_MASTER;
        }
        self.command
    }

    fn write_command(&mut self, command: u16) {
        self.command = command;
        self.command_writes += 1;
    }

    fn bar_word(&mut self, slot: u8) -> u32 {
        let index = usize::from(slot);
        if self.words[index] == u32::MAX {
            self.masks[index]
        } else {
            self.words[index]
        }
    }

    fn write_bar_word(&mut self, slot: u8, value: u32) {
        assert_eq!(self.command & DECODE_AND_MASTER, 0);
        self.writes.push((slot, value));
        if value == u32::MAX || self.broken_restore != Some(slot) {
            self.words[usize::from(slot)] = value;
        }
    }
}

fn header(words: [u32; BAR_COUNT]) -> [u8; 0x28] {
    let mut config = [0; 0x28];
    config[..4].copy_from_slice(&0x1042_1af4_u32.to_le_bytes());
    config[4..6].copy_from_slice(&SAVED.to_le_bytes());
    for (destination, word) in config[0x10..].chunks_exact_mut(4).zip(words) {
        destination.copy_from_slice(&word.to_le_bytes());
    }
    config
}

#[test]
fn inactive_measurement_preserves_every_word_and_never_writes_command() {
    let mut fixture = Fixture::new(ASSIGNED);
    let extents = size_inactive_assigned(&mut fixture, &header(ASSIGNED)).unwrap();
    assert_eq!(extents[1].unwrap().bytes, 4096);
    assert_eq!(extents[4].unwrap().bytes, 16384);
    assert_eq!(extents[4].unwrap().assignment.base(), 0x1_2000_0000);
    assert_eq!(fixture.words, ASSIGNED);
    assert_eq!(fixture.command, SAVED);
    assert_eq!(fixture.command_writes, 0);
    assert_eq!(
        fixture.writes,
        [
            (1, u32::MAX),
            (1, ASSIGNED[1]),
            (4, u32::MAX),
            (5, u32::MAX),
            (5, ASSIGNED[5]),
            (4, ASSIGNED[4])
        ]
    );
}

#[test]
fn rejects_command_decode_io_resources_and_stale_bars_without_a_write() {
    for (live, expected) in [
        (SAVED | 4, SizingError::BusMasterEnabled),
        (SAVED | 1, SizingError::DecodeEnabled),
        (SAVED | 2, SizingError::DecodeEnabled),
        (SAVED | 0x100, SizingError::CommandChanged),
    ] {
        let mut fixture = Fixture::new(ASSIGNED);
        fixture.command = live;
        assert_eq!(
            size_inactive_assigned(&mut fixture, &header(ASSIGNED)),
            Err(expected)
        );
        assert_eq!(fixture.command_writes, 0);
        assert!(fixture.writes.is_empty());
    }
    let mut io_words = ASSIGNED;
    io_words[0] = 0x1001;
    let mut fixture = Fixture::new(io_words);
    assert_eq!(
        size_inactive_assigned(&mut fixture, &header(io_words)),
        Err(SizingError::AssignedIo)
    );
    assert!(fixture.writes.is_empty());

    let mut fixture = Fixture::new(ASSIGNED);
    fixture.words[1] += 4096;
    assert_eq!(
        size_inactive_assigned(&mut fixture, &header(ASSIGNED)),
        Err(SizingError::StaleSnapshot)
    );
    assert!(fixture.writes.is_empty());
}

#[test]
fn invalid_mask_restores_both_halves_and_failed_readback_disallows_access() {
    let mut fixture = Fixture::new(ASSIGNED);
    fixture.masks[4] ^= 0x1000;
    assert_eq!(
        size_inactive_assigned(&mut fixture, &header(ASSIGNED)),
        Err(SizingError::InvalidMask { slot: 4 })
    );
    assert_eq!(fixture.words, ASSIGNED);
    assert_eq!(fixture.command_writes, 0);

    let mut fixture = Fixture::new(ASSIGNED);
    fixture.broken_restore = Some(5);
    assert_eq!(
        size_inactive_assigned(&mut fixture, &header(ASSIGNED)),
        Err(SizingError::BarRestore { slot: 5 })
    );
    assert_eq!(fixture.words[4], ASSIGNED[4]);
    assert_ne!(fixture.words[5], ASSIGNED[5]);
    assert_eq!(fixture.command_writes, 0);
}

#[test]
fn a_command_change_stops_all_further_bar_writes_even_when_the_bit_clears() {
    let mut fixture = Fixture::new(ASSIGNED);
    fixture.activity_after = Some(1);
    assert_eq!(
        size_inactive_assigned(&mut fixture, &header(ASSIGNED)),
        Err(SizingError::CommandChanged)
    );
    assert_eq!(fixture.writes, [(1, u32::MAX)]);
    assert_eq!(fixture.command_writes, 0);
}

#[test]
fn temporary_assignment_stops_rollback_after_measurement_observes_command_activity() {
    let mut fixture = Fixture::new(FRESH);
    let fresh = header(FRESH);
    let sizes = size_unassigned_memory(&mut fixture, &fresh).unwrap();
    assert_eq!(fixture.command_writes, 0);
    fixture.writes.clear();
    fixture.activity_after = Some(4);
    let mut bridge = [0; 0x30];
    bridge[..4].copy_from_slice(&0x000c_1b36_u32.to_le_bytes());
    bridge[4] = 2;
    bridge[10..12].copy_from_slice(&[4, 6]);
    bridge[14] = 1;
    bridge[0x20..0x24].copy_from_slice(&0x8000_8000_u32.to_le_bytes());
    bridge[0x24..0x28].copy_from_slice(&0x2001_2001_u32.to_le_bytes());
    bridge[0x28..0x2c].copy_from_slice(&1_u32.to_le_bytes());
    bridge[0x2c..0x30].copy_from_slice(&1_u32.to_le_bytes());
    let windows = crate::bridge::decode(&bridge).unwrap();
    let result = with_temporary(&mut fixture, &fresh, sizes, windows, |lease, _| {
        assert_eq!(
            lease.measure_assigned(&header(ASSIGNED)),
            Err(SizingError::CommandChanged)
        );
        assert_eq!(
            lease.check_decode_off(),
            Err(assignment::Error::CommandChanged)
        );
    });
    assert_eq!(result, Err(assignment::Error::CommandChanged));
    assert_eq!(
        fixture.writes,
        [
            (1, ASSIGNED[1]),
            (4, ASSIGNED[4]),
            (5, ASSIGNED[5]),
            (1, u32::MAX)
        ]
    );
    assert_eq!(fixture.command_writes, 0);
}
