//! A local Linux/WSL compare-and-persist provider for catalog_trust::Pending.

use std::{
    fmt::Write as _,
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    os::{
        fd::AsRawFd,
        unix::fs::{MetadataExt, OpenOptionsExt},
    },
    path::{Path, PathBuf},
    process::{self, Command, Stdio},
};

use bnix_package::{
    catalog_trust::{Checkpoint, STATEMENT_BYTES, Scope},
    update::Channel,
};

/// Requires a private, service-owned, stable directory on a local Linux
/// filesystem. Every writer must cooperate with the same directory flock.
pub(super) struct Store {
    directory: File,
    flock: PathBuf,
}

impl Store {
    pub(super) fn open(path: &Path, flock: &Path) -> io::Result<Self> {
        if !flock.is_absolute() || !flock.is_file() {
            return Err(invalid(
                "supply an absolute path to the trusted util-linux flock executable",
            ));
        }
        let before = fs::symlink_metadata(path)?;
        if !before.is_dir() || before.mode() & 0o077 != 0 || before.uid() != effective_uid()? {
            return Err(invalid(
                "checkpoint directory must be private and owned by the service user",
            ));
        }
        let directory = File::open(path)?;
        let opened = directory.metadata()?;
        if !opened.is_dir() || opened.dev() != before.dev() || opened.ino() != before.ino() {
            return Err(invalid("checkpoint directory changed during open"));
        }
        Ok(Self {
            directory,
            flock: flock.to_owned(),
        })
    }

    pub(super) fn current(&self, scope: Scope) -> io::Result<Option<Checkpoint>> {
        let _guard = self.lock()?;
        Ok(self.read_current(scope)?.map(|(checkpoint, _)| checkpoint))
    }

    /// Reconfirm exact durable state and retain its lock for a bounded query.
    /// Synchronization also covers a previously visible but uncertain record.
    pub(super) fn with_durable_checkpoint<T>(
        &self,
        expected: Checkpoint,
        use_checkpoint: impl FnOnce(Checkpoint) -> T,
    ) -> io::Result<T> {
        let _guard = self.lock()?;
        let Some((checkpoint, file)) = self.read_current(expected.scope)? else {
            return Err(invalid("no durable checkpoint for this catalogue"));
        };
        if checkpoint != expected {
            return Err(invalid(
                "signed catalogue is not the current durable checkpoint",
            ));
        }
        file.sync_all().map_err(uncertain)?;
        self.directory.sync_all().map_err(uncertain)?;
        Ok(use_checkpoint(checkpoint))
    }

    /// Return true only after the exact comparison and durable publication.
    /// A publication/sync error is uncertain. Reload under the lock before acting.
    pub(super) fn compare_and_persist(
        &self,
        scope: Scope,
        expected: Option<Checkpoint>,
        candidate: Checkpoint,
    ) -> io::Result<bool> {
        if candidate.scope != scope || expected.is_some_and(|prior| prior.scope != scope) {
            return Err(invalid(
                "checkpoint differs from the pinned repository or channel",
            ));
        }
        if let Some(prior) = expected {
            if candidate.sequence < prior.sequence
                || candidate.issued_at < prior.issued_at
                || (candidate.sequence == prior.sequence && candidate != prior)
            {
                return Err(invalid("checkpoint rollback or same-sequence conflict"));
            }
            prior.encode_statement().map_err(checkpoint_error)?;
        }
        let bytes = candidate.encode_statement().map_err(checkpoint_error)?;

        let _guard = self.lock()?;
        let current = self.read_current(scope)?;
        if current.as_ref().map(|(checkpoint, _)| *checkpoint) != expected {
            return Ok(false);
        }
        if let Some((checkpoint, file)) = current {
            if checkpoint == candidate {
                file.sync_all().map_err(uncertain)?;
                self.directory.sync_all().map_err(uncertain)?;
                return Ok(true);
            }
        }

        let (temporary, mut file) = self.stage()?;
        file.write_all(&bytes)?;
        file.sync_all()?;
        fs::rename(&temporary.0, self.record_path(scope)).map_err(uncertain)?;
        self.directory.sync_all().map_err(uncertain)?;
        Ok(true)
    }

    fn lock(&self) -> io::Result<File> {
        // Reopen the anchored inode for a distinct open-file description on
        // each call. The child locks a duplicate; retaining this fd retains the lock.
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
                "could not acquire the checkpoint directory lock",
            ));
        }
        Ok(descriptor)
    }

    fn anchor(&self) -> PathBuf {
        PathBuf::from(format!("/proc/self/fd/{}", self.directory.as_raw_fd()))
    }

    fn record_path(&self, scope: Scope) -> PathBuf {
        let mut name = String::from("catalogue-");
        for byte in scope.repository {
            write!(&mut name, "{byte:02x}").expect("String writes do not fail");
        }
        name.push_str(match scope.channel {
            Channel::Stable => "-stable.checkpoint",
            Channel::Beta => "-beta.checkpoint",
            Channel::Development => "-development.checkpoint",
        });
        self.anchor().join(name)
    }

    fn read_current(&self, scope: Scope) -> io::Result<Option<(Checkpoint, File)>> {
        let path = self.record_path(scope);
        match fs::symlink_metadata(&path) {
            Ok(_) => {
                let (checkpoint, file) = read_checkpoint(&path)?;
                if checkpoint.scope != scope || file.metadata()?.mode() & 0o077 != 0 {
                    return Err(invalid("checkpoint has the wrong scope or is not private"));
                }
                Ok(Some((checkpoint, file)))
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        }
    }

    fn stage(&self) -> io::Result<(Temporary, File)> {
        for attempt in 0..128 {
            let path = self
                .anchor()
                .join(format!(".catalogue-{}-{attempt}.tmp", process::id()));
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
            "could not allocate a fresh checkpoint staging file",
        ))
    }
}

struct Temporary(PathBuf);

impl Drop for Temporary {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

pub(super) fn read_checkpoint(path: &Path) -> io::Result<(Checkpoint, File)> {
    let before = fs::symlink_metadata(path)?;
    if !before.is_file() || before.len() != STATEMENT_BYTES as u64 {
        return Err(invalid(
            "checkpoint must be a regular file of exactly 98 bytes",
        ));
    }
    let file = File::open(path)?;
    let opened = file.metadata()?;
    if !opened.is_file() || opened.dev() != before.dev() || opened.ino() != before.ino() {
        return Err(invalid("checkpoint changed during open"));
    }
    let mut bytes = Vec::with_capacity(STATEMENT_BYTES);
    (&file)
        .take(STATEMENT_BYTES as u64 + 1)
        .read_to_end(&mut bytes)?;
    let checkpoint = Checkpoint::decode_statement(&bytes).map_err(checkpoint_error)?;
    Ok((checkpoint, file))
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

fn checkpoint_error(error: bnix_package::catalog_trust::Error) -> io::Error {
    invalid(&format!("invalid checkpoint bytes: {error:?}"))
}

fn uncertain(error: io::Error) -> io::Error {
    io::Error::other(format!(
        "checkpoint publication may be visible but was not confirmed durable: {error}"
    ))
}

#[cfg(test)]
mod tests;
