#![no_std]
#![forbid(unsafe_code)]

//! Fixed-width values for the implemented B-nix native syscall ABI v1.

pub const VERSION: u32 = 1;
pub const CONSOLE: u64 = 1;
pub const MAX_WRITE_BYTES: usize = 256;
pub const MAX_FILE_READ_BYTES: usize = 256;
/// Bound captured writes below the existing scheduler request size.
pub const MAX_FILE_WRITE_BYTES: usize = 128;
pub const FIRST_FILE_DESCRIPTOR: u64 = 16;
pub const MAX_SPAWN_ARGS: usize = 4;
pub const WAIT_KIND_SHIFT: u32 = 60;
/// Maximum number of serviced scheduler PIT ticks accepted by SLEEP_TICKS.
pub const MAX_SLEEP_TICKS: u64 = 32;

pub mod file_access {
    pub const READ_ONLY: u64 = 0;
    pub const WRITE_ONLY: u64 = 1;
    pub const READ_WRITE: u64 = 2;
}

pub mod file_remove {
    pub const UNLINK: u64 = 0;
    pub const RMDIR: u64 = 1;
}

pub mod file_create {
    pub const MODE_MASK: u64 = 0o777;
    pub const DIRECTORY: u64 = 1 << 16;
}

pub mod syscall {
    pub const EXIT: u64 = 0;
    pub const WRITE: u64 = 1;
    pub const WAIT: u64 = 3;
    pub const READ: u64 = 4;
    pub const SEND: u64 = 5;
    pub const RECEIVE: u64 = 6;
    pub const SPAWN: u64 = 7;
    pub const FILE_OPEN: u64 = 8;
    pub const FILE_READ: u64 = 9;
    pub const FILE_SEEK: u64 = 10;
    pub const FILE_CLOSE: u64 = 11;
    pub const FILE_WRITE: u64 = 12;
    pub const FILE_RENAME: u64 = 13;
    pub const FILE_REMOVE: u64 = 14;
    pub const FILE_CREATE: u64 = 15;
    pub const SLEEP_TICKS: u64 = 16;
    pub const YIELD: u64 = 17;
}
