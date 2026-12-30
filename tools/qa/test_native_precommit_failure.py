"""Negative controls for the post-barrier ordinary volume verifier."""

import errno
import unittest

from native_precommit_failure import (
    FAILED, PRECOMMIT_ERROR, PUBLISHED_RELEASE, READBACK_ERROR, RELEASE, Probe, check_published_reads,
)
import native_volume_release_failure as base


def sample():
    events = [dict(event="ready", bytes=2097152, readonly=False)]
    events.extend(dict(event="read", offset=lba * 512, length=512)
                  for lba in (*range(34), 4095, *range(4063, 4095), 64, 66, 65, 72))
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
    lines = []

    def submit(offset, size, op, fail=False):
        cookie = 0 if op == "2 (disconnect)" else 1
        lines.append(f"nbd_send_request {{ .from = {offset}, .len = {size}, .cookie = {cookie}, "
                     f".flags = 0x0, .type = {op} }}")
        if cookie:
            result = "5 (EIO)" if fail else "0 (success)"
            lines.append(f"nbd_receive_simple_reply {{ .error = {result}, cookie = 1 }}")

    for i, event in enumerate(e for e in events if e["event"] in ("request", "read", "precommit_eio")):
        if i:
            lines.extend(["virtio_queue_notify vdev"] * (2 if i == 1 else 1))
        error = event["event"] == "precommit_eio"
        op = {"write": "1 (write)", "flush": "3 (flush)"}.get(event.get("operation"), "0 (read)")
        submit(event["offset"], event["length"], op, error)
        if i:
            lines.append(f"virtio_blk_req_complete status {int(error)}")
    submit(0, 0, "3 (flush)", True)
    submit(0, 0, "3 (flush)", True)
    submit(0, 0, "2 (disconnect)")
    return events, timing, "\n".join(lines) + "\n"


def serial(reopen, postcommit=False):
    records = [
        base.BOOT_REGISTRY, base.ROUTE,
        b"BNIX_PCI_HOTPLUG_WINDOW kind=memory base=0000000081000000 end=0000000081100000",
        b"BNIX_PCI_HOTPLUG_WINDOW kind=prefetch base=000000c000000000 end=000000c000100000",
        base.HOTPLUG_READY,
        b"BNIX_STORAGE_DEVICE_CLAIM generation=1 bdf=01:00.0 vendor=1af4 device=1042 first=01 last=02 "
        b"memory_start=0000000081000000 memory_end=0000000081100000 "
        b"prefetch_start=000000c000000000 prefetch_end=000000c000100000 active=1",
        b"BNIX_STORAGE_GUARD_HEAP phase=allocate live_before=52864 live_after=53888 allocations_before=7 allocations_after=11",
        base.INIT_STARTED,
    ]
    if reopen:
        records.append(base.ORIGINAL)
    else:
        records.extend([READBACK_ERROR if postcommit else PRECOMMIT_ERROR, b"storage-rw-stage-failure-ok"])
    records.extend([b"init: native child reaped status=23", base.INIT_RETIRED])
    if reopen:
        records.extend([
            RELEASE + b"0 owners=0 descriptors=0",
            b"BNIX_STORAGE_NATIVE_WRITE_FILES owners=1 retired=1 archive_opens=0 persistent_opens=1 "
            b"persistent_read_bytes=600 persistent_written_bytes=0 retired_open=0 descriptors=0",
        ])
    else:
        records.extend([
            b"BNIX_STORAGE_NATIVE_EXIT_FAILURE recovery_required=1 owners=1 retired=1 "
            b"live_owners=0 live_descriptors=0 retired_open=1",
            RELEASE + b"1 owners=0 descriptors=0", base.PRIMARY,
        ])
    records.extend([
        b"BNIX_STORAGE_GUARD_HEAP phase=retire live_before=53760 live_after=52736 allocations_before=10 allocations_after=6",
        base.DEVICE_RELEASE,
    ])
    if reopen:
        records.extend([
            b"BNIX_STORAGE_NATIVE_SERVICE outcome=ready bdf=01:00.0 initial_generation=12 generation=12 "
            b"slot=1 previous_generation=7 root_lba=8 directories=1 files=1 file_bytes=600 "
            b"commits=0 writes=0 flushes=0 readonly=0 " + base.TEARDOWN, b"BNIX_BOOT_OK",
        ])
    else:
        records.extend([FAILED, b"BNIX_PANIC panicked at kernel/src/main.rs:187:45:", base.PANIC_MESSAGE])
    raw = b"\n".join(records) + b"\n"
    if reopen and postcommit:
        raw = raw.replace(RELEASE, PUBLISHED_RELEASE).replace(base.ORIGINAL, base.PUBLISHED)
        raw = raw.replace(b"initial_generation=12 generation=12 slot=1 previous_generation=7 root_lba=8 ",
                          b"initial_generation=13 generation=13 slot=0 previous_generation=12 root_lba=18 ")
    return raw


class PostcommitEvidence(unittest.TestCase):
    def test_reopened_pair_precedes_previous_then_current_inventory(self):
        pair = [64, 82, 65, 72]
        old = [72, 74, 73, 75]
        new = [82, 81, 73, 80]
        data = [78, 78, 79]
        suffix = pair + old + new
        check_published_reads(data + suffix)
        for invalid in (data + pair + new + old, data + pair + old + old,
                        data + old + new, [78, 79] + suffix, [78, 79, 78] + suffix,
                        data + [79] + suffix):
            with self.subTest(invalid=invalid), self.assertRaises(ValueError):
                check_published_reads(invalid)

    def test_only_correct_error_before_retirement(self):
        probe = Probe(False, postcommit=True)
        raw = serial(False, postcommit=True)
        before = raw.replace(READBACK_ERROR + b"\n", b"")
        probe.check_serial(raw)
        for bad in (before, raw.replace(READBACK_ERROR, READBACK_ERROR + b"\n" + READBACK_ERROR),
                    raw.replace(b"Request(Io)", b"Timeout"), raw.replace(b"READBACK_FAILURE", b"FLUSH_FAILURE"),
                    raw.replace(b"completed_flushes=1", b"completed_flushes=2"),
                    raw.replace(RELEASE, PUBLISHED_RELEASE), before + READBACK_ERROR + b"\n"):
            with self.assertRaises(ValueError):
                probe.check_serial(bad)
        with self.assertRaises(ValueError):
            Probe(False).check_serial(raw)

    def test_reopen_requires_new_payload_and_generation(self):
        probe = Probe(True, postcommit=True)
        old = serial(True)
        raw = serial(True, postcommit=True)
        probe.check_serial(raw)
        for bad in (old, raw.replace(base.PUBLISHED, base.ORIGINAL), raw.replace(PUBLISHED_RELEASE, RELEASE),
                    raw.replace(b"slot=0", b"slot=1"), raw.replace(b"previous_generation=12", b"previous_generation=7")):
            with self.assertRaises(ValueError):
                probe.check_serial(bad)

    def test_precommit_cannot_pass_as_final_readback(self):
        events, timing, qemu = sample()
        with self.assertRaises(ValueError):
            Probe(False, postcommit=True).check_transcript(events, timing, qemu, 11)


    def test_reopen_rejects_readback_receipts_even_after_boot(self):
        for postcommit in (False, True):
            raw = serial(True, postcommit)
            probe = Probe(True, postcommit)
            probe.check_serial(raw)
            for marker in (PRECOMMIT_ERROR, READBACK_ERROR):
                for bad in (raw.replace(base.INIT_STARTED, base.INIT_STARTED + b"\n" + marker),
                            raw + marker + b"\n", raw + marker):
                    with self.subTest(postcommit=postcommit, marker=marker), self.assertRaisesRegex(
                            ValueError, "checkpoint READ"):
                        probe.check_serial(bad)


class PrecommitEvidence(unittest.TestCase):
    def test_precommit_requires_one_exact_device_cause_before_retirement(self):
        probe = Probe(False)
        raw = serial(False)
        expected = (b"BNIX_STORAGE_NATIVE_READBACK_FAILURE phase=precommit completed_writes=5 "
                    b"completed_flushes=1 completed_commits=0 error=Request(Io)")
        self.assertIn(expected + b"\n", raw)
        probe.check_serial(raw)
        for replacement in (b"", READBACK_ERROR, expected + b"\n" + expected, expected + b"\n" + READBACK_ERROR,
                            expected.replace(b"Request(Io)", b"Request(Timeout)"),
                            expected.replace(b"Request(Io)", b'Control("native-precommit-read")'),
                            expected.replace(b"phase=precommit", b"phase=checkpoint"),
                            expected.replace(b"completed_writes=5", b"completed_writes=6"),
                            expected.replace(b"completed_flushes=1", b"completed_flushes=0"),
                            expected.replace(b"completed_commits=0", b"completed_commits=1"),
                            expected.replace(b"READBACK_FAILURE", b"FLUSH_FAILURE"), expected + b" extra=1"):
            with self.subTest(replacement=replacement), self.assertRaises(ValueError):
                probe.check_serial(raw.replace(expected, replacement))
        stripped = raw.replace(expected + b"\n", b"")
        with self.assertRaises(ValueError):
            probe.check_serial(stripped.replace(base.DEVICE_RELEASE, expected + b"\n" + base.DEVICE_RELEASE))
        with self.assertRaises(ValueError):
            Probe(False, postcommit=True).check_serial(raw)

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
                    qemu.replace("32768", "33280"), qemu.replace("(EIO)", "(success)"),
                    qemu.replace("1 (write)", "0 (read)", 1), qemu.split("\n", 4)[-1],
                    qemu.replace("virtio_blk_req_complete status 0\n", "", 1)):
            with self.assertRaises(ValueError):
                Probe(False).check_transcript(events, timing, bad, 11)

    def test_restart_rejects_mutation_and_unstaged_image(self):
        events, timing, qemu = sample()
        with self.assertRaises(ValueError):
            Probe(True).check_transcript(events, timing, qemu, 11)
        with self.assertRaises(ValueError):
            Probe(False).check_media(events, timing, qemu, bytes(2097152), 11)

    def test_serial_guard_deltas_and_retirement_order(self):
        for reopen in (False, True):
            probe = Probe(reopen)
            raw = serial(reopen)
            probe.check_serial(raw)
            for before, after in ((b"live_after=53888", b"live_after=53887"),
                                  (b"allocations_after=11", b"allocations_after=10"),
                                  (b"live_after=52736", b"live_after=52737"),
                                  (b"allocations_after=6", b"allocations_after=7")):
                with self.subTest(reopen=reopen, field=before), self.assertRaisesRegex(ValueError, "guard memory"):
                    probe.check_serial(raw.replace(before, after))
            retire = next(line for line in base.lines(raw) if b"phase=retire" in line) + b"\n"
            stripped = raw.replace(retire, b"")
            for marker in (RELEASE, base.DEVICE_RELEASE + b"\n"):
                misplaced = stripped.replace(marker, retire + marker if marker == RELEASE else marker + retire)
                with self.subTest(reopen=reopen, marker=marker), self.assertRaises(ValueError):
                    probe.check_serial(misplaced)

    def test_serial_rejects_conflicting_duplicate_verdicts(self):
        for reopen in (False, True):
            probe = Probe(reopen)
            raw = serial(reopen)
            probe.check_serial(raw)
            for prefix in (b"BNIX_STORAGE_VOLUME_RELEASE ", b"BNIX_STORAGE_NATIVE_SERVICE ",
                           b"BNIX_STORAGE_NATIVE_WRITE_FILES " if reopen else b"BNIX_STORAGE_NATIVE_EXIT_FAILURE "):
                line = next(record for record in base.lines(raw) if record.startswith(prefix))
                conflicting = line.replace(b"retired=1", b"retired=0").replace(b"owners=0", b"owners=2")
                conflicting = conflicting.replace(b"frames_restored=1", b"frames_restored=0")
                self.assertNotEqual(line, conflicting)
                with self.subTest(reopen=reopen, prefix=prefix), self.assertRaisesRegex(ValueError, "duplicate owner"):
                    probe.check_serial(raw.replace(line, conflicting + b"\n" + line))

    def test_restart_requires_original_report_and_zero_publication(self):
        probe = Probe(True)
        raw = serial(True)
        probe.check_serial(raw)
        for before, after in ((base.ORIGINAL, base.ORIGINAL[:-1] + b"!"),
                              (base.ORIGINAL, base.ORIGINAL * 2), (b"slot=1", b"slot=0"),
                              (b"generation=12 slot=", b"generation=13 slot="),
                              (b"commits=0", b"commits=1"), (b"writes=0", b"writes=1"),
                              (b"flushes=0", b"flushes=1"), (b"persistent_read_bytes=600", b"persistent_read_bytes=599"),
                              (b"BNIX_BOOT_OK", b"BNIX_PANIC unexpected\nBNIX_BOOT_OK")):
            with self.subTest(field=before[:24]), self.assertRaises(ValueError):
                probe.check_serial(raw.replace(before, after))
