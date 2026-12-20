extern crate std;

use super::*;
use crate::{inode, space::Extent};
use core::{cell::Cell, num::NonZeroU64};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Seek, SeekFrom, Write},
    path::PathBuf,
    process,
    time::{SystemTime, UNIX_EPOCH},
    vec,
    vec::Vec,
};

const WIDTH: usize = 512;
const OWNER: Credentials = Credentials {
    uid: 1001,
    gid: 2002,
};
const MEMBER: Credentials = Credentials {
    uid: 1003,
    gid: 2002,
};
const OTHER: Credentials = Credentials {
    uid: 1003,
    gid: 2004,
};
const INODE_LBA: u64 = 2;

fn limit(value: u32) -> NonZeroU32 {
    NonZeroU32::new(value).unwrap()
}

fn metadata(len_bytes: u64, mode: u16) -> Metadata {
    Metadata {
        inode: NonZeroU64::new(9).unwrap(),
        len_bytes,
        uid: OWNER.uid,
        gid: OWNER.gid,
        mode,
    }
}

#[derive(Clone, Copy)]
enum Fault {
    Failed,
    Short,
    Long,
    Geometry,
}

struct Blocks {
    geometry: Geometry,
    geometry_queries: Cell<usize>,
    reads: Vec<Range<u64>>,
    fault: Option<Fault>,
}

impl Blocks {
    fn new(geometry: Geometry) -> Self {
        Self {
            geometry,
            geometry_queries: Cell::new(0),
            reads: Vec::new(),
            fault: None,
        }
    }
}

impl BlockDevice for Blocks {
    type Error = &'static str;

    fn geometry(&self) -> Geometry {
        self.geometry_queries.set(self.geometry_queries.get() + 1);
        self.geometry
    }

    fn read_blocks(&mut self, lbas: Range<u64>, output: &mut [u8]) -> Result<usize, Self::Error> {
        let block_bytes = self.geometry.block_bytes() as usize;
        assert_eq!(
            output.len() as u64,
            (lbas.end - lbas.start) * block_bytes as u64
        );
        for (lba, block) in lbas.clone().zip(output.chunks_exact_mut(block_bytes)) {
            block.fill(lba as u8);
        }
        self.reads.push(lbas);
        match self.fault {
            Some(Fault::Failed) => Err("fixture I/O failed"),
            Some(Fault::Short) => Ok(output.len() - 1),
            Some(Fault::Long) => Ok(output.len() + 1),
            Some(Fault::Geometry) => {
                self.geometry =
                    Geometry::new(self.geometry.block_bytes(), self.geometry.block_count() + 1)
                        .unwrap();
                Ok(output.len())
            }
            None => Ok(output.len()),
        }
    }
}

#[test]
fn authorization_selects_owner_then_group_then_other_before_backend_access() {
    let geometry = Geometry::new(512, 16).unwrap();
    let mut sector = [0; WIDTH];
    let extents = [Extent { start: 8, end: 9 }];
    let mut output = [0x77; WIDTH];
    for (mode, credentials, allowed) in [
        (0o400, OWNER, true),
        (0o044, OWNER, false),
        (0o040, MEMBER, true),
        (0o004, MEMBER, false),
        (0o004, OTHER, true),
        (0o440, OTHER, false),
        (0o440, Credentials { uid: 0, gid: 0 }, false),
    ] {
        inode::encode(
            geometry,
            INODE_LBA,
            metadata(WIDTH as u64, mode),
            &extents,
            &mut sector,
        )
        .unwrap();
        let inode = Inode::parse(geometry, INODE_LBA, &sector).unwrap();
        let mut device = Blocks::new(geometry);
        output.fill(0x77);
        let read = read_at(
            &mut device,
            &inode,
            credentials,
            0,
            &mut output,
            &mut [],
            limit(1),
        );
        if allowed {
            assert_eq!(read, Ok(WIDTH));
            assert_eq!(output, [8; WIDTH]);
        } else {
            assert_eq!(read, Err(Error::Denied));
            assert_eq!(output, [0x77; WIDTH]);
            assert_eq!(
                read_at(
                    &mut device,
                    &inode,
                    credentials,
                    u64::MAX,
                    &mut [],
                    &mut [],
                    limit(1)
                ),
                Err(Error::Denied)
            );
            assert_eq!(device.geometry_queries.get(), 0);
            assert!(device.reads.is_empty());
        }
    }
}

#[test]
fn partial_sectors_cross_logical_extents_and_clip_to_eof() {
    let geometry = Geometry::new(512, 100).unwrap();
    let extents = [Extent { start: 50, end: 52 }, Extent { start: 8, end: 10 }];
    let mut sector = [0; WIDTH];
    inode::encode(
        geometry,
        INODE_LBA,
        metadata((3 * WIDTH + 11) as u64, 0o400),
        &extents,
        &mut sector,
    )
    .unwrap();
    let inode = Inode::parse(geometry, INODE_LBA, &sector).unwrap();
    let mut device = Blocks::new(geometry);
    let mut out = [0x5a; 600];
    let mut scratch = [0; WIDTH];
    let offset = (WIDTH * 2 - 25) as u64;
    assert_eq!(
        read_at(
            &mut device,
            &inode,
            OWNER,
            offset,
            &mut out,
            &mut scratch[..WIDTH - 1],
            limit(2)
        ),
        Err(Error::ScratchSize { required: WIDTH })
    );
    assert!(device.reads.is_empty());
    assert_eq!(out, [0x5a; 600]);
    let count = read_at(
        &mut device,
        &inode,
        OWNER,
        offset,
        &mut out,
        &mut scratch,
        limit(2),
    )
    .unwrap();
    assert_eq!(count, 25 + WIDTH + 11);
    assert_eq!(&out[..25], &[51; 25]);
    assert_eq!(&out[25..25 + WIDTH], &[8; WIDTH]);
    assert_eq!(&out[25 + WIDTH..count], &[9; 11]);
    assert!(out[count..].iter().all(|&byte| byte == 0x5a));
    assert_eq!(device.reads, [51..52, 8..9, 9..10]);

    device.reads.clear();
    for eof in [(3 * WIDTH + 11) as u64, u64::MAX] {
        assert_eq!(
            read_at(&mut device, &inode, OWNER, eof, &mut out, &mut [], limit(1)),
            Ok(0)
        );
    }
    assert_eq!(
        read_at(&mut device, &inode, OWNER, 0, &mut [], &mut [], limit(1)),
        Ok(0)
    );
    assert!(device.reads.is_empty());
}

#[test]
fn batched_transfers_report_exact_failures_and_detect_geometry_changes() {
    let geometry = Geometry::new(512, 100).unwrap();
    let mut sector = [0; WIDTH];
    let extents = [Extent { start: 50, end: 54 }, Extent { start: 8, end: 11 }];
    inode::encode(
        geometry,
        INODE_LBA,
        metadata((WIDTH * 7) as u64, 0o400),
        &extents,
        &mut sector,
    )
    .unwrap();
    let inode = Inode::parse(geometry, INODE_LBA, &sector).unwrap();
    let mut output = [0; WIDTH * 7];
    let mut device = Blocks::new(geometry);
    assert_eq!(
        read_at(
            &mut device,
            &inode,
            OWNER,
            0,
            &mut output,
            &mut [],
            limit(3)
        ),
        Ok(WIDTH * 7)
    );
    assert_eq!(device.reads, [50..53, 53..54, 8..11]);
    for (fault, expected) in [
        (Fault::Failed, Error::Device("fixture I/O failed")),
        (
            Fault::Short,
            Error::TransferLength {
                expected: WIDTH * 3,
                actual: WIDTH * 3 - 1,
            },
        ),
        (
            Fault::Long,
            Error::TransferLength {
                expected: WIDTH * 3,
                actual: WIDTH * 3 + 1,
            },
        ),
        (Fault::Geometry, Error::GeometryChanged),
    ] {
        let mut device = Blocks::new(geometry);
        device.fault = Some(fault);
        assert_eq!(
            read_at(
                &mut device,
                &inode,
                OWNER,
                0,
                &mut output,
                &mut [],
                limit(3)
            ),
            Err(expected)
        );
        assert_eq!(device.reads.len(), 1);
        assert_eq!(device.reads[0], 50..53);
    }
    let mut wrong = Blocks::new(Geometry::new(512, 101).unwrap());
    assert_eq!(
        read_at(&mut wrong, &inode, OWNER, 0, &mut output, &mut [], limit(3)),
        Err(Error::GeometryChanged)
    );
    assert!(wrong.reads.is_empty());
}

#[test]
fn seeks_into_later_extent_using_the_inodes_4096_byte_geometry() {
    const LARGE: usize = 4096;
    let geometry = Geometry::new(LARGE as u32, 100).unwrap();
    let extents = [Extent { start: 50, end: 52 }, Extent { start: 8, end: 10 }];
    let mut metadata_sector = [0; LARGE];
    inode::encode(
        geometry,
        INODE_LBA,
        metadata((3 * LARGE + 11) as u64, 0o400),
        &extents,
        &mut metadata_sector,
    )
    .unwrap();
    let inode = Inode::parse(geometry, INODE_LBA, &metadata_sector).unwrap();
    let mut device = Blocks::new(geometry);
    let mut output = [0xff; 21];
    assert_eq!(
        read_at(
            &mut device,
            &inode,
            OWNER,
            (3 * LARGE - 3) as u64,
            &mut output,
            &mut [0; LARGE],
            limit(32)
        ),
        Ok(14)
    );
    assert_eq!(&output[..3], &[8; 3]);
    assert_eq!(&output[3..14], &[9; 11]);
    assert_eq!(&output[14..], &[0xff; 7]);
    assert_eq!(device.reads, [8..9, 9..10]);
}
#[test]
fn maximum_offset_and_partition_endpoint_do_not_wrap() {
    let geometry = Geometry::new(512, u64::MAX).unwrap();
    let extents = [Extent {
        start: u64::MAX - (1_u64 << 55),
        end: u64::MAX,
    }];
    let mut sector = [0; WIDTH];
    inode::encode(
        geometry,
        INODE_LBA,
        metadata(u64::MAX, 0o400),
        &extents,
        &mut sector,
    )
    .unwrap();
    let inode = Inode::parse(geometry, INODE_LBA, &sector).unwrap();
    let mut device = Blocks::new(geometry);
    let mut out = [0x55; 32];
    assert_eq!(
        read_at(
            &mut device,
            &inode,
            OWNER,
            u64::MAX - 20,
            &mut out,
            &mut [0; WIDTH],
            limit(u32::MAX)
        ),
        Ok(20)
    );
    assert_eq!(device.reads.len(), 1);
    assert_eq!(device.reads[0], (u64::MAX - 1)..u64::MAX);
    assert_eq!(&out[..20], &[(u64::MAX - 1) as u8; 20]);
    assert_eq!(&out[20..], &[0x55; 12]);
}

struct TemporaryImage {
    directory: PathBuf,
    path: PathBuf,
}

impl TemporaryImage {
    fn create() -> io::Result<(Self, File)> {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory =
            std::env::temp_dir().join(std::format!("bnix-root-file-{}-{nonce}", process::id()));
        fs::create_dir(&directory)?;
        let path = directory.join("fixture.raw");
        let image = Self { directory, path };
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&image.path)?;
        Ok((image, file))
    }
}

impl Drop for TemporaryImage {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
        let _ = fs::remove_dir(&self.directory);
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ImageAction {
    Write(u64),
    Flush,
}

struct RawImage {
    file: File,
    geometry: Geometry,
    requests: Vec<Range<u64>>,
    actions: Vec<ImageAction>,
}

impl BlockDevice for RawImage {
    type Error = io::Error;

    fn geometry(&self) -> Geometry {
        self.geometry
    }

    fn read_blocks(&mut self, lbas: Range<u64>, output: &mut [u8]) -> io::Result<usize> {
        assert!(lbas.start < lbas.end && lbas.end <= self.geometry.block_count());
        assert_eq!(output.len() as u64, (lbas.end - lbas.start) * WIDTH as u64);
        self.file.seek(SeekFrom::Start(lbas.start * WIDTH as u64))?;
        self.file.read_exact(output)?;
        self.requests.push(lbas);
        Ok(output.len())
    }
}

// This backend belongs exclusively to the private regular-file fixtures in
// these tests. A successful flush is an actual synchronization of that file.
impl crate::commit::WritableBlockDevice for RawImage {
    fn write_block(&mut self, lba: u64, input: &[u8]) -> io::Result<usize> {
        assert!(lba < self.geometry.block_count());
        assert_eq!(input.len(), WIDTH);
        self.file.seek(SeekFrom::Start(lba * WIDTH as u64))?;
        self.file.write_all(input)?;
        self.actions.push(ImageAction::Write(lba));
        Ok(input.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.sync_all()?;
        self.actions.push(ImageAction::Flush);
        Ok(())
    }
}

fn fixture_byte(index: usize) -> u8 {
    (index * 31 + index / 257 * 17 + index / 1_048_576 * 113) as u8
}

#[test]
fn real_reopened_image_reads_all_thirty_two_mib_and_keeps_both_fragments_guarded() {
    const FILE_BYTES: usize = 32 * 1024 * 1024;
    const HALF: usize = FILE_BYTES / 2;
    const BATCH: usize = 64 * 1024;
    let geometry = Geometry::new(512, 131_072).unwrap();
    let extents = [
        Extent {
            start: 70_000,
            end: 102_768,
        },
        Extent {
            start: 2_000,
            end: 34_768,
        },
    ];
    let guards = [
        (69_999, 0x47),
        (102_768, 0x48),
        (1_999, 0x49),
        (34_768, 0x4a),
    ];
    let (image, mut file) = TemporaryImage::create().unwrap();
    file.set_len(geometry.block_count() * WIDTH as u64).unwrap();
    let mut sector = [0; WIDTH];
    inode::encode(
        geometry,
        INODE_LBA,
        metadata(FILE_BYTES as u64, 0o440),
        &extents,
        &mut sector,
    )
    .unwrap();
    file.seek(SeekFrom::Start(INODE_LBA * WIDTH as u64))
        .unwrap();
    file.write_all(&sector).unwrap();
    for (lba, byte) in guards {
        file.seek(SeekFrom::Start(lba * WIDTH as u64)).unwrap();
        file.write_all(&[byte; WIDTH]).unwrap();
    }
    let mut stage = vec![0; BATCH];
    for (index, extent) in extents.into_iter().enumerate() {
        file.seek(SeekFrom::Start(extent.start * WIDTH as u64))
            .unwrap();
        for start in (index * HALF..(index + 1) * HALF).step_by(BATCH) {
            for (offset, byte) in stage.iter_mut().enumerate() {
                *byte = fixture_byte(start + offset);
            }
            file.write_all(&stage).unwrap();
        }
    }
    file.sync_all().unwrap();
    drop(file);

    let mut disk = RawImage {
        file: File::open(&image.path).unwrap(),
        geometry,
        requests: Vec::new(),
        actions: Vec::new(),
    };
    assert_eq!(
        disk.read_blocks(INODE_LBA..INODE_LBA + 1, &mut sector)
            .unwrap(),
        WIDTH
    );
    let inode = Inode::parse(geometry, INODE_LBA, &sector).unwrap();
    let mut output = vec![0; FILE_BYTES];
    disk.requests.clear();
    assert_eq!(
        read_at(
            &mut disk,
            &inode,
            MEMBER,
            0,
            &mut output,
            &mut [],
            limit(32)
        )
        .unwrap(),
        FILE_BYTES
    );
    assert!(
        output
            .iter()
            .copied()
            .enumerate()
            .all(|(index, byte)| byte == fixture_byte(index))
    );
    assert_eq!(bnix_initramfs::crc32(&output), 0x6a64_d240);
    assert_eq!(disk.requests.len(), FILE_BYTES / (WIDTH * 32));
    assert_eq!(disk.requests[0], 70_000..70_032);
    assert_eq!(disk.requests[1024], 2_000..2_032);
    assert!(disk.requests.iter().all(|lbas| lbas.end - lbas.start == 32));
    for (lba, byte) in guards {
        assert_eq!(disk.read_blocks(lba..lba + 1, &mut sector).unwrap(), WIDTH);
        assert_eq!(sector, [byte; WIDTH]);
    }
}

mod mounted_scale;
