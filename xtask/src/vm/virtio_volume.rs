//! Independently encoded read-only namespace fixtures for native GPT tests.

use bnix_initramfs::crc32;
use bnix_rootfs::root_checksum;
use std::path::Path;

use super::{
    Result, pci_hotplug,
    virtio_gpt::{SECTOR, partitioned_image, put_u32},
    virtio_root::{checkpoint_record, guid},
};

const FIRST: u64 = 64;
const LAST: u64 = 255;
const BLOCKS: u64 = LAST - FIRST + 1;

pub(super) fn create_disk(output: &Path, alias: bool) -> Result<super::virtio_write::Disk> {
    let mut disk = partitioned_image(4096, FIRST, LAST, guid(0x35, 0), guid(0x35, 2));
    let volume = &mut disk[FIRST as usize * SECTOR..(LAST as usize + 1) * SECTOR];
    for (slot, generation, root_lba) in [(0, 7, 2), (1, 12, 3)] {
        let root = block(volume, root_lba);
        encode_root(root, root_lba as u64);
        let record = checkpoint_record(
            guid(0x35, 3),
            generation,
            root_lba as u64,
            root_checksum(root),
        );
        block(volume, slot).copy_from_slice(&record);
    }
    encode_directory(block(volume, 4), true);
    encode_directory(block(volume, 5), false);
    encode_index(block(volume, 6), 6, false);
    encode_index(block(volume, 7), 7, true);
    encode_inode(block(volume, 8), if alias { 6 } else { 11 });
    block(volume, 11).fill(0x33);
    block(volume, 9).fill(0xb7);
    super::virtio_write::Disk::create_with_images(output, &disk, disk.clone())
}

fn block(volume: &mut [u8], lba: usize) -> &mut [u8] {
    &mut volume[lba * SECTOR..(lba + 1) * SECTOR]
}

pub(super) fn encode_root(root: &mut [u8], lba: u64) {
    root[..8].copy_from_slice(b"BNIXVOL0");
    put_u32(root, 8, SECTOR as u32);
    root[12..14].copy_from_slice(&0o710_u16.to_le_bytes());
    root[14..16].copy_from_slice(&[1, 1]);
    put_u64(root, 16, BLOCKS);
    put_u64(root, 24, lba);
    put_u64(root, 32, 1);
    put_u32(root, 40, 1001);
    put_u32(root, 44, 2002);
    put_extent(root, 48, 4, 6);
    put_extent(root, 64, 6, 8);
    checksum(root, 80);
}

fn encode_directory(directory: &mut [u8], report: bool) {
    directory[..8].copy_from_slice(b"BNIXDIR0");
    put_u64(directory, 8, 1);
    let end = if report {
        directory[16..20].copy_from_slice(&[1, 0, 16, 0]);
        put_u64(directory, 20, 9);
        directory[28..30].copy_from_slice(&[1, 6]);
        directory[30..36].copy_from_slice(b"report");
        36
    } else {
        20
    };
    checksum(directory, end);
}

fn encode_index(index: &mut [u8], lba: u64, report: bool) {
    index[..8].copy_from_slice(b"BNIXIDX0");
    put_u32(index, 8, SECTOR as u32);
    put_u64(index, 16, BLOCKS);
    put_u64(index, 24, lba);
    let end = if report {
        index[12] = 1;
        put_u64(index, 32, 9);
        put_u64(index, 40, 8);
        48
    } else {
        32
    };
    checksum(index, end);
}

fn encode_inode(inode: &mut [u8], first_extent: u64) {
    inode[..8].copy_from_slice(b"BNIXFIL0");
    put_u64(inode, 8, 9);
    put_u64(inode, 16, 600);
    put_u32(inode, 24, 1001);
    put_u32(inode, 28, 2002);
    inode[32..36].copy_from_slice(&[0x20, 0x01, 2, 0]);
    put_u32(inode, 36, SECTOR as u32);
    put_u64(inode, 40, BLOCKS);
    put_u64(inode, 48, 8);
    put_extent(inode, 56, first_extent, first_extent + 1);
    put_extent(inode, 72, 9, 10);
    checksum(inode, 88);
}

fn put_u64(block: &mut [u8], offset: usize, value: u64) {
    block[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
}

fn put_extent(block: &mut [u8], offset: usize, start: u64, end: u64) {
    put_u64(block, offset, start);
    put_u64(block, offset + 8, end);
}

fn checksum(block: &mut [u8], offset: usize) {
    let value = crc32(&block[..offset]);
    put_u32(block, offset, value);
}

pub(super) fn verdict(lines: &[&str], exceptions: &[&str], alias: bool) -> Result {
    const PREFIX: &str = "BNIX_VIRTIO_VOLUME ";
    let mut evidence = lines
        .iter()
        .copied()
        .filter(|line| line.starts_with("BNIX_PCI_HOTPLUG_READY ") || line.starts_with(PREFIX));
    let (_, target) = pci_hotplug::ready_target(evidence.next())
        .ok_or("missing native volume hotplug readiness")?;
    let outcome = if alias {
        "outcome=refused error=bad-reference fragment_reads=0 output_unchanged=1"
    } else {
        "outcome=matched bytes=12 fragment_reads=2"
    };
    let expected = format!(
        "{PREFIX}bdf={target} gpt=matched partition=1 first={FIRST} last={LAST} generation=12 denied=1 denied_reads=0 missing=1 {outcome} status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1"
    );
    if exceptions.is_empty()
        && evidence.next() == Some(expected.as_str())
        && evidence.next().is_none()
    {
        return Ok(());
    }
    Err(format!("missing exact native volume evidence {expected:?}").into())
}
