use std::{
    error::Error,
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

use bnix_elf::{Image, PAGE};
use bnix_package::{FileKind, Manifest};

// Match STACK_GUARD in the current kernel ELF loader. The stack has four
// readable/writable pages and one inaccessible lower guard page.
const STACK_GUARD: u64 = 0x0000_7fff_ffff_f000 - 5 * PAGE;
const ENTRY: &str = "bin/hello-bnix";

fn main() -> Result<(), Box<dyn Error>> {
    let mut args = std::env::args_os().skip(1);
    let directory = args.next().ok_or("usage: verify-stage STAGING_DIRECTORY")?;
    if args.next().is_some() {
        return Err("usage: verify-stage STAGING_DIRECTORY".into());
    }
    let directory = PathBuf::from(directory);
    let metadata = read_bounded(
        &directory.join("manifest.tsv"),
        bnix_package::MAX_BYTES as u64,
    )?;
    let manifest = Manifest::parse(&metadata).map_err(|error| format!("manifest: {error:?}"))?;
    let mut files = manifest.files();
    let file = files.next().ok_or("manifest lacks a payload file")?;
    if manifest.entry != Some(ENTRY)
        || file.path != ENTRY
        || file.kind != FileKind::Executable
        || files.next().is_some()
    {
        return Err("expected the sample's single executable payload".into());
    }

    let payload = read_bounded(&directory.join(ENTRY), file.bytes)?;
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
    Ok(())
}

fn read_bounded(path: &Path, limit: u64) -> Result<Vec<u8>, Box<dyn Error>> {
    if !fs::metadata(path)?.is_file() {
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
