use super::*;
use std::{collections::BTreeMap, vec, vec::Vec};

const RESERVED: u64 = 32;
const ROOT: u32 = 2;
const EOC: u32 = 0x0fff_ffff;

struct Disk {
    geometry: Geometry,
    sectors: BTreeMap<u64, Vec<u8>>,
    reads: Vec<u64>,
    fat: u64,
    cluster_sectors: u64,
    fail: Option<u64>,
    short: Option<u64>,
    change_after_read: bool,
}

impl Disk {
    fn new(sector: u32, cluster_sectors: u8) -> Self {
        let clusters: u64 = 70_000;
        let fat = ((clusters + 2) * 4).div_ceil(u64::from(sector));
        let total = RESERVED + fat * 2 + clusters * u64::from(cluster_sectors);
        let geometry = Geometry::new(sector, total).unwrap();
        let mut disk = Self {
            geometry,
            sectors: BTreeMap::new(),
            reads: Vec::new(),
            fat,
            cluster_sectors: u64::from(cluster_sectors),
            fail: None,
            short: None,
            change_after_read: false,
        };
        let boot = disk.sector(0);
        boot[0..3].copy_from_slice(&[0xeb, 0x58, 0x90]);
        boot[11..13].copy_from_slice(&(sector as u16).to_le_bytes());
        boot[13] = cluster_sectors;
        boot[14..16].copy_from_slice(&(RESERVED as u16).to_le_bytes());
        boot[16] = 2;
        boot[21] = 0xf8;
        boot[32..36].copy_from_slice(&(total as u32).to_le_bytes());
        boot[36..40].copy_from_slice(&(fat as u32).to_le_bytes());
        boot[44..48].copy_from_slice(&ROOT.to_le_bytes());
        boot[510..512].copy_from_slice(&[0x55, 0xaa]);
        disk.set_fat(ROOT, EOC);
        disk
    }

    fn sector(&mut self, lba: u64) -> &mut [u8] {
        let bytes = self.geometry.block_bytes() as usize;
        self.sectors.entry(lba).or_insert_with(|| vec![0; bytes])
    }

    fn cluster(&self, cluster: u32) -> u64 {
        RESERVED + self.fat * 2 + u64::from(cluster - 2) * self.cluster_sectors
    }

    fn set_fat_copy(&mut self, copy: u64, cluster: u32, value: u32) {
        let bytes = u64::from(self.geometry.block_bytes());
        let offset = u64::from(cluster) * 4;
        let position = (offset % bytes) as usize;
        self.sector(RESERVED + copy * self.fat + offset / bytes)[position..position + 4]
            .copy_from_slice(&value.to_le_bytes());
    }

    fn set_fat(&mut self, cluster: u32, value: u32) {
        self.set_fat_copy(0, cluster, value);
        self.set_fat_copy(1, cluster, value);
    }

    fn file(&mut self, lba: u64, slot: usize, name: &[u8; 11], cluster: u32, length: u32) {
        let raw = &mut self.sector(lba)[slot * 32..(slot + 1) * 32];
        raw[..11].copy_from_slice(name);
        raw[11] = 0x20;
        raw[20..22].copy_from_slice(&((cluster >> 16) as u16).to_le_bytes());
        raw[26..28].copy_from_slice(&(cluster as u16).to_le_bytes());
        raw[28..32].copy_from_slice(&length.to_le_bytes());
    }
}

impl BlockDevice for Disk {
    type Error = &'static str;

    fn geometry(&self) -> Geometry {
        self.geometry
    }

    fn read_blocks(
        &mut self,
        lbas: core::ops::Range<u64>,
        output: &mut [u8],
    ) -> Result<usize, Self::Error> {
        assert_eq!(lbas.end, lbas.start + 1);
        assert!(lbas.end <= self.geometry.block_count());
        assert_eq!(output.len(), self.geometry.block_bytes() as usize);
        let lba = lbas.start;
        self.reads.push(lba);
        if self.fail == Some(lba) {
            return Err("device failure");
        }
        if let Some(sector) = self.sectors.get(&lba) {
            output.copy_from_slice(sector);
        } else {
            output.fill(0);
        }
        if self.change_after_read {
            self.geometry =
                Geometry::new(self.geometry.block_bytes(), self.geometry.block_count() + 1)
                    .unwrap();
        }
        Ok(output.len() - usize::from(self.short == Some(lba)))
    }
}

fn limits(root: u32, file: u32) -> Limits {
    Limits {
        root_clusters: root.try_into().unwrap(),
        file_clusters: file.try_into().unwrap(),
    }
}

#[test]
fn reads_fragmented_file_across_directory_and_cluster_boundaries() {
    for (bytes, cluster_sectors) in [(512, 1), (4096, 2)] {
        let mut disk = Disk::new(bytes, cluster_sectors);
        let root = disk.cluster(ROOT);
        let other_dir = disk.cluster(3);
        for lba in root..other_dir {
            disk.sector(lba).fill(0xe5);
        }
        disk.set_fat(ROOT, 3);
        disk.set_fat(3, EOC);
        let file_bytes = u32::from(cluster_sectors) * bytes + 17;
        disk.file(other_dir, 0, b"IGNORED TXT", 42, 87);
        disk.sector(other_dir)[11] = 0x0f;
        disk.file(other_dir, 1, b"HELLO   TXT", 20, file_bytes);
        disk.set_fat(20, 7);
        disk.set_fat(7, EOC);
        let first = disk.cluster(20);
        for (index, lba) in (first..first + u64::from(cluster_sectors)).enumerate() {
            disk.sector(lba).fill(0xa1 + index as u8);
        }
        let tail = disk.cluster(7);
        disk.sector(tail).fill(0xc4);

        let mut scratch = vec![0; bytes as usize];
        let mut output = vec![0x55; file_bytes as usize + 9];
        let mut volume = Volume::mount(&mut disk, &mut scratch).unwrap();
        assert_eq!(
            volume.read_root_file(
                ShortName::parse("hello.txt").unwrap(),
                &mut output,
                &mut scratch,
                limits(2, 2)
            ),
            Ok(file_bytes as usize)
        );
        for index in 0..usize::from(cluster_sectors) {
            assert!(
                output[index * bytes as usize..(index + 1) * bytes as usize]
                    .iter()
                    .all(|&byte| byte == 0xa1 + index as u8)
            );
        }
        let end = file_bytes as usize;
        assert_eq!(&output[end - 17..end], &[0xc4; 17]);
        assert_eq!(&output[end..], &[0x55; 9]);
    }
}

#[test]
fn rejects_boot_geometry_before_following_any_metadata() {
    for (offset, data, expected) in [
        (510, &b"\0"[..], FormatError::BootSector),
        (11, &b"\0\x10"[..], FormatError::Geometry),
        (13, &b"\x03"[..], FormatError::Geometry),
        (16, &b"\x03"[..], FormatError::Geometry),
        (32, &b"\xff\xff\xff\xff"[..], FormatError::Geometry),
        (36, &b"\x01\0\0\0"[..], FormatError::Geometry),
        (42, &b"\x01"[..], FormatError::Unsupported),
        (44, &b"\x01"[..], FormatError::Cluster),
    ] {
        let mut disk = Disk::new(512, 1);
        disk.sector(0)[offset..offset + data.len()].copy_from_slice(data);
        assert_eq!(
            Volume::mount(&mut disk, &mut [0; 512]).err(),
            Some(Error::Format(expected))
        );
        assert_eq!(disk.reads, [0]);
    }
}

#[test]
fn honours_active_fat_and_rejects_mirrored_disagreement() {
    let mut disk = Disk::new(512, 1);
    let root = disk.cluster(ROOT);
    disk.file(root, 0, b"HELLO   TXT", 6, 2);
    disk.set_fat_copy(1, 6, EOC);
    let content = disk.cluster(6);
    disk.sector(content)[..2].copy_from_slice(b"ok");
    let mut scratch = [0; 512];
    let mut output = [0x66; 2];
    let name = ShortName::parse("HELLO.TXT").unwrap();

    let mut volume = Volume::mount(&mut disk, &mut scratch).unwrap();
    assert_eq!(
        volume.read_root_file(name, &mut output, &mut scratch, limits(1, 1)),
        Err(Error::Format(FormatError::FatMirror))
    );
    assert_eq!(output, [0x66; 2]);

    disk.sector(0)[40] = 0x81;
    let mut volume = Volume::mount(&mut disk, &mut scratch).unwrap();
    assert_eq!(
        volume.read_root_file(name, &mut output, &mut scratch, limits(1, 1)),
        Ok(2)
    );
    assert_eq!(output, *b"ok");
}

#[test]
fn rejects_bad_cluster_cycles_truncated_and_overlong_chains() {
    let mut disk = Disk::new(512, 1);
    let root = disk.cluster(ROOT);
    let next = disk.cluster(3);
    disk.sector(root).fill(0xe5);
    disk.sector(next).fill(0xe5);
    disk.set_fat(ROOT, 3);
    disk.set_fat(3, ROOT);
    let mut scratch = [0; 512];
    let name = ShortName::parse("HELLO.TXT").unwrap();
    let mut volume = Volume::mount(&mut disk, &mut scratch).unwrap();
    assert_eq!(
        volume.read_root_file(name, &mut [], &mut scratch, limits(1, 1)),
        Err(Error::TraversalLimit)
    );
    assert_eq!(
        volume.read_root_file(name, &mut [], &mut scratch, limits(8, 1)),
        Err(Error::Format(FormatError::ChainCycle))
    );

    disk.set_fat(ROOT, EOC);
    disk.sector(root).fill(0);
    let mut output = [0x66; 1024];
    for (size, link, error) in [
        (514, EOC, FormatError::ChainLength),
        (1, 7, FormatError::ChainLength),
        (1, 6, FormatError::ChainCycle),
        (1, 0x0fff_fff7, FormatError::Cluster),
        (1, 70_002, FormatError::Cluster),
    ] {
        disk.file(root, 0, b"HELLO   TXT", 6, size);
        disk.set_fat(6, link);
        let mut volume = Volume::mount(&mut disk, &mut scratch).unwrap();
        assert_eq!(
            volume.read_root_file(name, &mut output, &mut scratch, limits(1, 2)),
            Err(Error::Format(error))
        );
        assert_eq!(output, [0x66; 1024]);
    }
}

#[test]
fn bounds_buffers_reports_transfer_failures_and_checks_stable_geometry() {
    let mut disk = Disk::new(512, 1);
    let root = disk.cluster(ROOT);
    let data = disk.cluster(6);
    let mut scratch = [0; 512];
    let mut output = [0; 32];
    let name = ShortName::parse("HELLO.TXT").unwrap();
    disk.file(root, 0, b"HELLO   TXT", 6, 9);
    disk.set_fat(6, EOC);

    assert_eq!(
        Volume::mount(&mut disk, &mut scratch[..511]).err(),
        Some(Error::Scratch { required: 512 })
    );
    assert!(disk.reads.is_empty());
    let mut volume = Volume::mount(&mut disk, &mut scratch).unwrap();
    assert_eq!(
        volume.read_root_file(name, &mut output[..8], &mut scratch, limits(1, 1)),
        Err(Error::Output { required: 9 })
    );
    assert!(!disk.reads.contains(&data));

    disk.fail = Some(data);
    let mut volume = Volume::mount(&mut disk, &mut scratch).unwrap();
    assert_eq!(
        volume.read_root_file(name, &mut output, &mut scratch, limits(1, 1)),
        Err(Error::Device("device failure"))
    );
    disk.fail = None;
    disk.short = Some(data);
    let mut volume = Volume::mount(&mut disk, &mut scratch).unwrap();
    assert_eq!(
        volume.read_root_file(name, &mut output, &mut scratch, limits(1, 1)),
        Err(Error::ReadLength {
            expected: 512,
            actual: 511
        })
    );
    disk.short = None;
    disk.change_after_read = true;
    let mut volume = Volume::mount(&mut disk, &mut scratch).unwrap();
    assert_eq!(
        volume.read_root_file(name, &mut output, &mut scratch, limits(1, 1)),
        Err(Error::GeometryChanged)
    );
}

#[test]
fn validates_short_names_and_handles_empty_missing_and_duplicate_entries() {
    for name in [
        "",
        ".",
        "..",
        "a.",
        "a.b.c",
        "é",
        "a/b",
        "a b",
        "toolongxx.txt",
    ] {
        assert_eq!(ShortName::parse(name), Err(InvalidShortName));
    }
    let mut disk = Disk::new(512, 1);
    let root = disk.cluster(ROOT);
    let name = ShortName::parse("EMPTY").unwrap();
    let mut scratch = [0; 512];
    let mut output = [0x66; 9];
    {
        let mut volume = Volume::mount(&mut disk, &mut scratch).unwrap();
        assert_eq!(
            volume.read_root_file(name, &mut output, &mut scratch, limits(1, 1)),
            Err(Error::NotFound)
        );
    }
    disk.file(root, 0, b"EMPTY      ", 0, 0);
    let mut volume = Volume::mount(&mut disk, &mut scratch).unwrap();
    assert_eq!(
        volume.read_root_file(name, &mut output, &mut scratch, limits(1, 1)),
        Ok(0)
    );
    assert_eq!(output, [0x66; 9]);
    disk.file(root, 1, b"EMPTY      ", 0, 0);
    let mut volume = Volume::mount(&mut disk, &mut scratch).unwrap();
    assert_eq!(
        volume.read_root_file(name, &mut output, &mut scratch, limits(1, 1)),
        Err(Error::Format(FormatError::DuplicateName))
    );
}
