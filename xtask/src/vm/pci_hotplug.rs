use std::fs;
use std::io::{Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::{self, Command};
use std::time::{SystemTime, UNIX_EPOCH};

use super::Result;

const READY: &str = "BNIX_PCI_HOTPLUG_READY ";
const BAR: &str = "BNIX_PCI_HOTPLUG_BAR ";
const SIZED: &str = "BNIX_PCI_HOTPLUG_SIZED ";
const BLOCK_BYTES: usize = 512;
const PROBE_LBA: u64 = 7;
const DEVICE_REPLY_LOST: i32 = 3;

pub(super) enum AttachReply {
    Confirmed,
    LostAfterDeviceAdd,
}

pub(super) fn write_readonly_probe_image(path: &Path) -> Result {
    let mut disk = fs::File::create(path)?;
    disk.set_len(2 * 1024 * 1024)?;
    disk.seek(SeekFrom::Start(PROBE_LBA * BLOCK_BYTES as u64))?;
    let sector: [u8; BLOCK_BYTES] =
        core::array::from_fn(|index| (index as u8).wrapping_mul(31).wrapping_add(0x5a));
    disk.write_all(&sector)?;
    Ok(())
}

pub(super) struct Endpoint {
    directory: PathBuf,
    socket: PathBuf,
}

impl Endpoint {
    pub(super) fn create() -> Result<Self> {
        let nonce = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
        let directory = std::env::temp_dir().join(format!("bnix-qmp-{}-{nonce}", process::id()));
        fs::create_dir(&directory)?;
        let socket = directory.join("qmp.sock");
        Ok(Self { directory, socket })
    }

    pub(super) fn qemu_argument(&self) -> String {
        let socket = self.socket.to_string_lossy().replace(',', ",,");
        format!("unix:{socket},server=on,wait=off")
    }

    pub(super) fn attach(&self, serial: &Path, small_queue: bool) -> Result<AttachReply> {
        let mut command = Command::new("python3");
        command
            .args(["tools/qa/pci-hotplug.py", "--socket"])
            .arg(&self.socket)
            .arg("--serial")
            .arg(serial)
            .args(["--attach", "true", "--timeout", "20"]);
        if small_queue {
            command.args(["--queue-size", "8"]);
        }
        let status = command
            .status()
            .map_err(|error| format!("{command:?}: {error}"))?;
        match status.code() {
            Some(0) => Ok(AttachReply::Confirmed),
            Some(DEVICE_REPLY_LOST) => Ok(AttachReply::LostAfterDeviceAdd),
            _ => Err(format!("{command:?} returned {status}").into()),
        }
    }
}

impl Drop for Endpoint {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.socket);
        let _ = fs::remove_dir(&self.directory);
    }
}

pub(super) fn verdict(after_ready: &[&str], exceptions: &[&str], attached: bool) -> Result {
    if !exceptions.is_empty() {
        return Err("unexpected exception while sizing hotplug BARs".into());
    }
    let mut evidence = after_ready.iter().copied().filter(|line| {
        [READY, BAR, SIZED]
            .iter()
            .any(|prefix| line.starts_with(prefix))
    });
    let (bus, target) =
        ready_target(evidence.next()).ok_or("missing valid empty root port readiness")?;
    let mut counts = [0u8; 2];
    let mut occupied = 0u8;
    let mut lines = evidence.peekable();
    while let Some(detail) = lines.peek().and_then(|line| line.strip_prefix(BAR)) {
        lines.next();
        let fields: Vec<_> = detail.split_ascii_whitespace().collect();
        let [slot, width, bytes] = fields.as_slice() else {
            return Err("invalid BAR measurement fields".into());
        };
        let slot = slot
            .strip_prefix("slot=")
            .and_then(|value| value.parse::<u8>().ok())
            .ok_or("invalid BAR slot")?;
        let wide = match *width {
            "width=32" => false,
            "width=64" => true,
            _ => return Err("invalid BAR width".into()),
        };
        let power_of_two = bytes
            .strip_prefix("bytes=")
            .and_then(|value| value.parse::<u64>().ok())
            .is_some_and(|value| value >= 16 && value.is_power_of_two());
        if !power_of_two || slot >= 6 - u8::from(wide) {
            return Err("invalid BAR size or span".into());
        }
        let used = (if wide { 3 } else { 1 }) << slot;
        if occupied & used != 0 {
            return Err("duplicate or overlapping BAR slots".into());
        }
        occupied |= used;
        counts[usize::from(wide)] += 1;
    }
    let expected = match (attached, counts) {
        (true, [narrow, wide]) if narrow > 0 && wide > 0 => {
            format!("{SIZED}bdf={target} memory32={narrow} memory64={wide} restored=1 unassigned=1")
        }
        (false, [0, 0]) => format!("{SIZED}target=absent bus={bus}"),
        _ => return Err("unexpected BAR count for hotplug fixture".into()),
    };
    if lines.next() != Some(expected.as_str()) || lines.next().is_some() {
        return Err(format!("missing exact hotplug BAR result {expected:?}").into());
    }
    Ok(())
}

pub(super) fn ready_target(line: Option<&str>) -> Option<(&str, &str)> {
    let ready = line?
        .strip_prefix(READY)?
        .strip_prefix("bridge=00:06.0 bus=")?;
    let (bus, target) = ready.split_once(" target=")?;
    if bus.len() == 2
        && u8::from_str_radix(bus, 16).is_ok_and(|value| value > 0)
        && target == format!("{bus}:00.0")
    {
        Some((bus, target))
    } else {
        None
    }
}

pub(super) fn virtio_mmio_verdict(lines: &[&str], exceptions: &[&str]) -> Result {
    const PREFIX: &str = "BNIX_VIRTIO_MMIO ";
    let mut evidence = lines
        .iter()
        .copied()
        .filter(|line| line.starts_with(READY) || line.starts_with(PREFIX));
    let (_, target) =
        ready_target(evidence.next()).ok_or("missing VirtIO MMIO hotplug readiness")?;
    let expected = format!(
        "{PREFIX}bdf={target} vendor=1af4 device=1042 queues=1 size=8 version1=1 status=0 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1"
    );
    if exceptions.is_empty()
        && evidence.next() == Some(expected.as_str())
        && evidence.next().is_none()
    {
        return Ok(());
    }
    Err(format!("missing exact VirtIO MMIO and cleanup evidence {expected:?}").into())
}

pub(super) fn virtio_read_verdict(lines: &[&str], exceptions: &[&str], attached: bool) -> Result {
    const PREFIX: &str = "BNIX_VIRTIO_READ ";
    let mut evidence = lines
        .iter()
        .copied()
        .filter(|line| line.starts_with(READY) || line.starts_with(PREFIX));
    let (bus, target) =
        ready_target(evidence.next()).ok_or("missing VirtIO disk hotplug readiness")?;
    let expected = if attached {
        format!(
            "{PREFIX}bdf={target} vendor=1af4 device=1042 queue=8 lba={PROBE_LBA} bytes={BLOCK_BYTES} matches=1 readonly=1 status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1"
        )
    } else {
        format!("{PREFIX}target=absent bus={bus}")
    };
    if exceptions.is_empty()
        && evidence.next() == Some(expected.as_str())
        && evidence.next().is_none()
    {
        return Ok(());
    }
    Err(format!("missing exact VirtIO disk read and cleanup evidence {expected:?}").into())
}

pub(super) fn virtio_flush_verdict(lines: &[&str], exceptions: &[&str], readonly: bool) -> Result {
    const PREFIX: &str = "BNIX_VIRTIO_FLUSH ";
    let mut evidence = lines
        .iter()
        .copied()
        .filter(|line| line.starts_with(READY) || line.starts_with(PREFIX));
    let (_, target) = ready_target(evidence.next()).ok_or("missing VirtIO FLUSH readiness")?;
    let result = if readonly {
        "result=read-only queue_inactive=1"
    } else {
        "result=complete queue=8 used_status=0"
    };
    let expected = format!(
        "{PREFIX}bdf={target} {result} sector_writes=0 status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1"
    );
    if exceptions.is_empty()
        && evidence.next() == Some(expected.as_str())
        && evidence.next().is_none()
    {
        return Ok(());
    }
    Err(format!("missing exact VirtIO FLUSH and cleanup evidence {expected:?}").into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_real_device_registers_and_scoped_cleanup_evidence() {
        let ready = "BNIX_PCI_HOTPLUG_READY bridge=00:06.0 bus=01 target=01:00.0";
        let report = "BNIX_VIRTIO_MMIO bdf=01:00.0 vendor=1af4 device=1042 queues=1 size=8 version1=1 status=0 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1";
        assert!(virtio_mmio_verdict(&[ready, report], &[]).is_ok());
        assert!(virtio_mmio_verdict(&[report, ready], &[]).is_err());
        assert!(virtio_mmio_verdict(&[ready, report, report], &[]).is_err());
        for (valid, invalid) in [
            ("size=8", "size=256"),
            ("frames_restored=1", "frames_restored=0"),
            ("status=0", "status=1"),
        ] {
            assert!(virtio_mmio_verdict(&[ready, &report.replace(valid, invalid)], &[]).is_err());
        }
    }
}
