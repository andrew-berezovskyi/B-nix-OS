//! Independent disposable GPT and root checkpoint fixtures.

use super::{
    Result, pci_hotplug,
    virtio_gpt::{SECTOR, partitioned_image, put_u32},
    virtio_volume,
};
use bnix_gpt::Geometry;
use bnix_initramfs::crc32;
use bnix_rootfs::{root_checksum, volume::Root};
use std::{fs, path::Path};

const FIRST: u64 = 64;
const LAST: u64 = 255;

#[derive(Clone, Copy)]
pub(crate) enum Copies {
    Matched,
    Fallback,
    TypedFallback,
    Reject,
    Legacy,
}

impl Copies {
    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Matched => "matched",
            Self::Fallback => "fallback",
            Self::TypedFallback => "typed-fallback",
            Self::Reject => "reject",
            Self::Legacy => "legacy",
        }
    }
}

pub(super) const fn guid(number: u8, kind: u8) -> [u8; 16] {
    [
        kind, 0, number, 0xb4, 0x69, 0x6e, 0, 0x40, 0x80, 0, 0, 0, 0, 0, 0, 1,
    ]
}

pub(super) fn write_image(path: &Path, copies: Copies) -> Result {
    let mut disk = partitioned_image(4096, FIRST, LAST, guid(0x28, 0), guid(0x28, 2));
    let volume = &mut disk[FIRST as usize * SECTOR..(LAST as usize + 1) * SECTOR];
    for (slot, generation, root, step, offset) in
        [(0, 7_u64, 8_usize, 29, 0x47), (1, 12, 19, 61, 0x9d)]
    {
        let root_bytes = &mut volume[root * SECTOR..(root + 1) * SECTOR];
        for (index, byte) in root_bytes.iter_mut().enumerate() {
            *byte = (index as u8).wrapping_mul(step).wrapping_add(offset);
        }
        let root_crc = match copies {
            Copies::TypedFallback if slot == 1 => alternate_typed_root(root as u64, root_bytes)?,
            Copies::Legacy => crc32(root_bytes),
            _ => root_checksum(root_bytes),
        };
        if matches!(copies, Copies::Reject) || matches!(copies, Copies::Fallback) && slot == 1 {
            root_bytes[0] ^= 1;
        }
        let mut record = checkpoint_record(guid(0x28, 3), generation, root as u64, root_crc);
        if matches!(copies, Copies::Legacy) {
            record[8..10].copy_from_slice(&0_u16.to_le_bytes());
            let checksum = crc32(&record[..60]);
            put_u32(&mut record, 60, checksum);
        }
        volume[slot * SECTOR..(slot + 1) * SECTOR].copy_from_slice(&record);
    }
    fs::write(path, disk)?;
    Ok(())
}

fn alternate_typed_root(lba: u64, output: &mut [u8]) -> Result<u32> {
    let geometry = Geometry::new(SECTOR as u32, LAST - FIRST + 1)
        .map_err(|error| format!("typed fixture geometry: {error:?}"))?;
    let mut expected = [0; SECTOR];
    virtio_volume::encode_root(&mut expected, lba);
    output.copy_from_slice(&expected);
    // Replace the inode-index extent with a different valid extent and reseal
    // the root's inner IEEE CRC without changing its layout or location.
    output[64..72].copy_from_slice(&9_u64.to_le_bytes());
    output[72..80].copy_from_slice(&11_u64.to_le_bytes());
    let checksum = crc32(&output[..80]);
    put_u32(output, 80, checksum);
    for sector in [&expected[..], &output[..]] {
        Root::parse(geometry, lba, sector)
            .map_err(|error| format!("typed fixture root invalid: {error:?}"))?;
    }
    if expected == output
        || crc32(&expected) != crc32(output)
        || root_checksum(&expected) == root_checksum(output)
    {
        return Err("typed fixture did not reproduce the same-layout IEEE CRC residue".into());
    }
    Ok(root_checksum(&expected))
}

pub(super) fn checkpoint_record(
    volume: [u8; 16],
    generation: u64,
    root: u64,
    root_crc: u32,
) -> [u8; SECTOR] {
    let mut record = [0; SECTOR];
    record[..8].copy_from_slice(b"BNIXROOT");
    record[8..10].copy_from_slice(&1_u16.to_le_bytes());
    record[10..12].copy_from_slice(&64_u16.to_le_bytes());
    put_u32(&mut record, 12, SECTOR as u32);
    record[16..24].copy_from_slice(&(LAST - FIRST + 1).to_le_bytes());
    record[24..32].copy_from_slice(&generation.to_le_bytes());
    record[32..40].copy_from_slice(&root.to_le_bytes());
    record[40..56].copy_from_slice(&volume);
    put_u32(&mut record, 56, root_crc);
    let checksum = crc32(&record[..60]);
    put_u32(&mut record, 60, checksum);
    record
}

pub(super) fn verdict(lines: &[&str], exceptions: &[&str], copies: Copies) -> Result {
    const PREFIX: &str = "BNIX_VIRTIO_ROOT ";
    let mut evidence = lines
        .iter()
        .copied()
        .filter(|line| line.starts_with("BNIX_PCI_HOTPLUG_READY ") || line.starts_with(PREFIX));
    let (_, target) = pci_hotplug::ready_target(evidence.next())
        .ok_or("missing root recovery hotplug readiness")?;
    let outcome = match copies {
        Copies::Matched => {
            "outcome=matched slot=1 generation=12 root_lba=19 bytes=512 root_match=1 other_generation=7"
        }
        Copies::Fallback => {
            "outcome=fallback slot=0 generation=7 root_lba=8 bytes=512 root_match=1 newer=root-checksum"
        }
        Copies::TypedFallback => {
            "outcome=typed-fallback slot=0 generation=7 root_lba=8 bytes=512 root_match=1 newer=root-checksum typed_root_valid=1"
        }
        Copies::Reject => "outcome=refused slot0=root-checksum slot1=root-checksum",
        Copies::Legacy => {
            "outcome=legacy-refused slot0=unsupported-version-0 slot1=unsupported-version-0"
        }
    };
    let expected = format!(
        "{PREFIX}bdf={target} gpt=matched partition=1 first={FIRST} last={LAST} {outcome} status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1"
    );
    if exceptions.is_empty()
        && evidence.next() == Some(expected.as_str())
        && evidence.next().is_none()
    {
        return Ok(());
    }
    Err(format!("missing exact root checkpoint recovery and teardown evidence {expected:?}").into())
}
