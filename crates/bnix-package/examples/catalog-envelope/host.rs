use std::{
    env,
    ffi::OsString,
    fs::{self, DirBuilder, File},
    io::{self, Read, Write},
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
    process::{self, Command, Stdio},
};

use bnix_package::{
    catalog_index::{MAX_INDEX_BYTES, coverage_channel},
    catalog_signature::{Algorithm, ENVELOPE_BYTES, Envelope},
    catalog_trust::{Checkpoint, STATEMENT_BYTES, Scope},
    update::Channel,
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const USAGE: &str = "usage: catalog-envelope verify OPENSSL REPOSITORY_HEX CHANNEL KEY_ID_HEX PUBLIC_DER STATEMENT INDEX ENVELOPE\n       catalog-envelope wrap OPENSSL REPOSITORY_HEX CHANNEL KEY_ID_HEX PUBLIC_DER STATEMENT INDEX SIGNATURE NEW_ENVELOPE";
const SPKI_ED25519_PREFIX: &[u8] = b"\x30\x2a\x30\x05\x06\x03\x2b\x65\x70\x03\x21\x00";
const PUBLIC_KEY_BYTES: usize = SPKI_ED25519_PREFIX.len() + 32;
const SCRATCH_FILES: [&str; 5] = ["key.der", "statement", "index", "signature", "envelope"];

pub(super) fn run() -> Result<()> {
    let args: Vec<OsString> = env::args_os().skip(1).take(11).collect();
    let (common, output) = match args.as_slice() {
        [mode, common @ ..] if mode == "verify" && common.len() == 8 => (common, None),
        [mode, common @ .., output] if mode == "wrap" && common.len() == 8 => {
            (common, Some(Path::new(output)))
        }
        _ => return Err(USAGE.into()),
    };

    let openssl = Path::new(&common[0]);
    if !openssl.is_absolute() || !openssl.is_file() {
        return Err("supply an absolute path to the trusted OpenSSL 3 executable".into());
    }
    let scope = Scope {
        repository: hex(&common[1])?,
        channel: match common[2].to_str() {
            Some("stable") => Channel::Stable,
            Some("beta") => Channel::Beta,
            Some("development") => Channel::Development,
            _ => return Err("channel must be stable, beta or development".into()),
        },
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
    let index_path = scratch.write("index", &index)?;
    let actual_digest = provider(openssl)
        .args(["dgst", "-provider", "default", "-sha256", "-binary"])
        .arg(index_path)
        .output()?;
    if !actual_digest.status.success() || actual_digest.stdout != checkpoint.index_sha256 {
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

fn provider(openssl: &Path) -> Command {
    let mut command = Command::new(openssl);
    command
        .env_clear()
        .env("OPENSSL_CONF", "/dev/null")
        .stdin(Stdio::null())
        .stderr(Stdio::null());
    command
}

fn verify_ed25519(
    openssl: &Path,
    scratch: &Scratch,
    public_key: &[u8; PUBLIC_KEY_BYTES],
    statement: &[u8],
    signature: &[u8; 64],
) -> Result<()> {
    if !public_key.starts_with(SPKI_ED25519_PREFIX) {
        return Err("public key must be canonical Ed25519 SubjectPublicKeyInfo DER".into());
    }
    let key = scratch.write("key.der", public_key)?;
    let statement = scratch.write("statement", statement)?;
    let signature = scratch.write("signature", signature)?;
    let status = provider(openssl)
        .args([
            "pkeyutl",
            "-provider",
            "default",
            "-verify",
            "-rawin",
            "-pubin",
            "-keyform",
            "DER",
            "-inkey",
        ])
        .arg(key)
        .arg("-in")
        .arg(statement)
        .arg("-sigfile")
        .arg(signature)
        .stdout(Stdio::null())
        .status()?;
    if !status.success() {
        return Err("Ed25519 signature verification failed".into());
    }
    Ok(())
}

fn read_bounded(path: &Path, limit: usize) -> Result<Vec<u8>> {
    if !fs::symlink_metadata(path)?.is_file() {
        return Err("inputs must be local regular files".into());
    }
    let file = File::open(path)?;
    if !file.metadata()?.is_file() {
        return Err("inputs must be local regular files".into());
    }
    let mut bytes = Vec::new();
    file.take(limit as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > limit {
        return Err("input exceeds its size limit".into());
    }
    Ok(bytes)
}

fn read_exact<const N: usize>(path: &Path) -> Result<[u8; N]> {
    read_bounded(path, N)?
        .try_into()
        .map_err(|_| "input has the wrong fixed byte length".into())
}

fn hex(value: &OsString) -> Result<[u8; 32]> {
    let text = value
        .to_str()
        .filter(|text| text.len() == 64)
        .ok_or("expected 64 ASCII hex digits")?;
    let mut result = [0; 32];
    for (byte, pair) in result.iter_mut().zip(text.as_bytes().chunks_exact(2)) {
        let digit = |value| match value {
            b'0'..=b'9' => Some(value - b'0'),
            b'a'..=b'f' => Some(value - b'a' + 10),
            _ => None,
        };
        *byte = (digit(pair[0]).ok_or("expected lowercase hex")? << 4)
            | digit(pair[1]).ok_or("expected lowercase hex")?;
    }
    Ok(result)
}

struct Scratch(PathBuf);

impl Scratch {
    fn new(parent: &Path) -> Result<Self> {
        for attempt in 0..128 {
            let path = parent.join(format!(".bnix-catalog-{}-{attempt}", process::id()));
            match DirBuilder::new().mode(0o700).create(&path) {
                Ok(()) => return Ok(Self(path)),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(error.into()),
            }
        }
        Err("could not allocate a private temporary directory".into())
    }

    fn write(&self, name: &str, bytes: &[u8]) -> Result<PathBuf> {
        let path = self.0.join(name);
        File::create_new(&path)?.write_all(bytes)?;
        Ok(path)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        for name in SCRATCH_FILES {
            let _ = fs::remove_file(self.0.join(name));
        }
        let _ = fs::remove_dir(&self.0);
    }
}

#[cfg(test)]
mod tests;
