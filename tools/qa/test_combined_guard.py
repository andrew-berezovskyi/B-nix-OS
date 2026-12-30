"""Tag 0x43 wire boundaries and read-only evidence controls."""

import io
import struct
import unittest

import combined_guard as guard

# Recorded 066603d preview and proposed separate owner reservation. The latter
# is a parser control only, never input for a claim of an actual guest boot.
MOUNT = ("BNIX_STORAGE_COMBINED_MOUNT_RO generation=8 claims=1023 next_claims=1026 next_refused=1 "
         "live_before=81952 live_mounted=176160 live_after=90144 "
         "allocations_before=6 allocations_mounted=13 allocations_after=7")
GUARD = ("BNIX_STORAGE_COMBINED_GUARD_RO generation=8 peer=7 capacity=1023 current=1021 previous=1021 "
         "maps=4 lookup=1015 writes=0 flushes=0 commits=0 live_before=81952 live_held=147488 live_after=81952 "
         "allocations_before=6 allocations_held=10 allocations_after=6")


def serial(mount=True):
    guard_row = GUARD
    if mount:
        guard_row = (GUARD.replace("81952", "90144").replace("147488", "155680")
                     .replace("allocations_before=6", "allocations_before=7")
                     .replace("allocations_after=6", "allocations_after=7")
                     .replace("allocations_held=10", "allocations_held=11"))
    return "\r\n".join([
        "BNIX_HEAP_READY base=0xfffffe8000000000 bytes=262144",
        "BNIX_STORAGE_DEVICE_CLAIM generation=1 bdf=01:00.0 active=1",
        "BNIX_STORAGE_COMBINED_PREFLIGHT_RO generation=8 peer=7 report=2 offset=16777214 length=5 "
        "data_start=1105 data_end=1107 inode=1107 index=1108 root=1109 lookup=1015 budget=86 "
        "scratch_bytes=20480 scratch_allocations=2 restored=1 read_only=1 data_checked=2",
        guard_row,
        *([MOUNT] if mount else []),
        "init: native userspace started",
        *(f"storage-large-read-progress bytes={i << 22}" for i in range(1, 9)),
        "storage-combined-ro-ok bytes=33554432 calls=131072 eof=1",
        "BNIX_STORAGE_VOLUME_RELEASE generation=8 root_lba=3 root_crc=b32450f3 recovery_required=0 owners=0 descriptors=0",
        "BNIX_STORAGE_NATIVE_FILES owners=1 retired=1 archive_opens=1 persistent_opens=3 persistent_read_bytes=33554432 "
        "retired_open=0 descriptors=0",
        "BNIX_STORAGE_DEVICE_RELEASE generation=1 bdf=01:00.0 selector_restored=1 active=0",
        "BNIX_STORAGE_SERVICE outcome=combined-mounted bdf=01:00.0 generation=8 slot=1 previous_generation=7 "
        "root_lba=3 directories=1 files=1015 file_bytes=33554432 owned_blocks=66641 readonly=1 status=0 "
        "bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1",
        "BNIX_BOOT_OK",
    ])


class CombinedGuardTests(unittest.TestCase):
    def test_extent_runs_and_page_split_are_not_sector_counts(self):
        # Only fields counted by inventory. This is deliberately not an image.
        records = bytearray(1115 * 512)
        for root, leaves, pages, files, runs, expected in (
            (3, 1, 35, 1015, 2, 1021), (1109, 1, 35, 1015, 3, 1023), (1114, 2, 36, 1016, 3, 1026)
        ):
            indexes = [(55, 90)] if pages == 35 else [(1108, 1109), (56, 89), (1111, 1113)]
            if root == 1109:
                indexes = [(1108, 1109), (56, 90)]
            struct.pack_into("<BB", records, root * 512 + 14, leaves, len(indexes))
            entries = iter(range(90, 90 + files))
            for index, (first, end) in enumerate(indexes, leaves):
                struct.pack_into("<QQ", records, root * 512 + 48 + 16 * index, first, end)
                for page in range(first, end):
                    addresses = [next(entries, None) for _ in range(29)]
                    used = [block for block in addresses if block is not None]
                    struct.pack_into("<H", records, page * 512 + 12, len(used))
                    for n, block in enumerate(used):
                        struct.pack_into("<Q", records, page * 512 + 40 + 16 * n, block)
            struct.pack_into("<H", records, 90 * 512 + 34, runs)
            self.assertEqual(guard.inventory(records, root), (files, pages, expected))

    def test_each_claim_bank_must_fit_before_rounding(self):
        self.assertEqual(guard.bank_bytes(1023, 1021, 1023), 32768)
        self.assertEqual(guard.bank_bytes(1024, 1023, 1024), 32768)
        self.assertEqual(guard.bank_bytes(1026, 1023, 1026), 65536)
        for capacity in (1023, 1024, 1025):
            for a, b in ((1026, 1023), (1023, 1026)):
                with self.subTest(capacity=capacity, current=a):
                    with self.assertRaises(ValueError):
                        guard.bank_bytes(a, b, capacity)

    def test_preview_is_not_a_simultaneous_mount(self):
        self.assertEqual(guard.verify(serial(False), 8), "preview-only")
        with self.assertRaises(ValueError):
            guard.verify(serial(False), 8, require_mount=True)
        self.assertEqual(guard.verify(serial(), 8, require_mount=True), "read-only-mount")

    def test_no_publication_or_replacement_of_the_retained_image(self):
        with self.assertRaises(ValueError):
            guard.verify("BNIX_STORAGE_NATIVE_SERVICE outcome=ready generation=9 commits=1" + "\n" + serial(), 8)
        for phase in (7, 9, 10, None):
            with self.assertRaises(ValueError):
                guard.verify(serial(), phase)
        for counter in ("writes", "flushes", "commits"):
            with self.assertRaises(ValueError):
                guard.verify(serial().replace(counter + "=0", counter + "=1"), 8)
        with self.assertRaises(ValueError):
            guard.inspect_image(io.BytesIO(b"truncated"))

    def test_recurring_scratch_cannot_stand_in_for_claim_capacity(self):
        for field in ("capacity", "claims"):
            for available in (1021, 1022, 1024):
                with self.subTest(field=field, available=available):
                    with self.assertRaises(ValueError):
                        guard.verify(serial().replace(f"{field}=1023", f"{field}={available}"), 8)

    def test_delta_only_receipts_cannot_hide_short_banks_or_a_peak_overflow(self):
        for delta in (-65536, 90000):
            log = serial()
            for count in (81952, 90144, 155680, 176160):
                log = log.replace(f"={count} ", f"={count + delta} ")
            with self.assertRaises(ValueError):
                guard.verify(log, 8)

    def test_reservation_must_follow_guard_and_precede_init(self):
        log = serial().splitlines()
        log.remove(MOUNT)
        for position in (0, log.index("init: native userspace started") + 1):
            with self.assertRaises(ValueError):
                guard.verify("\n".join(log[:position] + [MOUNT] + log[position:]), 8)

    def test_missing_owner_and_scratch_or_retirement_mismatch(self):
        for good, bad in [
            ("live_mounted=176160", "live_mounted=155680"),  # no planner
            ("live_mounted=176160", "live_mounted=176159"),
            ("live_mounted=176160", "live_mounted=159776"),
            ("allocations_mounted=13", "allocations_mounted=12"),
            ("allocations_before=6", "allocations_before=7"),
            ("live_before=81952", "live_before=81951"),
            ("live_after=90144 allocations_before=6", "live_after=81952 allocations_before=6"),
            ("allocations_after=7", "allocations_after=8"),
            ("live_held=155680", "live_held=155679"),
            ("allocations_held=11", "allocations_held=10"),
            ("next_claims=1026", "next_claims=1024"),
            ("next_refused=1", "next_refused=0"),
            ("previous=1021", "previous=1023"),
            ("data_checked=2", "data_checked=1"),
            ("descriptors=0", "descriptors=1"),
            ("recovery_required=0", "recovery_required=1"),
            ("status=0", "status=1"),
            ("active=0", "active=1"),
            ("bytes=12582912", "bytes=12582911"),
            ("readonly=1", "readonly=0"),
            ("BNIX_BOOT_OK", "BNIX_BOOT_OK\nBNIX_PANIC"),
            (MOUNT, MOUNT + "\n" + MOUNT),
            (MOUNT, ""),
        ]:
            with self.subTest(bad=bad):
                self.assertIn(good, serial())
                with self.assertRaises(ValueError):
                    guard.verify(serial().replace(good, bad), 8, require_mount=True)


if __name__ == "__main__":
    unittest.main()
