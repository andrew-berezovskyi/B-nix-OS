"""Generate the nested create checkpoints and all three byte states in memory."""

import hashlib
import io
from struct import pack
import unittest
from unittest.mock import patch

import native_full_volume as wire
from nested_create_media import verify


def images():
    # The same GPT layout as the full-volume fixture, with a distinct GUID family.
    with patch.object(wire, "TAG", 0x3c):
        disk = wire.gpt_image()
        volume = wire.guid(3)
    created = (1 << 63) | 13

    def put(lba, sector):
        start = (64 + lba) * 512
        disk[start:start + 512] = sector

    def checkpoint(slot, generation, lba, root):
        put(lba, root)
        put(slot, wire.encode_record(pack(
            "<8sHHIQQQ16sI", b"BNIXROOT", 1, 64, 512, 1984, generation, lba,
            volume, wire.crc32c(root))))

    def root(lba, index):
        return wire.encode_record(pack(
            "<8sIHBBQQQIIQQQQ", b"BNIXVOL0", 512, 0o750, 1, 1, 1984,
            lba, 1, 1001, 2002, 4, 5, index, index + 1))

    def directory(lba, owner, entries):
        records = b"".join(pack("<QBB", inode, kind, len(name)) + name
                           for inode, kind, name in entries)
        put(lba, wire.encode_record(
            pack("<8sQHH", b"BNIXDIR0", owner, len(entries), len(records)) + records))

    def index(lba, entries):
        put(lba, wire.encode_record(
            pack("<8sIHHQQ", b"BNIXIDX0", 512, len(entries), 0, 1984, lba)
            + b"".join(pack("<QQ", *pair) for pair in entries)))

    def child(lba, inode, parent, mode, leaf):
        put(lba, wire.encode_record(pack(
            "<8sIHBBQQQQIIQQ", b"BNIXSDR0", 512, mode, 1, 0, 1984, lba,
            inode, parent, 1001, 2002, leaf, leaf + 1)))

    def file(lba, inode, mode, data):
        count = (len(data) + 511) // 512
        put(lba, wire.encode_record(
            pack("<8sQQIIHHIQQ", b"BNIXFIL0", inode, len(data), 1001, 2002, mode,
                 int(bool(count)), 512, 1984, lba)
            + (pack("<QQ", lba + 1, lba + count + 1) if count else b"")))
        for i in range(count):
            put(lba + 1 + i, data[i * 512:i * 512 + 512].ljust(512, b"\0"))

    checkpoint(0, 7, 2, root(2, 5))
    checkpoint(1, 12, 3, root(3, 5))
    directory(4, 1, [(2, 2, b"docs"), (5, 1, b"sibling")])
    index(5, [(2, 6), (3, 8), (4, 10), (5, 13)])
    child(6, 2, 1, 0o710, 7)
    directory(7, 2, [(3, 2, b"notes")])
    child(8, 3, 2, 0o700, 9)
    directory(9, 3, [(4, 1, b"report")])
    file(10, 4, 0o660, wire.report_bytes())
    file(13, 5, 0o640, b"guard")
    initial = bytes(disk)

    file(17, created, 0o640, b"")
    directory(15, 3, [(created, 1, b"created"), (4, 1, b"report")])
    child(16, 3, 2, 0o700, 15)
    index(18, [(2, 6), (3, 16), (4, 10), (5, 13), (created, 17)])
    descriptor = root(19, 18)
    put(19, descriptor)
    staged = bytes(disk)
    checkpoint(0, 13, 19, descriptor)
    return initial, staged, bytes(disk)


class NestedCreateMedia(unittest.TestCase):
    def report(self, data, expected):
        file = io.BytesIO(data)
        file.seek(31)
        self.assertEqual(verify(file), {
            "size_bytes": len(data),
            "sha256": hashlib.sha256(data).hexdigest(),
            "nested_create_bytes": expected,
        })
        self.assertEqual(file.tell(), len(data))
        self.assertEqual(file.getvalue(), data)

    def test_every_exact_checkpoint_boundary(self):
        initial, staged, published = images()
        self.report(initial, "exact-initial")
        self.report(staged, "exact-staged-with-generation-12-slots")
        self.report(published, "exact-published")

    def test_unchanged_slots_alone_cannot_identify_media(self):
        initial, staged, _ = images()
        # Missing the last staged root, changed retained data or a dirty tail.
        self.report(staged[:83 * 512] + initial[83 * 512:], "unknown")
        for offset in (75 * 512, 79 * 512, 2047 * 512 + 511):
            changed = bytearray(staged)
            changed[offset] ^= 1
            self.report(changed, "unknown")

    def test_unknown_includes_the_full_digest_at_any_size(self):
        initial, _, _ = images()
        for data in (b"", initial[:-1], initial + b"extra", bytes(len(initial))):
            self.report(data, "unknown")


if __name__ == "__main__":
    unittest.main()
