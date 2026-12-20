//! Ordinary native ENOSPC and immutable reopening of the exact full fixture.

use super::{
    FIRST_FILE_DESCRIPTOR, REPORT, close, create, file_access, open, open_access, payload_matches,
    read, seek, write,
};

const FILLER: &str = "/mnt/rootfs/filler";
const NEW: &str = "/mnt/rootfs/new";
const FILLER_SIZE: i64 = 1_010_688;

fn filler_matches(data: &[u8], offset: usize) -> bool {
    data.iter().enumerate().all(|(index, &byte)| {
        let position = offset + index;
        let lba = (10 + position / 512) as u8;
        let within = (position % 512) as u8;
        byte == lba.wrapping_mul(29).wrapping_add(within.wrapping_mul(17))
    })
}

fn filler_start_and_end(descriptor: u64) -> bool {
    let mut bytes = [0x23; 4];
    read(descriptor, &mut bytes) == 4
        && filler_matches(&bytes, 0)
        && seek(descriptor, 0, 1) == 4
        && filler_end(descriptor)
}

fn filler_end(descriptor: u64) -> bool {
    let mut bytes = [0x23; 4];
    seek(descriptor, -4, 2) == FILLER_SIZE - 4
        && read(descriptor, &mut bytes) == 4
        && filler_matches(&bytes, (FILLER_SIZE - 4) as usize)
        && seek(descriptor, 0, 1) == FILLER_SIZE
        && read(descriptor, &mut bytes) == 0
        && filler_matches(&bytes, (FILLER_SIZE - 4) as usize)
        && close(descriptor) == 0
}

pub(super) fn writable() -> bool {
    let first = FIRST_FILE_DESCRIPTOR;
    let peer = first + 1;
    let mut across = [0x23; 4];
    let mut beginning = [0x23; 6];
    open_access(REPORT, file_access::READ_WRITE) == first as i64
        && open(REPORT) == peer as i64
        && seek(first, 510, 0) == 510
        && seek(peer, 0, 1) == 0
        && write(first, b"full") == -28
        && seek(first, 0, 1) == 510
        && seek(peer, 0, 1) == 0
        && create(NEW, 0o640) == -28
        && open(NEW) == -2
        && seek(first, 0, 1) == 510
        && read(first, &mut across) == 4
        && payload_matches(&across, 510)
        && seek(first, 0, 1) == 514
        && read(peer, &mut beginning) == 6
        && payload_matches(&beginning, 0)
        && seek(peer, 0, 1) == 6
        && write(peer, b"no") == -9
        && seek(peer, 0, 1) == 6
        && close(first) == 0
        && close(peer) == 0
        && open_access(FILLER, file_access::READ_WRITE) == -13
        && open(FILLER) == first as i64
        && filler_start_and_end(first)
        && seek(first, 0, 1) == -9
}

pub(super) fn readonly() -> bool {
    let first = FIRST_FILE_DESCRIPTOR;
    let mut beginning = [0x23; 6];
    open_access(REPORT, file_access::READ_WRITE) == -30
        && create(NEW, 0o640) == -30
        && open(NEW) == -2
        && open(REPORT) == first as i64
        && read(first, &mut beginning) == 6
        && payload_matches(&beginning, 0)
        && seek(first, 0, 1) == 6
        && write(first, b"no") == -9
        && seek(first, 0, 1) == 6
        && close(first) == 0
        && open(FILLER) == first as i64
        && filler_end(first)
        && seek(first, 0, 1) == -9
}
