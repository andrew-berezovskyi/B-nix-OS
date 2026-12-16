#![no_std]

//! Freestanding userspace wrappers for the implemented B-nix native ABI.

#[cfg(all(target_arch = "x86_64", target_os = "none"))]
use core::arch::asm;

#[cfg(any(test, all(target_arch = "x86_64", target_os = "none")))]
use bnix_abi::MAX_WRITE_BYTES;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WriteError {
    /// A negative status returned by the kernel.
    Kernel(i64),
    /// A successful call made no progress on a nonempty slice.
    NoProgress,
    /// The kernel reported more bytes than were submitted.
    InvalidCount,
}

/// Write all bytes to the native console, retrying positive short transfers.
///
/// On error a prefix may already have been written.
#[cfg(all(target_arch = "x86_64", target_os = "none"))]
pub fn write_console(bytes: &[u8]) -> Result<(), WriteError> {
    write_with(bytes, |chunk| {
        let result: i64;
        // SAFETY: This wrapper is only built for the bare-metal x86-64
        // userspace target. The kernel validates the borrowed buffer and
        // reads it synchronously, and SYSCALL clobbers RCX and R11.
        unsafe {
            asm!("syscall", inlateout("rax") bnix_abi::syscall::WRITE => result,
                in("rdi") bnix_abi::CONSOLE, in("rsi") chunk.as_ptr(), in("rdx") chunk.len(),
                lateout("rcx") _, lateout("r11") _, options(nostack));
        }
        result
    })
}

/// End the current native process.
#[cfg(all(target_arch = "x86_64", target_os = "none"))]
pub fn exit(status: u32) -> ! {
    // SAFETY: This wrapper is only built for x86-64 B-nix userspace. The
    // native exit consumes RDI and never returns to the exiting process.
    unsafe {
        asm!("syscall", "ud2", in("rax") bnix_abi::syscall::EXIT,
            in("rdi") u64::from(status), options(noreturn));
    }
}

#[cfg(any(test, all(target_arch = "x86_64", target_os = "none")))]
fn write_with(
    mut remaining: &[u8],
    mut transfer: impl FnMut(&[u8]) -> i64,
) -> Result<(), WriteError> {
    while !remaining.is_empty() {
        let chunk = &remaining[..remaining.len().min(MAX_WRITE_BYTES)];
        let sent = transfer(chunk);
        if sent < 0 {
            return Err(WriteError::Kernel(sent));
        }
        if sent == 0 {
            return Err(WriteError::NoProgress);
        }
        if sent as u64 > chunk.len() as u64 {
            return Err(WriteError::InvalidCount);
        }
        remaining = &remaining[sent as usize..];
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    extern crate std;

    use self::std::vec::Vec;

    use super::*;

    #[test]
    fn splits_and_retries_without_discarding_or_repeating_bytes() {
        let bytes: [u8; MAX_WRITE_BYTES * 2 + 13] =
            core::array::from_fn(|index| (index ^ (index >> 8)) as u8);
        let mut written = Vec::new();
        let mut calls = 0;
        write_with(&bytes, |chunk| {
            assert!(chunk.len() <= MAX_WRITE_BYTES);
            calls += 1;
            let sent = chunk.len().min(137);
            written.extend_from_slice(&chunk[..sent]);
            sent as i64
        })
        .unwrap();
        assert_eq!(calls, 4);
        assert_eq!(written, bytes);
    }

    #[test]
    fn rejects_failed_or_impossible_progress() {
        for (status, error) in [
            (-14, WriteError::Kernel(-14)),
            (0, WriteError::NoProgress),
            (4, WriteError::InvalidCount),
        ] {
            let mut calls = 0;
            assert_eq!(
                write_with(b"a", |_| {
                    calls += 1;
                    status
                }),
                Err(error)
            );
            assert_eq!(calls, 1);
        }
        assert_eq!(
            write_with(b"", |_| panic!("empty input must not transfer")),
            Ok(())
        );
    }
}
