use std::{error::Error, fs, path::PathBuf, process::Command};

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
    let metadata = fs::read(directory.join("manifest.tsv"))?;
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

    let executable = directory.join(ENTRY);
    let payload = fs::read(&executable)?;
    if file.bytes != payload.len() as u64 {
        return Err("manifest and payload lengths differ".into());
    }
    let hash = Command::new("sha256sum")
        .args(["--zero", "--"])
        .arg(&executable)
        .output()?;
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
