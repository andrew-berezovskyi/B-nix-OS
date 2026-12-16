//! A deterministic GPT and FAT32 disk for the disposable native probe.

use std::{fs, path::Path};

use super::{
    Result, pci_hotplug,
    virtio_gpt::{SECTOR, partitioned_image, put_u32},
};

const DISK_SECTORS: usize = 73_728;
const FIRST: u64 = 2048;
const LAST: u64 = 71_679;
const RESERVED: usize = 32;
const FAT_SECTORS: usize = 544;
const ROOT_CLUSTER: usize = 2;
const FILE_CLUSTERS: [usize; 3] = [5, 9, 6];
const FILE_BYTES: usize = 1101;
const END_OF_CHAIN: u32 = 0x0fff_ffff;
const DISK_GUID: [u8; 16] = [
    0, 0, 0x23, 0xb4, 0x69, 0x6e, 0, 0x40, 0x80, 0, 0, 0, 0, 0, 0, 1,
];
const ESP_GUID: [u8; 16] = [
    0x28, 0x73, 0x2a, 0xc1, 0x1f, 0xf8, 0xd2, 0x11, 0xba, 0x4b, 0, 0xa0, 0xc9, 0x3e, 0xc9, 0x3b,
];

pub(super) fn write_image(path: &Path, corrupt: bool) -> Result {
    let mut disk = partitioned_image(DISK_SECTORS, FIRST, LAST, DISK_GUID, ESP_GUID);
    let volume = &mut disk[FIRST as usize * SECTOR..(LAST as usize + 1) * SECTOR];
    let mut boot = [0; SECTOR];
    boot[..11].copy_from_slice(b"\xeb\x58\x90BNIX    ");
    boot[11..13].copy_from_slice(&(SECTOR as u16).to_le_bytes());
    boot[13] = 1;
    boot[14..16].copy_from_slice(&(RESERVED as u16).to_le_bytes());
    boot[16] = 2;
    boot[21] = 0xf8;
    put_u32(&mut boot, 28, FIRST as u32);
    put_u32(&mut boot, 32, (LAST - FIRST + 1) as u32);
    put_u32(&mut boot, 36, FAT_SECTORS as u32);
    put_u32(&mut boot, 44, ROOT_CLUSTER as u32);
    boot[48..52].copy_from_slice(&[1, 0, 6, 0]);
    boot[64..67].copy_from_slice(&[0x80, 0, 0x29]);
    put_u32(&mut boot, 67, 0xb423_0001);
    boot[71..82].copy_from_slice(b"BNIX ESP   ");
    boot[82..90].copy_from_slice(b"FAT32   ");
    boot[510..512].copy_from_slice(&[0x55, 0xaa]);
    let mut info = [0; SECTOR];
    put_u32(&mut info, 0, 0x4161_5252);
    put_u32(&mut info, 484, 0x6141_7272);
    put_u32(&mut info, 488, u32::MAX);
    put_u32(&mut info, 492, u32::MAX);
    put_u32(&mut info, 508, 0xaa55_0000);
    for backup in [0, 6] {
        volume[backup * SECTOR..(backup + 1) * SECTOR].copy_from_slice(&boot);
        volume[(backup + 1) * SECTOR..(backup + 2) * SECTOR].copy_from_slice(&info);
    }

    for (copy, fat) in volume[RESERVED * SECTOR..(RESERVED + FAT_SECTORS * 2) * SECTOR]
        .chunks_exact_mut(FAT_SECTORS * SECTOR)
        .enumerate()
    {
        put_u32(fat, 0, 0x0fff_fff8);
        put_u32(fat, 4, END_OF_CHAIN);
        put_u32(fat, ROOT_CLUSTER * 4, END_OF_CHAIN);
        let following = if copy == 1 && corrupt {
            7
        } else {
            FILE_CLUSTERS[1]
        };
        put_u32(fat, FILE_CLUSTERS[0] * 4, following as u32);
        put_u32(fat, FILE_CLUSTERS[1] * 4, FILE_CLUSTERS[2] as u32);
        put_u32(fat, FILE_CLUSTERS[2] * 4, END_OF_CHAIN);
    }

    let root = first_byte(ROOT_CLUSTER);
    let entry = &mut volume[root..root + 32];
    entry[..11].copy_from_slice(b"EVIDENCEBIN");
    entry[11] = 0x20;
    entry[26..28].copy_from_slice(&(FILE_CLUSTERS[0] as u16).to_le_bytes());
    put_u32(entry, 28, FILE_BYTES as u32);
    for (offset, cluster) in FILE_CLUSTERS.into_iter().enumerate() {
        let start = first_byte(cluster);
        let file_offset = offset * SECTOR;
        let count = SECTOR.min(FILE_BYTES - file_offset);
        for (index, byte) in volume[start..start + count].iter_mut().enumerate() {
            *byte = ((file_offset + index) as u8)
                .wrapping_mul(41)
                .wrapping_add(0xb3);
        }
    }
    fs::write(path, disk)?;
    Ok(())
}

fn first_byte(cluster: usize) -> usize {
    (RESERVED + 2 * FAT_SECTORS + cluster - 2) * SECTOR
}

pub(super) fn verdict(lines: &[&str], exceptions: &[&str], corrupt: bool) -> Result {
    const PREFIX: &str = "BNIX_VIRTIO_FAT32 ";
    let mut evidence = lines
        .iter()
        .copied()
        .filter(|line| line.starts_with("BNIX_PCI_HOTPLUG_READY ") || line.starts_with(PREFIX));
    let (_, target) =
        pci_hotplug::ready_target(evidence.next()).ok_or("missing FAT32 hotplug readiness")?;
    let result = if corrupt {
        "error=fat-mirror output_untouched=1"
    } else {
        "bytes=1101 matches=1"
    };
    let expected = format!(
        "{PREFIX}bdf={target} copies=matched first={FIRST} last={LAST} file=EVIDENCE.BIN {result} status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1"
    );
    if exceptions.is_empty()
        && evidence.next() == Some(expected.as_str())
        && evidence.next().is_none()
    {
        return Ok(());
    }
    Err(format!("missing exact VirtIO FAT32 and cleanup evidence {expected:?}").into())
}
