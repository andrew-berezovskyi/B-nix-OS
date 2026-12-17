use std::path::Path;

use bnix_package::{
    Dependency, Version, archive::Archive, catalog_snapshot::Snapshot, installed_graph::Target,
    payload::StagedFile, update::Channel,
};

use super::{Result, crypto};

#[cfg(target_arch = "x86_64")]
pub(super) fn read(path: &Path) -> Result<Vec<u8>> {
    use std::{
        fs::{File, OpenOptions},
        io::Read,
        os::{fd::AsRawFd, unix::fs::OpenOptionsExt},
    };

    const MAX_ARCHIVE_BYTES: u64 = 16 * 1024 * 1024;
    // Linux x86-64 UAPI. Pin the terminal object before opening it for I/O.
    const O_PATH: i32 = 0o10000000;
    const O_NOFOLLOW: i32 = 0o400000;
    let handle = OpenOptions::new()
        .read(true)
        .custom_flags(O_PATH | O_NOFOLLOW)
        .open(path)?;
    let metadata = handle.metadata()?;
    if !metadata.is_file() {
        return Err("package archives must be local regular files".into());
    }
    if metadata.len() > MAX_ARCHIVE_BYTES {
        return Err("package archive exceeds the 16 MiB host verification limit".into());
    }
    let file = File::open(format!("/proc/self/fd/{}", handle.as_raw_fd()))?;
    let mut bytes = Vec::new();
    file.take(MAX_ARCHIVE_BYTES + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_ARCHIVE_BYTES {
        return Err("package archive exceeds the 16 MiB host verification limit".into());
    }
    Ok(bytes)
}

#[cfg(not(target_arch = "x86_64"))]
pub(super) fn read(_path: &Path) -> Result<Vec<u8>> {
    Err("host archive verification requires x86-64 Linux".into())
}

pub(super) fn verify(
    snapshot: &Snapshot<'_>,
    release: Dependency<'_>,
    target: Target,
    channel: Channel,
    archive: &Archive<'_>,
    openssl: &Path,
) -> Result<String> {
    let session = snapshot
        .session(&[], target, channel)
        .map_err(|error| format!("invalid catalogue target: {error:?}"))?;
    let mut scratch = vec![
        StagedFile {
            path: "",
            bytes: &[]
        };
        archive.files().count()
    ];
    let mut digest_error = None;
    let verified =
        session.verify_archive(
            release,
            archive,
            &mut scratch,
            |bytes| match crypto::sha256(openssl, bytes) {
                Ok(digest) => digest,
                Err(error) => {
                    digest_error = Some(error);
                    [0; 32]
                }
            },
        );
    if let Some(error) = digest_error {
        return Err(error);
    }
    let payload = verified.map_err(|error| format!("package archive rejected: {error:?}"))?;
    let Version(major, minor, patch) = payload.manifest().version;
    Ok(format!(
        "verified archive {} {major}.{minor}.{patch} ({} payload files)",
        payload.manifest().id,
        payload.files().count()
    ))
}
