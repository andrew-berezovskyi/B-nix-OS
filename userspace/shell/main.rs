#![no_std]
#![no_main]

use core::arch::global_asm;
use core::panic::PanicInfo;
use core::ptr::with_exposed_provenance;

use bnix_runtime::{WriteError, exit, write_console};
use bnix_shell::{Command, CommandError, MAX_COMMAND_BYTES, parse};

global_asm!(
    r#".section .text.entry,"ax""#,
    ".global _start",
    "_start:",
    "mov rdi, rsp",
    "call shell_main",
    "ud2",
);

const USAGE: &[u8] = b"usage: shell -c COMMAND\n";
const HELP: &[u8] = b"commands: help, echo TEXT, exit [STATUS]\n";

#[unsafe(no_mangle)]
extern "C" fn shell_main(stack: *const usize) -> ! {
    let mut line = [0; MAX_COMMAND_BYTES + 1];
    // SAFETY: _start forwards the initial stack from the native ELF loader.
    // A matching argc gives access to argv[1], argv[2] and the null slot.
    // The pointed-to arguments have a readable NUL terminator.
    let args = unsafe {
        if !stack.addr().is_multiple_of(16) || *stack != 3 || *stack.add(4) != 0 {
            None
        } else {
            let flag = with_exposed_provenance(*stack.add(2));
            let command = with_exposed_provenance(*stack.add(3));
            let mut flag_buffer = [0; 3];
            if copy_argument(flag, &mut flag_buffer) == Some(b"-c".as_slice()) {
                copy_argument(command, &mut line)
            } else {
                None
            }
        }
    };
    let Some(line) = args else {
        exit(write_console(USAGE).map_or(1, |()| 2));
    };
    exit(execute(line).map_or(1, |result| match result {
        LineResult::Continue(status) | LineResult::Exit(status) => status,
    }));
}

enum LineResult {
    Continue(u32),
    Exit(u32),
}

fn execute(line: &[u8]) -> Result<LineResult, WriteError> {
    let status = match parse(line) {
        Ok(Command::Empty) => 0,
        Ok(Command::Help) => {
            write_console(HELP)?;
            0
        }
        Ok(Command::Echo(text)) => {
            write_console(text.as_bytes())?;
            write_console(b"\n")?;
            0
        }
        Ok(Command::Exit(status)) => return Ok(LineResult::Exit(u32::from(status))),
        Err(CommandError::Unknown) => {
            write_console(b"shell: unknown command\n")?;
            127
        }
        Err(_) => {
            write_console(b"shell: invalid command\n")?;
            2
        }
    };
    Ok(LineResult::Continue(status))
}

/// The source must point to a valid NUL-terminated argument supplied by the loader.
unsafe fn copy_argument(source: *const u8, buffer: &mut [u8]) -> Option<&[u8]> {
    for (index, byte) in buffer.iter_mut().enumerate() {
        // SAFETY: Each prior byte was nonzero. The argument remains readable
        // through its terminator, and the destination bounds the scan.
        let next = unsafe { source.add(index).read() };
        if next == 0 {
            return Some(&buffer[..index]);
        }
        *byte = next;
    }
    None
}

#[panic_handler]
fn panic(_: &PanicInfo<'_>) -> ! {
    exit(125)
}
