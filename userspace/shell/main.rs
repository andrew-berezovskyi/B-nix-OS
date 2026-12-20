#![no_std]
#![no_main]

use core::arch::global_asm;
use core::panic::PanicInfo;
use core::ptr::with_exposed_provenance;

use bnix_runtime::{
    ProcessError, ReadOnlyFile, WriteError, exit, read_console_byte, receive_message, send_message,
    write_console,
};
use bnix_shell::{Command, CommandError, LineEvent, LineInput, MAX_COMMAND_BYTES, parse};

#[cfg(feature = "storage-probe")]
mod storage_probe;

#[cfg(feature = "sleep-probe")]
mod sleep_probe;
#[cfg(feature = "yield-probe")]
mod yield_probe;

global_asm!(
    r#".section .text.entry,"ax""#,
    ".global _start",
    "_start:",
    "mov rdi, rsp",
    "call shell_main",
    "ud2",
);

const USAGE: &[u8] = b"usage: shell -c COMMAND\n";
const HELP: &[u8] = b"commands: help, echo TEXT, cat PATH, exit [STATUS]\n";

#[unsafe(no_mangle)]
extern "C" fn shell_main(stack: *const usize) -> ! {
    let mut line = [0; MAX_COMMAND_BYTES + 1];
    // SAFETY: _start forwards the initial stack from the native ELF loader.
    // A matching argc gives access to each required argument and the null
    // slot. Each pointed-to argument has a readable NUL terminator.
    let args = unsafe {
        let aligned = stack.addr().is_multiple_of(16);
        if aligned && *stack == 2 && *stack.add(3) == 0 {
            let flag = with_exposed_provenance(*stack.add(2));
            if copy_argument(flag, &mut [0; 14]) == Some(b"--interactive".as_slice()) {
                exit(interactive());
            }
            None
        } else if aligned && *stack == 3 && *stack.add(4) == 0 {
            let flag = with_exposed_provenance(*stack.add(2));
            let command = with_exposed_provenance(*stack.add(3));
            let mut flag_buffer = [0; 3];
            if copy_argument(flag, &mut flag_buffer) == Some(b"-c".as_slice()) {
                copy_argument(command, &mut line)
            } else {
                None
            }
        } else {
            None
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

fn interactive() -> u32 {
    const INIT: u64 = 1;
    let mut short = [0u8; 4];
    let mut message = [0u8; 32];
    if read_console_byte() != Err(ProcessError::Kernel(-13))
        || send_message(INIT, b"reverse") != Err(ProcessError::Kernel(-13))
        || receive_message(INIT, &mut short) != Err(ProcessError::Kernel(-90))
        || short != [0; 4]
        || !matches!(receive_message(INIT, &mut message), Ok(len) if &message[..len] == b"console-ready")
        || write_console(b"shell: init channel ready\n").is_err()
    {
        return 1;
    }
    let mut input = LineInput::default();
    loop {
        if write_console(b"bnix> ").is_err() {
            return 1;
        }
        let line = loop {
            let Ok(byte) = read_console_byte() else {
                let _ = write_console(b"shell: console read failed\n");
                return 1;
            };
            match input.push(byte) {
                LineEvent::Pending => {}
                event => break event,
            }
        };
        if write_console(b"\n").is_err() {
            return 1;
        }
        match line {
            LineEvent::Ready(bytes) => match execute(bytes) {
                Ok(LineResult::Exit(status)) => return status,
                Ok(LineResult::Continue(_)) => {}
                Err(_) => return 1,
            },
            LineEvent::TooLong => {
                if write_console(b"shell: line too long\n").is_err() {
                    return 1;
                }
            }
            LineEvent::Pending => unreachable!("a complete input line is required"),
        }
    }
}

fn execute(line: &[u8]) -> Result<LineResult, WriteError> {
    #[cfg(feature = "yield-probe")]
    if line == b"yield-child" {
        return Ok(LineResult::Exit(yield_probe::run()?));
    }
    #[cfg(feature = "sleep-probe")]
    if line == b"sleep-child" {
        return Ok(LineResult::Exit(sleep_probe::run()?));
    }
    #[cfg(feature = "storage-probe")]
    if let Some(status) = storage_probe::dispatch(line)? {
        return Ok(LineResult::Continue(status));
    }
    #[cfg(feature = "supervision-probe")]
    if line == b"fault-probe" {
        // SAFETY: This opt-in fixture intentionally faults in CPL3 so the
        // normal init supervisor must reap it and start a fresh process.
        unsafe { core::arch::asm!("ud2", options(noreturn)) };
    }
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
        Ok(Command::Cat(path)) => cat(path)?,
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

fn cat(path: &str) -> Result<u32, WriteError> {
    let Ok(mut file) = ReadOnlyFile::open(path) else {
        write_console(b"cat: open failed\n")?;
        return Ok(1);
    };
    let mut data = [0_u8; 256];
    loop {
        match file.read(&mut data) {
            Ok(0) => return Ok(0),
            Ok(length) => write_console(&data[..length])?,
            Err(_) => {
                write_console(b"cat: read failed\n")?;
                return Ok(1);
            }
        }
    }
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
