//! Export the guided installer's partition metadata to a fresh test image.

use std::{
    fs::{self, File},
    io::{Seek, SeekFrom, Write},
    num::NonZeroU64,
    ops::Range,
    path::Path,
};

use bnix_gpt::{CopyLocation, Geometry, Header};
use bnix_initramfs::crc32;
use bnix_installer_model::{Fixture, layout::Request};

const BLOCK: usize = 512;
const ENTRY_BYTES: usize = 128;
const ENTRY_COUNT: usize = 128;
const ARRAY_BYTES: usize = ENTRY_BYTES * ENTRY_COUNT;
const ARRAY_BLOCKS: u64 = (ARRAY_BYTES / BLOCK) as u64;
const HEADER_BYTES: usize = 92;
const MIB: u64 = 1024 * 1024;
// GPT-wire byte order of the EFI System Partition type GUID.
const ESP_TYPE: [u8; 16] = [
    0x28, 0x73, 0x2a, 0xc1, 0x1f, 0xf8, 0xd2, 0x11, 0xba, 0x4b, 0x00, 0xa0, 0xc9, 0x3e, 0xc9, 0x3b,
];
// Use the Linux filesystem-data type as a test placeholder with no filesystem.
// A native installer needs its own approved type and unique ID provider.
const FIXTURE_ROOT_TYPE: [u8; 16] = [
    0xaf, 0x3d, 0xc6, 0x0f, 0x83, 0x84, 0x72, 0x47, 0x8e, 0x79, 0x3d, 0x69, 0xd8, 0x47, 0x7d, 0xe4,
];

struct Metadata {
    geometry: Geometry,
    mbr: [u8; BLOCK],
    primary: [u8; BLOCK],
    backup: [u8; BLOCK],
    entries: [u8; ARRAY_BYTES],
}

#[derive(Clone, Copy)]
pub(crate) enum Profile {
    Reference,
    /// Blank GPT fixture for a separate disposable UEFI boot test.
    Boot,
}

fn metadata(profile: Profile) -> crate::Result<Metadata> {
    let (disk_mib, esp_mib, root_mib) = match profile {
        Profile::Reference => (64, 8, 52),
        Profile::Boot => (128, 64, 60),
    };
    let fixture = Fixture::new(1, 1, disk_mib * MIB).map_err(|e| format!("fixture {e:?}"))?;
    let layout = Request {
        esp_bytes: NonZeroU64::new(esp_mib * MIB).unwrap(),
        root_bytes: NonZeroU64::new(root_mib * MIB).unwrap(),
        alignment_lbas: NonZeroU64::new(2048).unwrap(),
        primary_reserved_lbas: 2 + ARRAY_BLOCKS,
        backup_reserved_lbas: 1 + ARRAY_BLOCKS,
    }
    .plan(fixture)
    .map_err(|e| format!("guided layout {e:?}"))?;
    let geometry = Geometry::new(BLOCK as u32, fixture.capacity_bytes() / BLOCK as u64)
        .map_err(|e| format!("GPT geometry {e:?}"))?;
    let last = geometry.header_lba(CopyLocation::Backup);
    let mut entries = [0; ARRAY_BYTES];
    encode_entry(&mut entries[..ENTRY_BYTES], ESP_TYPE, 2, layout.esp);
    encode_entry(
        &mut entries[ENTRY_BYTES..2 * ENTRY_BYTES],
        FIXTURE_ROOT_TYPE,
        3,
        layout.root,
    );
    let crc = crc32(&entries);
    let primary = header(1, last, 2, &layout.usable, crc);
    let backup = header(last, 1, last - ARRAY_BLOCKS, &layout.usable, crc);

    let mut mbr = [0; BLOCK];
    let record = &mut mbr[446..462];
    record[1..4].copy_from_slice(&[0, 2, 0]);
    record[4] = 0xee;
    record[5..8].fill(0xff);
    record[8..12].copy_from_slice(&1_u32.to_le_bytes());
    record[12..16].copy_from_slice(&u32::try_from(last).unwrap_or(u32::MAX).to_le_bytes());
    mbr[510..512].copy_from_slice(&[0x55, 0xaa]);
    Ok(Metadata {
        geometry,
        mbr,
        primary,
        backup,
        entries,
    })
}

fn fixture_guid(identity: u8) -> [u8; 16] {
    [
        0xb2, 0x7a, 0xec, 0x16, 0x70, 0x5c, 0x15, 0x49, 0x88, 0x20, 0x09, 0x5d, 0x43, 0x7e, 0,
        identity,
    ]
}

fn encode_entry(entry: &mut [u8], partition_type: [u8; 16], identity: u8, lbas: Range<u64>) {
    entry[..16].copy_from_slice(&partition_type);
    entry[16..32].copy_from_slice(&fixture_guid(identity));
    entry[32..40].copy_from_slice(&lbas.start.to_le_bytes());
    entry[40..48].copy_from_slice(&(lbas.end - 1).to_le_bytes());
}

fn header(at: u64, peer: u64, array_lba: u64, usable: &Range<u64>, array_crc: u32) -> [u8; BLOCK] {
    let mut bytes = [0; BLOCK];
    bytes[..8].copy_from_slice(b"EFI PART");
    bytes[8..12].copy_from_slice(&0x0001_0000u32.to_le_bytes());
    bytes[12..16].copy_from_slice(&(HEADER_BYTES as u32).to_le_bytes());
    bytes[24..32].copy_from_slice(&at.to_le_bytes());
    bytes[32..40].copy_from_slice(&peer.to_le_bytes());
    bytes[40..48].copy_from_slice(&usable.start.to_le_bytes());
    bytes[48..56].copy_from_slice(&(usable.end - 1).to_le_bytes());
    bytes[56..72].copy_from_slice(&fixture_guid(1));
    bytes[72..80].copy_from_slice(&array_lba.to_le_bytes());
    bytes[80..84].copy_from_slice(&(ENTRY_COUNT as u32).to_le_bytes());
    bytes[84..88].copy_from_slice(&(ENTRY_BYTES as u32).to_le_bytes());
    bytes[88..92].copy_from_slice(&array_crc.to_le_bytes());
    let header_crc = crc32(&bytes[..HEADER_BYTES]);
    bytes[16..20].copy_from_slice(&header_crc.to_le_bytes());
    bytes
}

/// The command exclusively creates a new regular file. Both GPT copies are
/// parsed in memory before the file is opened. No filesystem is installed.
pub(crate) fn export(path: &Path, profile: Profile) -> crate::Result {
    if path.try_exists()? {
        return Err("GPT fixture output already exists".into());
    }
    let image = metadata(profile)?;
    let primary = Header::parse(image.geometry, CopyLocation::Primary, &image.primary)
        .map_err(|e| format!("primary GPT {e:?}"))?;
    let backup = Header::parse(image.geometry, CopyLocation::Backup, &image.backup)
        .map_err(|e| format!("backup GPT {e:?}"))?;
    primary
        .partitions(&image.entries)
        .map_err(|e| format!("primary entries {e:?}"))?;
    backup
        .partitions(&image.entries)
        .map_err(|e| format!("backup entries {e:?}"))?;
    let file_name = path
        .file_name()
        .ok_or("GPT fixture output requires a file name")?;
    let mut temporary_name = file_name.to_os_string();
    temporary_name.push(format!(".{}.tmp", std::process::id()));
    let temporary = path.with_file_name(temporary_name);
    let file = File::create_new(&temporary)?;
    let result = write_image(file, &image).and_then(|()| {
        fs::hard_link(&temporary, path)?;
        Ok(())
    });
    let cleanup = fs::remove_file(&temporary);
    result?;
    cleanup?;
    Ok(())
}

fn write_image(mut file: File, image: &Metadata) -> crate::Result {
    let block = BLOCK as u64;
    let last = image.geometry.header_lba(CopyLocation::Backup);
    if !file.metadata()?.is_file() {
        return Err("GPT fixture output must be a newly created regular file".into());
    }
    file.set_len(image.geometry.block_count() * block)?;
    file.write_all(&image.mbr)?;
    file.write_all(&image.primary)?;
    file.write_all(&image.entries)?;
    file.seek(SeekFrom::Start((last - ARRAY_BLOCKS) * block))?;
    file.write_all(&image.entries)?;
    file.write_all(&image.backup)?;
    file.sync_all()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_copies_preserve_reference_fixture_partitions() -> crate::Result {
        check_fixture(
            Profile::Reference,
            131_072,
            131_039,
            2048..=18_431,
            18_432..=124_927,
        )
    }

    #[test]
    fn both_copies_describe_the_boot_fixture_partitions() -> crate::Result {
        check_fixture(
            Profile::Boot,
            262_144,
            262_111,
            2048..=133_119,
            133_120..=255_999,
        )
    }

    fn check_fixture(
        profile: Profile,
        blocks: u64,
        backup_array: u64,
        expected_esp: std::ops::RangeInclusive<u64>,
        expected_root: std::ops::RangeInclusive<u64>,
    ) -> crate::Result {
        let image = metadata(profile)?;
        assert_eq!(image.geometry.block_count(), blocks);
        assert_eq!(image.mbr[450], 0xee);
        assert_eq!(&image.mbr[454..458], &1_u32.to_le_bytes());
        assert_eq!(
            &image.mbr[458..462],
            &u32::try_from(blocks - 1)?.to_le_bytes()
        );
        assert_eq!(&image.mbr[510..], &[0x55, 0xaa]);
        for (location, bytes, array_start) in [
            (CopyLocation::Primary, &image.primary, 2),
            (CopyLocation::Backup, &image.backup, backup_array),
        ] {
            let header = Header::parse(image.geometry, location, bytes)
                .map_err(|e| format!("fixture header {e:?}"))?;
            assert_eq!(header.entry_lbas(), array_start..array_start + ARRAY_BLOCKS);
            assert_eq!(header.disk_guid(), fixture_guid(1));
            let table = header
                .partitions(&image.entries)
                .map_err(|e| format!("fixture table {e:?}"))?;
            let mut partitions = table.iter();
            let efi = partitions.next().expect("EFI partition");
            let root = partitions.next().expect("root partition");
            assert_eq!(efi.type_guid, ESP_TYPE);
            assert_eq!(efi.lbas(), expected_esp);
            assert_eq!(root.type_guid, FIXTURE_ROOT_TYPE);
            assert_eq!(root.lbas(), expected_root);
            assert_ne!(efi.unique_guid, root.unique_guid);
            assert!(partitions.next().is_none());
        }
        Ok(())
    }
}
