"""Negative controls for retained replacement and create cut receipts."""

import io
import json
import tarfile
import zipfile
import unittest

import replacement_cut_evidence as evidence
import virtio_file_crash as oracle
from test_virtio_file_crash import fixture


def example():
    original = fixture()
    published = oracle.expected_publication(original)
    events = []
    for i, lba in enumerate([78, 79, 80, 81, 82, None], 1):
        op = "write" if lba else "flush"
        row = {"ordinal": i, "operation": op}
        events.extend([dict(row, event="request", offset=(lba or 0) * 512, length=512 if lba else 0),
                       dict(row, event="applied", durable=not lba), dict(row, event="reply")])
    events.append(dict(event="end", result="peer_closed", mutations=6))
    times = [dict(operation="flush", handle="1", ordinal=6, event=event, mono_ns=i)
             for i, event in enumerate(("request", "fsync_start", "fsync_end", "reply_start", "reply_end"))]
    error = b"File replacement publication: Device { phase: RootFlush, error: Timeout }\n"
    trace = (b"nbd_send_request .cookie = 1, .type = 3 (flush) }\n"
             + b"".join(b"serial_write write addr 0x00 val 0x%02x\n" % byte for byte in error)
             + b"nbd_receive_simple_reply error = 0 (success), cookie = 1 }\n"
             + b"virtio_blk_req_complete req 1 status 0\n"
             + b"virtqueue_fill elem 1 len 1 idx 0\nvirtqueue_flush count 1\n")
    return {
        "media/initial.raw": original, "media/published.raw": published,
        evidence.CASE + "nbd/durable.raw": original[:78 * 512] + published[78 * 512:],
        evidence.CASE + "guest.serial.log": error, evidence.CASE + "qemu.trace": trace,
        evidence.CASE + "nbd/trace.jsonl": "\n".join(map(json.dumps, events)).encode(),
        evidence.CASE + "nbd/timing.jsonl": "\n".join(map(json.dumps, times)).encode(),
    }


class ReplacementCutEvidence(unittest.TestCase):
    def setUp(self):
        self.data = example()

    def test_retained_prefix_does_not_count_as_an_acknowledged_cut(self):
        report = evidence.check(self.data)
        self.assertTrue(report["diagnostic_only"])
        self.assertFalse(report["requested_cut_observed"])
        self.assertEqual(report["updated_lbas"], [78, 79, 80, 81, 82])
        self.assertEqual(report["unpublished_slot"], 64)
        self.assertEqual((report["fsync_ns"], report["request_to_reply_end_ns"]), (1, 4))

    def test_old_new_partial_and_unrelated_byte_changes_are_not_the_prefix(self):
        key = evidence.CASE + "nbd/durable.raw"
        old = self.data["media/initial.raw"]
        new = self.data["media/published.raw"]
        for other in (old, new, old[:82 * 512] + new[82 * 512:], self.data[key][:-1],
                      self.data[key][:-1] + b"X"):
            with self.assertRaises(ValueError):
                evidence.check(dict(self.data, **{key: other}))

    def test_reply_order_and_matching_timeout_are_mandatory(self):
        for key, before, after in (
            ("guest.serial.log", b"RootFlush", b"CheckpointFlush"),
            ("qemu.trace", b"status 0", b"status 1"),
            ("qemu.trace", b"serial_write", b"unrelated"),
            ("nbd/timing.jsonl", b"fsync_end", b"reply_end"),
            ("nbd/trace.jsonl", b"peer_closed", b"cut"),
            ("nbd/trace.jsonl", b'"ordinal": 6', b'"ordinal": 7'),
        ):
            name = evidence.CASE + key
            with self.subTest(key=key, event=before), self.assertRaises(ValueError):
                evidence.check(dict(self.data, **{name: self.data[name].replace(before, after)}))


CREATE = evidence.case_name("create")
TIMING = (b"BNIX_VIRTIO_FLUSH_TIMING begin_tsc=10 end_tsc=Some(22) polls=2 "
          b"used_start=114 used_last=Some(114) status=None result=Timeout "
          b"deadline_tsc=Some(21) timeout=Some(Deadline) deadline_resampled=1")
SAMPLE = b"BNIX_VIRTIO_POST_TIMEOUT before_tsc=Some(30) used=Some(114) after_tsc=Some(31)"
DENIED = b"Namespace edit: Publish(Device { phase: RootFlush, error: Timeout })"


def uart(payload):
    return b"".join(b"serial_write write addr 0x00 val 0x%02x\n" % byte for byte in payload)


def create_records():
    initial = fixture()
    published = oracle.expected_create(initial)
    transcript = b"\r\n".join((TIMING, SAMPLE, DENIED, b""))
    panic = b"BNIX_PANIC namespace edit refused\r\n"
    history = []
    timings = []
    for i, lba in enumerate([80, 78, 79, 81, None], 1):
        row = dict(ordinal=i, operation="flush" if lba is None else "write")
        history.extend((dict(row, event="request", offset=(lba or 0) * 512, length=512 if lba else 0),
                        dict(row, event="applied", durable=lba is None), dict(row, event="reply")))
        sync = ["fsync_start", "fsync_end"] if lba is None else []
        for action in ["request", *sync, "reply_start", "reply_end"]:
            timings.append(dict(row, handle="0000000000000001", event=action, mono_ns=len(timings)))
    history.append(dict(event="end", result="peer_closed", mutations=5))
    for close in ["channel_close_start", "channel_close_end"]:
        timings.append(dict(event=close, mono_ns=len(timings)))
    return {
        "media/initial.raw": initial, "media/published.raw": published,
        CREATE + "nbd/durable.raw": initial[:78 * 512] + published[78 * 512:82 * 512] + initial[82 * 512:],
        CREATE + "guest.serial.log": transcript + panic,
        CREATE + "qemu.trace": (
            b"nbd_send_request .cookie = 1, .type = 3 (flush) }\n" + uart(transcript)
            + b"nbd_receive_simple_reply error = 0 (success), cookie = 1 }\n"
            + b"virtio_blk_req_complete req 1 status 0\n"
            + b"virtqueue_fill elem 1 len 1 idx 0\nvirtqueue_flush count 1\n" + uart(panic)),
        CREATE + "nbd/trace.jsonl": "\n".join(map(json.dumps, history)).encode(),
        CREATE + "nbd/timing.jsonl": "\n".join(map(json.dumps, timings)).encode(),
    }


class CreateCutEvidence(unittest.TestCase):
    def setUp(self):
        self.data = create_records()

    def test_no_slot_submission_and_panic_can_follow_the_reply(self):
        report = evidence.check(self.data, "create")
        self.assertTrue(report["diagnostic_only"])
        self.assertFalse(report["requested_cut_observed"])
        self.assertEqual(report["updated_lbas"], [78, 79, 80, 81])
        self.assertEqual(report["unpublished_slot"], 64)
        self.assertEqual((report["fsync_ns"], report["request_to_reply_end_ns"]), (1, 4))
        with self.assertRaises(KeyError):
            evidence.check(self.data)

    def test_a_valid_guest_receipt_cannot_follow_the_host_reply(self):
        key = CREATE + "qemu.trace"
        before, tail = self.data[key].split(b"nbd_receive_simple_reply ")
        packet, trailing = tail.split(b"virtio_blk_req_complete ")
        submission, receipt = before.split(b"serial_write ", 1)
        reordered = (submission + b"nbd_receive_simple_reply " + packet + b"serial_write "
                     + receipt + b"virtio_blk_req_complete " + trailing)
        with self.assertRaises(ValueError):
            evidence.check({**self.data, key: reordered}, "create")

    def test_bad_guest_deadline_sample_or_late_uart(self):
        for source, old, new in [
            ("guest.serial.log", b"RootFlush", b"CheckpointFlush"),
            ("guest.serial.log", b"Some(114)", b"Some(115)"),
            ("guest.serial.log", b"status=None", b"status=Some(1)"),
            ("guest.serial.log", b"Some(30)", b"Some(19)"),
            ("guest.serial.log", b"used=Some(114)", b"used=Some(115)"),
            ("guest.serial.log", TIMING, TIMING + b"\n" + TIMING),
            ("qemu.trace", b"cookie = 1", b"cookie = 2"),
            ("qemu.trace", uart(TIMING), b""),
            ("qemu.trace", uart(DENIED), b""),
            ("qemu.trace", b"count 1", b"count 2"),
            ("qemu.trace", b"status 0", b"status 1"),
            ("nbd/trace.jsonl", b'"offset": 40960', b'"offset": 39936'),
            ("nbd/trace.jsonl", b"peer_closed", b"cut"),
            ("nbd/timing.jsonl", b'"ordinal": 5', b'"ordinal": 6'),
            ("nbd/timing.jsonl", b'"fsync_end"', b'"fsync_start"'),
        ]:
            key = CREATE + source
            with self.subTest(source=source, old=old):
                self.assertIn(old, self.data[key])
                with self.assertRaises(ValueError):
                    evidence.check({**self.data, key: self.data[key].replace(old, new)}, "create")

    def test_no_hidden_slot_or_padding_differences(self):
        key = CREATE + "nbd/durable.raw"
        original = self.data["media/initial.raw"]
        published = self.data["media/published.raw"]
        for invalid in (original, published, self.data[key][:-1], self.data[key] + b"x"):
            with self.assertRaises(ValueError):
                evidence.check({**self.data, key: invalid}, "create")
        for lba in (64, 65, 78, 79, 80, 81, 82, 4095):
            damaged = bytearray(self.data[key])
            damaged[(lba + 1) * 512 - 1] ^= 1
            with self.subTest(lba=lba), self.assertRaises(ValueError):
                evidence.check({**self.data, key: damaged}, "create")

    def test_no_duplicate_or_oversized_member_even_with_an_earlier_valid_record(self):
        for size in (1, 65537):
            tape = io.BytesIO()
            with tarfile.open(fileobj=tape, mode="w") as bundle:
                for name in ("./", "") if size == 1 else ("",):
                    info = tarfile.TarInfo(name + CREATE + "nbd/trace.jsonl")
                    info.size = size
                    bundle.addfile(info, io.BytesIO(bytes(size)))
            zipped = io.BytesIO()
            with zipfile.ZipFile(zipped, mode="w") as archive:
                archive.writestr("mutable-crash-evidence.tar", tape.getvalue())
            with self.assertRaisesRegex(ValueError, "invalid or duplicate"):
                evidence.evidence(zipped, "create")


if __name__ == "__main__":
    unittest.main()
