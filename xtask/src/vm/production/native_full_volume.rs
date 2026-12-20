//! Ordinary ENOSPC and fresh immutable reopening of an independently encoded volume.

use super::*;
use std::time::{SystemTime, UNIX_EPOCH};

const DIGEST: &str = "e5b3d5a00edfdc6d4f54f396c958b75836edb8fde0d856d6c9f2571470faf819";
const RW_MARKER: &str = "storage-rw-full-volume-ok";
const RO_MARKER: &str = "storage-ro-full-volume-ok";
const RW_RESULT: &str = "BNIX_STORAGE_NATIVE_SERVICE outcome=ready bdf=01:00.0 initial_generation=14 generation=14 slot=1 previous_generation=13 root_lba=3 directories=1 files=2 file_bytes=1011288 commits=0 writes=0 flushes=0 readonly=0 status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1";
const RO_RESULT: &str = "BNIX_STORAGE_SERVICE outcome=native-reopened bdf=01:00.0 generation=14 slot=1 previous_generation=13 root_lba=3 directories=1 files=2 file_bytes=1011288 readonly=1 status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1";
const RW_OWNER: &str = "BNIX_STORAGE_NATIVE_WRITE_FILES owners=1 retired=1 archive_opens=1 persistent_opens=3 persistent_read_bytes=18 persistent_written_bytes=0 retired_open=0 descriptors=0";
const RO_OWNER: &str = "BNIX_STORAGE_NATIVE_FILES owners=1 retired=1 archive_opens=1 persistent_opens=3 persistent_read_bytes=610 retired_open=0 descriptors=0";

pub(crate) fn storage_full_volume() -> Result {
    let output = std::path::PathBuf::from("target/bnix/storage-native-full");
    fs::create_dir_all(&output)?;
    let nonce = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let reference = output.join(format!("reference-{}-{nonce}.raw", std::process::id()));
    // The independent Python fixture generator uses create-exclusive and
    // checks the complete wire image before emitting it. The Rust runner
    // also pins the exact independently reviewed digest before using it.
    super::super::run(
        std::process::Command::new("python3")
            .args(["tools/qa/native_full_volume.py", "--create"])
            .arg(&reference),
    )?;
    if !crate::matches_hash(&reference, DIGEST)? {
        return Err("full-volume independent reference hash differs".into());
    }
    let original = fs::read(&reference)?;
    let writable = private_shell_image(
        Profile::StorageNativeService,
        &output.join("writable"),
        "storage-probe",
        true,
    )?;
    let readonly = private_shell_image(
        Profile::StorageNativeReopenService,
        &output.join("reopen"),
        "storage-probe",
        true,
    )?;
    let expected: Vec<u8> = (0..600)
        .map(|index| (index as u8).wrapping_mul(17).wrapping_add(0x42))
        .collect();
    let last_line = expected.rsplit(|&byte| byte == b'\n').next().unwrap();
    let prompt = format!("{}bnix> ", String::from_utf8_lossy(last_line));
    let write_input = [
        COMMANDS[0],
        COMMANDS[1],
        COMMANDS[2],
        COMMANDS[3],
        (MISSING, b"rw-full-volume\r".as_slice()),
        (RW_MARKER, b"exit 23\r".as_slice()),
    ];
    let reopen_input = [
        COMMANDS[0],
        COMMANDS[1],
        COMMANDS[2],
        COMMANDS[3],
        (MISSING, b"ro-full-volume\r".as_slice()),
        (RO_MARKER, b"cat /mnt/rootfs/report\r".as_slice()),
        (&prompt, b"exit 23\r".as_slice()),
    ];
    for cpu in ["qemu64", "max"] {
        let disk = super::super::virtio_write::Disk::create_with_images(
            &output,
            &original,
            original.clone(),
        )?;
        run_case(
            &writable,
            &output,
            &disk,
            cpu,
            Stage::Writable,
            &write_input,
            &expected,
        )?;
        // Reopen the exact same regular file in a separately launched guest.
        run_case(
            &readonly,
            &output,
            &disk,
            cpu,
            Stage::Reopen,
            &reopen_input,
            &expected,
        )?;
        let refusal = super::super::virtio_write::Disk::create_with_images(
            &output,
            &original,
            original.clone(),
        )?;
        run_case(
            &writable,
            &output,
            &refusal,
            cpu,
            Stage::DeviceRefusal,
            &COMMANDS,
            &expected,
        )?;
    }
    if !crate::matches_hash(&reference, DIGEST)? {
        return Err("full-volume independent reference changed".into());
    }
    Ok(())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Stage {
    Writable,
    Reopen,
    DeviceRefusal,
}

impl Stage {
    fn name(self) -> &'static str {
        match self {
            Self::Writable => "native-full",
            Self::Reopen => "native-full-reopen",
            Self::DeviceRefusal => "native-full-device-refused",
        }
    }

    fn result(self) -> (&'static str, &'static str) {
        match self {
            Self::Writable => ("BNIX_STORAGE_NATIVE_SERVICE ", RW_RESULT),
            Self::Reopen => ("BNIX_STORAGE_SERVICE ", RO_RESULT),
            Self::DeviceRefusal => ("BNIX_STORAGE_NATIVE_SERVICE ", NATIVE_REFUSED),
        }
    }
}

fn run_case(
    iso: &Path,
    output: &Path,
    disk: &super::super::virtio_write::Disk,
    cpu: &str,
    stage: Stage,
    input: &[(&str, &[u8])],
    expected: &[u8],
) -> Result {
    let id = format!("{}-{cpu}", stage.name());
    let vars = copy_vars(output, &id)?;
    if !crate::matches_hash(disk.path(), DIGEST)? {
        return Err("full-volume input image differs before guest launch".into());
    }
    let (command, endpoint) =
        late_storage_command(iso, &vars, disk.path(), stage != Stage::Writable, cpu)?;
    let boot = boot_case_with_fault(command, output, &id, input, false, Some(&endpoint), |log| {
        super::super::native_topology_verdict(log, 1)?;
        ap_timer_verdict(log, 1, true)?;
        let (prefix, result) = stage.result();
        storage_result_verdict(log, prefix, result, true)?;
        match stage {
            Stage::Writable => {
                native_owner_verdict(log, RW_OWNER_PREFIX, Some(RW_OWNER), result, disk.path())?
            }
            Stage::Reopen => mounted_owner_verdict(log, Some(RO_OWNER), result, disk.path())?,
            Stage::DeviceRefusal => {
                native_owner_verdict(log, RW_OWNER_PREFIX, None, result, disk.path())?
            }
        }
        if log.lines().filter(|&line| line == RW_MARKER).count()
            != usize::from(stage == Stage::Writable)
            || log.lines().filter(|&line| line == RO_MARKER).count()
                != usize::from(stage == Stage::Reopen)
            || log.contains("storage-probe-failed")
        {
            return Err("missing exact native full-volume syscall evidence".into());
        }
        if stage == Stage::Reopen {
            let raw = fs::read(output.join(format!("{id}.serial.log")))?;
            if raw
                .windows(expected.len())
                .filter(|window| *window == expected)
                .count()
                != 1
            {
                return Err("full-volume reopened report bytes differ".into());
            }
        }
        ready_verdict_with_count(
            log,
            cpu == "max",
            input.iter().map(|(_, bytes)| bytes.len()).sum(),
        )
    });
    verify_guest_media(boot, disk.verify_committed())?;
    if !crate::matches_hash(disk.path(), DIGEST)? {
        return Err("full-volume final image digest differs".into());
    }
    if std::env::var_os("BNIX_STORAGE_QEMU_TRACE").as_deref() == Some(std::ffi::OsStr::new("1")) {
        let trace = fs::read_to_string(output.join(format!("{id}.qemu.trace.log")))?;
        let reads = verify_read_only_trace(&trace, stage != Stage::DeviceRefusal)?;
        println!("PASS {id} observed {reads} VirtIO reads and zero write/FLUSH completions");
    }
    println!("PASS {id} complete independent full-volume image unchanged sha256={DIGEST}");
    Ok(())
}

/// Direct-file QEMU trace separately confirms that every completed block
/// request is an observed data read with a positive payload and status byte.
fn verify_read_only_trace(trace: &str, expect_reads: bool) -> Result<usize> {
    let (mut reads, mut completions, mut fills, mut publications) = (0, 0, 0, 0);
    for line in trace.lines() {
        if line.starts_with("virtio_blk_handle_write ") {
            return Err("full-volume trace contains a physical write".into());
        }
        if line.starts_with("virtio_blk_handle_read ") {
            reads += 1;
        } else if line.starts_with("virtio_blk_req_complete ") {
            if !line.ends_with(" status 0") {
                return Err("full-volume trace contains failed block completion".into());
            }
            completions += 1;
        } else if line.starts_with("virtqueue_fill ") {
            let extent: usize = line
                .split_once(" len ")
                .and_then(|(_, length)| length.split_ascii_whitespace().next())
                .and_then(|length| length.parse().ok())
                .ok_or("invalid block completion trace length")?;
            // A write or FLUSH returns a status-only used length of one.
            if extent <= 1 || (extent - 1) % 512 != 0 {
                return Err(
                    "full-volume trace contains a status-only or malformed completion".into(),
                );
            }
            fills += 1;
        } else if line.starts_with("virtqueue_flush ") {
            if !line.ends_with(" count 1") {
                return Err("full-volume trace contains unexpected used publication count".into());
            }
            publications += 1;
        }
    }
    if completions != reads
        || fills != reads
        || publications != reads
        || (reads != 0) != expect_reads
    {
        return Err("full-volume trace read/completion/publication counts differ".into());
    }
    Ok(reads)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_volume_trace_requires_real_read_completions_and_no_mutations() {
        let read = concat!(
            "virtio_blk_handle_read vdev 0x1 req 0x2 sector 71 nsectors 1\n",
            "virtio_blk_req_complete vdev 0x1 req 0x2 status 0\n",
            "virtqueue_fill vq 0x3 elem 0x2 len 513 idx 0\n",
            "virtqueue_flush vq 0x3 count 1\n",
        );
        assert!(matches!(verify_read_only_trace(read, true), Ok(1)));
        assert!(verify_read_only_trace(read, false).is_err());
        assert!(matches!(verify_read_only_trace("", false), Ok(0)));
        assert!(verify_read_only_trace("", true).is_err());
        assert!(verify_read_only_trace(&read.replace("len 513", "len 1"), true).is_err());
        assert!(verify_read_only_trace(&read.replace("status 0", "status 1"), true).is_err());
        assert!(
            verify_read_only_trace(&format!("{read}virtio_blk_handle_write vdev 0x1\n"), true)
                .is_err()
        );
        assert!(verify_read_only_trace(&read.replace("count 1", "count 2"), true).is_err());
    }
}
