//! Opt-in native syscall regression for the ordinary read-only mounted service.

use bnix_abi::{FIRST_FILE_DESCRIPTOR, syscall};
use bnix_runtime::{WriteError, exit, write_console};
use core::arch::asm;

const REPORT: &str = "/mnt/rootfs/report";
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
    call(
        syscall::FILE_OPEN,
        path.as_ptr() as u64,
        path.len() as u64,
        0,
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

pub(super) fn dispatch(line: &[u8]) -> Result<Option<u32>, WriteError> {
    match line {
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
        _ => Ok(None),
    }
}
