//! Private ordinary supervisor that deliberately terminates before reaping.

use bnix_runtime::{exit, sleep_ticks, spawn, write_console};

pub(super) fn run() {
    if spawn(b"/bin/shell", &[b"-c", b"sleep-child"]).is_err() {
        exit(20);
    }
    if sleep_ticks(8).is_err()
        || write_console(b"native-sleep-cancel: init retiring without reap\n").is_err()
    {
        exit(21);
    }
}
