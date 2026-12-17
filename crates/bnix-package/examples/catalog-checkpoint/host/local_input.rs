use std::path::Path;

use super::Result;

#[cfg(target_arch = "x86_64")]
pub(super) fn read(path: &Path, max_bytes: usize) -> Result<Vec<u8>> {
    use std::{
        fs::{File, OpenOptions},
        io::Read,
        os::{fd::AsRawFd, unix::fs::OpenOptionsExt},
    };

    // Linux x86-64 UAPI. Pin the terminal object before opening it for I/O.
    const O_PATH: i32 = 0o10000000;
    const O_NOFOLLOW: i32 = 0o400000;
    let handle = OpenOptions::new()
        .read(true)
        .custom_flags(O_PATH | O_NOFOLLOW)
        .open(path)?;
    let metadata = handle.metadata()?;
    if !metadata.is_file() {
        return Err("inputs must be local regular files".into());
    }
    if metadata.len() > max_bytes as u64 {
        return Err("input exceeds its size limit".into());
    }
    let file = File::open(format!("/proc/self/fd/{}", handle.as_raw_fd()))?;
    let mut bytes = Vec::new();
    file.take(max_bytes as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > max_bytes as u64 {
        return Err("input exceeds its size limit".into());
    }
    Ok(bytes)
}

#[cfg(not(target_arch = "x86_64"))]
pub(super) fn read(_path: &Path, _max_bytes: usize) -> Result<Vec<u8>> {
    Err("pinned input reads require x86-64 Linux".into())
}
