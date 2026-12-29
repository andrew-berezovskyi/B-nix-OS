"""Host checks for the native unlink byte oracle, evidence and twelve cut points."""

import json
import os
import struct
import tempfile
import unittest
import zlib
from pathlib import Path
from unittest.mock import patch

import test_durability_nbd as nbd
import virtio_file_crash as oracle
import virtio_write_at_crash as ranges
from virtio_root_crash import SECTOR, SIZE, TEARDOWN, crc32c

HEADER = "BNIX_VIRTIO_NAMESPACE_EDIT bdf=01:00.0 phase=unlink-reopen "
TRAILER = "old_trees_match=1 writes=0 flushes=0 " + TEARDOWN
PRIOR = (HEADER + "slot=1 generation=12 root_lba=8 previous_generation=7 previous_root=2 "
         "outcome=prior report_present=1 original_payload=600 staged=")
PUBLISHED = (HEADER + "slot=0 generation=13 root_lba=16 previous_generation=12 previous_root=8 "
             "outcome=unlinked " + TRAILER)
REQUESTS = (78, 79, 80, None, 64, None)
RECEIPT = ("BNIX_VIRTIO_FLUSH_TIMING begin_tsc=10 end_tsc=Some(15) polls=30 "
           "used_start=93 used_last=Some(94) status=Some(1) result=RequestError "
           "deadline_tsc=Some(20) timeout=None deadline_resampled=0\n")
ERRORS = (
    "Namespace edit: UncertainWrite { lba: 14, error: Request(Io) }",
    "Namespace edit: UncertainWrite { lba: 15, error: Request(Io) }",
    "Namespace edit: Publish(Device { phase: RootWrite, error: Request(Io) })",
    "Namespace edit: Publish(Device { phase: RootFlush, error: Request(Io) })",
    "Namespace edit: Publish(Device { phase: CheckpointWrite, error: Request(Io) })",
    "Namespace edit: Publish(Device { phase: CheckpointFlush, error: Request(Io) })",
)


def record(payload):
    return (payload + struct.pack("<I", zlib.crc32(payload))).ljust(SECTOR, b"\0")


def fixture():
    """Construct the two small prior trees directly from the fixture wire fields."""
    disk = bytearray(SIZE)
    disk[-SECTOR:] = b"G" * SECTOR

    def place(lba, data):
        disk[lba * SECTOR:(lba + 1) * SECTOR] = record(data)

    for slot, generation, root, first, step, seed in ((0, 7, 2, 6, 11, 101), (1, 12, 8, 12, 17, 66)):
        directory, index, metadata = root + 1, root + 2, root + 3
        place(64 + directory, struct.pack("<8sQHHQBB6s", b"BNIXDIR0", 1, 1, 16, 9, 1, 6, b"report"))
        place(64 + index, struct.pack("<8sIHHQQQQ", b"BNIXIDX0", 512, 1, 0, 192, index, 9, metadata))
        place(64 + metadata, struct.pack("<8sQQIIHHIQQQQ", b"BNIXFIL0", 9, 600, 1001, 2002,
                                         0o640, 1, 512, 192, metadata, first, first + 2))
        start = (64 + first) * SECTOR
        disk[start:start + 600] = bytes((i * step + seed) & 255 for i in range(600))
        place(64 + root, struct.pack("<8sIHHQQQIIQQQQ", b"BNIXVOL0", 512, 0o750, 257,
                                   192, root, 1, 1001, 2002, directory, directory + 1, index, index + 1))
        place(64 + slot, struct.pack("<8sHHIQQQ16sI", b"BNIXROOT", 1, 64, 512, 192,
                                   generation, root, bytes.fromhex("030038b4696e00408000000000000001"),
                                   crc32c(oracle.sector(disk, 64 + root))))
    return bytes(disk)


def events(boundary, ordinal):
    log = []
    for n, sector in enumerate(REQUESTS[:ordinal], 1):
        key = {"ordinal": n, "operation": "flush" if sector is None else "write"}
        log.append(dict(key, event="request", offset=(sector or 0) * SECTOR,
                        length=0 if sector is None else SECTOR))
        if n < ordinal or boundary == "after":
            log.append(dict(key, event="applied", durable=sector is None))
        if n == ordinal:
            log.append(dict(key, event="cut", boundary=boundary))
        else:
            log.append(dict(key, event="reply"))
    return log


class RangeTests(unittest.TestCase):
    def test_checkpoint_write_cannot_conceal_an_earlier_failed_barrier(self):
        failure = ranges.exact_failure("partial", 7)
        success = RECEIPT.replace("Some(1) result=RequestError", "Some(0) result=Complete")
        for prior in ["", success]:
            oracle.check_flush_completion(prior + failure, failure, 1, cut_on_flush=False)
        for serial in [RECEIPT + failure, success * 2 + failure, failure + "\n" + success,
                       "BNIX_VIRTIO_POST_TIMEOUT\n" + failure]:
            with self.assertRaises(ValueError):
                oracle.check_flush_completion(serial, failure, 1, cut_on_flush=False)

    def test_barrier_disconnect_requires_guest_completion_on_both_layouts(self):
        for profile in ranges.PROFILES:
            events = []
            for ordinal, lba in enumerate(ranges.operations(profile), 1):
                events.append(dict(event="request", ordinal=ordinal,
                                   operation="flush" if lba is None else "write",
                                   offset=(lba or 0) * SECTOR, length=0 if lba is None else SECTOR))
                if lba is None or lba == ranges.CHECKPOINT_LBA:
                    prefix = events + [dict(event="cut", ordinal=ordinal, boundary="before")]
                    failure = (ranges.exact_failure(profile, ordinal) +
                               "\nBNIX_PANIC panicked at kernel/src/drivers/pci_read.rs:1:2:\n"
                               "VirtIO fixture failed: write-at publication refused\n")
                    prior = RECEIPT if lba is None else ""
                    result = (35, 0, prefix, prior + failure, "disk")
                    self.assertEqual(ranges.check_cut(profile, result, "before", ordinal), "disk")
                    for bad in ["" if lba is None else RECEIPT, RECEIPT.replace("Some(94)", "Some(93)"),
                                RECEIPT.replace("RequestError", "Timeout"),
                                RECEIPT + "BNIX_VIRTIO_POST_TIMEOUT\n"]:
                        with self.subTest(profile=profile, ordinal=ordinal, bad=bad), self.assertRaises(ValueError):
                            ranges.check_cut(profile, (35, 0, prefix, bad + failure, "disk"),
                                             "before", ordinal)
                events.extend([dict(event=kind, ordinal=ordinal) for kind in ("applied", "reply")])


class UnlinkTests(unittest.TestCase):
    def test_wire_image_preserves_old_report_and_every_unrelated_sector(self):
        initial = fixture()
        new = oracle.publication("unlink", initial)
        self.assertEqual(len(new), SIZE)
        self.assertEqual([i for i in range(SIZE // SECTOR)
                          if oracle.sector(initial, i) != oracle.sector(new, i)], [64, 78, 79, 80])
        self.assertEqual(oracle.sector(new, 78), record(struct.pack("<8sQHH", b"BNIXDIR0", 1, 0, 0)))
        self.assertEqual(oracle.sector(new, 79), record(struct.pack("<8sIHHQQ", b"BNIXIDX0", 512, 0, 0, 192, 15)))
        root = record(struct.pack("<8sIHHQQQIIQQQQ", b"BNIXVOL0", 512, 0o750, 257, 192, 16,
                                  1, 1001, 2002, 14, 15, 15, 16))
        self.assertEqual(oracle.sector(new, 80), root)
        self.assertEqual(oracle.sector(new, 64),
                         record(oracle.sector(initial, 64)[:24] + struct.pack("<QQ", 13, 16)
                                + oracle.sector(initial, 64)[40:56] + struct.pack("<I", crc32c(root))))
        for offset in (64 * SECTOR + 60, 67 * SECTOR + 35, 73 * SECTOR + 32, 75 * SECTOR, 76 * SECTOR + 599,
                       71 * SECTOR + 83, 78 * SECTOR, 80 * SECTOR + 100):
            damaged = bytearray(initial)
            damaged[offset] ^= 1
            with self.subTest(offset=offset), self.assertRaises(ValueError):
                oracle.publication("unlink", damaged)

    def test_exact_six_requests_before_and_after(self):
        self.assertEqual(oracle.operations("unlink"), REQUESTS)
        initial = fixture()
        new = oracle.publication("unlink", initial)
        total = {"old": 0, "staged": 0, "published": 0}
        for boundary in ["before", "after"]:
            for ordinal, error in enumerate(ERRORS, 1):
                with self.subTest(boundary=boundary, ordinal=ordinal):
                    log = events(boundary, ordinal)
                    receipt = RECEIPT if REQUESTS[ordinal - 1] is None else ""
                    result = (35, 0, log, receipt + error + "\n", "durable")
                    self.assertEqual(oracle.check_cut(result, boundary, ordinal, "unlink"), "durable")
                    expected = []
                    if ordinal > 4 or (ordinal == 4 and boundary == "after"):
                        expected = [78, 79, 80]
                    if ordinal == 6 and boundary == "after":
                        expected = [64, 78, 79, 80]
                    actual = oracle.flushed_lbas(boundary, ordinal, "unlink")
                    self.assertEqual(actual, expected)
                    disk = oracle.expected_bytes(initial, new, actual)
                    if 64 in expected:
                        self.assertEqual(disk, new)
                        marker, state = PUBLISHED, "published"
                    elif expected:
                        self.assertEqual(disk[:78 * SECTOR], initial[:78 * SECTOR])
                        self.assertEqual(disk[78 * SECTOR:], new[78 * SECTOR:])
                        marker, state = PRIOR + "1 " + TRAILER, "staged"
                    else:
                        self.assertEqual(disk, initial)
                        marker, state = PRIOR + "0 " + TRAILER, "old"
                    total[state] += 1
                    self.assertTrue(oracle.reopen_marker(marker, actual, "unlink"))
                    self.assertFalse(oracle.reopen_marker(marker + "\n" + marker, actual, "unlink"))
                    self.assertFalse(oracle.reopen_marker(marker.replace("writes=0", "writes=1"),
                                                          actual, "unlink"))
        self.assertEqual(total, {"old": 7, "staged": 4, "published": 1})

    def test_cut_fails_closed_on_wrong_phase_deadline_ack_or_mutation(self):
        def check(log, serial=RECEIPT + ERRORS[3], status=35):
            return oracle.check_cut((status, 0, log, serial, "durable"), "after", 4, "unlink")

        for serial in [ERRORS[2], ERRORS[3].replace("Request(Io)", "Timeout"),
                       ERRORS[3] + "\n" + ERRORS[3], ERRORS[3] + "\n" + PUBLISHED]:
            with self.assertRaises(ValueError):
                check(events("after", 4), RECEIPT + serial)
        with self.assertRaises(ValueError):
            check(events("after", 4), status=33)
        for index, field, value in [(0, "offset", 79 * SECTOR), (1, "durable", True),
                                    (-2, "durable", False), (-1, "boundary", "before")]:
            log = events("after", 4)
            log[index][field] = value
            with self.assertRaises(ValueError):
                check(log)
        with self.assertRaises(ValueError):
            check(events("after", 4) + [{"event": "reply", "ordinal": 4, "operation": "flush"}])
        self.assertFalse(oracle.reopen_marker(PRIOR + "1 " + TRAILER, [], "unlink"))
        self.assertFalse(oracle.reopen_marker(PUBLISHED, [78, 79, 80], "unlink"))
        self.assertFalse(oracle.reopen_marker(PUBLISHED, [64], "unlink"))

    def test_disconnect_requires_status_and_exactly_one_consumed_descriptor(self):
        def check(row):
            oracle.check_flush_completion(row, ERRORS[3], 1)

        check(RECEIPT.replace("=93", "=65535").replace("(94)", "(0)") + ERRORS[3])
        for row in ["", RECEIPT * 2, RECEIPT.replace("(94)", "(93)"),
                    RECEIPT.replace("(94)", "(95)"), RECEIPT.replace("Some(1)", "None"),
                    RECEIPT.replace("RequestError", "Timeout"), RECEIPT.replace("polls=30", "polls=0"),
                    RECEIPT + "BNIX_VIRTIO_POST_TIMEOUT\n"]:
            with self.assertRaises(ValueError):
                check(row + ERRORS[3])
        with self.assertRaises(ValueError):
            check(ERRORS[3] + "\n" + RECEIPT)

    def test_only_a_checkpoint_cut_can_follow_one_successful_root_barrier(self):
        prior = (RECEIPT.replace("Some(1) result=RequestError", "Some(0) result=Complete")
                 .replace("=10", "=1").replace("(15)", "(8)").replace("=93", "=91")
                 .replace("(94)", "(92)"))
        oracle.check_flush_completion(prior + RECEIPT + ERRORS[5], ERRORS[5], 2)
        with self.assertRaises(ValueError):
            oracle.check_flush_completion(prior + RECEIPT + ERRORS[3], ERRORS[3], 1)
        for invalid in [prior * 2, prior.replace("Some(0)", "Some(1)"),
                        prior.replace("(8)", "(11)"), "BNIX_VIRTIO_FLUSH_TIMING result=Complete \n"]:
            with self.assertRaises(ValueError):
                oracle.check_flush_completion(invalid + RECEIPT + ERRORS[5], ERRORS[5], 2)

    def test_durable_backend_every_unlink_prefix_and_readonly_reconnect(self):
        """Drive the existing regular-file server directly. No guest verdict is inferred."""
        original = fixture()
        published = oracle.expected_unlink(original)
        backend = nbd.DurabilityTest()
        with tempfile.TemporaryDirectory() as tmp, patch.object(nbd, "ORIGINAL", original):
            root = Path(tmp)
            initial = root / "initial.raw"
            initial.write_bytes(original)
            for boundary in ("before", "after"):
                for ordinal in range(1, 7):
                    case = f"{boundary}-{ordinal}"
                    with self.subTest(case=case):
                        with backend.fixture(root, case, initial, f"--cut-{boundary}", str(ordinal)) as (disk, sock):
                            with nbd.connect(sock) as client:
                                for n, lba in enumerate(REQUESTS[:ordinal], 1):
                                    command = (3,) if lba is None else (
                                        1, lba * SECTOR, SECTOR, oracle.sector(published, lba))
                                    if n == ordinal:
                                        with self.assertRaises(EOFError):
                                            nbd.exchange(client, *command)
                                    else:
                                        self.assertEqual(nbd.exchange(client, *command), 0)
                        journal = [json.loads(line) for line in (disk / "trace.jsonl").read_text().splitlines()]
                        oracle.check_unlink_order(journal, boundary, ordinal)
                        durable = disk / "durable.raw"
                        changes = oracle.flushed_lbas(boundary, ordinal, "unlink")
                        wanted = oracle.expected_bytes(original, published, changes)
                        self.assertEqual(oracle.image(durable), wanted)
                        with backend.fixture(root, case + "-ro", durable, "--readonly") as (peer, sock):
                            with nbd.connect(sock) as reader:
                                for lba in (64, 65, 78, 79, 80):
                                    self.assertEqual(nbd.exchange(reader, 0, lba * SECTOR, SECTOR),
                                                     oracle.sector(wanted, lba))
                                nbd.exchange(reader, 2)
                        self.assertEqual(oracle.image(peer / "durable.raw"), wanted)
                        self.assertEqual(oracle.image(durable), wanted)
            self.assertEqual(oracle.image(initial), original)

    def test_existing_profile_orders_and_statuses_are_distinct(self):
        self.assertEqual(oracle.operations("create"), (80, 78, 79, 81, None, 64, None))
        self.assertEqual(oracle.operations("replacement"), (78, 79, 80, 81, 82, None, 64, None))
        self.assertEqual(oracle.exact_failure(5, "create"), ERRORS[3])
        self.assertIn("RootFlush", oracle.exact_failure(6, "replacement"))
        self.assertFalse(oracle.reopen_marker(PUBLISHED, [64, 78, 79, 80], "create"))
        self.assertFalse(oracle.reopen_marker(PUBLISHED, [64, 78, 79, 80], "replacement"))

    def test_combined_capture_separates_isos_and_fixture_phases(self):
        with tempfile.TemporaryDirectory() as tmp, patch("os.execv") as execute:
            root = Path(tmp)
            create, unlink = root / "create", root / "unlink"
            create.mkdir()
            unlink.mkdir()
            with patch.dict(os.environ, {"BNIX_FILE_CRASH_CAPTURE": str(create),
                                         "BNIX_FILE_CRASH_UNLINK": str(unlink),
                                         "BNIX_FILE_CRASH_PROFILE": "create",
                                         "BNIX_FILE_CRASH_QEMU": "stub"}):
                for profile in ("rename", "unlink", "create", "mkdir"):
                    output = root / f"virtio-{profile}"
                    output.mkdir()
                    iso = output / "bnix.iso"
                    disk = output / "write-probe.raw"
                    for phase, flag in (("commit", ""), ("reopen", "readonly=on,")):
                        label = f"{profile}-{phase}".encode()
                        iso.write_bytes(label)
                        disk.write_bytes(label.ljust(SIZE, b"\0"))
                        oracle.capture_qemu(["-cdrom", str(iso), "-drive",
                                             f"if=none,id=pci-probe,format=raw,{flag}file={disk}"])
                self.assertEqual(execute.call_count, 8)
                for folder in (create, unlink):
                    for phase, name in (("commit", "initial"), ("reopen", "published")):
                        label = f"{folder.name}-{phase}".encode()
                        self.assertEqual((folder / f"{phase}.iso").read_bytes(), label)
                        self.assertEqual((folder / f"{name}.raw").read_bytes(), label.ljust(SIZE, b"\0"))


if __name__ == "__main__":
    unittest.main()
