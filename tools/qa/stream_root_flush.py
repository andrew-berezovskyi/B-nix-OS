#!/usr/bin/env python3
"""Read-only byte oracle for the streaming fixture before checkpoint publication.

Use --raw on the retained write-probe.raw. The serial and trace verdicts stay
with stream_trace. Matching partition bytes alone prove neither durable FLUSH
completion nor the outcome of a fresh mount.
"""

import argparse
import hashlib
import json
from pathlib import Path
from struct import pack
import sys

from native_full_volume import crc32c, encode_record
import stream_trace as trace

WIDTH = trace.SECTOR
BLOCKS = 140_000
OLD = ((34_000, 66_768), (64, 32_832))
NEW = (trace.DATA - trace.FIRST, trace.DATA - trace.FIRST + trace.SECTORS)
INODE = NEW[1]
LENGTH = trace.SECTORS * WIDTH
GUARDS = {63: 0x47, 32_832: 0x48, 33_999: 0x49, 66_768: 0x4a}


def metadata():
    """Encode both trees independently of the kernel and host image builder."""
    pages = {4: encode_record(pack("<8sQHHQBB6s", b"BNIXDIR0", 1, 1, 16, 9, 1, 6, b"report"))}
    for inode, runs in ((6, OLD), (INODE, (NEW,))):
        pages[inode] = encode_record(
            pack("<8sQQIIHHIQQ", b"BNIXFIL0", 9, LENGTH, 1001, 2002, 0o640,
                 len(runs), WIDTH, BLOCKS, inode)
            + b"".join(pack("<QQ", start, end) for start, end in runs))
        index = 5 if inode == 6 else inode + 1
        pages[index] = encode_record(
            pack("<8sIIQQQQ", b"BNIXIDX0", WIDTH, 1, BLOCKS, index, 9, inode))
    for root, index in ((2, 5), (3, 5), (INODE + 2, INODE + 1)):
        pages[root] = encode_record(
            pack("<8sIHBBQQQIIQQQQ", b"BNIXVOL0", WIDTH, 0o750, 1, 1,
                 BLOCKS, root, 1, 1001, 2002, 4, 5, index, index + 1))
    volume = bytes.fromhex("030039b4696e00408000000000000001")
    for slot, generation, root in ((0, 7, 2), (1, 12, 3)):
        pages[slot] = encode_record(
            pack("<8sHHIQQQ16sI", b"BNIXROOT", 1, 64, WIDTH, BLOCKS,
                 generation, root, volume, crc32c(pages[root])))
    return pages


def blocks(file, start, end):
    file.seek((trace.FIRST + start) * WIDTH)
    while start < end:
        count = min(end - start, 2048)
        data = file.read(count * WIDTH)
        if len(data) != count * WIDTH:
            raise ValueError(f"short read at partition LBA {start}")
        yield data
        start += count


def retained(file):
    """The physically later half comes first in the old logical file."""
    digest = hashlib.sha256()
    offset = 0
    for start, end in OLD:
        for data in blocks(file, start, end):
            expected = bytes((i * 31 + i // 257 * 17 + i // 1048576 * 113) & 255
                             for i in range(offset, offset + len(data)))
            if data != expected:
                raise ValueError(f"old payload mismatch in chunk starting at byte {offset}")
            digest.update(data)
            offset += len(data)
    return digest.hexdigest()


def verify(file):
    observation = trace.media(file)
    if observation["pattern_blocks"] != trace.SECTORS:
        raise ValueError("incomplete staged payload")
    check_pages(file)
    staged = hashlib.sha256()
    for data in blocks(file, *NEW):
        staged.update(data)
    return {
        "diagnostic_only": True,
        "raw_sha256": observation["sha256"],
        "partition_bytes": "exact-staged-with-prior-slots",
        "slots": observation["slot_generation_root_fields"],
        "old_payload_sha256": retained(file),
        "staged_payload_sha256": staged.hexdigest(),
    }


def check_pages(file):
    for lba, expected in metadata().items():
        if next(blocks(file, lba, lba + 1)) != expected:
            raise ValueError(f"metadata mismatch at partition LBA {lba}")
    for lba, value in GUARDS.items():
        if next(blocks(file, lba, lba + 1)) != bytes([value]) * WIDTH:
            raise ValueError(f"guard mismatch at partition LBA {lba}")
    for start, end in ((7, 63), (32_833, 33_999), (INODE + 3, BLOCKS)):
        if any(any(data) for data in blocks(file, start, end)):
            raise ValueError(f"nonzero reserved gap at partition LBAs [{start}, {end})")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--raw", required=True, type=Path)
    args = parser.parse_args()
    try:
        with trace.regular(args.raw, trace.DISK_SIZE) as file:
            report = verify(file)
        print(json.dumps(report, sort_keys=True))
        return 0
    except (OSError, ValueError) as error:
        print(f"streaming RootFlush evidence: {error}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    raise SystemExit(main())
