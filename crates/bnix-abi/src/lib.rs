#![no_std]
#![forbid(unsafe_code)]

//! Fixed-width values for the implemented B-nix native syscall ABI v1.

pub const VERSION: u32 = 1;
pub const CONSOLE: u64 = 1;
pub const MAX_WRITE_BYTES: usize = 256;
pub const MAX_SPAWN_ARGS: usize = 4;
pub const WAIT_KIND_SHIFT: u32 = 60;

pub mod syscall {
    pub const EXIT: u64 = 0;
    pub const WRITE: u64 = 1;
    pub const WAIT: u64 = 3;
    pub const READ: u64 = 4;
    pub const SEND: u64 = 5;
    pub const RECEIVE: u64 = 6;
    pub const SPAWN: u64 = 7;
}
