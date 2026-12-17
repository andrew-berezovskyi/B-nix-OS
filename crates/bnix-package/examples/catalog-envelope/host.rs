use std::{env, ffi::OsString, fs, path::Path};

use bnix_package::{
    catalog_index::{MAX_INDEX_BYTES, coverage_channel},
    catalog_signature::{Algorithm, ENVELOPE_BYTES, Envelope},
    catalog_trust::{Checkpoint, STATEMENT_BYTES, Scope},
};

#[path = "../support/catalog_crypto.rs"]
mod crypto;
use crypto::{
    PUBLIC_KEY_BYTES, Result, Scratch, hex, openssl_path, parse_channel, read_bounded, read_exact,
    sha256, verify_ed25519,
};

const USAGE: &str = "usage: catalog-envelope verify OPENSSL REPOSITORY_HEX CHANNEL KEY_ID_HEX PUBLIC_DER STATEMENT INDEX ENVELOPE\n       catalog-envelope wrap OPENSSL REPOSITORY_HEX CHANNEL KEY_ID_HEX PUBLIC_DER STATEMENT INDEX SIGNATURE NEW_ENVELOPE";
pub(super) fn run() -> Result<()> {
    let args: Vec<OsString> = env::args_os().skip(1).take(11).collect();
    let (common, output) = match args.as_slice() {
        [mode, common @ ..] if mode == "verify" && common.len() == 8 => (common, None),
        [mode, common @ .., output] if mode == "wrap" && common.len() == 8 => {
            (common, Some(Path::new(output)))
        }
        _ => return Err(USAGE.into()),
    };

    let openssl = openssl_path(Path::new(&common[0]))?;
    let scope = Scope {
        repository: hex(&common[1])?,
        channel: parse_channel(&common[2])?,
    };
    let key_id = hex(&common[3])?;
    let public_key = read_exact::<PUBLIC_KEY_BYTES>(Path::new(&common[4]))?;
    let statement = read_exact::<STATEMENT_BYTES>(Path::new(&common[5]))?;
    let index = read_bounded(Path::new(&common[6]), MAX_INDEX_BYTES)?;
    let checkpoint = Checkpoint::decode_statement(&statement)
        .map_err(|error| format!("invalid trust statement {error:?}"))?;
    if checkpoint.scope != scope {
        return Err("statement repository or channel differs from the pinned scope".into());
    }
    if coverage_channel(&index).map_err(|error| format!("invalid catalogue header {error:?}"))?
        != scope.channel
    {
        return Err("catalogue coverage channel differs from the pinned scope".into());
    }

    let input = Path::new(&common[7]);
    let detached = if output.is_some() {
        let signature = read_exact::<64>(input)?;
        Envelope {
            algorithm: Algorithm::Ed25519,
            key_id: &key_id,
            signature: &signature,
        }
        .encode()
    } else {
        read_exact::<ENVELOPE_BYTES>(input)?
    };
    let envelope = Envelope::parse(&detached)
        .map_err(|error| format!("invalid detached envelope {error:?}"))?;
    if envelope.key_id != &key_id {
        return Err("envelope key ID differs from the pinned key ID".into());
    }

    let scratch = Scratch::new(&env::temp_dir())?;
    verify_ed25519(
        openssl,
        &scratch,
        &public_key,
        &statement,
        envelope.signature,
    )?;
    if sha256(openssl, &index)? != checkpoint.index_sha256 {
        return Err("catalog index SHA-256 verification failed".into());
    }
    if let Some(path) = output {
        let directory = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let staged = Scratch::new(directory)?;
        let envelope_path = staged.write("envelope", &detached)?;
        fs::hard_link(envelope_path, path)?;
    }
    println!("Verified detached signature, pinned scope, and exact catalog index digest");
    Ok(())
}

#[cfg(test)]
mod tests;
