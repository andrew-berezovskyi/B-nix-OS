//! Independent, deterministic GPT images for the disposable VirtIO probe.

use std::fs;
use std::path::Path;

use bnix_initramfs::crc32;

use super::{Result, pci_hotplug};

pub(super) const SECTOR: usize = 512;
const SECTORS: usize = 4096;
const BACKUP: usize = SECTORS - 1;
const ARRAY_BYTES: usize = 128 * 128;
const ARRAY_SECTORS: usize = ARRAY_BYTES / SECTOR;
const PRIMARY_ARRAY: usize = 2;
const FIRST: u64 = 64;
const LAST: u64 = 255;
const RELATIVE: usize = 7;
const DISK_GUID: [u8; 16] = [
    0, 0, 0x21, 0xb4, 0x69, 0x6e, 0, 0x40, 0x80, 0, 0, 0, 0, 0, 0, 1,
];
const TYPE_GUID: [u8; 16] = [
    0xaf, 0x3d, 0xc6, 0x0f, 0x83, 0x84, 0x72, 0x47, 0x8e, 0x79, 0x3d, 0x69, 0xd8, 0x47, 0x7d, 0xe4,
];

#[derive(Clone, Copy)]
pub(crate) enum Copies {
    Matched,
    Backup,
    Reject,
}

impl Copies {
    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Matched => "matched",
            Self::Backup => "backup",
            Self::Reject => "reject",
        }
    }
}

pub(super) fn write_image(path: &Path, copies: Copies) -> Result {
    fs::write(path, image_bytes(copies))?;
    Ok(())
}

pub(super) fn verdict(lines: &[&str], exceptions: &[&str], copies: Copies) -> Result {
    const PREFIX: &str = "BNIX_VIRTIO_GPT ";
    let mut evidence = lines
        .iter()
        .copied()
        .filter(|line| line.starts_with("BNIX_PCI_HOTPLUG_READY ") || line.starts_with(PREFIX));
    let (_, target) =
        pci_hotplug::ready_target(evidence.next()).ok_or("missing GPT hotplug readiness")?;
    let result = match copies {
        Copies::Matched => {
            "copies=matched partition=1 first=64 last=255 relative_lba=7 bytes=512 reads=67 bounds_rejected=1"
        }
        Copies::Backup => {
            "copies=backup-only primary=header-crc partition=1 first=64 last=255 relative_lba=7 bytes=512 reads=35 bounds_rejected=1"
        }
        Copies::Reject => "copies=rejected primary=header-crc backup=header-crc reads=2",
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
    Err(format!("missing exact VirtIO GPT and cleanup evidence {expected:?}").into())
}

fn image_bytes(copies: Copies) -> Vec<u8> {
    let mut disk = partitioned_image(SECTORS, FIRST, LAST, DISK_GUID, TYPE_GUID);
    let data_start = (FIRST as usize + RELATIVE) * SECTOR;
    for (index, byte) in disk[data_start..data_start + SECTOR].iter_mut().enumerate() {
        *byte = (index as u8).wrapping_mul(37).wrapping_add(0xa7);
    }
    if !matches!(copies, Copies::Matched) {
        disk[SECTOR + 16] ^= 1;
    }
    if matches!(copies, Copies::Reject) {
        disk[BACKUP * SECTOR + 16] ^= 1;
    }
    disk
}

pub(super) fn partitioned_image(
    sectors: usize,
    first: u64,
    last: u64,
    disk_guid: [u8; 16],
    type_guid: [u8; 16],
) -> Vec<u8> {
    let backup = sectors - 1;
    let backup_array = backup - ARRAY_SECTORS;
    let mut disk = vec![0; SECTOR * sectors];
    let mbr = &mut disk[446..462];
    mbr[1..4].copy_from_slice(&[0, 2, 0]);
    mbr[4] = 0xee;
    mbr[5..8].fill(0xff);
    put_u32(mbr, 8, 1);
    put_u32(mbr, 12, backup as u32);
    disk[510..512].copy_from_slice(&[0x55, 0xaa]);

    let mut entries = [0; ARRAY_BYTES];
    entries[..16].copy_from_slice(&type_guid);
    let mut partition_guid = disk_guid;
    partition_guid[0] = 1;
    entries[16..32].copy_from_slice(&partition_guid);
    put_u64(&mut entries, 32, first);
    put_u64(&mut entries, 40, last);
    let entries_crc = crc32(&entries);
    for (header_lba, peer_lba, array_lba) in [(1, backup, PRIMARY_ARRAY), (backup, 1, backup_array)]
    {
        let header = &mut disk[header_lba * SECTOR..(header_lba + 1) * SECTOR];
        header[..8].copy_from_slice(b"EFI PART");
        put_u32(header, 8, 0x0001_0000);
        put_u32(header, 12, 92);
        put_u64(header, 24, header_lba as u64);
        put_u64(header, 32, peer_lba as u64);
        put_u64(header, 40, (PRIMARY_ARRAY + ARRAY_SECTORS) as u64);
        put_u64(header, 48, (backup_array - 1) as u64);
        header[56..72].copy_from_slice(&disk_guid);
        put_u64(header, 72, array_lba as u64);
        put_u32(header, 80, 128);
        put_u32(header, 84, 128);
        put_u32(header, 88, entries_crc);
        let header_crc = crc32(&header[..92]);
        put_u32(header, 16, header_crc);
        let array_start = array_lba * SECTOR;
        disk[array_start..array_start + ARRAY_BYTES].copy_from_slice(&entries);
    }
    disk
}

pub(super) fn put_u32(bytes: &mut [u8], offset: usize, value: u32) {
    bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}

fn put_u64(bytes: &mut [u8], offset: usize, value: u64) {
    bytes[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
}
