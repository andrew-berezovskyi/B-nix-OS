#![no_std]
#![no_main]

use bnix_runtime::{exit, write_console};
use core::{arch::global_asm, panic::PanicInfo};

// The native ELF loader enters with RSP aligned to 16 bytes. CALL establishes
// System V AMD64 function-entry alignment without consuming argc or argv.
global_asm!(
    r#".section .text.entry,"ax""#,
    ".global _start",
    "_start:",
    "call hello_bnix",
    "ud2",
);

#[unsafe(no_mangle)]
extern "C" fn hello_bnix() -> ! {
    if write_console(b"Hello from native B-nix OS!\n").is_err() {
        exit(1);
    }
    exit(0);
}

#[panic_handler]
fn panic(_: &PanicInfo<'_>) -> ! {
    exit(2);
}
