//! Anchored fixed-record storage shared by the local Linux examples.

use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    os::{
        fd::AsRawFd,
        unix::fs::{MetadataExt, OpenOptionsExt},
    },
    path::{Component, Path, PathBuf},
    process::{self, Command, Stdio},
};

/// The caller provisions a stable, service-owned private local directory and
/// requires every writer to use the same directory flock.
pub(crate) struct PrivateStore {
    directory: File,
    flock: PathBuf,
}

pub(crate) struct LockedStore<'a> {
    store: &'a PrivateStore,
    _guard: File,
}

impl PrivateStore {
    pub(crate) fn open(path: &Path, flock: &Path) -> io::Result<Self> {
        if !flock.is_absolute() || !flock.is_file() {
            return Err(invalid(
                "supply an absolute path to the trusted util-linux flock executable",
            ));
        }
        let before = fs::symlink_metadata(path)?;
        if !before.is_dir() || before.mode() & 0o077 != 0 || before.uid() != effective_uid()? {
            return Err(invalid(
                "storage directory must be private and owned by the service user",
            ));
        }
        let directory = File::open(path)?;
        let opened = directory.metadata()?;
        if !opened.is_dir() || opened.dev() != before.dev() || opened.ino() != before.ino() {
            return Err(invalid("storage directory changed during open"));
        }
        Ok(Self {
            directory,
            flock: flock.to_owned(),
        })
    }

    pub(crate) fn lock(&self) -> io::Result<LockedStore<'_>> {
        // A new open-file description makes separate calls contend. The
        // parent retains the descriptor locked by the child.
        let descriptor = File::open(self.anchor())?;
        let status = Command::new(&self.flock)
            .env_clear()
            .args(["-x", "-w", "5", "0"])
            .stdin(Stdio::from(descriptor.try_clone()?))
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()?;
        if !status.success() {
            return Err(io::Error::other(
                "could not acquire the storage directory lock",
            ));
        }
        Ok(LockedStore {
            store: self,
            _guard: descriptor,
        })
    }

    pub(crate) fn anchor(&self) -> PathBuf {
        fd_path(&self.directory)
    }
}

impl LockedStore<'_> {
    pub(crate) fn read<const N: usize>(&self, name: &str) -> io::Result<Option<([u8; N], File)>> {
        let path = self.record_path(name)?;
        match read_record(&path) {
            Ok((bytes, file)) => {
                if file.metadata()?.mode() & 0o077 != 0 {
                    return Err(invalid("stored record is not private"));
                }
                Ok(Some((bytes, file)))
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        }
    }

    pub(crate) fn sync(&self, file: &File) -> io::Result<()> {
        file.sync_all().map_err(uncertain)?;
        self.store.directory.sync_all().map_err(uncertain)
    }

    /// Publish one regular file inside the locked directory. Errors from
    /// rename or directory sync leave durability unconfirmed.
    pub(crate) fn replace(&self, name: &str, bytes: &[u8]) -> io::Result<()> {
        let destination = self.record_path(name)?;
        let (temporary, mut file) = self.stage()?;
        file.write_all(bytes)?;
        file.sync_all()?;
        fs::rename(&temporary.0, destination).map_err(uncertain)?;
        self.store.directory.sync_all().map_err(uncertain)
    }

    fn record_path(&self, name: &str) -> io::Result<PathBuf> {
        let mut components = Path::new(name).components();
        if !matches!(components.next(), Some(Component::Normal(component)) if component == name)
            || components.next().is_some()
        {
            return Err(invalid("expected a single record file name"));
        }
        Ok(self.store.anchor().join(name))
    }

    fn stage(&self) -> io::Result<(Temporary, File)> {
        for attempt in 0..128 {
            let path = self
                .store
                .anchor()
                .join(format!(".bnix-record-{}-{attempt}.tmp", process::id()));
            match OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&path)
            {
                Ok(file) => return Ok((Temporary(path), file)),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(error),
            }
        }
        Err(io::Error::other(
            "could not allocate a fresh storage staging file",
        ))
    }
}

struct Temporary(PathBuf);

impl Drop for Temporary {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

pub(crate) fn read_record<const N: usize>(path: &Path) -> io::Result<([u8; N], File)> {
    let file = open_regular(path)?;
    if file.metadata()?.len() != N as u64 {
        return Err(invalid("record has the wrong fixed length"));
    }
    let mut bytes = [0; N];
    let mut reader = &file;
    if let Err(error) = reader.read_exact(&mut bytes) {
        return Err(if error.kind() == io::ErrorKind::UnexpectedEof {
            invalid("record has the wrong fixed length")
        } else {
            error
        });
    }
    if reader.read(&mut [0])? != 0 {
        return Err(invalid("record has the wrong fixed length"));
    }
    Ok((bytes, file))
}

#[cfg(target_arch = "x86_64")]
fn open_regular(path: &Path) -> io::Result<File> {
    // Linux x86-64 UAPI. Inspect the terminal inode before opening it for I/O.
    const O_PATH: i32 = 0o10000000;
    const O_NOFOLLOW: i32 = 0o400000;
    let handle = OpenOptions::new()
        .read(true)
        .custom_flags(O_PATH | O_NOFOLLOW)
        .open(path)?;
    if !handle.metadata()?.is_file() {
        return Err(invalid("record must be a local regular file"));
    }
    File::open(fd_path(&handle))
}

#[cfg(not(target_arch = "x86_64"))]
fn open_regular(path: &Path) -> io::Result<File> {
    let before = fs::symlink_metadata(path)?;
    if !before.is_file() {
        return Err(invalid("record must be a local regular file"));
    }
    let file = File::open(path)?;
    let opened = file.metadata()?;
    if !opened.is_file() || opened.dev() != before.dev() || opened.ino() != before.ino() {
        return Err(invalid("record changed during open"));
    }
    Ok(file)
}

fn fd_path(file: &File) -> PathBuf {
    PathBuf::from(format!("/proc/self/fd/{}", file.as_raw_fd()))
}

fn effective_uid() -> io::Result<u32> {
    let status = fs::read_to_string("/proc/self/status")?;
    status
        .lines()
        .find_map(|line| line.strip_prefix("Uid:"))
        .and_then(|line| line.split_ascii_whitespace().nth(1))
        .and_then(|uid| uid.parse().ok())
        .ok_or_else(|| io::Error::other("could not determine effective Linux user ID"))
}

fn invalid(reason: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, reason)
}

fn uncertain(error: io::Error) -> io::Error {
    io::Error::other(format!(
        "record publication may be visible but was not confirmed durable: {error}"
    ))
}
