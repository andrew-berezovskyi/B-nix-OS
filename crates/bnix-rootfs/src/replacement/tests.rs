extern crate std;

use super::*;
use crate::root_checksum;
use crate::{
    commit,
    directory::{self, Kind},
    inode_index,
    volume::{self, RootDirectory},
    volume_read::{self, Reader},
};
use bnix_gpt::block::BlockDevice;
use core::{num::NonZeroU32, ops::Range};
use std::vec::Vec;

const WIDTH: usize = 512;
const BLOCKS: usize = 32;
const DATA_LBA: u64 = 16;
const CURRENT: [Extent; 2] = [Extent { start: 2, end: 4 }, Extent { start: 8, end: 11 }];
const PREVIOUS: [Extent; 2] = [Extent { start: 4, end: 6 }, Extent { start: 12, end: 14 }];
const PINNED: [Extent; 3] = [
    Extent { start: 6, end: 8 },
    Extent { start: 11, end: 12 },
    Extent { start: 14, end: 16 },
];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Event {
    Read(u64),
    Write(u64),
    Flush,
}
use Event::{Flush, Read, Write};

struct Disk {
    sectors: [[u8; WIDTH]; BLOCKS],
    events: Vec<Event>,
    short: Option<u64>,
    fail: Option<u64>,
}

impl BlockDevice for Disk {
    type Error = &'static str;

    fn geometry(&self) -> Geometry {
        Geometry::new(WIDTH as u32, BLOCKS as u64).unwrap()
    }

    fn read_blocks(&mut self, range: Range<u64>, output: &mut [u8]) -> Result<usize, Self::Error> {
        assert_eq!(range.end - range.start, 1);
        self.events.push(Read(range.start));
        output.copy_from_slice(&self.sectors[range.start as usize]);
        Ok(output.len())
    }
}

impl WritableBlockDevice for Disk {
    fn write_block(&mut self, lba: u64, sector: &[u8]) -> Result<usize, Self::Error> {
        assert_eq!(sector.len(), WIDTH);
        self.events.push(Write(lba));
        let target = &mut self.sectors[lba as usize];
        if self.fail == Some(lba) {
            return Err("injected write error");
        }
        if self.short == Some(lba) {
            target[..37].copy_from_slice(&sector[..37]);
            return Ok(37);
        }
        target.copy_from_slice(sector);
        Ok(sector.len())
    }

    fn flush(&mut self) -> Result<(), Self::Error> {
        self.events.push(Flush);
        Ok(())
    }
}

fn id(value: u64) -> NonZeroU64 {
    NonZeroU64::new(value).unwrap()
}

fn metadata(len_bytes: u64) -> Metadata {
    Metadata {
        inode: id(9),
        len_bytes,
        uid: 1001,
        gid: 2002,
        mode: 0o640,
    }
}

fn disk() -> (Disk, Checkpoint, Checkpoint) {
    let mut disk = Disk {
        sectors: [[0xcc; WIDTH]; BLOCKS],
        events: Vec::new(),
        short: None,
        fail: None,
    };
    disk.sectors[4].fill(0x47);
    disk.sectors[8].fill(0xa1);
    let current = Checkpoint {
        volume: [0x35; 16],
        generation: id(12),
        root_lba: 8,
        root_checksum: root_checksum(&disk.sectors[8]),
    };
    let previous = Checkpoint {
        generation: id(7),
        root_lba: 4,
        root_checksum: root_checksum(&disk.sectors[4]),
        ..current
    };
    current
        .encode(disk.geometry(), &mut disk.sectors[1])
        .unwrap();
    previous
        .encode(disk.geometry(), &mut disk.sectors[0])
        .unwrap();
    (disk, current, previous)
}

fn snapshot(current: Checkpoint, previous: Checkpoint) -> Snapshot<'static> {
    Snapshot {
        current_slot: 1,
        current: OccupiedGeneration {
            checkpoint: current,
            reachable: &CURRENT,
        },
        previous: OccupiedGeneration {
            checkpoint: previous,
            reachable: &PREVIOUS,
        },
        pinned: &PINNED,
    }
}

fn plan(disk: &Disk, current: Checkpoint, previous: Checkpoint, length: u64) -> Plan {
    Plan::new(
        disk.geometry(),
        snapshot(current, previous),
        metadata(length),
    )
    .unwrap()
}

#[test]
fn plans_and_stages_data_and_inode_without_touching_reachable_or_unpublished_metadata() {
    let (mut disk, current, previous) = disk();
    let before = disk.sectors;
    let payload = [0xa2; WIDTH + 8];
    let plan = plan(&disk, current, previous, payload.len() as u64);
    let expected = Placement {
        data: Some(Extent {
            start: DATA_LBA,
            end: DATA_LBA + 2,
        }),
        inode_lba: DATA_LBA + 2,
        index_lba: DATA_LBA + 3,
        root_lba: DATA_LBA + 4,
    };
    assert_eq!(plan.placement(), expected);
    let staged = plan
        .stage(&mut disk, &payload, &mut [0x91; 2 * WIDTH])
        .unwrap();
    assert_eq!(staged.placement(), expected);
    assert_eq!(staged.inactive_slot(), 0);
    assert_eq!(
        disk.events,
        [
            Read(0),
            Read(4),
            Read(1),
            Read(8),
            Write(16),
            Write(17),
            Write(18)
        ]
    );
    assert_eq!(&disk.sectors[..16], &before[..16]);
    assert_eq!(&disk.sectors[19..], &before[19..]);
    assert_eq!(disk.sectors[16], [0xa2; WIDTH]);
    assert_eq!(disk.sectors[17][..8], [0xa2; 8]);
    assert_eq!(disk.sectors[17][8..], [0; WIDTH - 8]);
    let inode = inode::Inode::parse(disk.geometry(), 18, &disk.sectors[18]).unwrap();
    assert_eq!(inode.metadata(), metadata(payload.len() as u64));
    assert!(inode.extents().eq(expected.data));
}

#[test]
fn zero_length_writes_only_the_inode() {
    let (mut disk, current, previous) = disk();
    let plan = plan(&disk, current, previous, 0);
    assert_eq!(plan.placement().data, None);
    let staged = plan.stage(&mut disk, &[], &mut [0; 2 * WIDTH]).unwrap();
    assert_eq!(staged.placement().inode_lba, DATA_LBA);
    assert_eq!(disk.events, [Read(0), Read(4), Read(1), Read(8), Write(16)]);
    let inode = inode::Inode::parse(disk.geometry(), DATA_LBA, &disk.sectors[16]).unwrap();
    assert_eq!(inode.metadata(), metadata(0));
    assert_eq!(inode.extents().count(), 0);
}

#[test]
fn rejects_full_fragmented_and_unproven_reservations_without_a_device_handle() {
    let (disk, current, previous) = disk();
    let mut occupied = snapshot(current, previous);
    let fragmented = [
        Extent { start: 6, end: 8 },
        Extent { start: 11, end: 12 },
        Extent { start: 14, end: 16 },
        Extent { start: 18, end: 23 },
        Extent { start: 25, end: 32 },
    ];
    occupied.pinned = &fragmented;
    assert!(matches!(
        Plan::new(disk.geometry(), occupied, metadata(1)),
        Err(PlanError::Full)
    ));

    let mut missing = snapshot(current, previous);
    missing.previous.reachable = &[Extent { start: 12, end: 14 }];
    assert!(matches!(
        Plan::new(disk.geometry(), missing, metadata(1)),
        Err(PlanError::MissingRootReservation)
    ));
    assert!(matches!(
        Plan::new(
            disk.geometry(),
            snapshot(current, previous),
            metadata(u64::MAX)
        ),
        Err(PlanError::FileTooLarge)
    ));
    let exhausted = Checkpoint {
        generation: id(u64::MAX),
        ..current
    };
    assert!(matches!(
        Plan::new(disk.geometry(), snapshot(exhausted, previous), metadata(1)),
        Err(PlanError::GenerationExhausted)
    ));
    assert!(disk.events.is_empty());
}

#[test]
fn refuses_stale_or_unreadable_checkpoint_pairs_and_bad_preflight_before_writes() {
    let (mut disk, current, previous) = disk();
    let mut scratch = [0; 2 * WIDTH];
    let mut invalid = metadata(0);
    invalid.mode |= 0o1000;
    let invalid = Plan::new(disk.geometry(), snapshot(current, previous), invalid).unwrap();
    assert_eq!(
        invalid.stage(&mut disk, &[], &mut scratch),
        Err(StageError::Inode(inode::Error::Mode))
    );
    assert_eq!(
        plan(&disk, current, previous, 1).stage(&mut disk, &[], &mut scratch),
        Err(StageError::PayloadLength)
    );
    assert_eq!(
        plan(&disk, current, previous, 0).stage(&mut disk, &[], &mut scratch[..WIDTH]),
        Err(StageError::ScratchSize)
    );
    assert!(disk.events.is_empty());

    disk.sectors.swap(0, 1);
    let staged = plan(&disk, current, previous, 0).stage(&mut disk, &[], &mut scratch);
    assert_eq!(staged, Err(StageError::SnapshotChanged));
    assert_eq!(disk.events, [Read(0), Read(8), Read(1), Read(4)]);
    disk.sectors.swap(0, 1);
    disk.sectors[4][0] ^= 1;
    disk.events.clear();

    let staged = plan(&disk, current, previous, 0).stage(&mut disk, &[], &mut scratch);
    assert_eq!(staged, Err(StageError::Alternate(CopyError::RootChecksum)));
    assert_eq!(disk.events, [Read(0), Read(4), Read(1), Read(8)]);
}

#[test]
fn short_or_failed_staging_preserves_previous_roots_and_stops_before_later_writes() {
    for (lba, part) in [(17, WriteKind::Data), (18, WriteKind::Inode)] {
        let (mut disk, current, previous) = disk();
        let before = disk.sectors;
        disk.short = Some(lba);
        let payload = [0xa2; WIDTH + 8];
        let staged = plan(&disk, current, previous, payload.len() as u64).stage(
            &mut disk,
            &payload,
            &mut [0; 2 * WIDTH],
        );
        assert_eq!(
            staged,
            Err(StageError::TransferLength {
                part,
                lba,
                expected: WIDTH,
                actual: 37
            })
        );
        assert_eq!(disk.events.last(), Some(&Write(lba)));
        assert_ne!(
            &disk.sectors[lba as usize][..37],
            &before[lba as usize][..37]
        );
        assert_eq!(&disk.sectors[..16], &before[..16]);
        assert_eq!(
            &disk.sectors[(lba + 1) as usize..],
            &before[(lba + 1) as usize..]
        );
    }

    let (mut disk, current, previous) = disk();
    let before = disk.sectors;
    disk.fail = Some(DATA_LBA);
    let staged = plan(&disk, current, previous, 1).stage(&mut disk, &[0x70], &mut [0; 2 * WIDTH]);
    assert_eq!(
        staged,
        Err(StageError::Device {
            part: WriteKind::Data,
            lba: DATA_LBA,
            error: "injected write error",
        })
    );
    assert_eq!(disk.events.last(), Some(&Write(DATA_LBA)));
    assert_eq!(disk.sectors, before);
}

#[test]
fn staged_inode_can_be_linked_by_index_before_existing_root_publisher_flushes() {
    let (mut disk, current, previous) = disk();
    let mut scratch = [0; 2 * WIDTH];
    let geometry = disk.geometry();
    directory::encode(
        id(1),
        &[directory::Entry {
            inode: id(9),
            kind: Kind::File,
            name: "report",
        }],
        &mut disk.sectors[2],
    )
    .unwrap();
    let before = disk.sectors;
    let staged = plan(&disk, current, previous, 4)
        .stage(&mut disk, b"data", &mut scratch)
        .unwrap();
    let place = staged.placement();
    let mut index = [0; WIDTH];
    inode_index::encode(
        geometry,
        place.index_lba,
        &[inode_index::Entry {
            inode: id(9),
            metadata_lba: place.inode_lba,
        }],
        &mut index,
    )
    .unwrap();
    assert_eq!(disk.write_block(place.index_lba, &index), Ok(WIDTH));
    let mut root = [0; WIDTH];
    volume::encode(
        geometry,
        place.root_lba,
        RootDirectory {
            inode: id(1),
            uid: 0,
            gid: 0,
            mode: 0o755,
        },
        &[Extent { start: 2, end: 3 }],
        &[Extent {
            start: place.index_lba,
            end: place.index_lba + 1,
        }],
        &mut root,
    )
    .unwrap();
    let published = commit::publish(&mut disk, place.root_lba, &root, &mut scratch).unwrap();
    assert_eq!(published.slot, staged.inactive_slot());
    assert_eq!(published.checkpoint.generation, id(13));
    assert_eq!(
        disk.events
            .iter()
            .copied()
            .filter(|event| !matches!(event, Read(_)))
            .collect::<Vec<_>>(),
        [
            Write(16),
            Write(17),
            Write(18),
            Write(19),
            Flush,
            Write(0),
            Flush
        ]
    );
    assert_eq!(&disk.sectors[1..16], &before[1..16]);

    let mut root = [0; WIDTH];
    let mut reader = Reader::open(&mut disk, current.volume, &mut root).unwrap();
    let mut output = [0; 4];
    let result = reader.read_file(
        volume_read::Request {
            credentials: crate::file::Credentials { uid: 1001, gid: 0 },
            name: "report",
            offset: 0,
        },
        &mut output,
        volume_read::Scratch {
            extents: &mut [Extent { start: 0, end: 0 }],
            sector: &mut [0; WIDTH],
            inode: &mut [0; WIDTH],
        },
        volume_read::Limits {
            directory_blocks: NonZeroU32::MIN,
            index_blocks: NonZeroU32::MIN,
            data_transfer: NonZeroU32::MIN,
        },
    );
    assert_eq!(result, Ok(4));
    assert_eq!(&output, b"data");
}

#[test]
fn fixed_range_extent_slices_merge_only_adjacent_file_order_runs() {
    let geometry = Geometry::new(512, 100).unwrap();
    let mut sector = [0; 512];
    inode::encode(
        geometry,
        6,
        Metadata {
            inode: NonZeroU64::MIN,
            len_bytes: 6 * 512,
            uid: 1001,
            gid: 2002,
            mode: 0o640,
        },
        &[
            Extent { start: 20, end: 22 },
            Extent { start: 22, end: 24 },
            Extent { start: 30, end: 32 },
        ],
        &mut sector,
    )
    .unwrap();
    let old = Inode::parse(geometry, 6, &sector).unwrap();
    assert!(
        replacement_extents(
            &old,
            FixedRange {
                first_block: 5,
                end_block: 6
            },
            Extent { start: 60, end: 61 }
        )
        .eq([
            Extent { start: 20, end: 24 },
            Extent { start: 30, end: 31 },
            Extent { start: 60, end: 61 },
        ])
    );
    assert!(
        replacement_extents(
            &old,
            FixedRange {
                first_block: 1,
                end_block: 5
            },
            Extent { start: 60, end: 64 }
        )
        .eq([
            Extent { start: 20, end: 21 },
            Extent { start: 60, end: 64 },
            Extent { start: 31, end: 32 },
        ])
    );
}
