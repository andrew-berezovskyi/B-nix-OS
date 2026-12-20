"""Generate/check a fresh regular-file RootFS fixture with no available sectors.

This is the existing tag0x3a Q35 native volume format; no new device scope
or production authorization is needed. Wire encoding and verification use
only the Python standard library and no B-nix filesystem implementation.
"""

import argparse
import hashlib
import os
from pathlib import Path
import stat
import struct
import zlib

SECTOR = 512
DISK_SECTORS = 4096
FIRST, LAST = 64, 2047
BLOCKS = LAST - FIRST + 1
SIZE = DISK_SECTORS * SECTOR
UID, GID = 1001, 2002
REPORT_SIZE = 600
FILLER_SIZE = (BLOCKS - 10) * SECTOR
TAG = 0x3A
EXPECTED_SHA256 = "e5b3d5a00edfdc6d4f54f396c958b75836edb8fde0d856d6c9f2571470faf819"


def guid(kind):
    return bytes([kind, 0, TAG, 0xb4, 0x69, 0x6e, 0, 0x40, 0x80, 0, 0, 0, 0, 0, 0, 1])


def crc32c(data):
    crc = 0xffffffff
    for byte in data:
        crc ^= byte
        for _ in range(8):
            crc = (crc >> 1) ^ (0x82f63b78 if crc & 1 else 0)
    return crc ^ 0xffffffff


def encode_record(record):
    if len(record) > SECTOR - 4:
        raise ValueError("record exceeds sector")
    return (record + struct.pack("<I", zlib.crc32(record))).ljust(SECTOR, b"\0")


def gpt_image():
    disk = bytearray(SIZE)
    disk[447:450] = b"\0\x02\0"
    disk[450] = 0xee
    disk[451:454] = b"\xff" * 3
    struct.pack_into("<II", disk, 454, 1, DISK_SECTORS - 1)
    disk[510:512] = b"\x55\xaa"
    entries = struct.pack("<16s16sQQ", guid(2), guid(1), FIRST, LAST).ljust(16384, b"\0")
    for header, peer, table in ((1, 4095, 2), (4095, 1, 4063)):
        fields = bytearray(struct.pack(
            "<8sIIIIQQQQ16sQIII", b"EFI PART", 0x10000, 92, 0, 0,
            header, peer, 34, 4062, guid(0), table, 128, 128, zlib.crc32(entries),
        ))
        struct.pack_into("<I", fields, 16, zlib.crc32(fields))
        disk[header * SECTOR:header * SECTOR + len(fields)] = fields
        disk[table * SECTOR:table * SECTOR + len(entries)] = entries
    return disk


def report_bytes():
    return bytes((i * 17 + 0x42) % 256 for i in range(REPORT_SIZE))


def filler_sector(lba):
    return bytes((lba * 29 + offset * 17) % 256 for offset in range(SECTOR))


def encode_fixture():
    disk = gpt_image()

    def put(lba, data):
        if not 0 <= lba < BLOCKS or len(data) != SECTOR:
            raise ValueError("invalid fixture sector")
        offset = (FIRST + lba) * SECTOR
        disk[offset:offset + SECTOR] = data

    for slot, generation, lba in ((0, 13, 2), (1, 14, 3)):
        root = encode_record(struct.pack(
            "<8sIHBBQQQIIQQQQ", b"BNIXVOL0", SECTOR, 0o750, 1, 1,
            BLOCKS, lba, 1, UID, GID, 4, 5, 5, 6,
        ))
        put(lba, root)
        put(slot, encode_record(struct.pack(
            "<8sHHIQQQ16sI", b"BNIXROOT", 1, 64, SECTOR, BLOCKS,
            generation, lba, guid(3), crc32c(root),
        )))
    records = b"".join(struct.pack("<QBB", inode, 1, len(name)) + name
                       for name, inode in ((b"filler", 10), (b"report", 9)))
    put(4, encode_record(struct.pack("<8sQHH", b"BNIXDIR0", 1, 2, len(records)) + records))
    put(5, encode_record(struct.pack("<8sIHHQQQQQQ", b"BNIXIDX0", SECTOR, 2, 0,
                                     BLOCKS, 5, 9, 6, 10, 7)))
    for lba, inode, size, mode, start, end in (
        (6, 9, REPORT_SIZE, 0o640, 8, 10), (7, 10, FILLER_SIZE, 0o400, 10, BLOCKS),
    ):
        put(lba, encode_record(struct.pack(
            "<8sQQIIHHIQQQQ", b"BNIXFIL0", inode, size, UID, GID, mode,
            1, SECTOR, BLOCKS, lba, start, end,
        )))
    payload = report_bytes().ljust(2 * SECTOR, b"\0")
    put(8, payload[:SECTOR])
    put(9, payload[SECTOR:])
    for lba in range(10, BLOCKS):
        put(lba, filler_sector(lba))
    return bytes(disk)


def require(condition, description):
    if not condition:
        raise ValueError(description)


def decode_record(sector, used):
    require(len(sector) == SECTOR and used <= SECTOR - 4, "invalid sector record bounds")
    require(sector[used:used + 4] == struct.pack("<I", zlib.crc32(sector[:used])),
            "invalid record IEEE CRC")
    require(not any(sector[used + 4:]), "nonzero record padding")
    return sector[:used]


def verify_gpt(disk):
    mbr = disk[:SECTOR]
    require(not any(mbr[:446]) and mbr[446:454] == b"\0\0\x02\0\xee\xff\xff\xff"
            and struct.unpack_from("<II", mbr, 454) == (1, DISK_SECTORS - 1)
            and not any(mbr[462:510]) and mbr[510:] == b"\x55\xaa",
            "invalid protective MBR")
    for header, peer, table in ((1, 4095, 2), (4095, 1, 4063)):
        data = disk[header * SECTOR:(header + 1) * SECTOR]
        magic, version, size, checksum, reserved, here, alternate, low, high, identity, start, count, layout, entries_crc = struct.unpack_from(
            "<8sIIIIQQQQ16sQIII", data
        )
        require((magic, version, size, reserved, here, alternate, low, high, identity, start, count, layout) ==
                (b"EFI PART", 0x10000, 92, 0, header, peer, 34, 4062, guid(0), table, 128, 128),
                "invalid GPT header identity or geometry")
        checked = bytearray(data[:size])
        checked[16:20] = b"\0" * 4
        require(zlib.crc32(checked) == checksum and not any(data[size:]), "invalid GPT header CRC/padding")
        entries = disk[table * SECTOR:table * SECTOR + count * layout]
        require(zlib.crc32(entries) == entries_crc, "invalid GPT entry CRC")
        require(struct.unpack_from("<16s16sQQQ", entries) == (guid(2), guid(1), FIRST, LAST, 0)
                and not any(entries[56:]), "invalid GPT partition identity or extra entries")


def verify_image(disk):
    require(len(disk) == SIZE, "incorrect regular image size")
    verify_gpt(disk)

    def sector(lba):
        require(0 <= lba < BLOCKS, "volume sector out of bounds")
        offset = (FIRST + lba) * SECTOR
        return disk[offset:offset + SECTOR]

    roots = []
    for slot, generation, lba in ((0, 13, 2), (1, 14, 3)):
        root_sector = sector(lba)
        outer = struct.unpack("<8sHHIQQQ16sI", decode_record(sector(slot), 60))
        require(outer == (b"BNIXROOT", 1, 64, SECTOR, BLOCKS, generation, lba,
                          guid(3), crc32c(root_sector)), "invalid checkpoint identity or root CRC-32C")
        fields = struct.unpack("<8sIHBBQQQIIQQQQ", decode_record(root_sector, 80))
        require(fields == (b"BNIXVOL0", SECTOR, 0o750, 1, 1, BLOCKS, lba, 1,
                           UID, GID, 4, 5, 5, 6), "invalid retained root descriptor")
        roots.append(lba)

    leaf = sector(4)
    magic, owner, count, used = struct.unpack_from("<8sQHH", leaf)
    require((magic, owner, count) == (b"BNIXDIR0", 1, 2), "invalid directory identity")
    record = decode_record(leaf, 20 + used)
    entries = []
    position = 20
    for _ in range(count):
        inode, kind, name_len = struct.unpack_from("<QBB", record, position)
        position += 10
        name = record[position:position + name_len]
        require(len(name) == name_len, "incomplete directory name")
        entries.append((name, inode, kind))
        position += name_len
    require(position == len(record) and entries == [(b"filler", 10, 1), (b"report", 9, 1)],
            "directory identities/order differ")
    index = struct.unpack("<8sIHHQQQQQQ", decode_record(sector(5), 64))
    require(index == (b"BNIXIDX0", SECTOR, 2, 0, BLOCKS, 5, 9, 6, 10, 7), "invalid inode index")

    claimed = {0, 1, *roots, 4, 5, 6, 7}
    for lba, identity, size, mode in ((6, 9, REPORT_SIZE, 0o640), (7, 10, FILLER_SIZE, 0o400)):
        fields = struct.unpack("<8sQQIIHHIQQQQ", decode_record(sector(lba), 72))
        magic, file_id, length, uid, gid, perms, extents, block_size, geometry, location, start, end = fields
        require((magic, file_id, length, uid, gid, perms, extents, block_size, geometry, location) ==
                (b"BNIXFIL0", identity, size, UID, GID, mode, 1, SECTOR, BLOCKS, lba), "invalid file inode")
        require(0 < start < end <= BLOCKS and end - start == (length + SECTOR - 1) // SECTOR,
                "invalid file allocation bounds")
        allocation = set(range(start, end))
        require(not claimed.intersection(allocation), "overlapping retained claims")
        claimed.update(allocation)
        if identity == 9:
            require((start, end) == (8, 10) and sector(8) + sector(9) == report_bytes().ljust(2 * SECTOR, b"\0"),
                    "report bytes differ")
        else:
            require((start, end) == (10, BLOCKS) and all(sector(block) == filler_sector(block) for block in allocation),
                    "filler bytes differ")
    require(claimed == set(range(BLOCKS)), "volume has unclaimed allocation sectors")
    digest = hashlib.sha256(disk).hexdigest()
    require(digest == EXPECTED_SHA256, "complete image SHA-256 differs")
    return digest


def read_regular(path):
    info = path.lstat()
    require(stat.S_ISREG(info.st_mode) and info.st_size == SIZE, "expected exact fresh regular image")
    flags = os.O_RDONLY | getattr(os, "O_BINARY", 0) | getattr(os, "O_NOFOLLOW", 0) | getattr(os, "O_NONBLOCK", 0)
    with os.fdopen(os.open(path, flags), "rb") as stream:
        opened = os.fstat(stream.fileno())
        require(stat.S_ISREG(opened.st_mode) and opened.st_size == SIZE and
                (opened.st_dev, opened.st_ino) == (info.st_dev, info.st_ino), "regular image identity changed")
        data = stream.read(SIZE + 1)
    require(len(data) == SIZE, "regular image length changed")
    return data


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    modes = parser.add_mutually_exclusive_group(required=True)
    modes.add_argument("--create", type=Path, metavar="NEW_RAW")
    modes.add_argument("--verify", type=Path, metavar="RAW")
    args = parser.parse_args()
    try:
        if args.create is not None:
            data = encode_fixture()
            digest = verify_image(data)
            with args.create.open("xb") as stream:
                if stream.write(data) != SIZE:
                    raise OSError("short fixture write")
        else:
            digest = verify_image(read_regular(args.verify))
    except (OSError, ValueError, struct.error) as error:
        parser.exit(1, f"native-full-volume: {error}\n")
    print(f"sha256={digest} blocks={BLOCKS} free=0 generation=14 previous_generation=13 directories=1 files=2 file_bytes={REPORT_SIZE + FILLER_SIZE}")


if __name__ == "__main__":
    main()
