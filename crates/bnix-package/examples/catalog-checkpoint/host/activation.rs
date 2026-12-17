use std::{env, ffi::OsString, path::Path};

use bnix_package::{
    MAX_BYTES, Manifest,
    catalog_index::{MAX_INDEX_BYTES, Releases},
    catalog_signature::{self, Algorithm, ENVELOPE_BYTES, Envelope, SignedEvidence},
    catalog_trust::{Baseline, Checkpoint, Evidence, Policy, STATEMENT_BYTES, Scope},
};
use core::num::NonZeroU64;

use super::{Result, crypto, provider::Store};

pub(super) const USAGE: &str = "usage: catalog-checkpoint activate FLOCK DIRECTORY OPENSSL REPOSITORY_HEX CHANNEL KEY_ID_HEX PUBLIC_DER UTC MAX_AGE MAX_VALIDITY bootstrap|resume STATEMENT INDEX ENVELOPE [RELEASE_CHANNEL MANIFEST]...";
const MAX_RELEASES: usize = 128;
pub(super) const MAX_ARGUMENTS: usize = 1 + 14 + 2 * MAX_RELEASES;

pub(super) fn run(args: &[OsString]) -> Result<()> {
    let [
        flock,
        directory,
        openssl,
        repository,
        channel,
        key_id,
        public_key,
        now,
        max_age,
        max_validity,
        mode,
        statement,
        index,
        envelope,
        release_args @ ..,
    ] = args
    else {
        return Err(USAGE.into());
    };
    if release_args.len() % 2 != 0 || release_args.len() / 2 > MAX_RELEASES {
        return Err("supply at most 128 release channel and manifest pairs".into());
    }
    let scope = Scope {
        repository: crypto::hex(repository)?,
        channel: crypto::parse_channel(channel)?,
    };
    let policy = Policy {
        scope,
        max_age_seconds: NonZeroU64::new(seconds(max_age)?).ok_or("maximum age must be nonzero")?,
        max_validity_seconds: NonZeroU64::new(seconds(max_validity)?)
            .ok_or("maximum validity must be nonzero")?,
    };
    let now = seconds(now)?;
    let openssl = crypto::openssl_path(Path::new(openssl))?;
    let key_id = crypto::hex(key_id)?;
    let public_key = crypto::read_exact::<{ crypto::PUBLIC_KEY_BYTES }>(Path::new(public_key))?;
    let statement = crypto::read_exact::<STATEMENT_BYTES>(Path::new(statement))?;
    let envelope = crypto::read_exact::<ENVELOPE_BYTES>(Path::new(envelope))?;
    let checkpoint = Checkpoint::decode_statement(&statement)
        .map_err(|error| format!("invalid trust statement {error:?}"))?;
    if checkpoint.scope != scope {
        return Err("statement scope differs from the pinned repository or channel".into());
    }
    let verified_envelope = Envelope::parse(&envelope)
        .map_err(|error| format!("invalid detached envelope {error:?}"))?;
    if verified_envelope.algorithm != Algorithm::Ed25519 || verified_envelope.key_id != &key_id {
        return Err("envelope algorithm or key ID differs from the pinned key".into());
    }
    {
        let scratch = crypto::Scratch::new(&env::temp_dir())?;
        crypto::verify_ed25519(
            openssl,
            &scratch,
            &public_key,
            &statement,
            verified_envelope.signature,
        )?;
    }

    let index = crypto::read_bounded(Path::new(index), MAX_INDEX_BYTES)?;
    let mut channels = Vec::with_capacity(release_args.len() / 2);
    let mut manifest_bytes = Vec::with_capacity(release_args.len() / 2);
    for pair in release_args.chunks_exact(2) {
        channels.push(crypto::parse_channel(&pair[0])?);
        manifest_bytes.push(crypto::read_bounded(Path::new(&pair[1]), MAX_BYTES)?);
    }
    let original: Vec<&[u8]> = manifest_bytes.iter().map(Vec::as_slice).collect();
    let manifests: Vec<_> = original
        .iter()
        .enumerate()
        .map(|(index, bytes)| {
            Manifest::parse(bytes).map_err(|error| format!("release manifest {index}: {error:?}"))
        })
        .collect::<std::result::Result<_, _>>()?;

    let store = Store::open(Path::new(directory), Path::new(flock))?;
    let baseline = match mode.to_str() {
        Some("bootstrap") => Baseline::Bootstrap,
        Some("resume") => Baseline::Resume(store.current(scope)?.ok_or("no checkpoint to resume")?),
        _ => return Err("select bootstrap or resume explicitly".into()),
    };

    let mut digest_error = None;
    let prepared = catalog_signature::prepare(
        policy,
        SignedEvidence {
            catalogue: Evidence {
                statement: &statement,
                index: &index,
            },
            envelope: &envelope,
        },
        Releases {
            manifests: &manifests,
            original: &original,
            channels: &channels,
        },
        now,
        baseline,
        // Policy sees the same immutable statement and detached fields just verified above.
        |request| {
            request.scope == scope
                && request.envelope == verified_envelope
                && core::ptr::eq(request.statement, &statement)
        },
        |bytes| match crypto::sha256(openssl, bytes) {
            Ok(digest) => digest,
            Err(error) => {
                // The policy callback is infallible. Discard the prepared
                // result after any provider failure, regardless of this value.
                digest_error = Some(error);
                [0; 32]
            }
        },
    );
    if let Some(error) = digest_error {
        return Err(error);
    }
    let pending = prepared.map_err(|error| format!("catalogue rejected: {error:?}"))?;
    let mut persistence = None;
    let active = pending.activate(now, |expected, candidate| {
        let result = store.compare_and_persist(scope, expected, candidate);
        let accepted = matches!(result, Ok(true));
        persistence = Some(result);
        accepted
    });
    match persistence {
        Some(Err(error)) => return Err(error.into()),
        Some(Ok(false)) => return Err("durable checkpoint changed; reload before retrying".into()),
        _ => {}
    }
    let active = active.map_err(|error| format!("catalogue activation rejected: {error:?}"))?;
    println!(
        "Accepted local catalogue sequence {} after durable checkpoint comparison",
        active.checkpoint().sequence
    );
    Ok(())
}

fn seconds(input: &OsString) -> Result<u64> {
    input
        .to_str()
        .filter(|text| !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit()))
        .and_then(|text| text.parse().ok())
        .ok_or_else(|| "expected unsigned decimal UTC seconds or duration".into())
}
