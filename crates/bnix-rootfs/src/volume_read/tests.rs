use super::*;
use crate::{directory, inode::Metadata, volume::RootDirectory};
use core::ops::Range;

const SECTOR: usize = 512;
const VOLUME: [u8; 16] = [7; 16];
const ALLOWED: Credentials = Credentials {
    uid: 1003,
    gid: 2002,
};

fn id(value: u64) -> NonZeroU64 {
    NonZeroU64::new(value).unwrap()
}

struct Disk {
    blocks: [[u8; SECTOR]; 16],
    reads: usize,
}

impl BlockDevice for Disk {
    type Error = ();

    fn geometry(&self) -> Geometry {
        Geometry::new(SECTOR as u32, self.blocks.len() as u64).unwrap()
    }

    fn read_blocks(&mut self, lbas: Range<u64>, bytes: &mut [u8]) -> Result<usize, Self::Error> {
        self.reads += 1;
        for (lba, sector) in lbas.zip(bytes.chunks_exact_mut(SECTOR)) {
            sector.copy_from_slice(&self.blocks[lba as usize]);
        }
        Ok(bytes.len())
    }
}

fn disk(first_file_lba: u64) -> Disk {
    let mut disk = Disk {
        blocks: [[0; SECTOR]; 16],
        reads: 0,
    };
    let geometry = disk.geometry();
    let root = RootDirectory {
        inode: id(1),
        uid: 1001,
        gid: 2002,
        mode: 0o710,
    };
    let leaves = [Extent { start: 4, end: 6 }];
    let index = [Extent { start: 6, end: 8 }];
    for (slot, generation, root_lba) in [(0, 7, 2), (1, 12, 3)] {
        volume::encode(
            geometry,
            root_lba,
            root,
            &leaves,
            &index,
            &mut disk.blocks[root_lba as usize],
        )
        .unwrap();
        let checkpoint = Checkpoint {
            volume: VOLUME,
            generation: id(generation),
            root_lba,
            root_checksum: root_checksum(&disk.blocks[root_lba as usize]),
        };
        checkpoint.encode(geometry, &mut disk.blocks[slot]).unwrap();
    }
    directory::encode(
        id(1),
        &[directory::Entry {
            inode: id(9),
            kind: Kind::File,
            name: "report",
        }],
        &mut disk.blocks[4],
    )
    .unwrap();
    directory::encode(id(1), &[], &mut disk.blocks[5]).unwrap();
    inode_index::encode(geometry, 6, &[], &mut disk.blocks[6]).unwrap();
    inode_index::encode(
        geometry,
        7,
        &[inode_index::Entry {
            inode: id(9),
            metadata_lba: 8,
        }],
        &mut disk.blocks[7],
    )
    .unwrap();
    inode::encode(
        geometry,
        8,
        Metadata {
            inode: id(9),
            len_bytes: 600,
            uid: 1001,
            gid: 2002,
            mode: 0o440,
        },
        &[
            Extent {
                start: first_file_lba,
                end: first_file_lba + 1,
            },
            Extent { start: 9, end: 10 },
        ],
        &mut disk.blocks[8],
    )
    .unwrap();
    disk.blocks[11].fill(0x33);
    disk.blocks[9].fill(0xb7);
    disk
}

fn read(
    reader: &mut Reader<'_, '_, Disk>,
    credentials: Credentials,
    output: &mut [u8],
) -> Result<usize, Error<()>> {
    reader.read_file(
        Request {
            credentials,
            name: "report",
            offset: 510,
        },
        output,
        Scratch {
            extents: &mut [Extent { start: 0, end: 0 }; 2],
            sector: &mut [0; SECTOR],
            inode: &mut [0; SECTOR],
        },
        Limits {
            directory_blocks: NonZeroU32::new(2).unwrap(),
            index_blocks: NonZeroU32::new(2).unwrap(),
            data_transfer: NonZeroU32::MIN,
        },
    )
}

#[test]
fn walks_checkpoint_directory_index_and_both_file_fragments() {
    let mut disk = disk(11);
    let mut root = [0; SECTOR];
    let mut reader = Reader::open(&mut disk, VOLUME, &mut root).unwrap();
    assert_eq!(reader.checkpoint().generation, id(12));
    let mut output = [0; 12];
    assert_eq!(read(&mut reader, ALLOWED, &mut output), Ok(12));
    assert_eq!(output[..2], [0x33; 2]);
    assert_eq!(output[2..], [0xb7; 10]);
}

#[test]
fn denied_directory_search_performs_no_lookup_io() {
    let mut disk = disk(11);
    let mut root = [0; SECTOR];
    let mut reader = Reader::open(&mut disk, VOLUME, &mut root).unwrap();
    let before = reader.device.reads;
    let mut output = [0x23; 12];
    assert_eq!(
        read(
            &mut reader,
            Credentials {
                uid: 2002,
                gid: 1001
            },
            &mut output
        ),
        Err(Error::Denied)
    );
    assert_eq!(reader.device.reads, before);
    assert_eq!(output, [0x23; 12]);
}

#[test]
fn a_file_cannot_treat_index_metadata_as_data() {
    let mut disk = disk(6);
    let mut root = [0; SECTOR];
    let mut reader = Reader::open(&mut disk, VOLUME, &mut root).unwrap();
    let mut output = [0x23; 12];
    assert_eq!(
        read(&mut reader, ALLOWED, &mut output),
        Err(Error::BadReference)
    );
    assert_eq!(output, [0x23; 12]);
}
