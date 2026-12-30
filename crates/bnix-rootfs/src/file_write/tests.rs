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
    replace_peer: bool,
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
        if self.replace_peer && lba == 16 {
            Checkpoint {
                volume: VOLUME,
                generation: id(6),
                root_lba: 2,
                root_checksum: root_checksum(&self.sectors[2]),
            }
            .encode(self.geometry(), &mut self.sectors[0])
            .unwrap();
        }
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
        replace_peer: false,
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
fn changed_peer_after_index_write_prevents_publication() {
    let mut disk = disk(0o640);
    disk.replace_peer = true;
    let result = execute(&mut disk, request(507, b"replacement!"), PINS);
    assert_eq!(result, Err(Error::Publish(commit::Error::SnapshotChanged)));
    assert_eq!(disk.actions, [13, 14, 15, 16].map(Action::Write));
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

fn stream_request(offset: u64, length: u64) -> StreamRequest<'static> {
    StreamRequest {
        volume: VOLUME,
        generation: id(8),
        credentials: OWNER,
        name: "report",
        inode: id(9),
        offset,
        length,
    }
}

fn stream<D: WritableBlockDevice, S: Source>(
    disk: &mut D,
    request: StreamRequest<'_>,
    source: &mut S,
    pins: &[Extent],
    transfer: &mut [u8],
    stage: &mut [u8],
) -> Result<Outcome, StreamError<D::Error, S::Error>> {
    write_at_streaming(
        disk,
        request,
        source,
        pins,
        StreamScratch {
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
        },
        4,
        NonZeroU32::MIN,
    )
}

fn stream_range<D: WritableBlockDevice, S: Source>(
    disk: &mut D,
    request: StreamRequest<'_>,
    source: &mut S,
    pins: &[Extent],
    transfer: &mut [u8],
    stage: &mut [u8],
) -> Result<Outcome, StreamError<D::Error, S::Error>> {
    write_at_streaming_range(
        disk,
        request,
        source,
        pins,
        StreamScratch {
            nodes: &mut [Node::default(); 2],
            jobs: &mut [],
            current_claims: &mut [EMPTY; 64],
            previous_claims: &mut [EMPTY; 64],
            root: &mut [0; BYTES],
            leaf: &mut [0; BYTES],
            index: &mut [0; BYTES],
            inode: &mut [0; BYTES],
            new_index: &mut [0; BYTES],
            transfer,
            stage,
        },
        4,
        NonZeroU32::MIN,
    )
}

#[derive(Default)]
struct PatternSource {
    calls: Vec<(u64, usize)>,
    fail: Option<u64>,
    short: Option<u64>,
}

fn source_byte(index: u64) -> u8 {
    (index as u8).wrapping_mul(37).wrapping_add(0x91)
}

impl Source for PatternSource {
    type Error = &'static str;
    fn read_at(&mut self, offset: u64, output: &mut [u8]) -> Result<usize, Self::Error> {
        assert!(output.len() <= BYTES && output.iter().all(|&b| b == 0));
        self.calls.push((offset, output.len()));
        for (index, byte) in output.iter_mut().enumerate() {
            *byte = source_byte(offset + index as u64);
        }
        if self.fail == Some(offset) {
            return Err("source failed");
        }
        if self.short == Some(offset) {
            return Ok(output.len() - 1);
        }
        Ok(output.len())
    }
}

#[test]
fn streaming_fragmented_range_preserves_old_bytes_and_hides_them_from_source() {
    let mut disk = disk(0o640);
    let before = disk.sectors;
    let mut source = PatternSource::default();
    let mut transfer = [0x7b; BYTES];
    let mut stage = [0x7b; 2 * BYTES];
    let outcome = stream(
        &mut disk,
        stream_request(507, 12),
        &mut source,
        PINS,
        &mut transfer,
        &mut stage,
    )
    .unwrap();
    assert!(matches!(
        outcome,
        Outcome::Committed {
            bytes: 12,
            length: 600,
            ..
        }
    ));
    assert_eq!(source.calls, [(0, 5), (5, 7)]);
    assert_eq!(changed(&before, &disk.sectors), [0, 13, 14, 15, 16, 17]);
    assert_eq!(&before[2..13], &disk.sectors[2..13]);
    let mut output = [0x23; 620];
    let mut expected = old_bytes();
    for (i, byte) in expected[507..519].iter_mut().enumerate() {
        *byte = source_byte(i as u64);
    }
    assert_eq!(reopened(&mut disk, OWNER, &mut output), Ok(600));
    assert_eq!(&output[..600], &expected);
    assert_eq!(&output[600..], &[0x23; 20]);
    assert_eq!(transfer, [0; BYTES]);
    assert_eq!(stage, [0; 2 * BYTES]);
}

#[test]
fn streaming_preflight_and_write_only_gap_do_not_expose_old_data() {
    let mut disk = disk(0o200);
    let before = disk.sectors;
    let mut source = PatternSource::default();
    let mut transfer = [0x7b; BYTES];
    let mut stage = [0x7b; 2 * BYTES];
    let mut denied = stream_request(0, 1);
    denied.credentials = GROUP;
    assert_eq!(
        stream(
            &mut disk,
            denied,
            &mut source,
            PINS,
            &mut transfer,
            &mut stage
        ),
        Err(StreamError::File(Error::Denied))
    );
    assert_eq!(
        stream(
            &mut disk,
            stream_request(u64::MAX, 0),
            &mut source,
            PINS,
            &mut transfer,
            &mut stage
        ),
        Ok(Outcome::Unchanged { length: 600 })
    );
    assert_eq!(
        stream(
            &mut disk,
            stream_request(0, 1),
            &mut source,
            &[Extent { start: 13, end: 40 }],
            &mut transfer,
            &mut stage
        ),
        Err(StreamError::File(Error::Full))
    );
    assert_eq!(
        stream(
            &mut disk,
            stream_request(32 * 1024 * 1024, 1),
            &mut source,
            PINS,
            &mut transfer,
            &mut stage
        ),
        Err(StreamError::File(Error::TooLarge))
    );
    assert!(source.calls.is_empty() && disk.actions.is_empty());
    assert_eq!(disk.sectors, before);

    assert!(matches!(
        stream(
            &mut disk,
            stream_request(1025, 4),
            &mut source,
            PINS,
            &mut transfer,
            &mut stage
        ),
        Ok(Outcome::Committed {
            bytes: 4,
            length: 1029,
            ..
        })
    ));
    assert_eq!(source.calls, [(0, 4)]);
    assert_eq!(&disk.sectors[13][..], &before[11][..]);
    assert_eq!(&disk.sectors[14][..88], &before[8][..88]);
    assert!(disk.sectors[14][88..].iter().all(|&x| x == 0));
    assert_eq!(
        &disk.sectors[15][..6],
        &[
            0,
            source_byte(0),
            source_byte(1),
            source_byte(2),
            source_byte(3),
            0
        ]
    );
    assert_eq!(transfer, [0; BYTES]);
    assert_eq!(stage, [0; 2 * BYTES]);
}

#[test]
fn streaming_source_fault_and_short_transfer_preserve_progress_and_clear_scratch() {
    for short in [false, true] {
        let mut disk = disk(0o640);
        let before = disk.sectors;
        let mut source = PatternSource {
            fail: (!short).then_some(512),
            short: short.then_some(512),
            ..PatternSource::default()
        };
        let mut transfer = [0x7b; BYTES];
        let mut stage = [0x7b; 2 * BYTES];
        let error = stream(
            &mut disk,
            stream_request(0, 600),
            &mut source,
            PINS,
            &mut transfer,
            &mut stage,
        )
        .unwrap_err();
        if short {
            assert_eq!(
                error,
                StreamError::ShortSource {
                    offset: 512,
                    completed_data_blocks: 1,
                    expected: 88,
                    actual: 87
                }
            );
        } else {
            assert_eq!(
                error,
                StreamError::Source {
                    offset: 512,
                    completed_data_blocks: 1,
                    error: "source failed"
                }
            );
        }
        assert_eq!(disk.actions, [Action::Write(13)]);
        assert_eq!(selected(&mut disk).generation, id(8));
        assert_eq!(&before[..13], &disk.sectors[..13]);
        assert_eq!(transfer, [0; BYTES]);
        assert_eq!(stage, [0; 2 * BYTES]);
    }

    let mut disk = disk(0o640);
    let before = disk.sectors;
    disk.short_write = Some(14);
    let mut source = PatternSource::default();
    let mut transfer = [0x7b; BYTES];
    let mut stage = [0x7b; 2 * BYTES];
    assert_eq!(
        stream(
            &mut disk,
            stream_request(0, 600),
            &mut source,
            PINS,
            &mut transfer,
            &mut stage
        ),
        Err(StreamError::Stage {
            error: replacement::StageError::TransferLength {
                part: replacement::WriteKind::Data,
                lba: 14,
                expected: BYTES,
                actual: BYTES / 2,
            },
            completed_data_blocks: 1
        })
    );
    assert_eq!(disk.actions, [Action::Write(13), Action::Write(14)]);
    assert_eq!(selected(&mut disk).generation, id(8));
    assert_eq!(&before[..13], &disk.sectors[..13]);
    assert_eq!(transfer, [0; BYTES]);
    assert_eq!(stage, [0; 2 * BYTES]);
}

struct LargeDisk {
    sectors: Vec<[u8; BYTES]>,
    actions: Vec<Action>,
}

impl BlockDevice for LargeDisk {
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
            block.copy_from_slice(&self.sectors[lba as usize]);
        }
        Ok(output.len())
    }
}
impl WritableBlockDevice for LargeDisk {
    fn write_block(&mut self, lba: u64, input: &[u8]) -> Result<usize, Self::Error> {
        self.actions.push(Action::Write(lba));
        self.sectors[lba as usize].copy_from_slice(input);
        Ok(input.len())
    }
    fn flush(&mut self) -> Result<(), Self::Error> {
        self.actions.push(Action::Flush);
        Ok(())
    }
}

fn large_fragmented_fixture(
    blocks: usize,
    extents: &[Extent],
    length: u64,
    guards: &[Extent],
) -> LargeDisk {
    let mut large = LargeDisk {
        sectors: std::vec![[0; BYTES]; blocks],
        actions: Vec::new(),
    };
    let geometry = large.geometry();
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
        &mut large.sectors[4],
    )
    .unwrap();
    inode_index::encode(
        geometry,
        5,
        &[inode_index::Entry {
            inode: id(9),
            metadata_lba: 6,
        }],
        &mut large.sectors[5],
    )
    .unwrap();
    inode::encode(
        geometry,
        6,
        inode::Metadata {
            inode: id(9),
            len_bytes: length,
            uid: OWNER.uid,
            gid: OWNER.gid,
            mode: 0o640,
        },
        extents,
        &mut large.sectors[6],
    )
    .unwrap();
    let mut offset = 0;
    for extent in extents {
        for lba in extent.start..extent.end {
            large.sectors[lba as usize] = core::array::from_fn(|i| byte(offset + i));
            offset += BYTES;
        }
    }
    for guard in guards {
        large.sectors[guard.start as usize].fill(0x5a);
    }
    for (slot, root_lba) in [(0, 2), (1, 3)] {
        volume::encode(
            geometry,
            root_lba,
            directory,
            &[one_block(4)],
            &[one_block(5)],
            &mut large.sectors[root_lba as usize],
        )
        .unwrap();
        Checkpoint {
            volume: VOLUME,
            generation: id(7 + slot as u64),
            root_lba,
            root_checksum: root_checksum(&large.sectors[root_lba as usize]),
        }
        .encode(geometry, &mut large.sectors[slot])
        .unwrap();
    }
    large
}

#[test]
fn streaming_full_32_mib_file_from_bounded_source_preserves_old_fragmented_snapshot() {
    const DATA_BLOCKS: u64 = 65536;
    const LENGTH: u64 = DATA_BLOCKS * BYTES as u64;
    const OLD: [Extent; 2] = [
        Extent {
            start: 34000,
            end: 66768,
        },
        Extent {
            start: 64,
            end: 32832,
        },
    ];
    const NEW: u64 = 66769;
    const GUARDS: [Extent; 4] = [
        Extent { start: 63, end: 64 },
        Extent {
            start: 32832,
            end: 32833,
        },
        Extent {
            start: 33999,
            end: 34000,
        },
        Extent {
            start: 66768,
            end: 66769,
        },
    ];
    let mut large = large_fragmented_fixture(140000, &OLD, LENGTH, &GUARDS);
    let geometry = large.geometry();
    let old_meta = [
        large.sectors[2],
        large.sectors[3],
        large.sectors[4],
        large.sectors[5],
        large.sectors[6],
    ];
    let mut source = PatternSource::default();
    let mut transfer = [0x7b; BYTES];
    let mut stage = [0x7b; 2 * BYTES];
    let outcome = stream(
        &mut large,
        stream_request(0, LENGTH),
        &mut source,
        &GUARDS,
        &mut transfer,
        &mut stage,
    )
    .unwrap();
    assert!(
        matches!(outcome, Outcome::Committed { bytes, length, .. } if bytes as u64 == LENGTH && length == LENGTH)
    );
    assert_eq!(source.calls.len(), DATA_BLOCKS as usize);
    assert!(
        source
            .calls
            .iter()
            .enumerate()
            .all(|(i, &(offset, len))| offset == i as u64 * BYTES as u64 && len == BYTES)
    );
    assert_eq!(large.actions.len(), DATA_BLOCKS as usize + 6);
    assert!(
        large.actions[..(DATA_BLOCKS + 3) as usize]
            .iter()
            .enumerate()
            .all(|(i, action)| *action == Action::Write(NEW + i as u64))
    );
    assert_eq!(
        &large.actions[(DATA_BLOCKS + 3) as usize..],
        &[Action::Flush, Action::Write(0), Action::Flush]
    );
    assert_eq!(&large.sectors[2..7], &old_meta);
    let mut offset = 0;
    for extent in OLD {
        for lba in extent.start..extent.end {
            assert!(
                large.sectors[lba as usize]
                    .iter()
                    .enumerate()
                    .all(|(i, &value)| value == byte(offset + i))
            );
            offset += BYTES;
        }
    }
    for guard in GUARDS {
        assert_eq!(large.sectors[guard.start as usize], [0x5a; BYTES]);
    }
    let state = recover(&mut large, &mut [0; BYTES]).unwrap();
    assert_eq!(
        (
            state.slot,
            state.checkpoint.generation,
            state.checkpoint.root_lba
        ),
        (0, id(9), NEW + DATA_BLOCKS + 2)
    );
    assert_eq!(state.other.unwrap().generation, id(8));
    let sector = large.sectors[(NEW + DATA_BLOCKS) as usize];
    let inode = Inode::parse(geometry, NEW + DATA_BLOCKS, &sector).unwrap();
    assert_eq!(inode.metadata().len_bytes, LENGTH);
    assert_eq!(
        inode.extents().collect::<Vec<_>>(),
        [Extent {
            start: NEW,
            end: NEW + DATA_BLOCKS
        }]
    );
    let mut block = [0; BYTES];
    for offset in (0..LENGTH).step_by(BYTES) {
        assert_eq!(
            file::read_at(
                &mut large,
                &inode,
                OWNER,
                offset,
                &mut block,
                &mut transfer,
                NonZeroU32::MIN
            ),
            Ok(BYTES)
        );
        assert!(
            block
                .iter()
                .enumerate()
                .all(|(i, &value)| value == source_byte(offset + i as u64))
        );
    }
    assert_eq!(stage, [0; 2 * BYTES]);
}

#[test]
fn streaming_old_read_and_publication_errors_keep_exact_progress() {
    let mut disk = disk(0o640);
    let before = disk.sectors;
    disk.short_read = Some(8);
    let mut source = PatternSource::default();
    let mut transfer = [0x7b; BYTES];
    let mut stage = [0x7b; 2 * BYTES];
    assert_eq!(
        stream(
            &mut disk,
            stream_request(0, 1),
            &mut source,
            PINS,
            &mut transfer,
            &mut stage
        ),
        Err(StreamError::OldRead {
            logical_offset: 512,
            completed_data_blocks: 1,
            error: file::Error::TransferLength {
                expected: BYTES,
                actual: BYTES / 2
            },
        })
    );
    assert_eq!(disk.actions, [Action::Write(13)]);
    assert_eq!(selected(&mut disk).generation, id(8));
    assert_eq!(&before[..13], &disk.sectors[..13]);
    assert_eq!(transfer, [0; BYTES]);
    assert_eq!(stage, [0; 2 * BYTES]);

    disk.short_read = None;
    disk.actions.clear();
    disk.fail_flush = true;
    let mut source = PatternSource::default();
    assert_eq!(
        stream(
            &mut disk,
            stream_request(0, 600),
            &mut source,
            PINS,
            &mut transfer,
            &mut stage
        ),
        Err(StreamError::AfterStage {
            completed_data_blocks: 2,
            error: Error::Publish(commit::Error::Device {
                phase: commit::Phase::RootFlush,
                error: "flush failed",
            }),
        })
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
        ]
    );
    assert_eq!(selected(&mut disk).generation, id(8));
    assert_eq!(&before[..13], &disk.sectors[..13]);
    assert_eq!(transfer, [0; BYTES]);
    assert_eq!(stage, [0; 2 * BYTES]);
}

#[test]
fn buffered_write_replaces_one_page_of_shallow_multipage_index() {
    let mut disk = disk(0o640);
    let geometry = disk.geometry();
    let directory = Root::parse(geometry, 3, &disk.sectors[3])
        .unwrap()
        .directory;
    directory::encode(
        directory.inode,
        &[
            directory::Entry {
                inode: id(9),
                kind: Kind::File,
                name: "report",
            },
            directory::Entry {
                inode: id(10),
                kind: Kind::File,
                name: "spare",
            },
        ],
        &mut disk.sectors[4],
    )
    .unwrap();
    for (lba, entry) in [
        (
            13,
            inode_index::Entry {
                inode: id(9),
                metadata_lba: 6,
            },
        ),
        (
            14,
            inode_index::Entry {
                inode: id(10),
                metadata_lba: 15,
            },
        ),
    ] {
        inode_index::encode(geometry, lba as u64, &[entry], &mut disk.sectors[lba]).unwrap();
    }
    inode::encode(
        geometry,
        15,
        inode::Metadata {
            inode: id(10),
            len_bytes: 0,
            uid: OWNER.uid,
            gid: OWNER.gid,
            mode: 0o640,
        },
        &[],
        &mut disk.sectors[15],
    )
    .unwrap();
    for (slot, root_lba) in [(0, 2), (1, 3)] {
        volume::encode(
            geometry,
            root_lba,
            directory,
            &[one_block(4)],
            &[Extent { start: 13, end: 15 }],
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
    let original = disk.sectors;
    assert_eq!(
        execute(&mut disk, request(510, &[]), &[]),
        Ok(Outcome::Unchanged { length: 600 })
    );
    assert!(disk.actions.is_empty());
    assert!(matches!(
        execute(&mut disk, request(510, b"range"), &[]),
        Ok(Outcome::Committed {
            bytes: 5,
            length: 600,
            ..
        })
    ));
    let recovered = recover(&mut disk, &mut [0; BYTES]).unwrap();
    assert_eq!(recovered.checkpoint.generation, id(9));
    assert_eq!(recovered.other.unwrap().generation, id(8));
    let root_sector = disk.sectors[recovered.checkpoint.root_lba as usize];
    let root = Root::parse(geometry, recovered.checkpoint.root_lba, &root_sector).unwrap();
    assert!(root.directory_extents().eq([one_block(4)]));
    let mut pages = root
        .index_extents()
        .flat_map(|extent| extent.start..extent.end);
    let page = pages.next().unwrap();
    assert_ne!(page, 13);
    assert_eq!(pages.next(), Some(14));
    assert_eq!(pages.next(), None);
    let index = Index::parse(geometry, page, &disk.sectors[page as usize]).unwrap();
    let location = index.lookup(id(9)).unwrap();
    assert_ne!(location, 6);
    let inode_sector = disk.sectors[location as usize];
    let inode = Inode::parse(geometry, location, &inode_sector).unwrap();
    let mut payload = [0; 600];
    assert_eq!(
        file::read_at(
            &mut disk,
            &inode,
            OWNER,
            0,
            &mut payload,
            &mut [0; BYTES],
            NonZeroU32::MIN
        ),
        Ok(600)
    );
    let mut expected = old_bytes();
    expected[510..515].copy_from_slice(b"range");
    assert_eq!(&payload[..], &expected);
    for lba in [1, 2, 3, 4, 6, 8, 11, 13, 14, 15] {
        assert_eq!(disk.sectors[lba], original[lba]);
    }
}

#[test]
fn fixed_range_32_mib_cow_keeps_old_fragments_and_publishes_only_touched_sectors() {
    const LENGTH: u64 = 32 * 1024 * 1024;
    const OFFSET: u64 = LENGTH / 2 - 2;
    const OLD: [Extent; 2] = [
        Extent {
            start: 34000,
            end: 66768,
        },
        Extent {
            start: 64,
            end: 32832,
        },
    ];
    const GUARDS: [Extent; 4] = [
        Extent { start: 63, end: 64 },
        Extent {
            start: 32832,
            end: 32833,
        },
        Extent {
            start: 33999,
            end: 34000,
        },
        Extent {
            start: 66768,
            end: 66769,
        },
    ];
    let mut disk = large_fragmented_fixture(140000, &OLD, LENGTH, &GUARDS);
    let geometry = disk.geometry();
    let original_metadata = disk.sectors[2..7].to_vec();
    let mut transfer = [0x7b; BYTES];
    let mut stage = [0x7b; 2 * BYTES];
    let mut source = PatternSource::default();
    assert_eq!(
        stream_range(
            &mut disk,
            stream_request(0, (MAX_TEST_RANGE_BLOCKS as u64 + 1) * BYTES as u64),
            &mut source,
            &GUARDS,
            &mut transfer,
            &mut stage
        ),
        Err(StreamError::File(Error::TooLarge))
    );
    assert!(source.calls.is_empty() && disk.actions.is_empty());
    assert!(matches!(
        stream_range(
            &mut disk,
            stream_request(OFFSET, 6),
            &mut source,
            &GUARDS,
            &mut transfer,
            &mut stage
        ),
        Ok(Outcome::Committed {
            bytes: 6,
            length: LENGTH,
            ..
        })
    ));
    assert_eq!(source.calls, [(0, 2), (2, 4)]);
    assert_eq!(
        disk.actions,
        [
            Action::Write(7),
            Action::Write(8),
            Action::Write(9),
            Action::Write(10),
            Action::Write(11),
            Action::Flush,
            Action::Write(0),
            Action::Flush,
        ]
    );
    assert_eq!(&disk.sectors[2..7], &original_metadata);
    let state = recover(&mut disk, &mut [0; BYTES]).unwrap();
    assert_eq!(
        (
            state.slot,
            state.checkpoint.generation,
            state.checkpoint.root_lba
        ),
        (0, id(9), 11)
    );
    assert_eq!(state.other.as_ref().unwrap().generation, id(8));
    let first_inode_sector = disk.sectors[9];
    let first_inode = Inode::parse(geometry, 9, &first_inode_sector).unwrap();
    assert_eq!(
        first_inode.extents().collect::<Vec<_>>(),
        [
            Extent {
                start: 34000,
                end: 66767
            },
            Extent { start: 7, end: 9 },
            Extent {
                start: 65,
                end: 32832
            },
        ]
    );
    let first_publication = disk.sectors[7..12].to_vec();
    let first_checkpoint = disk.sectors[0];

    // A second partial operation still protects every extent reachable from
    // the current and prior snapshots, including the first replacement run.
    source.calls.clear();
    disk.actions.clear();
    let second = StreamRequest {
        generation: id(9),
        ..stream_request(OFFSET + 1, 4)
    };
    assert!(matches!(
        stream_range(
            &mut disk,
            second,
            &mut source,
            &GUARDS,
            &mut transfer,
            &mut stage
        ),
        Ok(Outcome::Committed {
            bytes: 4,
            length: LENGTH,
            ..
        })
    ));
    assert_eq!(source.calls, [(0, 1), (1, 3)]);
    assert_eq!(
        disk.actions,
        [
            Action::Write(12),
            Action::Write(13),
            Action::Write(14),
            Action::Write(15),
            Action::Write(16),
            Action::Flush,
            Action::Write(1),
            Action::Flush,
        ]
    );
    assert_eq!(disk.sectors[0], first_checkpoint);
    assert_eq!(&disk.sectors[2..7], &original_metadata);
    assert_eq!(&disk.sectors[7..12], &first_publication);
    let state = recover(&mut disk, &mut [0; BYTES]).unwrap();
    assert_eq!(
        (
            state.slot,
            state.checkpoint.generation,
            state.checkpoint.root_lba
        ),
        (1, id(10), 16)
    );
    let peer = state.other.unwrap();
    assert_eq!((peer.generation, peer.root_lba), (id(9), 11));
    for (current, alternate) in [(state.checkpoint, peer), (peer, state.checkpoint)] {
        let summary = inventory::scan(
            &mut disk,
            current,
            Some(alternate),
            inventory::Scratch {
                nodes: &mut [Node::default(); 2],
                jobs: &mut [],
                claims: &mut [EMPTY; 64],
                root: &mut [0; BYTES],
                leaf: &mut [0; BYTES],
                inode: &mut [0; BYTES],
            },
            4,
        )
        .unwrap();
        assert_eq!(summary.file_bytes, LENGTH);
    }
    let inode_sector = disk.sectors[14];
    let current = Inode::parse(geometry, 14, &inode_sector).unwrap();
    assert_eq!(
        current.extents().collect::<Vec<_>>(),
        [
            Extent {
                start: 34000,
                end: 66767
            },
            Extent { start: 12, end: 14 },
            Extent {
                start: 65,
                end: 32832
            },
        ]
    );
    let mut logical = 0;
    for extent in OLD {
        for lba in extent.start..extent.end {
            assert!(
                disk.sectors[lba as usize]
                    .iter()
                    .enumerate()
                    .all(|(i, &value)| value == byte(logical + i))
            );
            logical += BYTES;
        }
    }
    for guard in GUARDS {
        assert_eq!(disk.sectors[guard.start as usize], [0x5a; BYTES]);
    }
    // Reopened selected file and first published predecessor each retain
    // all 32 MiB of expected logical bytes, including the unmodified slices.
    let mut output = [0; BYTES];
    for block in (0..LENGTH).step_by(BYTES) {
        for (inode, latest) in [(&current, true), (&first_inode, false)] {
            assert_eq!(
                file::read_at(
                    &mut disk,
                    inode,
                    OWNER,
                    block,
                    &mut output,
                    &mut transfer,
                    NonZeroU32::MIN
                ),
                Ok(BYTES)
            );
            assert!(output.iter().enumerate().all(|(i, &actual)| {
                let position = block + i as u64;
                let expected = if latest && (OFFSET + 1..OFFSET + 5).contains(&position) {
                    source_byte(position - OFFSET - 1)
                } else if (OFFSET..OFFSET + 6).contains(&position) {
                    source_byte(position - OFFSET)
                } else {
                    byte(position as usize)
                };
                actual == expected
            }));
        }
    }
    assert_eq!(stage, [0; 2 * BYTES]);
}

const MAX_TEST_RANGE_BLOCKS: usize = 128;

#[test]
fn fixed_range_rejects_bounds_full_and_extent_capacity_before_source_or_write() {
    let mut disk = disk(0o640);
    let original = disk.sectors;
    let mut source = PatternSource::default();
    let mut transfer = [0; BYTES];
    let mut stage = [0; 2 * BYTES];
    assert_eq!(
        stream_range(
            &mut disk,
            stream_request(599, 2),
            &mut source,
            PINS,
            &mut transfer,
            &mut stage
        ),
        Err(StreamError::File(Error::RangeOutsideFile))
    );
    assert_eq!(
        stream_range(
            &mut disk,
            stream_request(u64::MAX, 0),
            &mut source,
            PINS,
            &mut transfer,
            &mut stage
        ),
        Ok(Outcome::Unchanged { length: 600 })
    );
    assert_eq!(
        stream_range(
            &mut disk,
            stream_request(510, 5),
            &mut source,
            &[Extent { start: 12, end: 40 }],
            &mut transfer,
            &mut stage
        ),
        Err(StreamError::File(Error::Full))
    );
    assert!(source.calls.is_empty() && disk.actions.is_empty());
    assert_eq!(disk.sectors, original);

    let mut extents = core::array::from_fn::<_, 28, _>(|i| Extent {
        start: 50 + i as u64 * 4,
        end: 51 + i as u64 * 4,
    });
    extents[0].end = 53;
    let mut fragmented = large_fragmented_fixture(200, &extents, 30 * BYTES as u64, &[]);
    let original = fragmented.sectors.clone();
    assert_eq!(
        stream_range(
            &mut fragmented,
            stream_request(BYTES as u64 + 1, 1),
            &mut source,
            &[],
            &mut transfer,
            &mut stage
        ),
        Err(StreamError::File(Error::Inode(
            inode::Error::TooManyExtents
        )))
    );
    assert!(source.calls.is_empty() && fragmented.actions.is_empty());
    assert_eq!(fragmented.sectors, original);
}

#[test]
fn fixed_range_final_partial_sector_is_zero_padded_and_old_tail_remains_unchanged() {
    let mut disk = disk(0o640);
    let original = disk.sectors;
    let mut source = PatternSource::default();
    let mut transfer = [0x7b; BYTES];
    let mut stage = [0x7b; 2 * BYTES];
    assert!(matches!(
        stream_range(
            &mut disk,
            stream_request(599, 1),
            &mut source,
            PINS,
            &mut transfer,
            &mut stage
        ),
        Ok(Outcome::Committed {
            bytes: 1,
            length: 600,
            ..
        })
    ));
    assert_eq!(
        disk.actions,
        [
            Action::Write(13),
            Action::Write(14),
            Action::Write(15),
            Action::Write(16),
            Action::Flush,
            Action::Write(0),
            Action::Flush,
        ]
    );
    assert_eq!(&disk.sectors[13][..87], &original[8][..87]);
    assert_eq!(disk.sectors[13][87], source_byte(0));
    assert!(disk.sectors[13][88..].iter().all(|&byte| byte == 0));
    assert_eq!(&disk.sectors[1..13], &original[1..13]);
    let mut output = [0; 600];
    assert_eq!(reopened(&mut disk, OWNER, &mut output), Ok(600));
    let mut expected = old_bytes();
    expected[599] = source_byte(0);
    assert_eq!(&output[..], &expected);
    assert_eq!(transfer, [0; BYTES]);
    assert_eq!(stage, [0; 2 * BYTES]);
}

#[test]
fn fixed_range_failure_reports_only_touched_sector_progress() {
    for (short_source, short_write, fail_flush) in [
        (true, false, false),
        (false, true, false),
        (false, false, true),
    ] {
        let mut disk = disk(0o640);
        let original = disk.sectors;
        disk.short_write = short_write.then_some(14);
        disk.fail_flush = fail_flush;
        let mut source = PatternSource {
            short: short_source.then_some(2),
            ..PatternSource::default()
        };
        let mut transfer = [0x7b; BYTES];
        let mut stage = [0x7b; 2 * BYTES];
        let result = stream_range(
            &mut disk,
            stream_request(510, 5),
            &mut source,
            PINS,
            &mut transfer,
            &mut stage,
        );
        if short_source {
            assert_eq!(
                result,
                Err(StreamError::ShortSource {
                    offset: 2,
                    completed_data_blocks: 1,
                    expected: 3,
                    actual: 2,
                })
            );
            assert_eq!(disk.actions, [Action::Write(13)]);
        } else if short_write {
            assert_eq!(
                result,
                Err(StreamError::Stage {
                    error: replacement::StageError::TransferLength {
                        part: replacement::WriteKind::Data,
                        lba: 14,
                        expected: BYTES,
                        actual: BYTES / 2
                    },
                    completed_data_blocks: 1,
                })
            );
            assert_eq!(disk.actions, [Action::Write(13), Action::Write(14)]);
        } else {
            assert_eq!(
                result,
                Err(StreamError::AfterStage {
                    completed_data_blocks: 2,
                    error: Error::Publish(commit::Error::Device {
                        phase: commit::Phase::RootFlush,
                        error: "flush failed"
                    })
                })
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
        }
        assert_eq!(&disk.sectors[..13], &original[..13]);
        assert_eq!(selected(&mut disk).generation, id(8));
        assert_eq!(transfer, [0; BYTES]);
        assert_eq!(stage, [0; 2 * BYTES]);
        let mut output = [0; 600];
        assert_eq!(reopened(&mut disk, OWNER, &mut output), Ok(600));
        assert_eq!(&output[..], &old_bytes());
    }
}

mod reopen_budget;
