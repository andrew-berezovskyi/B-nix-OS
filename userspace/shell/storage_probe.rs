//! Opt-in native syscall regressions for the ordinary mounted services.

use bnix_abi::{FIRST_FILE_DESCRIPTOR, file_access, file_create, file_remove, syscall};
use bnix_runtime::{WriteError, exit, write_console};
use core::arch::asm;

mod fixed_range;
mod full_volume;
mod large_fixed_range;

const REPORT: &str = "/mnt/rootfs/report";
const RENAMED: &str = "/mnt/rootfs/renamed";
const CREATED: &str = "/mnt/rootfs/created";
const FOLDER: &str = "/mnt/rootfs/folder";
const WORK: &str = "/mnt/rootfs/work";
const TRASH: &str = "/mnt/rootfs/trash";
const NESTED: &str = "/mnt/rootfs/docs/notes/report";
const NESTED_CREATED: &str = "/mnt/rootfs/docs/notes/created";
const NESTED_RENAMED: &str = "/mnt/rootfs/docs/notes/renamed";
const SIBLING: &str = "/mnt/rootfs/sibling";
const MOTD: &str = "/etc/motd";
const SLOTS: u64 = 8;

fn call(number: u64, a: u64, b: u64, c: u64) -> i64 {
    let result: i64;
    // SAFETY: This fixture runs at CPL3. The kernel owns validation of each
    // syscall argument, including the deliberately invalid address probe.
    unsafe {
        asm!("syscall", inlateout("rax") number => result, in("rdi") a,
            in("rsi") b, in("rdx") c, lateout("rcx") _, lateout("r11") _, options(nostack));
    }
    result
}

fn open(path: &str) -> i64 {
    open_access(path, file_access::READ_ONLY)
}

fn open_access(path: &str, access: u64) -> i64 {
    call(
        syscall::FILE_OPEN,
        path.as_ptr() as u64,
        path.len() as u64,
        access,
    )
}

fn read(descriptor: u64, output: &mut [u8]) -> i64 {
    call(
        syscall::FILE_READ,
        descriptor,
        output.as_mut_ptr() as u64,
        output.len() as u64,
    )
}

fn seek(descriptor: u64, offset: i64, origin: u64) -> i64 {
    call(
        syscall::FILE_SEEK,
        descriptor,
        offset.cast_unsigned(),
        origin,
    )
}

fn close(descriptor: u64) -> i64 {
    call(syscall::FILE_CLOSE, descriptor, 0, 0)
}

fn payload_matches(bytes: &[u8], start: usize) -> bool {
    bytes
        .iter()
        .enumerate()
        .all(|(index, &byte)| byte == ((start + index) as u8).wrapping_mul(17).wrapping_add(0x42))
}

fn open_mixed() -> bool {
    for slot in 0..SLOTS {
        let path = if slot % 2 == 0 { REPORT } else { MOTD };
        if open(path) != (FIRST_FILE_DESCRIPTOR + slot) as i64 {
            return false;
        }
    }
    open(REPORT) == -24 && open(MOTD) == -24
}

fn stale_descriptors_rejected() -> bool {
    let mut byte = [0x5a];
    (FIRST_FILE_DESCRIPTOR..FIRST_FILE_DESCRIPTOR + SLOTS)
        .all(|fd| read(fd, &mut byte) == -9 && seek(fd, 0, 1) == -9 && byte == [0x5a])
}

fn exercise() -> bool {
    let first = FIRST_FILE_DESCRIPTOR;
    let peer = first + 2;
    let mut start = [0; 8];
    let mut second = [0; 8];
    let mut crossing = [0; 12];
    let mut tail = [0x5a; 4];
    stale_descriptors_rejected()
        && open_mixed()
        && read(first, &mut start) == 8
        && payload_matches(&start, 0)
        && read(peer, &mut second) == 8
        && start == second
        && seek(first, 510, 0) == 510
        && read(first, &mut crossing) == 12
        && payload_matches(&crossing, 510)
        && call(syscall::FILE_READ, first, 0xffff_8000_0000_0000, 1) == -14
        && seek(first, 0, 1) == 522
        && seek(first, -2, 2) == 598
        && read(first, &mut tail) == 2
        && payload_matches(&tail[..2], 598)
        && tail[2..] == [0x5a; 2]
        && read(first, &mut tail) == 0
        && close(peer) == 0
        && seek(peer, 0, 1) == -9
        && open(REPORT) == peer as i64
}

fn fresh() -> bool {
    let first = FIRST_FILE_DESCRIPTOR;
    let mut data = [0; 8];
    if !stale_descriptors_rejected()
        || !open_mixed()
        || read(first, &mut data) != 8
        || !payload_matches(&data, 0)
    {
        return false;
    }
    (first..first + SLOTS).all(|descriptor| close(descriptor) == 0) && stale_descriptors_rejected()
}

fn write(descriptor: u64, input: &[u8]) -> i64 {
    call(
        syscall::FILE_WRITE,
        descriptor,
        input.as_ptr() as u64,
        input.len() as u64,
    )
}

fn exercise_write() -> bool {
    let first = FIRST_FILE_DESCRIPTOR;
    let peer = first + 1;
    let patch = b"BNIX-RANGE";
    let mut before = [0; 10];
    let mut after = [0; 10];
    let mut observed = [0; 10];
    open_access(MOTD, file_access::WRITE_ONLY) == -30
        && open_access(REPORT, 3) == -22
        && open_access(REPORT, file_access::READ_WRITE) == first as i64
        && open(REPORT) == peer as i64
        && seek(first, 509, 0) == 509
        && read(first, &mut before) == 10
        && payload_matches(&before, 509)
        && seek(first, 509, 0) == 509
        && seek(peer, 509, 0) == 509
        && write(peer, patch) == -9
        && call(syscall::FILE_WRITE, first, 0xffff_8000_0000_0000, 10) == -14
        && seek(first, 0, 1) == 509
        && write(first, patch) == 10
        && seek(first, 0, 1) == 519
        && seek(first, 509, 0) == 509
        && read(first, &mut after) == 10
        && &after == patch
        && read(peer, &mut observed) == 10
        && &observed == patch
        && close(first) == 0
        && write(first, patch) == -9
        && close(peer) == 0
}

fn exercise_storage_failure() -> bool {
    let first = FIRST_FILE_DESCRIPTOR;
    let peer = first + 1;
    let patch = b"BNIX-RANGE";
    let mut original = [0; 10];
    let mut denied = [0xa5; 10];
    open_access(REPORT, file_access::READ_WRITE) == first as i64
        && open(REPORT) == peer as i64
        && seek(first, 509, 0) == 509
        && read(first, &mut original) == 10
        && payload_matches(&original, 509)
        && seek(first, 509, 0) == 509
        && seek(peer, 509, 0) == 509
        && write(first, patch) == -5
        && seek(first, 0, 1) == -5
        && read(peer, &mut denied) == -5
        && denied == [0xa5; 10]
        && open(REPORT) == -5
        && write(first, patch) == -5
        && close(first) == 0
        && close(first) == -9
    // The other descriptor is deliberately retired by the ordinary process
    // owner after this probe exits, without additional storage operations.
}

fn rename(descriptor: u64, destination: &str) -> i64 {
    call(
        syscall::FILE_RENAME,
        descriptor,
        destination.as_ptr() as u64,
        destination.len() as u64,
    )
}

fn exercise_rename() -> bool {
    let first = FIRST_FILE_DESCRIPTOR;
    let peer = first + 1;
    let new = first + 2;
    let mut before = [0; 10];
    let mut after = [0; 10];
    let mut retained = [0; 8];
    let mut reopened = [0; 8];
    open(MOTD) == first as i64
        && rename(first, RENAMED) == -30
        && close(first) == 0
        && rename(first, RENAMED) == -9
        && open(REPORT) == first as i64
        && open(REPORT) == peer as i64
        && seek(first, 509, 0) == 509
        && read(first, &mut before) == 10
        && payload_matches(&before, 509)
        && seek(first, 509, 0) == 509
        && seek(peer, 7, 0) == 7
        && call(syscall::FILE_RENAME, first, 0xffff_8000_0000_0000, 8) == -14
        && rename(first, MOTD) == -18
        && rename(first, "/mnt/rootfs/sub/name") == -22
        && rename(first, REPORT) == 0
        && seek(first, 0, 1) == 509
        && rename(first, RENAMED) == 0
        && seek(first, 0, 1) == 509
        && seek(peer, 0, 1) == 7
        && read(first, &mut after) == 10
        && after == before
        && read(peer, &mut retained) == 8
        && payload_matches(&retained, 7)
        && open(REPORT) == -2
        && open(RENAMED) == new as i64
        && read(new, &mut reopened) == 8
        && payload_matches(&reopened, 0)
        && close(first) == 0
        && rename(first, REPORT) == -9
        && close(peer) == 0
        && close(new) == 0
}

fn exercise_rename_refusal() -> bool {
    let first = FIRST_FILE_DESCRIPTOR;
    open(REPORT) == -2
        && open(RENAMED) == first as i64
        && rename(first, REPORT) == -30
        && seek(first, 0, 1) == 0
        && close(first) == 0
}

fn remove(path: &str, kind: u64) -> i64 {
    call(
        syscall::FILE_REMOVE,
        path.as_ptr() as u64,
        path.len() as u64,
        kind,
    )
}

fn exercise_unlink() -> bool {
    let first = FIRST_FILE_DESCRIPTOR;
    let mut data = [0; 8];
    remove(MOTD, file_remove::UNLINK) == -30
        && remove(REPORT, 3) == -22
        && call(
            syscall::FILE_REMOVE,
            0xffff_8000_0000_0000,
            REPORT.len() as u64,
            file_remove::UNLINK,
        ) == -14
        && remove("/mnt/rootfs/sub/report", file_remove::UNLINK) == -22
        && remove(REPORT, file_remove::RMDIR) == -20
        && open(REPORT) == first as i64
        && remove(REPORT, file_remove::UNLINK) == -16
        && seek(first, 0, 1) == 0
        && read(first, &mut data) == 8
        && payload_matches(&data, 0)
        && close(first) == 0
        && remove(REPORT, file_remove::UNLINK) == 0
        && open(REPORT) == -2
        && remove(REPORT, file_remove::UNLINK) == -2
}

fn exercise_unlink_refusal() -> bool {
    open(REPORT) == -2 && remove(REPORT, file_remove::UNLINK) == -30
}

fn create(path: &str, flags: u64) -> i64 {
    call(
        syscall::FILE_CREATE,
        path.as_ptr() as u64,
        path.len() as u64,
        flags,
    )
}

fn empty_file() -> bool {
    let fd = FIRST_FILE_DESCRIPTOR;
    let mut byte = [0x5a];
    open(CREATED) == fd as i64
        && read(fd, &mut byte) == 0
        && byte == [0x5a]
        && seek(fd, 0, 2) == 0
        && close(fd) == 0
}

fn report_preserved() -> bool {
    let fd = FIRST_FILE_DESCRIPTOR;
    let mut bytes = [0; 8];
    open(REPORT) == fd as i64
        && read(fd, &mut bytes) == 8
        && payload_matches(&bytes, 0)
        && close(fd) == 0
}

fn exercise_creation(directory: bool) -> bool {
    let (path, flags) = if directory {
        (FOLDER, file_create::DIRECTORY | 0o750)
    } else {
        (CREATED, 0o640)
    };
    create(MOTD, flags) == -30
        && create(path, flags | (1 << 20)) == -22
        && call(
            syscall::FILE_CREATE,
            0xffff_8000_0000_0000,
            path.len() as u64,
            flags,
        ) == -14
        && create("/mnt/rootfs/sub/new", flags) == -22
        && create(REPORT, flags) == -17
        && create(path, flags) == 0
        && create(path, flags) == -17
        && (if directory {
            open(FOLDER) == -21 && remove(FOLDER, file_remove::UNLINK) == -21
        } else {
            empty_file()
        })
        && report_preserved()
}

fn exercise_creation_refusal(directory: bool) -> bool {
    if directory {
        open(FOLDER) == -21 && create(FOLDER, file_create::DIRECTORY | 0o750) == -30
    } else {
        empty_file() && create(CREATED, 0o640) == -30
    }
}

fn exercise_rmdir() -> bool {
    remove(MOTD, file_remove::RMDIR) == -30
        && remove("/mnt/rootfs/folder/sub", file_remove::RMDIR) == -22
        && call(
            syscall::FILE_REMOVE,
            0xffff_8000_0000_0000,
            FOLDER.len() as u64,
            file_remove::RMDIR,
        ) == -14
        && open(FOLDER) == -21
        && remove(FOLDER, file_remove::UNLINK) == -21
        && remove(FOLDER, file_remove::RMDIR) == 0
        && open(FOLDER) == -2
        && remove(FOLDER, file_remove::RMDIR) == -2
        && report_preserved()
}

fn exercise_rmdir_refusal() -> bool {
    open(FOLDER) == -2 && remove(FOLDER, file_remove::RMDIR) == -30
}

fn verify_work(descriptor: u64) -> bool {
    let mut bytes = [0; 256];
    let mut tail = [0x5a; 4];
    seek(descriptor, 0, 0) == 0
        && read(descriptor, &mut bytes) == 256
        && &bytes[..5] == b"HELLO"
        && bytes[5..].iter().all(|&byte| byte == 0)
        && read(descriptor, &mut bytes) == 256
        && bytes[..253].iter().all(|&byte| byte == 0)
        && &bytes[253..] == b"RAN"
        && read(descriptor, &mut tail) == 2
        && &tail[..2] == b"GE"
        && tail[2..] == [0x5a; 2]
        && read(descriptor, &mut tail) == 0
        && seek(descriptor, 0, 1) == 514
}

fn exercise_native() -> bool {
    let first = FIRST_FILE_DESCRIPTOR;
    let peer = first + 1;
    let mut initial = [0; 5];
    create(WORK, 0o640) == 0
        && open_access(WORK, file_access::READ_WRITE) == first as i64
        && write(first, b"HELLO") == 5
        && seek(first, 0, 0) == 0
        && read(first, &mut initial) == 5
        && &initial == b"HELLO"
        && create(FOLDER, file_create::DIRECTORY | 0o750) == 0
        && open(FOLDER) == -21
        && seek(first, 509, 0) == 509
        && write(first, b"RANGE") == 5
        && seek(first, 0, 1) == 514
        && rename(first, RENAMED) == 0
        && open(WORK) == -2
        && open(RENAMED) == peer as i64
        && seek(first, 0, 1) == 514
        && seek(peer, 0, 1) == 0
        && verify_work(first)
        && seek(peer, 0, 1) == 0
        && close(peer) == 0
        && close(first) == 0
        && create(TRASH, 0o640) == 0
        && open(TRASH) == first as i64
        && remove(TRASH, file_remove::UNLINK) == -16
        && close(first) == 0
        && remove(TRASH, file_remove::UNLINK) == 0
        && remove(FOLDER, file_remove::RMDIR) == 0
        && open(TRASH) == -2
        && open(FOLDER) == -2
        && report_preserved()
}

fn exercise_native_refusal() -> bool {
    let first = FIRST_FILE_DESCRIPTOR;
    open(RENAMED) == first as i64
        && verify_work(first)
        && close(first) == 0
        && open(WORK) == -2
        && open(TRASH) == -2
        && open(FOLDER) == -2
        && open_access(RENAMED, file_access::READ_WRITE) == -30
        && create(WORK, 0o640) == -30
        && remove(RENAMED, file_remove::UNLINK) == -30
}

fn native_restart_write(step: u8) -> bool {
    let first = FIRST_FILE_DESCRIPTOR;
    match step {
        1 => create(WORK, 0o640) == 0,
        2 => {
            open_access(WORK, file_access::READ_WRITE) == first as i64
                && write(first, b"HELLO") == 5
                && close(first) == 0
        }
        3 => create(FOLDER, file_create::DIRECTORY | 0o750) == 0,
        4 => {
            open_access(WORK, file_access::READ_WRITE) == first as i64
                && seek(first, 509, 0) == 509
                && write(first, b"RANGE") == 5
                && close(first) == 0
        }
        5 => open(WORK) == first as i64 && rename(first, RENAMED) == 0 && close(first) == 0,
        6 => create(TRASH, 0o640) == 0,
        7 => remove(TRASH, file_remove::UNLINK) == 0,
        8 => remove(FOLDER, file_remove::RMDIR) == 0,
        _ => false,
    }
}

fn native_restart_read(step: u8) -> bool {
    let first = FIRST_FILE_DESCRIPTOR;
    let mut bytes = [0x5a; 5];
    let (present, absent) = if step < 5 {
        (WORK, RENAMED)
    } else {
        (RENAMED, WORK)
    };
    if open(present) != first as i64 || open(absent) != -2 {
        return false;
    }
    let payload = match step {
        1 => read(first, &mut bytes) == 0 && bytes == [0x5a; 5],
        2 | 3 => read(first, &mut bytes) == 5 && &bytes == b"HELLO" && read(first, &mut bytes) == 0,
        4..=8 => verify_work(first),
        _ => false,
    };
    if !payload
        || close(first) != 0
        || open(FOLDER) != if (3..=7).contains(&step) { -21 } else { -2 }
    {
        return false;
    }
    let trash = if step == 6 {
        open(TRASH) == first as i64 && read(first, &mut bytes) == 0 && close(first) == 0
    } else {
        open(TRASH) == -2
    };
    trash
        && open_access(present, file_access::READ_WRITE) == -30
        && create(present, 0o640) == -30
        && remove(present, file_remove::UNLINK) == -30
}

fn sibling_preserved() -> bool {
    let first = FIRST_FILE_DESCRIPTOR;
    let mut bytes = [0; 5];
    open(SIBLING) == first as i64
        && read(first, &mut bytes) == 5
        && &bytes == b"guard"
        && close(first) == 0
}

fn exercise_nested() -> bool {
    let first = FIRST_FILE_DESCRIPTOR;
    let peer = first + 1;
    let mut before = [0; 6];
    let mut after = [0; 6];
    let mut observed = [0; 6];
    open("/mnt/rootfs/docs") == -21
        && open("/mnt/rootfs/docs/notes/missing") == -2
        && open_access(NESTED, file_access::READ_WRITE) == first as i64
        && open(NESTED) == peer as i64
        && seek(first, 510, 0) == 510
        && read(first, &mut before) == 6
        && payload_matches(&before, 510)
        && seek(first, 510, 0) == 510
        && seek(peer, 510, 0) == 510
        && write(peer, b"nested") == -9
        && rename(first, RENAMED) == -95
        && seek(first, 0, 1) == 510
        && write(first, b"nested") == 6
        && seek(first, 0, 1) == 516
        && seek(first, 510, 0) == 510
        && read(first, &mut after) == 6
        && &after == b"nested"
        && read(peer, &mut observed) == 6
        && &observed == b"nested"
        && close(first) == 0
        && close(peer) == 0
        && sibling_preserved()
}

fn exercise_nested_refusal() -> bool {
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
            let expected = if (510..516).contains(&position) {
                b"nested"[position - 510]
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
        && remove(NESTED, file_remove::UNLINK) == -30
}

fn nested_created_empty() -> bool {
    let first = FIRST_FILE_DESCRIPTOR;
    let mut byte = [0x5a];
    open(NESTED_CREATED) == first as i64
        && seek(first, 0, 2) == 0
        && read(first, &mut byte) == 0
        && byte == [0x5a]
        && close(first) == 0
}

fn exercise_nested_creation() -> bool {
    let first = FIRST_FILE_DESCRIPTOR;
    let mut bytes = [0; 8];
    open(NESTED_CREATED) == -2
        && create(NESTED_CREATED, file_create::DIRECTORY | 0o750) == -95
        && create(NESTED_CREATED, 0o640) == 0
        && create(NESTED_CREATED, 0o640) == -17
        && nested_created_empty()
        && open(NESTED) == first as i64
        && read(first, &mut bytes) == 8
        && payload_matches(&bytes, 0)
        && close(first) == 0
        && sibling_preserved()
}

fn exercise_nested_creation_refusal() -> bool {
    nested_created_empty()
        && sibling_preserved()
        && open_access(NESTED_CREATED, file_access::READ_WRITE) == -30
        && create(NESTED_CREATED, 0o640) == -30
        && remove(NESTED_CREATED, file_remove::UNLINK) == -30
}

const NESTED_FOLDER: &str = "/mnt/rootfs/docs/notes/folder";

fn nested_report_preserved() -> bool {
    let first = FIRST_FILE_DESCRIPTOR;
    let mut buffer = [0; 256];
    if open(NESTED) != first as i64 {
        return false;
    }
    for offset in [0, 256, 512] {
        let count = core::cmp::min(256, 600 - offset);
        if read(first, &mut buffer[..count]) != count as i64
            || !payload_matches(&buffer[..count], offset)
        {
            return false;
        }
    }
    read(first, &mut buffer) == 0 && close(first) == 0 && sibling_preserved()
}

fn exercise_nested_directory() -> bool {
    let flags = file_create::DIRECTORY | 0o750;
    open(NESTED_FOLDER) == -2
        && open_access(NESTED, file_access::READ_WRITE) == -95
        && create(NESTED_FOLDER, 0o640) == -95
        && create(NESTED_FOLDER, file_create::DIRECTORY | 0o700) == -95
        && create("/mnt/rootfs/docs/folder", flags) == -95
        && remove(NESTED_FOLDER, file_remove::RMDIR) == -95
        && create(NESTED_FOLDER, flags) == 0
        && open(NESTED_FOLDER) == -21
        && open("/mnt/rootfs/docs/notes/folder/missing") == -2
        && create(NESTED_FOLDER, flags) == -95
        && remove(NESTED_FOLDER, file_remove::UNLINK) == -95
        && remove("/mnt/rootfs/docs/notes", file_remove::RMDIR) == -95
        && remove(NESTED_FOLDER, file_remove::RMDIR) == 0
        && open(NESTED_FOLDER) == -2
        && open("/mnt/rootfs/docs/notes/folder/missing") == -2
        && remove(NESTED_FOLDER, file_remove::RMDIR) == -95
        && create(NESTED_FOLDER, flags) == -95
        && nested_report_preserved()
}

fn exercise_nested_directory_refusal() -> bool {
    open(NESTED_FOLDER) == -2
        && open("/mnt/rootfs/docs/notes/folder/missing") == -2
        && create(NESTED_FOLDER, file_create::DIRECTORY | 0o750) == -30
        && remove(NESTED_FOLDER, file_remove::RMDIR) == -30
        && nested_report_preserved()
}

fn combined_readonly(patched: bool, created: bool) -> Result<bool, WriteError> {
    const LAST: &str = "/mnt/rootfs/zzzz";
    const START: usize = 16 * 1024 * 1024 - 2;
    let expected_crc = if patched { 0x514c_1624 } else { 0x6a64_d240 };
    let empty = |path| {
        let mut byte = [0x23];
        let fd = FIRST_FILE_DESCRIPTOR;
        open(path) == fd as i64
            && seek(fd, 0, 2) == 0
            && read(fd, &mut byte) == 0
            && byte == [0x23]
            && close(fd) == 0
    };
    if !empty("/mnt/rootfs/f0000")
        || !empty("/mnt/rootfs/f1013")
        || !(if created {
            empty(LAST)
        } else {
            open(LAST) == -2
        })
        || open_access(REPORT, file_access::READ_WRITE) != -30
        || remove(REPORT, file_remove::UNLINK) != -30
        || create(CREATED, 0o600) != -30
    {
        return Ok(false);
    }
    large_fixed_range::verify_large_file(REPORT, expected_crc, |bytes, offset| {
        bytes.iter().enumerate().all(|(i, &byte)| {
            let p = offset + i;
            let expected = if patched && (START..START + 5).contains(&p) {
                b"RANGE"[p - START]
            } else {
                (p * 31 + p / 257 * 17 + p / 1_048_576 * 113) as u8
            };
            byte == expected
        })
    })
}

fn exercise_inventory_ro() -> bool {
    const FIRST: &str = "/mnt/rootfs/dir-00/dir-00";
    const SECOND: &str = "/mnt/rootfs/dir-00/dir-01";
    const EMPTY: &str = "/mnt/rootfs/dir-39/dir-23";
    const DENIED: &str = "/mnt/rootfs/dir-39/dir-24";
    let descriptor = FIRST_FILE_DESCRIPTOR;
    let peer = descriptor + 1;
    let mut bytes = [0x23; 2];
    open("/mnt/rootfs/dir-39/missing") == -2
        && open(DENIED) == -13
        && open_access(FIRST, file_access::READ_WRITE) == -30
        && create(EMPTY, 0o600) == -30
        && remove(EMPTY, file_remove::UNLINK) == -30
        && open(FIRST) == descriptor as i64
        && open(SECOND) == peer as i64
        && read(descriptor, &mut bytes) == 1
        && bytes == [0xa5, 0x23]
        && seek(peer, 0, 1) == 0
        && read(descriptor, &mut bytes) == 0
        && rename(descriptor, SECOND) == -30
        && close(descriptor) == 0
        && read(peer, &mut bytes) == 1
        && bytes == [0x5a, 0x23]
        && seek(peer, 0, 1) == 1
        && close(peer) == 0
        && open(EMPTY) == descriptor as i64
        && seek(descriptor, 0, 2) == 0
        && read(descriptor, &mut bytes) == 0
        && bytes == [0x5a, 0x23]
    // Leave this empty file open to prove automatic ordinary owner retirement.
}

fn exercise_nested_general() -> bool {
    let first = FIRST_FILE_DESCRIPTOR;
    open_access(SIBLING, file_access::READ_WRITE) == -95
        && open_access("/mnt/rootfs/docs", file_access::WRITE_ONLY) == -95
        && create("/mnt/rootfs/outside", 0o640) == -95
        && create("/mnt/rootfs/docs/outside", 0o640) == -95
        && remove(SIBLING, file_remove::UNLINK) == -95
        && remove("/mnt/rootfs/docs/notes", file_remove::UNLINK) == -95
        && open(NESTED_CREATED) == -2
        && create(NESTED_CREATED, file_create::DIRECTORY | 0o750) == -95
        && create(NESTED_CREATED, 0o640) == 0
        && create(NESTED_CREATED, 0o640) == -17
        && nested_created_empty()
        && exercise_nested()
        && open(NESTED_CREATED) == first as i64
        && remove(NESTED_CREATED, file_remove::UNLINK) == -16
        && remove(NESTED_CREATED, file_remove::RMDIR) == -95
        && close(first) == 0
        && remove(NESTED_CREATED, file_remove::UNLINK) == 0
        && open(NESTED_CREATED) == -2
        && remove(NESTED_CREATED, file_remove::UNLINK) == -2
}

fn exercise_nested_general_refusal() -> bool {
    exercise_nested_refusal()
        && open(NESTED_CREATED) == -2
        && create(NESTED_CREATED, 0o640) == -30
        && remove(NESTED_CREATED, file_remove::UNLINK) == -30
}

fn exercise_nested_general_rename() -> bool {
    let first = FIRST_FILE_DESCRIPTOR;
    let peer = first + 1;
    let sibling = first + 2;
    let mut original = [0; 6];
    let mut unrelated = [0; 5];
    let mut reopened = [0; 8];
    open(NESTED_RENAMED) == -2
        && open(NESTED) == first as i64
        && open_access(NESTED, file_access::WRITE_ONLY) == peer as i64
        && open(SIBLING) == sibling as i64
        && rename(sibling, NESTED_RENAMED) == -95
        && read(sibling, &mut unrelated) == 5
        && &unrelated == b"guard"
        && close(sibling) == 0
        && seek(first, 75, 0) == 75
        && seek(peer, 510, 0) == 510
        && rename(first, RENAMED) == -95
        && rename(first, NESTED) == 0
        && rename(first, NESTED_RENAMED) == 0
        && seek(first, 0, 1) == 75
        && seek(peer, 0, 1) == 510
        && read(first, &mut original) == 6
        && payload_matches(&original, 75)
        && read(peer, &mut original) == -9
        && seek(peer, 0, 1) == 510
        && write(first, b"denied") == -9
        && close(first) == 0
        && close(peer) == 0
        && open(NESTED) == -2
        && open(NESTED_RENAMED) == first as i64
        && read(first, &mut reopened) == 8
        && payload_matches(&reopened, 0)
        && close(first) == 0
}

fn exercise_nested_general_rename_refusal() -> bool {
    let first = FIRST_FILE_DESCRIPTOR;
    let mut buffer = [0; 256];
    if open(NESTED) != -2 || open(NESTED_RENAMED) != first as i64 {
        return false;
    }
    for offset in [0, 256, 512] {
        let count = core::cmp::min(256, 600 - offset);
        if read(first, &mut buffer[..count]) != count as i64
            || !payload_matches(&buffer[..count], offset)
        {
            return false;
        }
    }
    read(first, &mut buffer) == 0
        && rename(first, NESTED) == -30
        && close(first) == 0
        && sibling_preserved()
        && open_access(NESTED_RENAMED, file_access::READ_WRITE) == -30
        && create(NESTED, 0o640) == -30
        && remove(NESTED_RENAMED, file_remove::UNLINK) == -30
}

pub(super) fn dispatch(line: &[u8]) -> Result<Option<u32>, WriteError> {
    if let Some((writable, step)) = line
        .strip_prefix(b"rw-step ")
        .map(|step| (true, step))
        .or_else(|| line.strip_prefix(b"ro-step ").map(|step| (false, step)))
    {
        let success = match step {
            [digit @ b'1'..=b'8'] => {
                let step = *digit - b'0';
                if writable {
                    native_restart_write(step)
                } else {
                    native_restart_read(step)
                }
            }
            _ => false,
        };
        if !success {
            write_console(b"storage-probe-failed\n")?;
            exit(1);
        }
        write_console(if writable {
            b"storage-rw-step-ok\n"
        } else {
            b"storage-ro-step-ok\n"
        })?;
        return Ok(Some(0));
    }
    match line {
        b"rw-full-volume" | b"ro-full-volume" => {
            let writable = line == b"rw-full-volume";
            if !(if writable {
                full_volume::writable()
            } else {
                full_volume::readonly()
            }) {
                write_console(b"storage-probe-failed\n")?;
                exit(1);
            }
            write_console(if writable {
                b"storage-rw-full-volume-ok\n"
            } else {
                b"storage-ro-full-volume-ok\n"
            })?;
            Ok(Some(0))
        }
        b"combined-ro-8" | b"combined-ro-9" | b"combined-ro-10" => {
            if !combined_readonly(line != b"combined-ro-8", line == b"combined-ro-10")? {
                write_console(b"storage-probe-failed\n")?;
                exit(1);
            }
            write_console(b"storage-combined-ro-ok bytes=33554432 calls=131072 eof=1\n")?;
            Ok(Some(0))
        }
        b"inventory-ro" => {
            if !exercise_inventory_ro() {
                write_console(b"storage-probe-failed\n")?;
                exit(1);
            }
            write_console(b"storage-inventory-ro-ok\n")?;
            Ok(Some(0))
        }
        b"rw-nested-fixed-range" | b"rw-nested-fixed-range-refused" => {
            let writable = line == b"rw-nested-fixed-range";
            if !(if writable {
                fixed_range::exercise()
            } else {
                fixed_range::exercise_refusal()
            }) {
                write_console(b"storage-probe-failed\n")?;
                exit(1);
            }
            write_console(if writable {
                b"storage-rw-nested-fixed-range-ok\n"
            } else {
                b"storage-rw-nested-fixed-range-refused-ok\n"
            })?;
            Ok(Some(0))
        }
        b"rw-nested-large-fixed-range" | b"ro-nested-large-fixed-range" => {
            let writable = line == b"rw-nested-large-fixed-range";
            let verified = if writable {
                large_fixed_range::writable()
            } else {
                large_fixed_range::reopen()?
            };
            if !verified {
                write_console(b"storage-probe-failed\n")?;
                exit(1);
            }
            write_console(if writable {
                b"storage-rw-nested-large-fixed-range-ok\n"
            } else {
                b"storage-ro-nested-large-fixed-range-ok\n"
            })?;
            Ok(Some(0))
        }
        b"rw-nested-dir" | b"rw-nested-dir-refused" => {
            let writable = line == b"rw-nested-dir";
            if !(if writable {
                exercise_nested_directory()
            } else {
                exercise_nested_directory_refusal()
            }) {
                write_console(b"storage-probe-failed\n")?;
                exit(1);
            }
            write_console(if writable {
                b"storage-rw-nested-dir-ok\n"
            } else {
                b"storage-rw-nested-dir-refused-ok\n"
            })?;
            Ok(Some(0))
        }
        b"rw-nested-general-rename" | b"rw-nested-general-rename-refused" => {
            let writable = line == b"rw-nested-general-rename";
            if !(if writable {
                exercise_nested_general_rename()
            } else {
                exercise_nested_general_rename_refusal()
            }) {
                write_console(b"storage-probe-failed\n")?;
                exit(1);
            }
            write_console(if writable {
                b"storage-rw-nested-general-rename-ok\n"
            } else {
                b"storage-rw-nested-general-rename-refused-ok\n"
            })?;
            Ok(Some(0))
        }
        b"rw-nested-general" | b"rw-nested-general-refused" => {
            let writable = line == b"rw-nested-general";
            if !(if writable {
                exercise_nested_general()
            } else {
                exercise_nested_general_refusal()
            }) {
                write_console(b"storage-probe-failed\n")?;
                exit(1);
            }
            write_console(if writable {
                b"storage-rw-nested-general-ok\n"
            } else {
                b"storage-rw-nested-general-refused-ok\n"
            })?;
            Ok(Some(0))
        }
        b"rw-nested-create" | b"rw-nested-create-refused" => {
            let writable = line == b"rw-nested-create";
            if !(if writable {
                exercise_nested_creation()
            } else {
                exercise_nested_creation_refusal()
            }) {
                write_console(b"storage-probe-failed\n")?;
                exit(1);
            }
            write_console(if writable {
                b"storage-rw-nested-create-ok\n"
            } else {
                b"storage-rw-nested-create-refused-ok\n"
            })?;
            Ok(Some(0))
        }
        b"rw-nested" | b"rw-nested-refused" => {
            let writable = line == b"rw-nested";
            if !(if writable {
                exercise_nested()
            } else {
                exercise_nested_refusal()
            }) {
                write_console(b"storage-probe-failed\n")?;
                exit(1);
            }
            write_console(if writable {
                b"storage-rw-nested-ok\n"
            } else {
                b"storage-rw-nested-refused-ok\n"
            })?;
            Ok(Some(0))
        }
        b"rw-native" | b"rw-native-refused" => {
            let writable = line == b"rw-native";
            if !(if writable {
                exercise_native()
            } else {
                exercise_native_refusal()
            }) {
                write_console(b"storage-probe-failed\n")?;
                exit(1);
            }
            write_console(if writable {
                b"storage-rw-native-ok\n"
            } else {
                b"storage-rw-native-refused-ok\n"
            })?;
            Ok(Some(0))
        }
        b"fd-fault" => {
            if !exercise() {
                write_console(b"storage-probe-failed\n")?;
                exit(1);
            }
            write_console(b"storage-fd-fault-ready\n")?;
            // SAFETY: Deliberate CPL3 fault after leaving all eight real file
            // descriptors live. The boot supervisor must reap this process.
            unsafe { asm!("ud2", options(noreturn)) };
        }
        b"fd-fresh" => {
            if !fresh() {
                write_console(b"storage-probe-failed\n")?;
                exit(1);
            }
            write_console(b"storage-fd-fresh-ok\n")?;
            Ok(Some(0))
        }
        b"rw-write" => {
            if !exercise_write() {
                write_console(b"storage-probe-failed\n")?;
                exit(1);
            }
            write_console(b"storage-rw-write-ok\n")?;
            Ok(Some(0))
        }
        b"rw-flush-failure" | b"rw-stage-failure" => {
            if !exercise_storage_failure() {
                write_console(b"storage-probe-failed\n")?;
                exit(1);
            }
            write_console(if line == b"rw-flush-failure" {
                b"storage-rw-flush-failure-ok\n"
            } else {
                b"storage-rw-stage-failure-ok\n"
            })?;
            exit(23);
        }
        b"rw-rename" => {
            if !exercise_rename() {
                write_console(b"storage-probe-failed\n")?;
                exit(1);
            }
            write_console(b"storage-rw-rename-ok\n")?;
            Ok(Some(0))
        }
        b"rw-rename-refused" => {
            if !exercise_rename_refusal() {
                write_console(b"storage-probe-failed\n")?;
                exit(1);
            }
            write_console(b"storage-rw-rename-refused-ok\n")?;
            Ok(Some(0))
        }
        b"rw-unlink" => {
            if !exercise_unlink() {
                write_console(b"storage-probe-failed\n")?;
                exit(1);
            }
            write_console(b"storage-rw-unlink-ok\n")?;
            Ok(Some(0))
        }
        b"rw-unlink-refused" => {
            if !exercise_unlink_refusal() {
                write_console(b"storage-probe-failed\n")?;
                exit(1);
            }
            write_console(b"storage-rw-unlink-refused-ok\n")?;
            Ok(Some(0))
        }
        b"rw-create" | b"rw-mkdir" => {
            let directory = line == b"rw-mkdir";
            if !exercise_creation(directory) {
                write_console(b"storage-probe-failed\n")?;
                exit(1);
            }
            write_console(if directory {
                b"storage-rw-mkdir-ok\n"
            } else {
                b"storage-rw-create-ok\n"
            })?;
            Ok(Some(0))
        }
        b"rw-create-refused" | b"rw-mkdir-refused" => {
            let directory = line == b"rw-mkdir-refused";
            if !exercise_creation_refusal(directory) {
                write_console(b"storage-probe-failed\n")?;
                exit(1);
            }
            write_console(if directory {
                b"storage-rw-mkdir-refused-ok\n"
            } else {
                b"storage-rw-create-refused-ok\n"
            })?;
            Ok(Some(0))
        }
        b"rw-rmdir" => {
            if !exercise_rmdir() {
                write_console(b"storage-probe-failed\n")?;
                exit(1);
            }
            write_console(b"storage-rw-rmdir-ok\n")?;
            Ok(Some(0))
        }
        b"rw-rmdir-refused" => {
            if !exercise_rmdir_refusal() {
                write_console(b"storage-probe-failed\n")?;
                exit(1);
            }
            write_console(b"storage-rw-rmdir-refused-ok\n")?;
            Ok(Some(0))
        }
        _ => Ok(None),
    }
}
