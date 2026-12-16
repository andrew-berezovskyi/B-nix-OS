//! Independent 32 MiB patterned file on a disposable read-only GPT image.

use bnix_initramfs::crc32;
use std::{fs, path::Path};

use super::{
    Result, pci_hotplug,
    virtio_gpt::{SECTOR, partitioned_image, put_u32},
    virtio_root::guid,
};

const FIRST: u64 = 2048;
const LAST: u64 = 71_679;
const BLOCKS: usize = 73_728;
const INODE: usize = 8;
const INODE_ID: u64 = 0x1_0000_0434;
const EXTENTS: [(usize, usize); 2] = [(35_000, 67_768), (64, 32_832)];
const GUARDS: [(usize, u8); 4] = [(63, 0x47), (32_832, 0x48), (34_999, 0x49), (67_768, 0x4a)];
const FILE_BYTES: usize = 32 * 1024 * 1024;

pub(super) fn write_image(path: &Path) -> Result {
    let mut disk = partitioned_image(BLOCKS, FIRST, LAST, guid(0x34, 0), guid(0x34, 2));
    let volume = &mut disk[FIRST as usize * SECTOR..(LAST as usize + 1) * SECTOR];
    let mut offset = 0_usize;
    for (start, end) in EXTENTS {
        for byte in &mut volume[start * SECTOR..end * SECTOR] {
            *byte = ((offset * 31 + offset / 257 * 17 + offset / 1_048_576 * 113) & 255) as u8;
            offset += 1;
        }
    }
    for (lba, byte) in GUARDS {
        volume[lba * SECTOR..(lba + 1) * SECTOR].fill(byte);
    }
    let record = &mut volume[INODE * SECTOR..(INODE + 1) * SECTOR];
    record[..8].copy_from_slice(b"BNIXFIL0");
    record[8..16].copy_from_slice(&INODE_ID.to_le_bytes());
    record[16..24].copy_from_slice(&(FILE_BYTES as u64).to_le_bytes());
    put_u32(record, 24, 1001);
    put_u32(record, 28, 2002);
    record[32..34].copy_from_slice(&0o440_u16.to_le_bytes());
    record[34..36].copy_from_slice(&2_u16.to_le_bytes());
    put_u32(record, 36, SECTOR as u32);
    record[40..48].copy_from_slice(&(LAST - FIRST + 1).to_le_bytes());
    record[48..56].copy_from_slice(&(INODE as u64).to_le_bytes());
    for (bounds, (start, end)) in record[56..88].chunks_exact_mut(16).zip(EXTENTS) {
        bounds[..8].copy_from_slice(&(start as u64).to_le_bytes());
        bounds[8..].copy_from_slice(&(end as u64).to_le_bytes());
    }
    let checksum = crc32(&record[..88]);
    put_u32(record, 88, checksum);
    fs::write(path, disk)?;
    Ok(())
}

pub(super) fn verdict(lines: &[&str], exceptions: &[&str]) -> Result {
    const PREFIX: &str = "BNIX_VIRTIO_FILE ";
    let mut evidence = lines
        .iter()
        .copied()
        .filter(|line| line.starts_with("BNIX_PCI_HOTPLUG_READY ") || line.starts_with(PREFIX));
    let (_, target) = pci_hotplug::ready_target(evidence.next())
        .ok_or("missing native file hotplug readiness")?;
    let expected = format!(
        "{PREFIX}bdf={target} gpt=matched partition=1 first={FIRST} last={LAST} inode_lba={INODE} bytes={FILE_BYTES} crc32=6a64d240 extents=2 data_reads=65536 guards=4 denied=1 denied_reads=0 status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1"
    );
    if exceptions.is_empty()
        && evidence.next() == Some(expected.as_str())
        && evidence.next().is_none()
    {
        return Ok(());
    }
    Err(format!("missing exact file, extent, permission and teardown evidence {expected:?}").into())
}
