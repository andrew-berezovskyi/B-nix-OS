//! Local Linux/WSL catalogue compare-and-persist policy.

use std::{fmt::Write as _, fs::File, io, path::Path};

use bnix_package::{
    catalog_trust::{Checkpoint, STATEMENT_BYTES, Scope},
    update::Channel,
};

use super::private_store::{LockedStore, PrivateStore, read_record};

pub(super) struct Store {
    directory: PrivateStore,
}

impl Store {
    pub(super) fn open(path: &Path, flock: &Path) -> io::Result<Self> {
        Ok(Self {
            directory: PrivateStore::open(path, flock)?,
        })
    }

    pub(super) fn current(&self, scope: Scope) -> io::Result<Option<Checkpoint>> {
        Ok(read_current(&self.directory.lock()?, scope)?.map(|(checkpoint, _)| checkpoint))
    }

    /// Reconfirm exact durable state and retain its lock for a bounded query.
    pub(super) fn with_durable_checkpoint<T>(
        &self,
        expected: Checkpoint,
        use_checkpoint: impl FnOnce(Checkpoint) -> T,
    ) -> io::Result<T> {
        let locked = self.directory.lock()?;
        let Some((checkpoint, file)) = read_current(&locked, expected.scope)? else {
            return Err(invalid("no durable checkpoint for this catalogue"));
        };
        if checkpoint != expected {
            return Err(invalid(
                "signed catalogue is not the current durable checkpoint",
            ));
        }
        locked.sync(&file)?;
        Ok(use_checkpoint(checkpoint))
    }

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

        let locked = self.directory.lock()?;
        let current = read_current(&locked, scope)?;
        if current.as_ref().map(|(checkpoint, _)| *checkpoint) != expected {
            return Ok(false);
        }
        if let Some((checkpoint, file)) = current
            && checkpoint == candidate
        {
            locked.sync(&file)?;
            return Ok(true);
        }
        locked.replace(&record_name(scope), &bytes)?;
        Ok(true)
    }
}

fn record_name(scope: Scope) -> String {
    let mut name = String::from("catalogue-");
    for byte in scope.repository {
        write!(&mut name, "{byte:02x}").expect("String writes do not fail");
    }
    name.push_str(match scope.channel {
        Channel::Stable => "-stable.checkpoint",
        Channel::Beta => "-beta.checkpoint",
        Channel::Development => "-development.checkpoint",
    });
    name
}

fn read_current(locked: &LockedStore<'_>, scope: Scope) -> io::Result<Option<(Checkpoint, File)>> {
    let Some((bytes, file)) = locked.read::<STATEMENT_BYTES>(&record_name(scope))? else {
        return Ok(None);
    };
    let checkpoint = Checkpoint::decode_statement(&bytes).map_err(checkpoint_error)?;
    if checkpoint.scope != scope {
        return Err(invalid("checkpoint has the wrong scope or is not private"));
    }
    Ok(Some((checkpoint, file)))
}

pub(super) fn read_checkpoint(path: &Path) -> io::Result<(Checkpoint, File)> {
    let (bytes, file) = read_record::<STATEMENT_BYTES>(path)?;
    let checkpoint = Checkpoint::decode_statement(&bytes).map_err(checkpoint_error)?;
    Ok((checkpoint, file))
}

fn invalid(reason: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, reason)
}

fn checkpoint_error(error: bnix_package::catalog_trust::Error) -> io::Error {
    invalid(&format!("invalid checkpoint bytes: {error:?}"))
}

#[cfg(test)]
mod tests;
