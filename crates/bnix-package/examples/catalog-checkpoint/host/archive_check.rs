use std::path::Path;

use bnix_package::{
    Dependency, Version, archive::Archive, catalog_snapshot::Snapshot, installed_graph::Target,
    payload::StagedFile, update::Channel,
};

use super::{Result, crypto};

pub(super) fn read(path: &Path) -> Result<Vec<u8>> {
    const MAX_ARCHIVE_BYTES: usize = 16 * 1024 * 1024;
    super::local_input::read(path, MAX_ARCHIVE_BYTES)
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
