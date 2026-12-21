//! A disposable readback disk shared only by two consecutive QEMU processes.

use std::{
    fs::{self, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    process,
    time::{SystemTime, UNIX_EPOCH},
};

use super::{Result, pci_hotplug};

const SECTOR: usize = 512;
const DISK_SECTORS: usize = 4096;
const LARGE_FIXED_RANGE_SECTORS: usize = 73_728;
const DATA_LBA: usize = 7;

pub(super) struct Disk {
    path: PathBuf,
    committed: Vec<u8>,
}

impl Disk {
    pub(super) fn create(output: &Path) -> Result<Self> {
        let mut original = vec![0; DISK_SECTORS * SECTOR];
        pattern(&mut original, 6, 17, 0x61);
        pattern(&mut original, DATA_LBA, 31, 0x72);
        pattern(&mut original, 8, 47, 0x83);
        let mut committed = original.clone();
        pattern(&mut committed, DATA_LBA, 53, 0x91);
        Self::create_with_images(output, &original, committed)
    }

    pub(super) fn create_with_images(
        output: &Path,
        original: &[u8],
        committed: Vec<u8>,
    ) -> Result<Self> {
        Self::create_with_geometry(output, original, committed, DISK_SECTORS)
    }

    pub(super) fn create_with_geometry(
        output: &Path,
        original: &[u8],
        committed: Vec<u8>,
        sectors: usize,
    ) -> Result<Self> {
        if !matches!(sectors, DISK_SECTORS | LARGE_FIXED_RANGE_SECTORS | 143_360)
            || sectors.checked_mul(SECTOR) != Some(original.len())
            || original.len() != committed.len()
        {
            return Err("invalid disposable write fixture geometry".into());
        }
        let nonce = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
        let directory = output.join(format!("disk-{}-{nonce}", process::id()));
        fs::create_dir(&directory)?;
        let path = directory.join("write-probe.raw");
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)?;
        file.write_all(original)?;
        file.sync_all()?;

        Ok(Self { path, committed })
    }

    pub(super) fn path(&self) -> &Path {
        &self.path
    }

    pub(super) fn verify_committed(&self) -> Result {
        self.verify_image(&self.committed)
    }

    pub(super) fn verify_image(&self, expected: &[u8]) -> Result {
        if fs::read(&self.path)? == expected {
            return Ok(());
        }
        Err(format!(
            "wrong bytes in disposable write image {}",
            self.path.display()
        )
        .into())
    }
}

fn pattern(bytes: &mut [u8], lba: usize, step: u8, start: u8) {
    for (index, byte) in bytes[lba * SECTOR..(lba + 1) * SECTOR]
        .iter_mut()
        .enumerate()
    {
        *byte = (index as u8).wrapping_mul(step).wrapping_add(start);
    }
}

pub(super) fn verdict(lines: &[&str], exceptions: &[&str], reopen: bool) -> Result {
    const PREFIX: &str = "BNIX_VIRTIO_WRITE ";
    let mut evidence = lines
        .iter()
        .copied()
        .filter(|line| line.starts_with("BNIX_PCI_HOTPLUG_READY ") || line.starts_with(PREFIX));
    let (_, target) = pci_hotplug::ready_target(evidence.next())
        .ok_or("missing VirtIO write hotplug readiness")?;
    let result = if reopen {
        "phase=reopen lba=7 bytes=512 guards=2 matches=1"
    } else {
        "phase=commit lba=7 bytes=512 guards=2 fingerprint=1 write_status=0 flush_status=0"
    };
    let expected = format!(
        "{PREFIX}bdf={target} {result} status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1"
    );
    if exceptions.is_empty()
        && evidence.next() == Some(expected.as_str())
        && evidence.next().is_none()
    {
        return Ok(());
    }
    Err(format!("missing exact VirtIO write and cleanup evidence {expected:?}").into())
}
