//! Decode a prepared EFI fixture inventory from standard input.

use std::io::{self, Read};

use bnix_installer_model::boot_media::{self, PATHS, REPORT_BYTES};

fn main() -> Result<(), String> {
    let mut bytes = Vec::new();
    io::stdin()
        .take(REPORT_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| format!("EFI inventory read failed: {error}"))?;
    let files =
        boot_media::decode(&bytes).map_err(|error| format!("invalid EFI inventory: {error:?}"))?;
    for (path, file) in PATHS.iter().zip(files) {
        let mut digest = String::with_capacity(64);
        use std::fmt::Write as _;
        for byte in file.sha256 {
            write!(&mut digest, "{byte:02x}").expect("String writes do not fail");
        }
        println!("{}\t{}\t{}\t{digest}", file.id, path, file.bytes);
    }
    Ok(())
}
