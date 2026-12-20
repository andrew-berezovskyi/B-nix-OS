extern crate std;

use std::vec::Vec;

use super::*;
use crate::{
    Checkpoint,
    volume::RootDirectory,
    volume_read::{Limits, PathRequest, PathScratch, Reader},
};

const BYTES: usize = 512;
const VOLUME: [u8; 16] = [0x71; 16];
const OWNER: Credentials = Credentials {
    uid: 1001,
    gid: 2002,
};
const GROUP: Credentials = Credentials {
    uid: 1002,
    gid: 2002,
};
const EMPTY: Extent = Extent { start: 0, end: 0 };
const PINS: &[Extent] = &[Extent { start: 12, end: 13 }];

#[derive(Debug, Eq, PartialEq)]
enum Action {
    Write(u64),
    Flush,
}

struct Disk {
    sectors: [[u8; BYTES]; 40],
    reads: Vec<u64>,
    actions: Vec<Action>,
    short_read: Option<u64>,
    short_write: Option<u64>,
    fail_flush: bool,
}

impl BlockDevice for Disk {
    type Error = &'static str;
    fn geometry(&self) -> Geometry {
        Geometry::new(BYTES as u32, self.sectors.len() as u64).unwrap()
    }
    fn read_blocks(
        &mut self,
        range: core::ops::Range<u64>,
        output: &mut [u8],
    ) -> Result<usize, Self::Error> {
        assert_eq!(output.len(), (range.end - range.start) as usize * BYTES);
        for (lba, block) in range.zip(output.chunks_exact_mut(BYTES)) {
            self.reads.push(lba);
            block.copy_from_slice(&self.sectors[lba as usize]);
            if self.short_read == Some(lba) {
                return Ok(BYTES / 2);
            }
        }
        Ok(output.len())
    }
}

impl WritableBlockDevice for Disk {
    fn write_block(&mut self, lba: u64, bytes: &[u8]) -> Result<usize, Self::Error> {
        self.actions.push(Action::Write(lba));
        let count = if self.short_write == Some(lba) {
            BYTES / 2
        } else {
            BYTES
        };
        self.sectors[lba as usize][..count].copy_from_slice(&bytes[..count]);
        Ok(count)
    }
    fn flush(&mut self) -> Result<(), Self::Error> {
        self.actions.push(Action::Flush);
        if self.fail_flush {
            Err("flush failed")
        } else {
            Ok(())
        }
    }
}

fn id(value: u64) -> NonZeroU64 {
    NonZeroU64::new(value).unwrap()
}
fn byte(index: usize) -> u8 {
    (index as u8).wrapping_mul(19).wrapping_add(0x63)
}
fn old_bytes() -> Vec<u8> {
    (0..600).map(byte).collect()
}

fn disk(mode: u16) -> Disk {
    let mut disk = Disk {
        sectors: [[0; BYTES]; 40],
        reads: Vec::new(),
        actions: Vec::new(),
        short_read: None,
        short_write: None,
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
        &[directory::Entry {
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
        &[one_block(11), one_block(8)],
        &mut disk.sectors[6],
    )
    .unwrap();
    for lba in [7, 9, 10, 12] {
        disk.sectors[lba].fill(0x80 + lba as u8);
    }
    disk.sectors[11] = core::array::from_fn(byte);
    disk.sectors[8].fill(0xba);
    for (offset, value) in disk.sectors[8][..88].iter_mut().enumerate() {
        *value = byte(BYTES + offset);
    }
    for (slot, root_lba) in [(0, 2), (1, 3)] {
        volume::encode(
            geometry,
            root_lba,
            directory,
            &[one_block(4)],
            &[one_block(5)],
            &mut disk.sectors[root_lba as usize],
        )
        .unwrap();
        Checkpoint {
            volume: VOLUME,
            generation: id(7 + slot as u64),
            root_lba,
            root_checksum: root_checksum(&disk.sectors[root_lba as usize]),
        }
        .encode(geometry, &mut disk.sectors[slot])
        .unwrap();
    }
    disk
}

fn request(offset: u64, bytes: &[u8]) -> Request<'_> {
    Request {
        volume: VOLUME,
        generation: id(8),
        credentials: OWNER,
        name: "report",
        inode: id(9),
        offset,
        bytes,
    }
}

fn perform(
    disk: &mut Disk,
    request: Request<'_>,
    pinned: &[Extent],
    payload: &mut [u8],
    transfer: &mut [u8],
    stage: &mut [u8],
) -> Result<Outcome, Error<&'static str>> {
    write_at(
        disk,
        request,
        pinned,
        Scratch {
            nodes: &mut [Node::default(); 2],
            jobs: &mut [],
            current_claims: &mut [EMPTY; 12],
            previous_claims: &mut [EMPTY; 12],
            root: &mut [0; BYTES],
            leaf: &mut [0; BYTES],
            index: &mut [0; BYTES],
            inode: &mut [0; BYTES],
            new_index: &mut [0; BYTES],
            transfer,
            stage,
            payload,
        },
        4,
        NonZeroU32::MIN,
    )
}

fn execute(
    disk: &mut Disk,
    request: Request<'_>,
    pinned: &[Extent],
) -> Result<Outcome, Error<&'static str>> {
    perform(
        disk,
        request,
        pinned,
        &mut [0x7b; 2048],
        &mut [0x7b; BYTES],
        &mut [0x7b; 2 * BYTES],
    )
}

fn changed(before: &[[u8; BYTES]], after: &[[u8; BYTES]]) -> Vec<usize> {
    before
        .iter()
        .zip(after)
        .enumerate()
        .filter_map(|(lba, (old, new))| (old != new).then_some(lba))
        .collect()
}

fn selected(disk: &mut Disk) -> Checkpoint {
    recover(disk, &mut [0; BYTES]).unwrap().checkpoint
}

fn reopened(
    disk: &mut Disk,
    credentials: Credentials,
    output: &mut [u8],
) -> Result<usize, crate::volume_read::Error<&'static str>> {
    let mut root = [0; BYTES];
    let mut reader = Reader::open(disk, VOLUME, &mut root).unwrap();
    reader.read_path(
        PathRequest {
            credentials,
            path: "report",
            offset: 0,
        },
        output,
        PathScratch {
            extents: &mut [EMPTY; 1],
            index: &mut [None; 1],
            sector: &mut [0; BYTES],
            inode: &mut [0; BYTES],
        },
        Limits {
            directory_blocks: NonZeroU32::MIN,
            index_blocks: NonZeroU32::MIN,
            data_transfer: NonZeroU32::MIN,
        },
    )
}

#[test]
fn partial_overwrite_across_disjoint_fragments_preserves_every_other_byte() {
    let mut disk = disk(0o640);
    let before = disk.sectors;
    let mut scratch = [0x7b; 2048];
    let mut transfer = [0x7b; BYTES];
    let mut stage = [0x7b; 2 * BYTES];
    let result = perform(
        &mut disk,
        request(507, b"replacement!"),
        PINS,
        &mut scratch,
        &mut transfer,
        &mut stage,
    )
    .unwrap();
    let Outcome::Committed {
        commit,
        bytes,
        length,
    } = result
    else {
        panic!("write must publish");
    };
    assert_eq!(
        (
            bytes,
            length,
            commit.checkpoint.generation,
            commit.checkpoint.root_lba
        ),
        (12, 600, id(9), 17)
    );
    assert_eq!(
        disk.actions,
        [
            Action::Write(13),
            Action::Write(14),
            Action::Write(15),
            Action::Write(16),
            Action::Write(17),
            Action::Flush,
            Action::Write(0),
            Action::Flush
        ]
    );
    assert_eq!(changed(&before, &disk.sectors), [0, 13, 14, 15, 16, 17]);
    assert_eq!(scratch[..600], [0; 600]);
    assert_eq!(transfer, [0; BYTES]);
    assert_eq!(stage, [0; 2 * BYTES]);
    let mut expected = old_bytes();
    expected[507..519].copy_from_slice(b"replacement!");
    let mut output = [0x23; 620];
    assert_eq!(reopened(&mut disk, OWNER, &mut output), Ok(600));
    assert_eq!(&output[..600], &expected);
    assert_eq!(&output[600..], &[0x23; 20]);
    assert!(disk.sectors[14][88..].iter().all(|&value| value == 0));
    let inode = Inode::parse(disk.geometry(), 15, &disk.sectors[15]).unwrap();
    assert_eq!(
        inode.metadata(),
        inode::Metadata {
            inode: id(9),
            len_bytes: 600,
            uid: OWNER.uid,
            gid: OWNER.gid,
            mode: 0o640
        }
    );
    assert_eq!(
        inode.extents().collect::<Vec<_>>(),
        [Extent { start: 13, end: 15 }]
    );
    assert_eq!(selected(&mut disk), commit.checkpoint);
    assert_eq!(&before[2..13], &disk.sectors[2..13]);
}

#[test]
fn append_at_eof_then_extend_beyond_eof_zeroes_the_gap_and_preserves_old_snapshots() {
    let mut disk = disk(0o640);
    let mut expected = old_bytes();
    let original = disk.sectors;
    assert!(matches!(
        execute(&mut disk, request(600, b"append"), PINS),
        Ok(Outcome::Committed {
            bytes: 6,
            length: 606,
            ..
        })
    ));
    expected.extend_from_slice(b"append");
    let first = disk.sectors;
    assert!(matches!(
        execute(
            &mut disk,
            Request {
                generation: id(9),
                ..request(700, b"end")
            },
            PINS
        ),
        Ok(Outcome::Committed {
            bytes: 3,
            length: 703,
            ..
        })
    ));
    expected.resize(700, 0);
    expected.extend_from_slice(b"end");
    let mut output = [0; 703];
    assert_eq!(reopened(&mut disk, OWNER, &mut output), Ok(703));
    assert_eq!(&output[..], expected);
    assert_eq!(&first[2..18], &disk.sectors[2..18]);
    assert_eq!(&original[2..13], &disk.sectors[2..13]);
}

#[test]
fn empty_write_and_write_only_caller_use_exact_permission_precedence() {
    let mut disk = disk(0o020);
    let before = disk.sectors;
    assert_eq!(
        execute(&mut disk, request(0, b"no"), PINS),
        Err(Error::Denied)
    );
    assert!(!disk.reads.contains(&8) && !disk.reads.contains(&11));
    assert!(disk.actions.is_empty());
    assert_eq!(disk.sectors, before);
    assert_eq!(
        execute(
            &mut disk,
            Request {
                credentials: GROUP,
                ..request(u64::MAX, b"")
            },
            PINS
        ),
        Ok(Outcome::Unchanged { length: 600 })
    );
    assert!(disk.actions.is_empty());
    assert!(!disk.reads.contains(&8) && !disk.reads.contains(&11));
    assert!(matches!(
        execute(
            &mut disk,
            Request {
                credentials: GROUP,
                ..request(1, b"x")
            },
            PINS
        ),
        Ok(Outcome::Committed {
            bytes: 1,
            length: 600,
            ..
        })
    ));
    // The kernel preserved old bytes for the admitted write, but the same
    // credentials still cannot read this write-only file through the public API.
    let mut output = [0x23; 600];
    assert_eq!(
        reopened(&mut disk, GROUP, &mut output),
        Err(crate::volume_read::Error::File(file::Error::Denied))
    );
    assert_eq!(output, [0x23; 600]);
    let inode = Inode::parse(disk.geometry(), 15, &disk.sectors[15]).unwrap();
    assert_eq!(
        (
            inode.metadata().uid,
            inode.metadata().gid,
            inode.metadata().mode
        ),
        (OWNER.uid, OWNER.gid, 0o020)
    );
    let mut expected = old_bytes();
    expected[1] = b'x';
    assert_eq!(&disk.sectors[13][..], &expected[..BYTES]);
    assert_eq!(&disk.sectors[14][..88], &expected[BYTES..]);
}

#[test]
fn stale_full_oversized_overflow_invalid_and_mixed_version_issue_no_writes() {
    let mut disk = disk(0o640);
    let before = disk.sectors;
    assert_eq!(
        execute(&mut disk, request(u64::MAX, b"x"), PINS),
        Err(Error::OffsetOverflow)
    );
    assert_eq!(
        execute(
            &mut disk,
            Request {
                name: "../report",
                ..request(0, b"x")
            },
            PINS
        ),
        Err(Error::BadName)
    );
    assert!(disk.reads.is_empty());
    assert_eq!(
        execute(
            &mut disk,
            Request {
                generation: id(7),
                ..request(0, b"x")
            },
            PINS
        ),
        Err(Error::Stale)
    );
    assert_eq!(
        execute(
            &mut disk,
            Request {
                inode: id(8),
                ..request(0, b"x")
            },
            PINS
        ),
        Err(Error::Stale)
    );
    assert_eq!(
        execute(&mut disk, request(128 * BYTES as u64, b"x"), PINS),
        Err(Error::TooLarge)
    );
    assert_eq!(
        execute(
            &mut disk,
            request(0, b"x"),
            &[Extent { start: 16, end: 40 }]
        ),
        Err(Error::Full)
    );
    assert_eq!(
        perform(
            &mut disk,
            request(0, b"x"),
            PINS,
            &mut [0; 599],
            &mut [0; BYTES],
            &mut [0; 2 * BYTES]
        ),
        Err(Error::Scratch)
    );
    assert!(disk.actions.is_empty());
    assert_eq!(disk.sectors, before);
    let old = disk.sectors[2];
    crate::tests::encode_legacy_checksum(&mut disk.sectors[0], &old);
    let before = disk.sectors;
    assert_eq!(
        execute(&mut disk, request(0, b"x"), PINS),
        Err(Error::AlternateUnverified)
    );
    assert!(disk.actions.is_empty());
    assert_eq!(disk.sectors, before);
}

#[test]
fn short_old_read_and_uncertain_data_index_or_flush_never_acknowledge_publication() {
    let mut disk = disk(0o640);
    let before = disk.sectors;
    disk.short_read = Some(11);
    let mut payload = [0x7b; 2048];
    let mut transfer = [0x7b; BYTES];
    let mut stage = [0x7b; 2 * BYTES];
    assert_eq!(
        perform(
            &mut disk,
            request(0, b"x"),
            PINS,
            &mut payload,
            &mut transfer,
            &mut stage
        ),
        Err(Error::OldPayload(file::Error::TransferLength {
            expected: BYTES,
            actual: BYTES / 2
        }))
    );
    assert_eq!(payload[..600], [0; 600]);
    assert_eq!(transfer, [0; BYTES]);
    assert_eq!(stage, [0; 2 * BYTES]);
    assert!(disk.actions.is_empty());
    assert_eq!(disk.sectors, before);
    disk.short_read = None;
    disk.short_write = Some(14);
    assert_eq!(
        execute(&mut disk, request(0, b"x"), PINS),
        Err(Error::Stage(replacement::StageError::TransferLength {
            part: replacement::WriteKind::Data,
            lba: 14,
            expected: BYTES,
            actual: BYTES / 2
        }))
    );
    assert_eq!(disk.actions, [Action::Write(13), Action::Write(14)]);
    assert_eq!(selected(&mut disk).generation, id(8));
    assert_eq!(&before[..13], &disk.sectors[..13]);
    disk.actions.clear();
    disk.short_write = Some(16);
    assert_eq!(
        execute(&mut disk, request(0, b"x"), PINS),
        Err(Error::UncertainIndexTransfer {
            lba: 16,
            actual: BYTES / 2
        })
    );
    assert_eq!(
        disk.actions,
        [
            Action::Write(13),
            Action::Write(14),
            Action::Write(15),
            Action::Write(16)
        ]
    );
    assert_eq!(selected(&mut disk).generation, id(8));
    assert_eq!(&before[..13], &disk.sectors[..13]);
    disk.actions.clear();
    disk.short_write = None;
    disk.fail_flush = true;
    assert_eq!(
        execute(&mut disk, request(0, b"x"), PINS),
        Err(Error::Publish(commit::Error::Device {
            phase: commit::Phase::RootFlush,
            error: "flush failed"
        }))
    );
    assert_eq!(
        disk.actions,
        [
            Action::Write(13),
            Action::Write(14),
            Action::Write(15),
            Action::Write(16),
            Action::Write(17),
            Action::Flush
        ]
    );
    assert_eq!(selected(&mut disk).generation, id(8));
    assert_eq!(&before[..13], &disk.sectors[..13]);
}

#[test]
fn empty_file_extension_and_identical_nonempty_write_follow_publication_policy() {
    let mut empty = disk(0o640);
    let geometry = empty.geometry();
    inode::encode(
        geometry,
        6,
        inode::Metadata {
            inode: id(9),
            len_bytes: 0,
            uid: OWNER.uid,
            gid: OWNER.gid,
            mode: 0o640,
        },
        &[],
        &mut empty.sectors[6],
    )
    .unwrap();
    // A zero-byte write has no allocation or data-buffer requirement.
    assert_eq!(
        perform(
            &mut empty,
            request(u64::MAX, b""),
            PINS,
            &mut [],
            &mut [],
            &mut []
        ),
        Ok(Outcome::Unchanged { length: 0 })
    );
    assert!(empty.actions.is_empty());
    assert!(matches!(
        execute(&mut empty, request(4, b"xy"), PINS),
        Ok(Outcome::Committed {
            bytes: 2,
            length: 6,
            ..
        })
    ));
    let mut output = [0x23; 10];
    assert_eq!(reopened(&mut empty, OWNER, &mut output), Ok(6));
    assert_eq!(output, [0, 0, 0, 0, b'x', b'y', 0x23, 0x23, 0x23, 0x23]);
    let mut same = disk(0o200);
    let input = [byte(8), byte(9)];
    assert!(matches!(
        execute(&mut same, request(8, &input), PINS),
        Ok(Outcome::Committed {
            bytes: 2,
            length: 600,
            ..
        })
    ));
    assert_eq!(selected(&mut same).generation, id(9));
}
