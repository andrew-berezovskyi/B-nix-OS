use std::{
    error::Error,
    ffi::OsStr,
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

use bnix_elf::{Image, PAGE};
use bnix_package::{FileKind, Manifest, archive, payload::StagedFile};

// Match STACK_GUARD in the current kernel ELF loader. The stack has four
// readable/writable pages and one inaccessible lower guard page.
const STACK_GUARD: u64 = 0x0000_7fff_ffff_f000 - 5 * PAGE;
const USAGE: &str = "usage: verify-stage STAGING_DIRECTORY [--archive]";

fn main() -> Result<(), Box<dyn Error>> {
    let mut args = std::env::args_os().skip(1);
    let directory = args.next().ok_or(USAGE)?;
    let pack = match args.next().as_deref() {
        None => false,
        Some(flag) if flag == "--archive" && args.next().is_none() => true,
        Some(_) => return Err(USAGE.into()),
    };
    let directory = PathBuf::from(directory);
    require_directory(&directory)?;
    let metadata = read_bounded(
        &directory.join("manifest.tsv"),
        bnix_package::MAX_BYTES as u64,
    )?;
    let manifest = Manifest::parse(&metadata).map_err(|error| format!("manifest: {error:?}"))?;
    let entry = manifest.entry.ok_or("manifest lacks a launch entry")?;
    let mut files = manifest.files();
    let file = files.next().ok_or("manifest lacks a payload file")?;
    if file.path != entry || file.kind != FileKind::Executable || files.next().is_some() {
        return Err("expected a single executable payload matching the launch entry".into());
    }

    validate_tree(&directory, entry)?;
    let payload = read_bounded(&directory.join(entry), file.bytes)?;
    if file.bytes != payload.len() as u64 {
        return Err("manifest and payload lengths differ".into());
    }
    // Hash the same bytes passed to the ELF parser even if the staged path changes.
    let mut worker = Command::new("sha256sum")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    let submitted = worker
        .stdin
        .take()
        .ok_or("missing SHA-256 input")?
        .write_all(&payload);
    let hash = worker.wait_with_output()?;
    submitted?;
    if !hash.status.success() || hash.stdout.get(..64) != Some(file.sha256.as_bytes()) {
        return Err("manifest and payload SHA-256 digests differ".into());
    }

    let image = Image::parse(&payload, STACK_GUARD).map_err(|error| format!("ELF: {error:?}"))?;
    eprintln!(
        "Validated {} at ELF entry {:#x} ({} load segments)",
        manifest.id,
        image.entry(),
        image.segments().count()
    );
    if pack {
        let expected = std::str::from_utf8(&hash.stdout[..64])?;
        let mut digest = [0; 32];
        for (index, byte) in digest.iter_mut().enumerate() {
            *byte = u8::from_str_radix(&expected[index * 2..index * 2 + 2], 16)?;
        }
        let staged = [StagedFile {
            path: entry,
            bytes: &payload,
        }];
        let mut frame = vec![0; archive::HEADER_BYTES + metadata.len() + payload.len()];
        // The single staged file borrows the exact buffer already hashed above.
        let length = archive::encode(&metadata, &staged, &mut frame, |_| digest)
            .map_err(|error| format!("package: {error:?}"))?;
        let packed = archive::Archive::parse(&frame[..length])
            .map_err(|error| format!("encoded package: {error:?}"))?;
        if packed.original_manifest() != metadata
            || packed.files().next().map(|file| file.bytes) != Some(payload.as_slice())
        {
            return Err("encoded package differs from verified staging bytes".into());
        }
        std::io::stdout().lock().write_all(&frame[..length])?;
    }
    Ok(())
}

fn require_directory(path: &Path) -> Result<(), Box<dyn Error>> {
    if !fs::symlink_metadata(path)?.is_dir() {
        return Err("expected a regular staging directory".into());
    }
    Ok(())
}

/// Validate the closed tree produced by the single-executable template.
/// The caller owns the local staging directory throughout verification.
fn validate_tree(directory: &Path, entry: &str) -> Result<(), Box<dyn Error>> {
    let mut parent = directory.to_path_buf();
    for (depth, component) in entry.split('/').enumerate() {
        require_directory(&parent)?;
        for child in parent.read_dir()? {
            let name = child?.file_name();
            if name != OsStr::new(component) && !(depth == 0 && name == "manifest.tsv") {
                return Err("unexpected entry in SDK staging directory".into());
            }
        }
        parent.push(component);
    }
    Ok(())
}

fn read_bounded(path: &Path, limit: u64) -> Result<Vec<u8>, Box<dyn Error>> {
    if !fs::symlink_metadata(path)?.is_file() {
        return Err("expected a regular staging file".into());
    }
    let mut bytes = Vec::new();
    fs::File::open(path)?
        .take(limit + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err("staging file exceeds its size limit".into());
    }
    Ok(bytes)
}
