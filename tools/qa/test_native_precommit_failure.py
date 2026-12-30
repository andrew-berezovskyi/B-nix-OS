"""Negative controls for the post-barrier ordinary volume verifier."""

import errno
import unittest

from native_precommit_failure import Probe


def sample():
    events = [dict(event="ready", bytes=2097152, readonly=False)]
    timing = []
    for n, sector in enumerate([78, 79, 80, 81, 82, None], 1):
        key = dict(ordinal=n, operation="write" if sector else "flush")
        events.extend([dict(event="request", offset=(sector or 0) * 512, length=512 if sector else 0, **key),
                       dict(event="applied", durable=sector is None, **key), dict(event="reply", **key)])
        if sector is None:
            for i, name in enumerate(("request", "fsync_start", "fsync_end", "reply_start")):
                timing.append(dict(event=name, mono_ns=i + 6, **key))
        timing.append(dict(event="reply_end", mono_ns=n if sector else 10, **key))
    events.extend(dict(event="read", offset=sector * 512, length=512) for sector in [82, 81, 73, 80])
    events.append(dict(event="precommit_eio", offset=32768, length=512))
    for t in [12, 13]:
        events.append(dict(event="drain_refused", errno=errno.EIO))
        timing.append(dict(event="drain_refused", mono_ns=t))
    events.append(dict(event="end", result="disconnect", mutations=6))
    qemu = ("virtio_blk_req_complete status 0\n"
            "nbd_send_request .from = 32768, .len = 512, .type = 0 (read)\n"
            "nbd_receive_simple_reply .error = 5 (EIO)\n"
            "virtio_blk_req_complete status 1\n"
            + "nbd_send_request .type = 3 (flush)\nnbd_receive_simple_reply .error = 5 (EIO)\n" * 2
            + "nbd_send_request .type = 2 (disconnect)\n")
    return events, timing, qemu


class PrecommitEvidence(unittest.TestCase):
    def test_barrier_and_post_stop_drains(self):
        events, timing, qemu = sample()
        probe = Probe(False)
        probe.check_transcript(events, timing, qemu, 11)
        for stop in (9, 12, 14):
            with self.assertRaises(ValueError):
                probe.check_transcript(events, timing, qemu, stop)
        for i in range(len(timing)):
            with self.assertRaises(ValueError):
                probe.check_transcript(events, timing[:i] + timing[i + 1:], qemu, 11)

    def test_each_read_and_response_is_required(self):
        events, timing, qemu = sample()
        for i in range(len(events)):
            with self.assertRaises(ValueError):
                Probe(False).check_transcript(events[:i] + events[i + 1:], timing, qemu, 11)

    def test_late_guest_and_wrong_device_status_rejected(self):
        events, timing, qemu = sample()
        for bad in (qemu + "virtio_queue_notify late\n", qemu.replace("status 1", "status 0"),
                    qemu.replace("32768", "33280"), qemu.replace("(EIO)", "(success)")):
            with self.assertRaises(ValueError):
                Probe(False).check_transcript(events, timing, bad, 11)

    def test_restart_rejects_mutation_and_unstaged_image(self):
        events, timing, qemu = sample()
        with self.assertRaises(ValueError):
            Probe(True).check_transcript(events, timing, qemu, 11)
        with self.assertRaises(ValueError):
            Probe(False).check_media(events, timing, qemu, bytes(2097152), 11)
