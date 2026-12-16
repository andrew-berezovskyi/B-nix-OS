use std::fs;
use std::io::Write;
use std::path::Path;

use super::Result;

const ARMED: &str = "BNIX_CONSOLE_READ_ARMED reader=parked sibling=progressed";

/// Do not send bytes until the native reader has parked and its peer ran.
pub(super) fn respond_when_armed(log_path: &Path, input: &mut impl Write) -> std::io::Result<bool> {
    let log = fs::read(log_path)?;
    respond(&String::from_utf8_lossy(&log), input)
}

fn respond(log: &str, input: &mut impl Write) -> std::io::Result<bool> {
    if log.lines().any(|line| line == ARMED) {
        input.write_all(b"AZ")?;
        input.flush()?;
        Ok(true)
    } else {
        Ok(false)
    }
}

pub(super) fn verdict(lines: &[&str], exceptions: &[&str], frames: Option<u64>) -> Result {
    let frames = frames
        .filter(|&count| count != 0)
        .ok_or("missing console read frame baseline")?;
    let expected = format!(
        "BNIX_CONSOLE_READ_OK reads=2 bytes=2 invalid=6 pending=preserved sibling=progressed resumed=2 frames={frames} restored={frames}"
    );
    if !exceptions.is_empty() || lines != [ARMED, expected.as_str()] {
        return Err("missing real serial input, buffer validation or exact frame recovery".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sends_bytes_only_after_the_exact_marker() {
        let mut input = Vec::new();
        assert!(!respond("BNIX_CONSOLE_READ_ARMED reader=running", &mut input).unwrap());
        assert!(input.is_empty());
        assert!(respond(&format!("BNIX_BOOT_OK\n{ARMED}\n"), &mut input).unwrap());
        assert_eq!(input, b"AZ");
    }
}
