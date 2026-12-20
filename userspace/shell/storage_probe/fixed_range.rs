//! Exact ordinary fixed-range fixture workload and immutable reopen check.

use super::{
    FIRST_FILE_DESCRIPTOR, NESTED, NESTED_CREATED, NESTED_RENAMED, SIBLING,
    close, create, file_access, file_remove, open, open_access, payload_matches, read, remove,
    rename, seek, sibling_preserved, write,
};

const OFFSET: i64 = 75;
const PATCH: &[u8; 5] = b"RANGE";

pub(super) fn exercise() -> bool {
    let first = FIRST_FILE_DESCRIPTOR;
    let peer = first + 1;
    let mut before = [0; 5];
    let mut after = [0; 5];
    let mut observed = [0; 5];
    let mut tail = [0; 2];
    open_access(SIBLING, file_access::READ_WRITE) == -95
        && open_access(NESTED, file_access::READ_WRITE) == first as i64
        && open(NESTED) == peer as i64
        && seek(first, OFFSET, 0) == OFFSET
        && read(first, &mut before) == 5
        && payload_matches(&before, OFFSET as usize)
        && seek(first, OFFSET - 1, 0) == OFFSET - 1
        && write(first, PATCH) == -95
        && seek(first, 0, 1) == OFFSET - 1
        && seek(first, OFFSET, 0) == OFFSET
        && seek(peer, OFFSET, 0) == OFFSET
        && write(first, b"other") == -95
        && write(peer, PATCH) == -9
        && rename(first, NESTED_RENAMED) == -95
        && create(NESTED_CREATED, 0o640) == -95
        && remove(NESTED, file_remove::UNLINK) == -95
        && seek(first, 0, 1) == OFFSET
        && write(first, PATCH) == 5
        && seek(first, 0, 1) == OFFSET + 5
        && seek(peer, 0, 1) == OFFSET
        && seek(first, OFFSET, 0) == OFFSET
        && write(first, PATCH) == -95
        && read(first, &mut after) == 5
        && &after == PATCH
        && read(peer, &mut observed) == 5
        && &observed == PATCH
        && seek(first, -2, 2) == 598
        && read(first, &mut tail) == 2
        && payload_matches(&tail, 598)
        && read(first, &mut tail) == 0
        && close(first) == 0
        && close(peer) == 0
        && sibling_preserved()
}

pub(super) fn exercise_refusal() -> bool {
    let first = FIRST_FILE_DESCRIPTOR;
    let mut bytes = [0; 256];
    if open(NESTED) != first as i64 {
        return false;
    }
    for offset in [0, 256, 512] {
        let count = core::cmp::min(256, 600 - offset);
        if read(first, &mut bytes[..count]) != count as i64 {
            return false;
        }
        if bytes[..count].iter().enumerate().any(|(index, &byte)| {
            let position = offset + index;
            let expected = if (OFFSET as usize..OFFSET as usize + PATCH.len()).contains(&position) {
                PATCH[position - OFFSET as usize]
            } else {
                (position as u8).wrapping_mul(17).wrapping_add(0x42)
            };
            byte != expected
        }) {
            return false;
        }
    }
    read(first, &mut bytes) == 0
        && close(first) == 0
        && sibling_preserved()
        && open_access(NESTED, file_access::READ_WRITE) == -30
        && create(NESTED_CREATED, 0o640) == -30
        && remove(NESTED, file_remove::UNLINK) == -30
}
