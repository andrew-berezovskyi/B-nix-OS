#![no_std]
#![no_main]

use core::arch::global_asm;
use core::panic::PanicInfo;
use core::ptr::{read_volatile, with_exposed_provenance};

use bnix_runtime::{exit, write_console};

#[cfg(feature = "sleep-cancel-probe")]
mod sleep_cancel_probe;
#[cfg(feature = "sleep-probe")]
mod sleep_probe;
#[cfg(feature = "yield-probe")]
mod yield_probe;

global_asm!(
    r#".section .text.entry,"ax""#,
    ".global _start",
    "_start:",
    "mov rdi, rsp",
    "call init",
    "ud2",
);

#[unsafe(no_mangle)]
extern "C" fn init(stack: *const usize) -> ! {
    if !stack.addr().is_multiple_of(16) {
        exit(1);
    }
    // SAFETY: The native loader supplies one argument, followed by a null
    // pointer. argv[0] points to the complete NUL-terminated path.
    let valid = unsafe {
        *stack == 1 && *stack.add(2) == 0 && {
            let name = with_exposed_provenance::<u8>(*stack.add(1));
            b"/sbin/init\0"
                .iter()
                .enumerate()
                .all(|(index, byte)| read_volatile(name.add(index)) == *byte)
        }
    };
    if !valid {
        exit(2);
    }
    if write_console(b"init: native userspace started\n").is_err() {
        exit(3);
    }
    #[cfg(all(
        feature = "supervisor",
        not(any(
            feature = "sleep-probe",
            feature = "sleep-cancel-probe",
            feature = "yield-probe"
        ))
    ))]
    supervise();
    #[cfg(feature = "sleep-probe")]
    sleep_probe::run();
    #[cfg(feature = "sleep-cancel-probe")]
    sleep_cancel_probe::run();
    #[cfg(feature = "yield-probe")]
    yield_probe::run();
    exit(0);
}

#[cfg(all(
    feature = "supervisor",
    not(any(
        feature = "sleep-probe",
        feature = "sleep-cancel-probe",
        feature = "yield-probe"
    ))
))]
fn supervise() {
    use bnix_runtime::{ChildStatus, ProcessError, read_console_byte, send_message, spawn, wait};

    if spawn(b"/sbin/init", &[]) != Err(ProcessError::Kernel(-13)) {
        exit(8);
    }
    if read_console_byte() != Err(ProcessError::Kernel(-13)) {
        exit(9);
    }
    // Reap an attributable fault before granting fresh process, mailbox and
    // console ownership. The restart budget contains repeated failure.
    for attempt in 0..2 {
        let Ok(child) = spawn(b"/bin/shell", &[b"--interactive"]) else {
            exit(5);
        };
        // Let the stock interactive shell reach its short receive. The
        // runner independently requires an actual blocked peer publication.
        #[cfg(feature = "ipc-wake-probe")]
        if bnix_runtime::sleep_ticks(32).is_err()
            || write_console(b"init: IPC sender resumed\n").is_err()
        {
            exit(11);
        }
        if send_message(child, b"console-ready").is_err() {
            exit(10);
        }
        let Ok(status) = wait(child) else {
            exit(6);
        };
        if wait(child) != Err(ProcessError::Kernel(-10)) {
            exit(6);
        }
        match status {
            ChildStatus::Exited(status) => {
                report_exit(status);
                return;
            }
            ChildStatus::Fault { .. } | ChildStatus::InvalidReturn if attempt == 0 => {
                if write_console(b"init: native child fault reaped; restarting\n").is_err() {
                    exit(7);
                }
            }
            ChildStatus::Fault { .. } | ChildStatus::InvalidReturn => {
                let _ =
                    write_console(b"init: native child fault reaped; restart budget exhausted\n");
                exit(6);
            }
        }
    }
    unreachable!();
}

#[cfg(all(
    feature = "supervisor",
    not(any(
        feature = "sleep-probe",
        feature = "sleep-cancel-probe",
        feature = "yield-probe"
    ))
))]
fn report_exit(status: u32) {
    let mut decimal = [0u8; 10];
    let mut first = decimal.len();
    let mut remainder = status;
    loop {
        first -= 1;
        decimal[first] = b'0' + (remainder % 10) as u8;
        remainder /= 10;
        if remainder == 0 {
            break;
        }
    }
    if write_console(b"init: native child reaped status=")
        .and_then(|()| write_console(&decimal[first..]))
        .and_then(|()| write_console(b"\n"))
        .is_err()
    {
        exit(7);
    }
}

#[panic_handler]
fn panic(_: &PanicInfo<'_>) -> ! {
    exit(4)
}
