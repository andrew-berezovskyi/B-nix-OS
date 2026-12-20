use super::*;
use crate::{
    directory::{Entry, Kind},
    inode, inode_index, root_checksum,
    volume::{self, RootDirectory},
};
use bnix_gpt::block::BlockDevice;
use core::ops::Range;

const WIDTH: usize = 512;
const VOLUME: [u8; 16] = [0x59; 16];
const OWNER: Credentials = Credentials {
    uid: 1001,
    gid: 2002,
};
const GROUP: Credentials = Credentials {
    uid: 1002,
    gid: 2002,
};
const EMPTY: Extent = Extent { start: 0, end: 0 };

struct Disk {
    sectors: [[u8; WIDTH]; 40],
    writes: usize,
    flushes: usize,
    fail_flush: bool,
}

impl BlockDevice for Disk {
    type Error = &'static str;
    fn geometry(&self) -> Geometry {
        Geometry::new(WIDTH as u32, self.sectors.len() as u64).unwrap()
    }
    fn read_blocks(&mut self, range: Range<u64>, output: &mut [u8]) -> Result<usize, Self::Error> {
        assert_eq!(output.len(), (range.end - range.start) as usize * WIDTH);
        for (lba, bytes) in range.zip(output.chunks_exact_mut(WIDTH)) {
            bytes.copy_from_slice(&self.sectors[lba as usize]);
        }
        Ok(output.len())
    }
}

impl WritableBlockDevice for Disk {
    fn write_block(&mut self, lba: u64, bytes: &[u8]) -> Result<usize, Self::Error> {
        self.writes += 1;
        self.sectors[lba as usize].copy_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> Result<(), Self::Error> {
        self.flushes += 1;
        if self.fail_flush {
            Err("flush refused")
        } else {
            Ok(())
        }
    }
}

fn id(value: u64) -> NonZeroU64 {
    NonZeroU64::new(value).unwrap()
}
fn extent(start: u64, end: u64) -> Extent {
    Extent { start, end }
}

fn disk(mode: u16) -> Disk {
    let mut disk = Disk {
        sectors: [[0; WIDTH]; 40],
        writes: 0,
        flushes: 0,
        fail_flush: false,
    };
    let geometry = disk.geometry();
    let directory = RootDirectory {
        inode: id(1),
        uid: OWNER.uid,
        gid: OWNER.gid,
        mode: 0o750,
    };
    directory::encode(
        directory.inode,
        &[Entry {
            inode: id(9),
            kind: Kind::File,
            name: "report",
        }],
        &mut disk.sectors[4],
    )
    .unwrap();
    inode_index::encode(
        geometry,
        5,
        &[inode_index::Entry {
            inode: id(9),
            metadata_lba: 6,
        }],
        &mut disk.sectors[5],
    )
    .unwrap();
    inode::encode(
        geometry,
        6,
        inode::Metadata {
            inode: id(9),
            len_bytes: 600,
            uid: OWNER.uid,
            gid: OWNER.gid,
            mode,
        },
        &[extent(7, 9)],
        &mut disk.sectors[6],
    )
    .unwrap();
    for index in 0..600 {
        disk.sectors[7 + index / WIDTH][index % WIDTH] =
            (index as u8).wrapping_mul(17).wrapping_add(0x42);
    }
    for (slot, root) in [(0, 2), (1, 3)] {
        volume::encode(
            geometry,
            root,
            directory,
            &[extent(4, 5)],
            &[extent(5, 6)],
            &mut disk.sectors[root as usize],
        )
        .unwrap();
        Checkpoint {
            volume: VOLUME,
            generation: id(7 + slot as u64),
            root_lba: root,
            root_checksum: root_checksum(&disk.sectors[root as usize]),
        }
        .encode(geometry, &mut disk.sectors[slot])
        .unwrap();
    }
    disk
}

type Owner<'a> = WritableMount<'a, Disk, 3, 2>;

fn mount(disk: &mut Disk) -> Owner<'_> {
    WritableMount::mount(
        disk,
        VOLUME,
        &mut [0; WIDTH],
        inventory::Scratch {
            nodes: &mut [inventory::Node::default(); 2],
            jobs: &mut [],
            claims: &mut [EMPTY; 12],
            root: &mut [0; WIDTH],
            leaf: &mut [0; WIDTH],
            inode: &mut [0; WIDTH],
        },
        4,
    )
    .unwrap()
}

struct Lookup {
    root: [u8; WIDTH],
    sector: [u8; WIDTH],
    inode: [u8; WIDTH],
    extents: [Extent; 4],
    index: [Option<inode_index::Entry>; 4],
}

impl Lookup {
    fn new() -> Self {
        Self {
            root: [0; WIDTH],
            sector: [0; WIDTH],
            inode: [0; WIDTH],
            extents: [EMPTY; 4],
            index: [None; 4],
        }
    }
    fn scratch(&mut self) -> LookupScratch<'_> {
        LookupScratch {
            root: &mut self.root,
            path: PathScratch {
                extents: &mut self.extents,
                index: &mut self.index,
                sector: &mut self.sector,
                inode: &mut self.inode,
            },
            limits: Limits {
                directory_blocks: NonZeroU32::MIN,
                index_blocks: NonZeroU32::MIN,
                data_transfer: NonZeroU32::MIN,
            },
        }
    }
}

fn read(
    owner: &mut Owner<'_>,
    process: u64,
    descriptor: usize,
    bytes: &mut [u8],
) -> Result<usize, Error<&'static str>> {
    owner.read(
        id(process),
        descriptor,
        bytes,
        Lookup::new().scratch(),
        ReadScratch {
            inode: &mut [0; WIDTH],
            sector: &mut [0; WIDTH],
            limit: NonZeroU32::MIN,
        },
    )
}

fn write(
    owner: &mut Owner<'_>,
    process: u64,
    descriptor: usize,
    bytes: &[u8],
    pins: &[Extent],
) -> Result<usize, Error<&'static str>> {
    owner.write(
        id(process),
        descriptor,
        bytes,
        file_write::Scratch {
            nodes: &mut [inventory::Node::default(); 2],
            jobs: &mut [],
            current_claims: &mut [EMPTY; 12],
            previous_claims: &mut [EMPTY; 12],
            root: &mut [0; WIDTH],
            leaf: &mut [0; WIDTH],
            index: &mut [0; WIDTH],
            inode: &mut [0; WIDTH],
            new_index: &mut [0; WIDTH],
            transfer: &mut [0; WIDTH],
            stage: &mut [0; WIDTH * 2],
            payload: &mut [0; 2048],
        },
        WriteOptions {
            pinned: pins,
            inventory_budget: 4,
            transfer: NonZeroU32::MIN,
        },
    )
}

#[test]
fn committed_write_updates_the_generation_and_independent_descriptor_cursors() {
    let mut disk = disk(0o640);
    let old = disk.sectors;
    let mut owner = mount(&mut disk);
    owner.register(id(1), OWNER).unwrap();
    owner.register(id(2), GROUP).unwrap();
    assert_eq!(
        owner.open(id(1), "report", Access::ReadWrite, Lookup::new().scratch()),
        Ok(0)
    );
    assert_eq!(
        owner.open(id(2), "report", Access::ReadOnly, Lookup::new().scratch()),
        Ok(0)
    );
    assert_eq!(
        owner.open(id(2), "report", Access::WriteOnly, Lookup::new().scratch()),
        Err(Error::Lookup(volume_read::Error::Denied))
    );
    assert_eq!(
        owner.seek(id(1), 0, Seek::Absolute(509), Lookup::new().scratch()),
        Ok(509)
    );
    assert_eq!(write(&mut owner, 1, 0, b"ABCDE", &[]), Ok(5));
    assert_eq!(owner.checkpoint().generation, id(9));
    assert_eq!(
        owner.seek(id(1), 0, Seek::Current(0), Lookup::new().scratch()),
        Ok(514)
    );
    assert_eq!(
        owner.seek(id(2), 0, Seek::Current(0), Lookup::new().scratch()),
        Ok(0)
    );
    assert_eq!(write(&mut owner, 2, 0, b"denied", &[]), Err(Error::Access));
    assert_eq!(
        owner.seek(id(2), 0, Seek::Absolute(509), Lookup::new().scratch()),
        Ok(509)
    );
    let mut changed = [0; 5];
    assert_eq!(read(&mut owner, 2, 0, &mut changed), Ok(5));
    assert_eq!(&changed, b"ABCDE");
    owner.remove(id(2)).unwrap();
    assert_eq!(
        read(&mut owner, 2, 0, &mut changed),
        Err(Error::UnknownProcess)
    );
    owner.close(id(1), 0).unwrap();
    assert_eq!(
        read(&mut owner, 1, 0, &mut changed),
        Err(Error::InvalidDescriptor)
    );
    assert_eq!(&disk.sectors[2..9], &old[2..9]);
    assert_eq!((disk.writes, disk.flushes), (6, 2));
    assert_eq!(
        crate::recover(&mut disk, &mut [0; WIDTH])
            .unwrap()
            .checkpoint
            .generation,
        id(9)
    );
}

#[test]
fn write_only_open_never_grants_read_and_full_or_empty_operations_keep_cursor() {
    let mut disk = disk(0o200);
    let mut owner = mount(&mut disk);
    owner.register(id(1), OWNER).unwrap();
    assert_eq!(
        owner.open(id(1), "report", Access::ReadOnly, Lookup::new().scratch()),
        Err(Error::Lookup(volume_read::Error::Denied))
    );
    assert_eq!(
        owner.open(id(1), "report", Access::WriteOnly, Lookup::new().scratch()),
        Ok(0)
    );
    assert_eq!(read(&mut owner, 1, 0, &mut [0; 4]), Err(Error::Access));
    assert_eq!(
        owner.seek(id(1), 0, Seek::Absolute(1025), Lookup::new().scratch()),
        Ok(1025)
    );
    assert_eq!(write(&mut owner, 1, 0, &[], &[]), Ok(0));
    assert_eq!(
        write(&mut owner, 1, 0, b"GAP!", &[extent(9, 40)]),
        Err(Error::Write(file_write::Error::Full))
    );
    assert_eq!(owner.checkpoint().generation, id(8));
    assert_eq!(
        owner.seek(id(1), 0, Seek::Current(0), Lookup::new().scratch()),
        Ok(1025)
    );
    assert!(!owner.requires_recovery());
    assert_eq!(write(&mut owner, 1, 0, b"GAP!", &[]), Ok(4));
    assert_eq!(
        owner.seek(id(1), 0, Seek::End(0), Lookup::new().scratch()),
        Ok(1029)
    );
    assert_eq!((disk.writes, disk.flushes), (7, 2));
}

#[test]
fn uncertain_flush_poison_requires_recovery_but_retirement_remains_available() {
    let mut disk = disk(0o640);
    disk.fail_flush = true;
    let mut owner = mount(&mut disk);
    owner.register(id(1), OWNER).unwrap();
    owner
        .open(id(1), "report", Access::ReadWrite, Lookup::new().scratch())
        .unwrap();
    assert!(matches!(
        write(&mut owner, 1, 0, b"uncertain", &[]),
        Err(Error::Write(file_write::Error::Publish(_)))
    ));
    assert!(owner.requires_recovery());
    assert_eq!(
        write(&mut owner, 1, 0, b"retry", &[]),
        Err(Error::RecoveryRequired)
    );
    assert_eq!(
        read(&mut owner, 1, 0, &mut [0; 1]),
        Err(Error::RecoveryRequired)
    );
    assert_eq!(
        owner.seek(id(1), 0, Seek::Current(0), Lookup::new().scratch()),
        Err(Error::RecoveryRequired)
    );
    owner.close(id(1), 0).unwrap();
    owner.remove(id(1)).unwrap();
    assert_eq!(
        crate::recover(&mut disk, &mut [0; WIDTH])
            .unwrap()
            .checkpoint
            .generation,
        id(8)
    );
}
