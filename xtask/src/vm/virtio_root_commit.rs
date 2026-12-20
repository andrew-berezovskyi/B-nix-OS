//! Disposable root commit images and strict restart evidence.

use super::{
    Result, pci_hotplug,
    virtio_gpt::{SECTOR, partitioned_image},
    virtio_root::{checkpoint_record, guid},
    virtio_write::Disk,
};
use bnix_rootfs::root_checksum;
use std::path::Path;

const FIRST: u64 = 64;
const LAST: u64 = 255;

pub(super) fn create_disk(output: &Path) -> Result<Disk> {
    let mut original = partitioned_image(4096, FIRST, LAST, guid(0x29, 0), guid(0x29, 2));
    install(&mut original, 0, 7, 8, 29, 0x47);
    install(&mut original, 1, 12, 19, 61, 0x9d);
    let mut committed = original.clone();
    install(&mut committed, 0, 13, 27, 73, 0xc1);
    Disk::create_with_images(output, &original, committed)
}

fn install(disk: &mut [u8], slot: usize, generation: u64, root: usize, step: u8, offset: u8) {
    let volume = &mut disk[FIRST as usize * SECTOR..(LAST as usize + 1) * SECTOR];
    let root_bytes = &mut volume[root * SECTOR..(root + 1) * SECTOR];
    for (index, byte) in root_bytes.iter_mut().enumerate() {
        *byte = (index as u8).wrapping_mul(step).wrapping_add(offset);
    }
    let record = checkpoint_record(
        guid(0x29, 3),
        generation,
        root as u64,
        root_checksum(root_bytes),
    );
    volume[slot * SECTOR..(slot + 1) * SECTOR].copy_from_slice(&record);
}

pub(super) fn verdict(lines: &[&str], exceptions: &[&str], reopen: bool) -> Result {
    const PREFIX: &str = "BNIX_VIRTIO_ROOT_COMMIT ";
    let mut evidence = lines
        .iter()
        .copied()
        .filter(|line| line.starts_with("BNIX_PCI_HOTPLUG_READY ") || line.starts_with(PREFIX));
    let (_, target) = pci_hotplug::ready_target(evidence.next())
        .ok_or("missing root commit hotplug readiness")?;
    let (phase, outcome) = if reopen {
        ("reopen", "root_match=1")
    } else {
        (
            "commit",
            "writes=2 flushes=2 order=root-flush-checkpoint-flush",
        )
    };
    let expected = format!(
        "{PREFIX}bdf={target} phase={phase} partition=1 first={FIRST} last={LAST} slot=0 generation=13 root_lba=27 previous_generation=12 previous_root=19 previous_roots_match=1 {outcome} status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1"
    );
    if exceptions.is_empty()
        && evidence.next() == Some(expected.as_str())
        && evidence.next().is_none()
    {
        return Ok(());
    }
    Err(format!("missing exact root commit, teardown and readback evidence {expected:?}").into())
}
