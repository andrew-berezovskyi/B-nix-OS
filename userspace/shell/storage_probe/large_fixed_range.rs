//! Exact sampled write and full bounded native read of the tag 0x42 fixture.

use super::{
    FIRST_FILE_DESCRIPTOR, NESTED, NESTED_CREATED, NESTED_RENAMED, SIBLING, WriteError, close,
    create, file_access, file_remove, open, open_access, read, remove, rename, seek,
    sibling_preserved, write, write_console,
};

const LENGTH: usize = 32 * 1024 * 1024;
const HALF: usize = LENGTH / 2;
const OFFSET: i64 = 75;
const PATCH: &[u8; 5] = b"RANGE";
const CAPTURE: usize = 256;
const PROGRESS_BYTES: usize = 4 * 1024 * 1024;
const PROGRESS: [&[u8]; 8] = [
    b"storage-large-read-progress bytes=4194304\n",
    b"storage-large-read-progress bytes=8388608\n",
    b"storage-large-read-progress bytes=12582912\n",
    b"storage-large-read-progress bytes=16777216\n",
    b"storage-large-read-progress bytes=20971520\n",
    b"storage-large-read-progress bytes=25165824\n",
    b"storage-large-read-progress bytes=29360128\n",
    b"storage-large-read-progress bytes=33554432\n",
];
const _: () = assert!(bnix_abi::MAX_FILE_READ_BYTES == CAPTURE);

fn expected_byte(offset: usize, published: bool) -> u8 {
    if published && (OFFSET as usize..OFFSET as usize + PATCH.len()).contains(&offset) {
        return PATCH[offset - OFFSET as usize];
    }
    let position = offset % HALF;
    let salt = if offset < HALF { 0x42 } else { 0xb7 };
    (position as u8)
        .wrapping_mul(17)
        .wrapping_add((position >> 9) as u8)
        .wrapping_add(salt)
}

fn matches(bytes: &[u8], offset: usize, published: bool) -> bool {
    bytes
        .iter()
        .enumerate()
        .all(|(index, &byte)| byte == expected_byte(offset + index, published))
}

pub(super) fn writable() -> bool {
    let first = FIRST_FILE_DESCRIPTOR;
    let peer = first + 1;
    let mut before = [0; 5];
    let mut after = [0; 5];
    let mut observed = [0; 5];
    let mut boundary = [0; 8];
    let mut tail = [0; 2];
    open_access(SIBLING, file_access::READ_WRITE) == -95
        && open_access(NESTED, file_access::READ_WRITE) == first as i64
        && open(NESTED) == peer as i64
        && seek(first, OFFSET, 0) == OFFSET
        && read(first, &mut before) == 5
        && matches(&before, OFFSET as usize, false)
        && seek(first, (HALF - 4) as i64, 0) == (HALF - 4) as i64
        && read(first, &mut boundary) == 8
        && matches(&boundary, HALF - 4, false)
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
        && seek(first, -2, 2) == (LENGTH - 2) as i64
        && read(first, &mut tail) == 2
        && matches(&tail, LENGTH - 2, true)
        && read(first, &mut tail) == 0
        && close(first) == 0
        && close(peer) == 0
        && sibling_preserved()
}

pub(super) fn verify_large_file(
    path: &str,
    expected_crc: u32,
    check: impl Fn(&[u8], usize) -> bool,
) -> Result<bool, WriteError> {
    let first = FIRST_FILE_DESCRIPTOR;
    let mut bytes = [0; CAPTURE];
    if open(path) != first as i64 {
        return Ok(false);
    }
    let mut crc = u32::MAX;
    let mut calls = 0usize;
    for offset in (0..LENGTH).step_by(CAPTURE) {
        if read(first, &mut bytes) != CAPTURE as i64 || !check(&bytes, offset) {
            return Ok(false);
        }
        calls += 1;
        for byte in bytes {
            crc ^= u32::from(byte);
            for _ in 0..8 {
                crc = (crc >> 1) ^ (0xedb8_8320 & (crc & 1).wrapping_neg());
            }
        }
        let verified = offset + CAPTURE;
        if verified % PROGRESS_BYTES == 0 {
            write_console(PROGRESS[verified / PROGRESS_BYTES - 1])?;
        }
    }
    bytes.fill(0xa5);
    Ok(calls == 131072
        && !crc == expected_crc
        && seek(first, 0, 1) == LENGTH as i64
        && read(first, &mut bytes) == 0
        && bytes == [0xa5; CAPTURE]
        && close(first) == 0)
}

pub(super) fn reopen() -> Result<bool, WriteError> {
    if !verify_large_file(NESTED, 0xf7a1_83e7, |bytes, offset| {
        matches(bytes, offset, true)
    })? || !sibling_preserved()
        || open_access(NESTED, file_access::READ_WRITE) != -30
        || create(NESTED_CREATED, 0o640) != -30
        || remove(NESTED, file_remove::UNLINK) != -30
    {
        return Ok(false);
    }
    write_console(
        b"storage-large-read-verified bytes=33554432 crc32=f7a183e7 calls=131072 eof=1\n",
    )?;
    Ok(true)
}
