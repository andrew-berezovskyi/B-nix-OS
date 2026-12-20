//! Private ordinary initial supervisor for cooperative scheduler yield checks.

use bnix_runtime::{ChildStatus, ProcessError, exit, spawn, wait, write_console, yield_cpu};

pub(super) fn run() {
    if yield_cpu().is_err() || write_console(b"native-yield: init alone returned\n").is_err() {
        exit(20);
    }
    let Ok(child) = spawn(b"/bin/shell", &[b"-c", b"yield-child"]) else {
        exit(21);
    };
    if yield_cpu().is_err() || write_console(b"native-yield: init with peer returned\n").is_err() {
        exit(22);
    }
    if wait(child) != Ok(ChildStatus::Exited(23))
        || wait(child) != Err(ProcessError::Kernel(-10))
        || write_console(b"native-yield: child reaped status=23\n").is_err()
    {
        exit(24);
    }
}
