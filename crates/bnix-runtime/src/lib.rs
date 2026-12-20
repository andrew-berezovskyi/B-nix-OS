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

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ProcessError {
    TooManyArguments,
    Kernel(i64),
    InvalidResult,
}

#[cfg(all(target_arch = "x86_64", target_os = "none"))]
pub struct ReadOnlyFile(u64);

#[cfg(all(target_arch = "x86_64", target_os = "none"))]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SeekFrom {
    Start(u64),
    Current(i64),
    End(i64),
}

#[cfg(all(target_arch = "x86_64", target_os = "none"))]
impl ReadOnlyFile {
    pub fn open(path: &str) -> Result<Self, ProcessError> {
        let result: i64;
        // SAFETY: The kernel snapshots the immutable path during the call.
        unsafe {
            asm!("syscall", inlateout("rax") bnix_abi::syscall::FILE_OPEN => result,
                in("rdi") path.as_ptr(), in("rsi") path.len(), in("rdx") 0_u64,
                lateout("rcx") _, lateout("r11") _, options(nostack));
        }
        match u64::try_from(result) {
            Ok(descriptor) if descriptor >= bnix_abi::FIRST_FILE_DESCRIPTOR => Ok(Self(descriptor)),
            Ok(_) => Err(ProcessError::InvalidResult),
            Err(_) => Err(ProcessError::Kernel(result)),
        }
    }

    pub fn read(&mut self, output: &mut [u8]) -> Result<usize, ProcessError> {
        let count = output.len().min(bnix_abi::MAX_FILE_READ_BYTES);
        let result: i64;
        // SAFETY: The destination remains exclusively borrowed until this
        // syscall returns, and the kernel validates writable user memory.
        unsafe {
            asm!("syscall", inlateout("rax") bnix_abi::syscall::FILE_READ => result,
                in("rdi") self.0, in("rsi") output.as_mut_ptr(), in("rdx") count,
                lateout("rcx") _, lateout("r11") _, options(nostack));
        }
        match usize::try_from(result) {
            Ok(read) if read <= count => Ok(read),
            Ok(_) => Err(ProcessError::InvalidResult),
            Err(_) => Err(ProcessError::Kernel(result)),
        }
    }

    pub fn seek(&mut self, position: SeekFrom) -> Result<u64, ProcessError> {
        seek_file(self.0, position)
    }

    /// Rename this descriptor's persistent file using the caller's parent
    /// directory permissions. The descriptor's contents, rights and cursor
    /// are unaffected. An immutable provider returns its normal error.
    pub fn rename(&self, destination: &str) -> Result<(), ProcessError> {
        rename_file(self.0, destination)
    }
}

#[cfg(all(target_arch = "x86_64", target_os = "none"))]
fn rename_file(descriptor: u64, destination: &str) -> Result<(), ProcessError> {
    let result: i64;
    // SAFETY: The destination remains immutably borrowed for this native
    // syscall. The kernel captures it before parking the issuing owner.
    unsafe {
        asm!("syscall", inlateout("rax") bnix_abi::syscall::FILE_RENAME => result,
            in("rdi") descriptor, in("rsi") destination.as_ptr(), in("rdx") destination.len(),
            lateout("rcx") _, lateout("r11") _, options(nostack));
    }
    decode_mutation(result)
}

#[cfg(any(test, all(target_arch = "x86_64", target_os = "none")))]
fn decode_mutation(result: i64) -> Result<(), ProcessError> {
    match result {
        0 => Ok(()),
        ..0 => Err(ProcessError::Kernel(result)),
        _ => Err(ProcessError::InvalidResult),
    }
}

/// Remove an existing regular file from its parent directory.
#[cfg(all(target_arch = "x86_64", target_os = "none"))]
pub fn unlink(path: &str) -> Result<(), ProcessError> {
    remove_path(path, bnix_abi::file_remove::UNLINK)
}

/// Remove an empty directory. The owner verifies its type and emptiness.
#[cfg(all(target_arch = "x86_64", target_os = "none"))]
pub fn remove_dir(path: &str) -> Result<(), ProcessError> {
    remove_path(path, bnix_abi::file_remove::RMDIR)
}

#[cfg(all(target_arch = "x86_64", target_os = "none"))]
fn remove_path(path: &str, kind: u64) -> Result<(), ProcessError> {
    let result: i64;
    // SAFETY: The path remains immutably borrowed until the native kernel
    // captures it. The kernel derives the issuing process and target inode.
    unsafe {
        asm!("syscall", inlateout("rax") bnix_abi::syscall::FILE_REMOVE => result,
            in("rdi") path.as_ptr(), in("rsi") path.len(), in("rdx") kind,
            lateout("rcx") _, lateout("r11") _, options(nostack));
    }
    decode_mutation(result)
}

/// Create an empty regular file with ordinary permission bits.
#[cfg(all(target_arch = "x86_64", target_os = "none"))]
pub fn create_file(path: &str, mode: u16) -> Result<(), ProcessError> {
    create_path(path, u64::from(mode))
}

/// Create an empty directory with ordinary permission bits.
#[cfg(all(target_arch = "x86_64", target_os = "none"))]
pub fn create_dir(path: &str, mode: u16) -> Result<(), ProcessError> {
    create_path(path, u64::from(mode) | bnix_abi::file_create::DIRECTORY)
}

#[cfg(all(target_arch = "x86_64", target_os = "none"))]
fn create_path(path: &str, flags: u64) -> Result<(), ProcessError> {
    let result: i64;
    // SAFETY: The path is borrowed until the kernel captures it. Only the
    // filesystem owner allocates the persistent identity.
    unsafe {
        asm!("syscall", inlateout("rax") bnix_abi::syscall::FILE_CREATE => result,
            in("rdi") path.as_ptr(), in("rsi") path.len(), in("rdx") flags,
            lateout("rcx") _, lateout("r11") _, options(nostack));
    }
    decode_mutation(result)
}

#[cfg(all(target_arch = "x86_64", target_os = "none"))]
fn seek_file(descriptor: u64, position: SeekFrom) -> Result<u64, ProcessError> {
    let (offset, origin) = match position {
        SeekFrom::Start(offset) if offset <= i64::MAX as u64 => (offset, 0),
        SeekFrom::Start(_) => return Err(ProcessError::InvalidResult),
        SeekFrom::Current(offset) => (offset.cast_unsigned(), 1),
        SeekFrom::End(offset) => (offset.cast_unsigned(), 2),
    };
    let result: i64;
    // SAFETY: This native call carries only the live descriptor and fixed-width
    // offset; the kernel validates its owner and checks the new cursor.
    unsafe {
        asm!("syscall", inlateout("rax") bnix_abi::syscall::FILE_SEEK => result,
            in("rdi") descriptor, in("rsi") offset, in("rdx") origin,
            lateout("rcx") _, lateout("r11") _, options(nostack));
    }
    u64::try_from(result).map_err(|_| ProcessError::Kernel(result))
}

/// A native writable file descriptor. Opening an immutable mount fails.
#[cfg(all(target_arch = "x86_64", target_os = "none"))]
pub struct WritableFile(u64);

#[cfg(all(target_arch = "x86_64", target_os = "none"))]
impl WritableFile {
    pub fn open(path: &str) -> Result<Self, ProcessError> {
        let result: i64;
        // SAFETY: The native kernel snapshots the immutable pathname and
        // grants only the write-only access requested here.
        unsafe {
            asm!("syscall", inlateout("rax") bnix_abi::syscall::FILE_OPEN => result,
                in("rdi") path.as_ptr(), in("rsi") path.len(), in("rdx") bnix_abi::file_access::WRITE_ONLY,
                lateout("rcx") _, lateout("r11") _, options(nostack));
        }
        match u64::try_from(result) {
            Ok(descriptor) if descriptor >= bnix_abi::FIRST_FILE_DESCRIPTOR => Ok(Self(descriptor)),
            Ok(_) => Err(ProcessError::InvalidResult),
            Err(_) => Err(ProcessError::Kernel(result)),
        }
    }

    /// Submit at most one ABI-sized slice; a positive result is durable for
    /// the native writable RootFS service. A caller can advance by that count.
    pub fn write(&mut self, input: &[u8]) -> Result<usize, ProcessError> {
        let count = input.len().min(bnix_abi::MAX_FILE_WRITE_BYTES);
        let result: i64;
        // SAFETY: The slice remains immutable until the kernel snapshots it.
        unsafe {
            asm!("syscall", inlateout("rax") bnix_abi::syscall::FILE_WRITE => result,
                in("rdi") self.0, in("rsi") input.as_ptr(), in("rdx") count,
                lateout("rcx") _, lateout("r11") _, options(nostack));
        }
        match usize::try_from(result) {
            Ok(written) if written <= count => Ok(written),
            Ok(_) => Err(ProcessError::InvalidResult),
            Err(_) => Err(ProcessError::Kernel(result)),
        }
    }

    pub fn seek(&mut self, position: SeekFrom) -> Result<u64, ProcessError> {
        seek_file(self.0, position)
    }

    /// Rename this descriptor's persistent file using the caller's parent
    /// directory permissions. The descriptor's contents, rights and cursor
    /// are unaffected. An immutable provider returns its normal error.
    pub fn rename(&self, destination: &str) -> Result<(), ProcessError> {
        rename_file(self.0, destination)
    }
}

#[cfg(all(target_arch = "x86_64", target_os = "none"))]
impl Drop for WritableFile {
    fn drop(&mut self) {
        // SAFETY: The process owns the descriptor until this one close.
        unsafe {
            asm!("syscall", inlateout("rax") bnix_abi::syscall::FILE_CLOSE => _,
                in("rdi") self.0, lateout("rcx") _, lateout("r11") _, options(nostack));
        }
    }
}

#[cfg(all(target_arch = "x86_64", target_os = "none"))]
impl Drop for ReadOnlyFile {
    fn drop(&mut self) {
        // SAFETY: The process owns this descriptor until its one close.
        unsafe {
            asm!("syscall", inlateout("rax") bnix_abi::syscall::FILE_CLOSE => _,
                in("rdi") self.0, lateout("rcx") _, lateout("r11") _, options(nostack));
        }
    }
}

/// Read one byte from the console assigned to the calling process.
#[cfg(all(target_arch = "x86_64", target_os = "none"))]
pub fn read_console_byte() -> Result<u8, ProcessError> {
    let mut byte = 0u8;
    let result: i64;
    // SAFETY: The writable byte remains live across the blocking call. The
    // kernel validates the current process's destination before copying.
    unsafe {
        asm!("syscall", inlateout("rax") bnix_abi::syscall::READ => result,
            in("rdi") bnix_abi::CONSOLE, in("rsi") &mut byte as *mut u8, in("rdx") 1_u64,
            lateout("rcx") _, lateout("r11") _, options(nostack));
    }
    match result {
        1 => Ok(byte),
        result if result < 0 => Err(ProcessError::Kernel(result)),
        _ => Err(ProcessError::InvalidResult),
    }
}

/// Copy one message to the configured peer mailbox.
#[cfg(all(target_arch = "x86_64", target_os = "none"))]
pub fn send_message(peer: u64, message: &[u8]) -> Result<(), ProcessError> {
    let result: i64;
    // SAFETY: The kernel snapshots the immutable source during the call.
    unsafe {
        asm!("syscall", inlateout("rax") bnix_abi::syscall::SEND => result,
            in("rdi") peer, in("rsi") message.as_ptr(), in("rdx") message.len(),
            lateout("rcx") _, lateout("r11") _, options(nostack));
    }
    match usize::try_from(result) {
        Ok(count) if count == message.len() && count != 0 => Ok(()),
        Ok(_) => Err(ProcessError::InvalidResult),
        Err(_) => Err(ProcessError::Kernel(result)),
    }
}

/// Read one complete message from the configured peer mailbox.
#[cfg(all(target_arch = "x86_64", target_os = "none"))]
pub fn receive_message(peer: u64, destination: &mut [u8]) -> Result<usize, ProcessError> {
    let result: i64;
    // SAFETY: The destination remains exclusively borrowed until this call
    // resumes, including any period when the kernel parks the caller.
    unsafe {
        asm!("syscall", inlateout("rax") bnix_abi::syscall::RECEIVE => result,
            in("rdi") peer, in("rsi") destination.as_mut_ptr(), in("rdx") destination.len(),
            lateout("rcx") _, lateout("r11") _, options(nostack));
    }
    match usize::try_from(result) {
        Ok(count) if count != 0 && count <= destination.len() => Ok(count),
        Ok(_) => Err(ProcessError::InvalidResult),
        Err(_) => Err(ProcessError::Kernel(result)),
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ChildStatus {
    Exited(u32),
    Fault { vector: u8, error: u32 },
    InvalidReturn,
}

/// Start an authorized program from the boot archive. The path supplies argv[0].
#[cfg(all(target_arch = "x86_64", target_os = "none"))]
pub fn spawn(path: &[u8], arguments: &[&[u8]]) -> Result<u64, ProcessError> {
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Argument {
        address: u64,
        length: u64,
    }

    let mut vector = [Argument {
        address: 0,
        length: 0,
    }; bnix_abi::MAX_SPAWN_ARGS];
    if arguments.len() > vector.len() {
        return Err(ProcessError::TooManyArguments);
    }
    for (descriptor, bytes) in vector.iter_mut().zip(arguments) {
        *descriptor = Argument {
            address: bytes.as_ptr().addr() as u64,
            length: bytes.len() as u64,
        };
    }
    let result: i64;
    // SAFETY: Path, vector and the strings remain borrowed through the call.
    // The kernel copies and validates them before returning.
    unsafe {
        asm!("syscall", inlateout("rax") bnix_abi::syscall::SPAWN => result,
            in("rdi") path.as_ptr(), in("rsi") path.len(), in("rdx") vector.as_ptr(),
            in("r10") arguments.len(), lateout("rcx") _, lateout("r11") _, options(nostack));
    }
    match result {
        ..0 => Err(ProcessError::Kernel(result)),
        0 => Err(ProcessError::InvalidResult),
        _ => Ok(result as u64),
    }
}

/// Suspend the calling process for 1 to MAX_SLEEP_TICKS serviced BSP
/// scheduler PIT ticks. This interval is not a wall-clock duration.
#[cfg(all(target_arch = "x86_64", target_os = "none"))]
pub fn sleep_ticks(ticks: u64) -> Result<(), ProcessError> {
    let result: i64;
    // SAFETY: The call takes a scalar delay and preserves the user stack.
    unsafe {
        asm!("syscall", inlateout("rax") bnix_abi::syscall::SLEEP_TICKS => result,
            in("rdi") ticks, lateout("rcx") _, lateout("r11") _, options(nostack));
    }
    match result {
        0 => Ok(()),
        ..0 => Err(ProcessError::Kernel(result)),
        _ => Err(ProcessError::InvalidResult),
    }
}

/// Voluntarily return the current process to the ordinary scheduler FIFO.
#[cfg(all(target_arch = "x86_64", target_os = "none"))]
pub fn yield_cpu() -> Result<(), ProcessError> {
    let result: i64;
    // SAFETY: The call takes no arguments and preserves the user stack.
    unsafe {
        asm!("syscall", inlateout("rax") bnix_abi::syscall::YIELD => result,
            lateout("rcx") _, lateout("r11") _, options(nostack));
    }
    match result {
        0 => Ok(()),
        ..0 => Err(ProcessError::Kernel(result)),
        _ => Err(ProcessError::InvalidResult),
    }
}

/// Wait for and reap one child of the calling process.
#[cfg(all(target_arch = "x86_64", target_os = "none"))]
pub fn wait(pid: u64) -> Result<ChildStatus, ProcessError> {
    let result: i64;
    // SAFETY: The call takes a scalar PID and preserves the user stack.
    unsafe {
        asm!("syscall", inlateout("rax") bnix_abi::syscall::WAIT => result,
            in("rdi") pid, lateout("rcx") _, lateout("r11") _, options(nostack));
    }
    decode_wait(result)
}

#[cfg(any(test, all(target_arch = "x86_64", target_os = "none")))]
fn decode_wait(result: i64) -> Result<ChildStatus, ProcessError> {
    let value = u64::try_from(result).map_err(|_| ProcessError::Kernel(result))?;
    let kind = value >> bnix_abi::WAIT_KIND_SHIFT;
    let payload = value & ((1 << bnix_abi::WAIT_KIND_SHIFT) - 1);
    match kind {
        0 if payload <= u64::from(u32::MAX) => Ok(ChildStatus::Exited(payload as u32)),
        1 if payload >> 40 == 0 => Ok(ChildStatus::Fault {
            vector: (payload >> 32) as u8,
            error: payload as u32,
        }),
        2 if payload == 0 => Ok(ChildStatus::InvalidReturn),
        _ => Err(ProcessError::InvalidResult),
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
    fn rename_accepts_only_zero_success_and_preserves_kernel_errors() {
        assert_eq!(decode_mutation(0), Ok(()));
        for error in [-9, -13, -14, -17, -18, -22, -30, -116] {
            assert_eq!(decode_mutation(error), Err(ProcessError::Kernel(error)));
        }
        for invalid in [1, i64::MAX] {
            assert_eq!(decode_mutation(invalid), Err(ProcessError::InvalidResult));
        }
    }

    #[test]
    fn decodes_only_defined_wait_results() {
        let kind = 1_i64 << bnix_abi::WAIT_KIND_SHIFT;
        assert_eq!(
            decode_wait(i64::from(u32::MAX)),
            Ok(ChildStatus::Exited(u32::MAX))
        );
        assert_eq!(
            decode_wait(kind | (14 << 32) | 5),
            Ok(ChildStatus::Fault {
                vector: 14,
                error: 5
            })
        );
        assert_eq!(decode_wait(2 * kind), Ok(ChildStatus::InvalidReturn));
        assert_eq!(decode_wait(-10), Err(ProcessError::Kernel(-10)));
        for invalid in [1 << 32, kind | (1 << 40), 2 * kind + 1, 3 * kind] {
            assert_eq!(decode_wait(invalid), Err(ProcessError::InvalidResult));
        }
    }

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
