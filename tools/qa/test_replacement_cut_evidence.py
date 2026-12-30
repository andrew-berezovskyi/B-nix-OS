"""Negative controls for the offline after-7 replacement receipt."""

import json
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
    trace = (b"nbd_send_request message (flush) }\n"
             + b"".join(b"serial_write write addr 0x00 val 0x%02x\n" % byte for byte in error)
             + b"nbd_receive_simple_reply error = 0 (success)\n"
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


if __name__ == "__main__":
    unittest.main()
