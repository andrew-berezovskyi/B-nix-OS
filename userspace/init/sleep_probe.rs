//! Private normal-image supervisor for scheduler sleep admission and retirement.

use bnix_runtime::{ChildStatus, ProcessError, exit, sleep_ticks, spawn, wait, write_console};

pub(super) fn run() {
    let Ok(child) = spawn(b"/bin/shell", &[b"-c", b"sleep-child"]) else {
        exit(20);
    };
    if sleep_ticks(8).is_err() || write_console(b"native-sleep: peer progressed\n").is_err() {
        exit(21);
    }
    if wait(child) != Ok(ChildStatus::Exited(23))
        || wait(child) != Err(ProcessError::Kernel(-10))
        || write_console(b"native-sleep: child reaped status=23\n").is_err()
    {
        exit(22);
    }
}
