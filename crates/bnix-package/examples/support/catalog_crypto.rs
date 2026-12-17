//! Shared Linux host helpers for the local catalogue examples.

use bnix_package::update::Channel;
use std::{
    ffi::{OsStr, OsString},
    fs::{self, DirBuilder, File},
    io::{self, Read, Write},
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
    process::{self, Command, Stdio},
};

pub(crate) type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

pub(crate) fn openssl_path(path: &Path) -> Result<&Path> {
    if !path.is_absolute() || !path.is_file() {
        return Err("supply an absolute path to the trusted OpenSSL 3 executable".into());
    }
    Ok(path)
}

pub(crate) fn parse_channel(input: &OsStr) -> Result<Channel> {
    match input.to_str() {
        Some("stable") => Ok(Channel::Stable),
        Some("beta") => Ok(Channel::Beta),
        Some("development") => Ok(Channel::Development),
        _ => Err("channel must be stable, beta or development".into()),
    }
}

pub(crate) fn sha256(openssl: &Path, bytes: &[u8]) -> Result<[u8; 32]> {
    let mut child = provider(openssl)
        .args(["dgst", "-provider", "default", "-sha256", "-binary"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    let written = child.stdin.take().expect("piped stdin").write_all(bytes);
    let output = child.wait_with_output()?;
    written?;
    if !output.status.success() {
        return Err("OpenSSL SHA-256 failed".into());
    }
    output
        .stdout
        .try_into()
        .map_err(|_| "OpenSSL returned an invalid SHA-256 length".into())
}

pub(crate) const SPKI_ED25519_PREFIX: &[u8] = b"\x30\x2a\x30\x05\x06\x03\x2b\x65\x70\x03\x21\x00";
pub(crate) const PUBLIC_KEY_BYTES: usize = SPKI_ED25519_PREFIX.len() + 32;
const SCRATCH_FILES: [&str; 4] = ["key.der", "statement", "signature", "envelope"];

fn provider(openssl: &Path) -> Command {
    let mut command = Command::new(openssl);
    command
        .env_clear()
        .env("OPENSSL_CONF", "/dev/null")
        .stdin(Stdio::null())
        .stderr(Stdio::null());
    command
}

pub(crate) fn verify_ed25519(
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

pub(crate) fn read_bounded(path: &Path, limit: usize) -> Result<Vec<u8>> {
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

pub(crate) fn read_exact<const N: usize>(path: &Path) -> Result<[u8; N]> {
    read_bounded(path, N)?
        .try_into()
        .map_err(|_| "input has the wrong fixed byte length".into())
}

pub(crate) fn hex(value: &OsString) -> Result<[u8; 32]> {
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

pub(crate) struct Scratch(PathBuf);

impl Scratch {
    pub(crate) fn new(parent: &Path) -> Result<Self> {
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

    pub(crate) fn write(&self, name: &str, bytes: &[u8]) -> Result<PathBuf> {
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
