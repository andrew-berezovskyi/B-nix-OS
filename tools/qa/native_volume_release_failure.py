#!/usr/bin/env python3
"""Replay an explicit ordinary RootFS WRITE or FLUSH error or deadline timeout and fresh read-only boot.

The source images must come from the ordinary storage-service and
storage-write-service builds. Both durable final barrier modes require the
published storage-reopen-service image. This test never addresses a host block device.
"""
import argparse
import errno
import hashlib
import json
import os
import stat
import re
import shutil
import subprocess
import sys
import time
from pathlib import Path

from durability_nbd import FLUSH_HOLD_NS, load_initial, timeout_marker
from flush_receipt import completion_end

TOOLS = Path(__file__).resolve().parent
SECTOR = 512
ORIGINAL_SHA = "084f456c1b64e466ca2fea39c20dbb8789f928e71477b91fcc6c6d2c1cb7faa8"
ORIGINAL = bytes((i * 17 + 0x42) % 256 for i in range(600))
PUBLISHED = ORIGINAL[:509] + b"BNIX-RANGE" + ORIGINAL[519:]
PUBLISHED_SHA = "f22720d80c30d8db5a1951048df7ecf93fbf4da5187584b4861ca72c9c91b3f0"
INITIAL_READY = b"BNIX_BOOT_SESSION_READY console=blocked"
INIT_STARTED = b"init: native userspace started"
INIT_RETIRED = b"BNIX_INIT_READY abi=1 exit=0 frames=restored"
RELEASE = b"BNIX_STORAGE_VOLUME_RELEASE generation=12 root_lba=8 root_crc=98ad1176 recovery_required="
PUBLISHED_RELEASE = b"BNIX_STORAGE_VOLUME_RELEASE generation=13 root_lba=18 root_crc=7c188996 recovery_required="
TEARDOWN = b"status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1"
FAILED = b"BNIX_STORAGE_WRITE_SERVICE outcome=failed reason=native-writable-boot callback_started=1 " + TEARDOWN
REOPENED = (b"BNIX_STORAGE_SERVICE outcome=ready bdf=01:00.0 generation=12 directories=1 "
            b"files=1 bytes=600 denied_reads=0 readonly=1 " + TEARDOWN)
PUBLISHED_REOPEN = (b"BNIX_STORAGE_SERVICE outcome=reopened bdf=01:00.0 generation=13 slot=0 root_lba=18 "
                    b"previous_generation=12 previous_root=8 file_bytes=600 range_bytes=10 readonly=1 " + TEARDOWN)
PRIMARY = b'BNIX_STORAGE_NATIVE_BOOT_FAILURE Memory(Control("native mounted volume requires recovery after normal init exit"))'
PANIC_MESSAGE = b"writable storage after admission: native-writable-boot"
BOOT_REGISTRY = b"BNIX_STORAGE_BOOT_REGISTRY first=01 last=02 observed_storage=0 verified=1"
ROUTE = b"BNIX_STORAGE_SERVICE_ROUTE primary=0 secondary=01 subordinate=02 empty=1"
HOTPLUG_READY = b"BNIX_PCI_HOTPLUG_READY bridge=00:06.0 bus=01 target=01:00.0"
DEVICE_CLAIM = b"BNIX_STORAGE_DEVICE_CLAIM "
DEVICE_RELEASE = b"BNIX_STORAGE_DEVICE_RELEASE generation=1 bdf=01:00.0 selector_restored=1 active=0"
TIMEOUT = 25  # The existing ordinary per-guest host deadline.
LIMIT = 256 * 1024


def require(condition, message):
    if not condition:
        raise ValueError(message)


def digest(data):
    return hashlib.sha256(data).hexdigest()


def file_digest(path):
    require(path.is_file() and not path.is_symlink(), f"expected regular file {path}")
    with path.open("rb") as source:
        return hashlib.file_digest(source, "sha256").hexdigest()


def select_initial(directory, expected_sha=None):
    """Select one verified pristine image from the standard generated output."""
    if expected_sha is None:
        expected_sha = ORIGINAL_SHA
    metadata = directory.lstat()
    require(stat.S_ISDIR(metadata.st_mode), "initial fixture output must be a real directory")
    candidates = []
    # The ordinary suite creates four disk-* directories. Permit a bounded
    # number of retained local runs. Reject unsafe candidates before reading.
    with os.scandir(directory) as entries:
        for index, entry in enumerate(entries):
            require(index < 512, "initial fixture output exceeds directory entry budget")
            if not entry.name.startswith("disk-"):
                continue
            require(len(candidates) < 32, "initial fixture output exceeds disk candidate budget")
            require(entry.is_dir(follow_symlinks=False), "initial fixture candidate must be a real directory")
            raw = Path(entry.path) / "write-probe.raw"
            info = raw.lstat()
            require(stat.S_ISREG(info.st_mode) and info.st_size == 4096 * SECTOR,
                    f"unexpected regular-file candidate geometry: {raw}")
            candidates.append(raw)
    selected = None
    pristine = None
    matches = 0
    for raw in sorted(candidates):
        data = load_initial(raw)
        require(len(data) == 4096 * SECTOR, "candidate geometry changed while selecting")
        if digest(data) == expected_sha:
            if pristine is not None:
                require(data == pristine, "matching candidate bytes disagree")
            else:
                selected, pristine = raw, data
            matches += 1
    require(matches > 0, "no exact original raw image in fixture output")
    return selected, pristine, len(candidates), matches


def lines(raw):
    return [line.removesuffix(b"\r") for line in raw.split(b"\n")[:-1]]


def ordered(records, markers):
    previous = -1
    for marker in markers:
        require(records.count(marker) == 1, f"missing or duplicate diagnostic: {marker!r}")
        position = records.index(marker)
        require(position > previous, f"out-of-order diagnostic: {marker!r}")
        previous = position


def device_claim(records):
    windows = [line for line in records if line.startswith(b"BNIX_PCI_HOTPLUG_WINDOW ")]
    require(len(windows) == 2, "expected exactly two ordinary bridge aperture records")
    bounds = []
    for kind, line in zip((b"memory", b"prefetch"), windows):
        match = re.fullmatch(rb"BNIX_PCI_HOTPLUG_WINDOW kind=" + kind
                             + rb" base=([0-9a-f]{16}) end=([0-9a-f]{16})", line)
        require(match and 0 < int(match[1], 16) < int(match[2], 16),
                "invalid exact ordinary bridge window")
        bounds.extend((match[1], match[2]))
    require(not (int(bounds[0], 16) < int(bounds[3], 16) and int(bounds[2], 16) < int(bounds[1], 16)),
            "overlapping exclusive ordinary bridge windows")
    claim = (DEVICE_CLAIM + b"generation=1 bdf=01:00.0 vendor=1af4 device=1042 first=01 last=02 "
             b"memory_start=%s memory_end=%s prefetch_start=%s prefetch_end=%s active=1" % tuple(bounds))
    require(sum(line.startswith(DEVICE_CLAIM.rstrip()) for line in records) == 1
            and sum(line.startswith(b"BNIX_STORAGE_DEVICE_RELEASE") for line in records) == 1,
            "expected one actual PCI claim and one retirement")
    ordered(records, [BOOT_REGISTRY, ROUTE, *windows, HOTPLUG_READY, claim, DEVICE_RELEASE])
    return claim


def check_failure(raw, expect_timeout=False, expect_write_error=False, expect_final_flush_error=False,
                  expect_late_final_success=False):
    records = lines(raw)
    claim = device_claim(records)
    require(sum((expect_timeout, expect_write_error, expect_final_flush_error, expect_late_final_success)) <= 1,
            "conflicting failure modes")
    expect_timeout = expect_timeout or expect_late_final_success
    samples = [line for line in records if line.startswith(b"BNIX_VIRTIO_POST_TIMEOUT")]
    require(len(samples) == int(expect_timeout), "unexpected post-timeout sample count")
    if expect_write_error:
        marker = b"BNIX_STORAGE_SCOPED_WRITE_FAILURE lba=15 completed_writes=1 completed_flushes=0 attempted_writes=2 poisoned=1 error=Request(Io)"
        require(sum(line.startswith(b"BNIX_STORAGE_SCOPED_WRITE_FAILURE ") for line in records) == 1,
                "expected exactly one typed staged WRITE failure")
        require(not any(line.startswith((b"BNIX_VIRTIO_FLUSH_TIMING ", b"BNIX_STORAGE_SCOPED_FLUSH_FAILURE "))
                        for line in records), "unexpected guest FLUSH after failed WRITE")
        check_terminal_failure(raw, records, claim, [marker, b"storage-rw-stage-failure-ok"])
        return
    error = b"Timeout" if expect_timeout else b"Request(Io)"
    marker = (b"BNIX_STORAGE_SCOPED_FLUSH_FAILURE phase=checkpoint completed_writes=6 completed_flushes=1 attempted_flushes=2 poisoned=1 error="
              if expect_final_flush_error or expect_late_final_success else
              b"BNIX_STORAGE_SCOPED_FLUSH_FAILURE phase=root completed_writes=5 completed_flushes=0 attempted_flushes=1 poisoned=1 error=") + error
    flush = [line for line in records if line.startswith(b"BNIX_VIRTIO_FLUSH_TIMING ")]
    require(len(flush) == 1, "expected exactly one actual terminal FLUSH observation")
    if expect_timeout:
        require(timeout_marker(raw) == flush[0], "FLUSH must report the exact outstanding deadline timeout")
        clocks = [line for line in records if line.startswith(b"BNIX_VIRTIO_FLUSH_CLOCK ")]
        require(len(clocks) == 1 and records.index(clocks[0]) < records.index(flush[0]),
                "expected one accepted clock calibration before the terminal deadline")
        clock = re.fullmatch(rb"BNIX_VIRTIO_FLUSH_CLOCK pit_divisor=11932 samples=(\d+),(\d+) deadline_ticks=(\d+)",
                             clocks[0])
        require(clock is not None, "invalid calibrated clock evidence")
        first, second, budget = map(int, clock.groups())
        small, large = sorted((first, second))
        begin = int(re.search(rb" begin_tsc=(\d+)", flush[0])[1])
        deadline = int(re.search(rb" deadline_tsc=Some\((\d+)\)", flush[0])[1])
        require(1_000_000 <= small <= 200_000_000 and large <= small + small // 4
                and budget == 25 * small and 0 < deadline - begin <= budget,
                "terminal deadline does not match the existing calibrated 250 ms budget")
        sample = re.fullmatch(
            rb"BNIX_VIRTIO_POST_TIMEOUT before_tsc=Some\((\d+)\) used=Some\((\d+)\) after_tsc=Some\((\d+)\)",
            samples[0])
        require(sample is not None, "invalid post-timeout observation")
        before, used, after = map(int, sample.groups())
        end = int(re.search(rb" end_tsc=Some\((\d+)\)", flush[0])[1])
        start_index = int(re.search(rb" used_start=(\d+)", flush[0])[1])
        require(end <= before <= after < 1 << 64 and used in (start_index, (start_index + 1) % 65536),
                "invalid post-timeout clock or queue advance")
        ordered(records, [flush[0], samples[0], marker])
    else:
        completion_end(flush[0].decode("ascii"), failed=True)
    check_terminal_failure(raw, records, claim, [flush[0], marker, b"storage-rw-flush-failure-ok"])


def check_terminal_failure(raw, records, claim, failure_markers, *, release=RELEASE, failed=FAILED):
    panics = [line for line in records if line.startswith(b"BNIX_PANIC ")]
    require(len(panics) == 1
            and re.fullmatch(rb"BNIX_PANIC panicked at kernel/src/main\.rs:\d+:\d+:", panics[0]) is not None
            and records.index(panics[0]) + 1 < len(records)
            and records[records.index(panics[0]) + 1] == PANIC_MESSAGE,
            "missing exact terminal ordinary storage panic")
    require(sum(line.startswith(b"BNIX_STORAGE_VOLUME_RELEASE") for line in records) == 1,
            "expected one logical volume retirement")
    ordered(records, [
        claim, INIT_STARTED, *failure_markers,
        b"init: native child reaped status=23", INIT_RETIRED,
        b"BNIX_STORAGE_NATIVE_EXIT_FAILURE recovery_required=1 owners=1 retired=1 live_owners=0 live_descriptors=0 retired_open=1",
        release + b"1 owners=0 descriptors=0", PRIMARY, DEVICE_RELEASE, failed, panics[0], PANIC_MESSAGE,
    ])
    require(not any(line.startswith((b"BNIX_STORAGE_NATIVE_FILES ", b"BNIX_STORAGE_NATIVE_WRITE_FILES ",
                                    b"BNIX_STORAGE_VOLUME_RELEASE_FAILURE ",
                                    b"BNIX_STORAGE_NATIVE_PRIMARY_FAILURE ",
                                    b"BNIX_STORAGE_WRITE_SERVICE outcome=ready"))
                    for line in records), "failed callback reported successful mounted owner")
    require(b"BNIX_BOOT_OK" not in records and b"storage-probe-failed" not in records
            and b"BNIX_EXCEPTION " not in raw, "unexpected success or exception in the failed guest")


def check_reopen(raw, published=False):
    records = lines(raw)
    claim = device_claim(records)
    release = PUBLISHED_RELEASE if published else RELEASE
    reopened = PUBLISHED_REOPEN if published else REOPENED
    payload = PUBLISHED if published else ORIGINAL
    require(sum(line.startswith(b"BNIX_STORAGE_VOLUME_RELEASE") for line in records) == 1,
            "expected one fresh logical volume retirement")
    ordered(records, [
        claim, INIT_STARTED, b"init: native child reaped status=23", INIT_RETIRED,
        release + b"0 owners=0 descriptors=0",
        b"BNIX_STORAGE_NATIVE_FILES owners=1 retired=1 archive_opens=0 persistent_opens=1 persistent_read_bytes=600 retired_open=0 descriptors=0",
        DEVICE_RELEASE, reopened, b"BNIX_BOOT_OK",
    ])
    require(raw.count(payload) == 1, "read-only reboot did not emit the exact expected report once")
    require(not any(line.startswith((b"BNIX_PANIC ", b"BNIX_EXCEPTION ",
                                    b"BNIX_STORAGE_NATIVE_EXIT_FAILURE ",
                                    b"BNIX_STORAGE_NATIVE_BOOT_FAILURE ",
                                    b"BNIX_STORAGE_VOLUME_RELEASE_FAILURE "))
                    for line in records), "unexpected reopened guest failure")


def check_requests(trace, readonly, timing=(), qemu_trace="", host_stop_ns=None, observed_timeout=None):
    requested = [event for event in trace if event["event"] == "request"]
    if readonly:
        require(not requested and not any(event["event"] in ("applied", "reply", "error_reply", "write_refused")
                                            for event in trace),
                "read-only restart issued a mutation request")
        require(any(event["event"] == "read" for event in trace), "read-only reboot had no actual device I/O")
        require(observed_timeout is None and not any(event["event"] in ("flush_hold_start", "flush_timeout_observed")
                                                    for event in timing), "unexpected timeout hold in read-only restart")
        return
    expected = [("write", (64 + lba) * SECTOR, SECTOR) for lba in range(14, 19)]
    expected.append(("flush", 0, 0))
    require([(e["operation"], e["offset"], e["length"]) for e in requested[:6]] == expected,
            "unexpected guest staged writes or failing barrier")
    require([e["ordinal"] for e in trace if e["event"] == "applied"] == [1, 2, 3, 4, 5],
            "the failed barrier must never apply staged data")
    require([e["ordinal"] for e in trace if e["event"] == "reply"] == [1, 2, 3, 4, 5],
            "unexpected successful mutation reply")
    errors = [e for e in trace if e["event"] == "error_reply"]
    require(errors == [
        {"event": "error_reply", "ordinal": ordinal, "operation": "flush",
         "errno": errno.EIO, "first_flush": int(ordinal == 6)}
        for ordinal in (6, 7, 8)
    ], "missing exact explicit guest and host-teardown FLUSH EIO replies")
    require(not any(e["event"] == "cut" for e in trace), "unexpected connection-cut fault")
    require(trace[-1]["event"] == "end" and trace[-1]["mutations"] == 8,
            "missing bounded completed session trace")

    # In this QEMU runtime the graceful host stop sends two backend FLUSH
    # requests after the device's only failed request has completed. Prove
    # those exact requests occurred after our host-stop boundary and produced
    # no device notification, completion, successful flush or write.
    require(len(requested) == 8 and all(e["operation"] == "flush"
            and e["offset"] == e["length"] == 0 for e in requested[6:]),
            "unexpected backend teardown mutation shape")
    require(host_stop_ns is not None and isinstance(host_stop_ns, int) and host_stop_ns > 0,
            "missing host-stop monotonic boundary")
    requests = [e for e in timing if e["event"] == "request"]
    require([e["ordinal"] for e in requests] == list(range(1, 9)),
            "missing one timing observation per NBD mutation")
    require(all(e["mono_ns"] < host_stop_ns for e in requests[:6])
            and all(e["mono_ns"] >= host_stop_ns for e in requests[6:]),
            "extra FLUSH not proven to occur after host stop")
    replies = [e for e in timing if e["event"] == "error_reply_end"]
    require([e["ordinal"] for e in replies] == [6, 7, 8]
            and replies[0]["mono_ns"] < host_stop_ns
            and all(e["mono_ns"] >= host_stop_ns for e in replies[1:])
            and all(reply["mono_ns"] >= requests[reply["ordinal"] - 1]["mono_ns"]
                    and reply["handle"] == requests[reply["ordinal"] - 1]["handle"]
                    and reply["errno"] == errno.EIO for reply in replies),
            "NBD EIO reply timing does not match the proven stop boundary")

    holds = [e for e in timing if e["event"] == "flush_hold_start"]
    observations = [e for e in timing if e["event"] == "flush_timeout_observed"]
    if observed_timeout is None:
        require(not holds and not observations, "unexpected delayed FLUSH in the explicit EIO mode")
    else:
        require(timeout_marker(observed_timeout + b"\n") == observed_timeout,
                "invalid guest timeout supplied to request oracle")
        require(len(holds) == len(observations) == 1, "expected one held FLUSH and observed timeout")
        hold, observation = holds[0], observations[0]
        start = [e for e in timing if e["event"] == "error_reply_start" and e["ordinal"] == 6]
        require(len(start) == 1 and all(e["ordinal"] == 6 and e["operation"] == "flush"
                and e["handle"] == requests[5]["handle"] for e in (hold, observation, start[0])),
                "timeout hold and release must identify the same first FLUSH request")
        require(observation["marker"] == observed_timeout.decode("ascii")
                and requests[5]["mono_ns"] <= hold["mono_ns"] < observation["mono_ns"]
                <= start[0]["mono_ns"] <= replies[0]["mono_ns"] < host_stop_ns
                and observation["mono_ns"] - hold["mono_ns"] <= FLUSH_HOLD_NS,
                "terminal guest timeout was not observed before releasing the held request")

    qemu = qemu_trace.splitlines()
    if observed_timeout is not None:
        sent = [i for i, line in enumerate(qemu) if line.startswith("nbd_send_request ")
                and " .type = 3 (flush)" in line]
        require(sent and not any(line.startswith("virtio_queue_notify ") for line in qemu[sent[0] + 1:]),
                "guest issued another queue notification after its held FLUSH")
    completions = [i for i, line in enumerate(qemu) if line.startswith("virtio_blk_req_complete ")]
    require(completions and qemu[completions[-1]].endswith(" status 1")
            and sum(qemu[i].endswith(" status 1") for i in completions) == 1,
            "missing one final actual guest device error completion")
    prefix, suffix = qemu[:completions[-1]], qemu[completions[-1] + 1:]
    require(sum(" .type = 3 (flush)" in line for line in prefix) == 1
            and sum(" .error = 5 (EIO)" in line for line in prefix) == 1,
            "unexpected guest FLUSH trace before final device completion")
    require(not any(line.startswith(("virtio_queue_notify ", "virtio_blk_req_complete ")) for line in suffix),
            "guest queued or completed a request after its terminal error")
    sends = [line for line in suffix if line.startswith("nbd_send_request ")]
    replies = [line for line in suffix if line.startswith("nbd_receive_simple_reply ")]
    require(len(sends) == 3 and all(" .type = 3 (flush)" in line for line in sends[:2])
            and " .type = 2 (disconnect)" in sends[2]
            and len(replies) == 2 and all(" .error = 5 (EIO)" in line for line in replies),
            "backend teardown must contain only two rejected FLUSHs and disconnect")


def check_write_requests(trace, timing, qemu_trace, host_stop_ns):
    requested = [event for event in trace if event["event"] == "request"]
    expected = [("write", 78 * SECTOR, SECTOR), ("write", 79 * SECTOR, SECTOR),
                ("flush", 0, 0), ("flush", 0, 0)]
    require([(e["operation"], e["offset"], e["length"]) for e in requested] == expected
            and [e["ordinal"] for e in requested] == [1, 2, 3, 4],
            "unexpected staged WRITE or teardown request order")
    require([e for e in trace if e["event"] == "applied"] ==
            [{"event": "applied", "ordinal": 1, "operation": "write", "durable": False}],
            "only the first sector may be staged; none may be durable")
    require([e for e in trace if e["event"] == "reply"] ==
            [{"event": "reply", "ordinal": 1, "operation": "write"}],
            "unexpected successful mutation reply")
    require([e for e in trace if e["event"] == "error_reply"] == [
        {"event": "error_reply", "ordinal": ordinal, "operation": operation,
         "errno": errno.EIO, "first_write": int(ordinal == 2)}
        for ordinal, operation in ((2, "write"), (3, "flush"), (4, "flush"))
    ], "missing exact WRITE failure and rejected teardown FLUSHs")
    require(not any(e["event"] in ("cut", "write_refused") for e in trace)
            and trace[-1]["event"] == "end" and trace[-1]["mutations"] == 4,
            "unexpected fault or incomplete bounded WRITE failure session")

    require(isinstance(host_stop_ns, int) and host_stop_ns > 0,
            "missing host-stop monotonic boundary")
    requests = [e for e in timing if e["event"] == "request"]
    require([e["ordinal"] for e in requests] == [1, 2, 3, 4]
            and [e["operation"] for e in requests] == ["write", "write", "flush", "flush"],
            "missing exact mutation timing")
    require(all(e["mono_ns"] < host_stop_ns for e in requests[:2])
            and all(e["mono_ns"] >= host_stop_ns for e in requests[2:]),
            "extra mutation not proven to be host teardown")
    done = [e for e in timing if e["event"] == "reply_end"]
    require(len(done) == 1 and done[0]["ordinal"] == 1 and done[0]["operation"] == "write"
            and done[0]["handle"] == requests[0]["handle"]
            and requests[0]["mono_ns"] <= done[0]["mono_ns"] <= requests[1]["mono_ns"],
            "first staged WRITE reply was not completed before the failing request")
    replies = [e for e in timing if e["event"] == "error_reply_end"]
    require([e["ordinal"] for e in replies] == [2, 3, 4]
            and replies[0]["mono_ns"] < host_stop_ns
            and all(e["mono_ns"] >= host_stop_ns for e in replies[1:])
            and all(reply["operation"] == requests[reply["ordinal"] - 1]["operation"]
                    and reply["mono_ns"] >= requests[reply["ordinal"] - 1]["mono_ns"]
                    and reply["handle"] == requests[reply["ordinal"] - 1]["handle"]
                    and reply["errno"] == errno.EIO for reply in replies),
            "failed WRITE or teardown reply timing differs")
    require(not any(e["event"] in ("flush_hold_start", "flush_timeout_observed", "fsync_start", "fsync_end")
                    for e in timing), "unexpected durability barrier or timeout hold")

    qemu = qemu_trace.splitlines()
    completions = [i for i, line in enumerate(qemu) if line.startswith("virtio_blk_req_complete ")]
    require(completions and qemu[completions[-1]].endswith(" status 1")
            and sum(qemu[i].endswith(" status 1") for i in completions) == 1,
            "missing one final actual guest WRITE error completion")
    prefix, suffix = qemu[:completions[-1]], qemu[completions[-1] + 1:]
    require(sum(" .type = 1 (write)" in line for line in prefix) == 2
            and not any(" .type = 3 (flush)" in line for line in prefix)
            and sum(" .error = 5 (EIO)" in line for line in prefix) == 1,
            "unexpected guest request trace before failed WRITE completion")
    require(not any(line.startswith(("virtio_queue_notify ", "virtio_blk_req_complete ")) for line in suffix),
            "guest queued or completed a request after its terminal WRITE error")
    sends = [line for line in suffix if line.startswith("nbd_send_request ")]
    replies = [line for line in suffix if line.startswith("nbd_receive_simple_reply ")]
    require(len(sends) == 3 and all(" .type = 3 (flush)" in line for line in sends[:2])
            and " .type = 2 (disconnect)" in sends[2]
            and len(replies) == 2 and all(" .error = 5 (EIO)" in line for line in replies),
            "backend teardown must contain only two rejected FLUSHs and disconnect")


def check_final_flush_requests(trace, timing, qemu_trace, host_stop_ns, observed_timeout=None):
    late = observed_timeout is not None
    acknowledged = 8 if late else 7
    expected = [("write", lba * SECTOR, SECTOR) for lba in range(78, 83)]
    expected.extend([("flush", 0, 0), ("write", 64 * SECTOR, SECTOR), ("flush", 0, 0),
                     ("flush", 0, 0), ("flush", 0, 0)])
    requested = [e for e in trace if e["event"] == "request"]
    require([(e["operation"], e["offset"], e["length"]) for e in requested] == expected
            and [e["ordinal"] for e in requested] == list(range(1, 11)),
            "unexpected ordered final publication or teardown requests")
    require([e for e in trace if e["event"] == "applied"] == [
        {"event": "applied", "ordinal": ordinal, "operation": operation, "durable": operation == "flush"}
        for ordinal, (operation, _, _) in enumerate(expected[:8], 1)
    ], "both actual barriers must be applied; no later mutation may be applied")
    require([e for e in trace if e["event"] == "reply"] == [
        {"event": "reply", "ordinal": ordinal, "operation": operation}
        for ordinal, (operation, _, _) in enumerate(expected[:acknowledged], 1)
    ], "unexpected successful acknowledgments for this final barrier mode")
    require([e for e in trace if e["event"] == "error_reply"] == [
        {"event": "error_reply", "ordinal": ordinal, "operation": "flush", "errno": errno.EIO,
         "first_final_flush": int(ordinal == 8)} for ordinal in range(acknowledged + 1, 11)
    ], "missing exact durable-final-FLUSH error and rejected teardown replies")
    require(not any(e["event"] in ("cut", "write_refused") for e in trace)
            and trace[-1]["event"] == "end" and trace[-1]["mutations"] == 10,
            "unexpected fault or incomplete bounded final-barrier session")

    require(isinstance(host_stop_ns, int) and host_stop_ns > 0,
            "missing host-stop monotonic boundary")
    requests = [e for e in timing if e["event"] == "request"]
    require([e["ordinal"] for e in requests] == list(range(1, 11))
            and [e["operation"] for e in requests] == [operation for operation, _, _ in expected],
            "missing exact mutation timing")
    require(all(e["mono_ns"] < host_stop_ns for e in requests[:8])
            and all(e["mono_ns"] >= host_stop_ns for e in requests[8:]),
            "extra mutation not proven to be host teardown")
    successful = [e for e in timing if e["event"] == "reply_end"]
    errors = [e for e in timing if e["event"] == "error_reply_end"]
    require([e["ordinal"] for e in successful] == list(range(1, acknowledged + 1))
            and [e["ordinal"] for e in errors] == list(range(acknowledged + 1, 11)),
            "unexpected successful or failed reply timing")
    for reply in [*successful, *errors]:
        request = requests[reply["ordinal"] - 1]
        require(reply["operation"] == request["operation"] and reply["handle"] == request["handle"]
                and request["mono_ns"] <= reply["mono_ns"], "reply does not match the actual request")
    final = successful[7] if late else errors[0]
    require(all(e["mono_ns"] <= requests[e["ordinal"]]["mono_ns"] for e in successful[:7])
            and final["mono_ns"] < host_stop_ns
            and all(e["mono_ns"] >= host_stop_ns for e in errors[-2:])
            and all(e["errno"] == errno.EIO for e in errors),
            "reply completion does not match the ordered transaction/stop boundary")
    starts = [e for e in timing if e["event"] == "fsync_start"]
    ends = [e for e in timing if e["event"] == "fsync_end"]
    require([e["ordinal"] for e in starts] == [6, 8] and [e["ordinal"] for e in ends] == [6, 8],
            "missing both completed real synchronization boundaries")
    for start, end, reply in zip(starts, ends, (successful[5], final)):
        request = requests[start["ordinal"] - 1]
        require(start["operation"] == end["operation"] == "flush"
                and start["handle"] == end["handle"] == request["handle"]
                and request["mono_ns"] <= start["mono_ns"] <= end["mono_ns"] <= reply["mono_ns"],
                "synchronization did not complete before its reply")
    starts = [e for e in timing if e["event"] in ("error_reply_start", "reply_start") and e["ordinal"] == 8]
    require(len(starts) == 1 and starts[0]["handle"] == requests[7]["handle"]
            and starts[0]["operation"] == "flush"
            and starts[0]["event"] == ("reply_start" if late else "error_reply_start")
            and (late or starts[0]["errno"] == errno.EIO)
            and ends[1]["mono_ns"] <= starts[0]["mono_ns"] <= final["mono_ns"],
            "final durable synchronization did not precede the expected reply")
    holds = [e for e in timing if e["event"] == "flush_hold_start"]
    observations = [e for e in timing if e["event"] == "flush_timeout_observed"]
    if late:
        require(timeout_marker(observed_timeout + b"\n") == observed_timeout
                and len(holds) == len(observations) == 1, "missing exact final timeout evidence")
        hold, observation = holds[0], observations[0]
        require(all(e["ordinal"] == 8 and e["operation"] == "flush" and e["handle"] == final["handle"]
                    for e in (hold, observation))
                and observation["marker"] == observed_timeout.decode("ascii")
                and ends[1]["mono_ns"] <= hold["mono_ns"] < observation["mono_ns"] <= starts[0]["mono_ns"]
                and observation["mono_ns"] - hold["mono_ns"] <= FLUSH_HOLD_NS,
                "terminal timeout must precede the successful reply on the same durable barrier")
    else:
        require(not holds and not observations, "unexpected timeout injection in completed-final-error mode")

    qemu = qemu_trace.splitlines()
    completions = [i for i, line in enumerate(qemu) if line.startswith("virtio_blk_req_complete ")]
    require(completions and qemu[completions[-1]].endswith(" status 0" if late else " status 1")
            and all(qemu[i].endswith(" status 0") for i in completions[:-1]),
            "unexpected final guest FLUSH completion status")
    prefix, suffix = qemu[:completions[-1]], qemu[completions[-1] + 1:]
    require(sum(" .type = 1 (write)" in line for line in prefix) == 6
            and sum(" .type = 3 (flush)" in line for line in prefix) == 2
            and sum(" .error = 5 (EIO)" in line for line in prefix) == int(not late),
            "unexpected guest request trace before final FLUSH completion")
    if late:
        sent = max(i for i, line in enumerate(prefix) if " .type = 3 (flush)" in line)
        after = prefix[sent + 1:]
        replies = [line for line in after if line.startswith("nbd_receive_simple_reply ")]
        require(len(replies) == 1 and " .error = 0 " in replies[0]
                and not any(line.startswith(("virtio_queue_notify ", "virtio_blk_req_complete ",
                                             "nbd_send_request ")) for line in after),
                "expected exactly one late QEMU success without further guest requests")
    # Cross-check the frontend independently of the backend journal. Counts
    # alone cannot distinguish a checkpoint write before the data barrier.
    mutations = []
    for line in prefix:
        if not line.startswith("nbd_send_request ") or " .type = 0 (read)" in line:
            continue
        fields = re.search(r"\.from = (\d+), \.len = (\d+), .*\.type = (?:1 \(write\)|3 \(flush\))", line)
        require(fields is not None, "unrecognized guest NBD mutation")
        mutations.append(("write" if " .type = 1 (write)" in line else "flush",
                          int(fields[1]), int(fields[2])))
    require(mutations == expected[:8], "QEMU publication order or sector range differs from backend")
    require(not any(line.startswith(("virtio_queue_notify ", "virtio_blk_req_complete ")) for line in suffix),
            "guest queued or completed a request after its terminal final-FLUSH error")
    sends = [line for line in suffix if line.startswith("nbd_send_request ")]
    replies = [line for line in suffix if line.startswith("nbd_receive_simple_reply ")]
    require(len(sends) == 3 and all(" .type = 3 (flush)" in line for line in sends[:2])
            and " .type = 2 (disconnect)" in sends[2]
            and len(replies) == 2 and all(" .error = 5 (EIO)" in line for line in replies),
            "backend teardown must contain only two rejected FLUSHs and disconnect")


def stop(process):
    if process.poll() is None:
        process.terminate()
        try:
            process.wait(timeout=5)
        except subprocess.TimeoutExpired:
            process.kill()
            process.wait(timeout=5)


def launch(args, folder, source, iso, cpu, readonly=False, *, precommit=None):
    folder.mkdir(mode=0o700)
    export = folder / "nbd"
    serial = folder / "guest.serial.log"
    qmp = folder / "qmp.sock"
    variables = folder / "vars.fd"
    shutil.copyfile(args.ovmf / "OVMF_VARS_4M.fd", variables)
    commands = [sys.executable, str(TOOLS / "durability_nbd.py"), "--initial", str(source),
                "--run-dir", str(export), "--timing"]
    if precommit is not None:
        require(not readonly, "the native precommit probe requires its own device contract")
        commands.append(precommit.mode)
    elif readonly:
        commands.append("--readonly")
    elif args.expect_late_final_success:
        commands.extend(["--delay-final-success", str(serial)])
    elif args.expect_final_flush_error:
        commands.append("--fail-final-flush-after-durable")
    elif args.expect_write_error:
        commands.append("--fail-second-write")
    elif args.expect_timeout:
        commands.extend(["--fail-first-flush-after-timeout", str(serial)])
    else:
        commands.append("--fail-first-flush")
    observed_timeout = None
    with ((folder / "nbd.log").open("xb") as nbd_log,
          (folder / "qemu.log").open("xb") as qemu_log,
          (folder / "qmp.log").open("xb") as qmp_log,
          serial.open("xb") as serial_log):
        server = subprocess.Popen(commands, stdout=nbd_log, stderr=nbd_log)
        guest = None
        started = None
        observed = False
        sent = 0
        try:
            deadline = time.monotonic() + 5
            while not (export / "export.sock").is_socket():
                require(server.poll() is None and time.monotonic() < deadline,
                        "NBD private socket did not become ready")
                time.sleep(0.01)
            drive = ("if=none,id=pci-probe,format=raw,cache=writeback,werror=report,rerror=report,"
                     f"{'readonly=on,' if readonly else ''}file=nbd:unix:{export / 'export.sock'}")
            events = folder / "qemu-trace-events.txt"
            events.write_text("virtio_queue_notify\nvirtio_blk_req_complete\n"
                              "nbd_send_request\nnbd_receive_simple_reply\nnbd_co_request_fail\n")
            qemu = [args.qemu, "-machine", "q35", "-accel", "tcg", "-cpu", cpu,
                    "-m", "256", "-smp", "1", "-nic", "none", "-display", "none",
                    "-monitor", "none", "-no-reboot", "-vga", "std",
                    "-drive", f"if=pflash,format=raw,unit=0,readonly=on,file={args.ovmf / 'OVMF_CODE_4M.fd'}",
                    "-drive", f"if=pflash,format=raw,unit=1,file={variables}",
                    "-cdrom", str(iso),
                    "-device", "pcie-root-port,id=p416rp,bus=pcie.0,addr=0x6,slot=6,chassis=6,bus-reserve=1,mem-reserve=1M,pref64-reserve=1M",
                    "-drive", drive, "-qmp", f"unix:{qmp},server=on,wait=off",
                    "-trace", f"events={events},file={folder / 'qemu.trace'}",
                    "-serial", "stdio"]
            started = time.monotonic()
            guest = subprocess.Popen(qemu, stdin=subprocess.PIPE, stdout=serial_log, stderr=qemu_log)
            helper = subprocess.run(
                [sys.executable, str(TOOLS / "pci-hotplug.py"), "--socket", str(qmp),
                 "--serial", str(serial), "--attach", "true", "--queue-size", "8", "--timeout", "20"],
                stdout=qmp_log, stderr=qmp_log, timeout=22,
            )
            require(helper.returncode == 0, f"ordinary QMP attach exit={helper.returncode}")
            if precommit is not None:
                inputs = precommit.inputs()
            else:
                expected_payload = PUBLISHED if args.expect_final_flush_error else ORIGINAL
                inputs = ([(INITIAL_READY, b"cat /mnt/rootfs/report\r"),
                           (expected_payload.rsplit(b"\n", 1)[-1] + b"bnix> ", b"exit 23\r")]
                          if readonly else [(INITIAL_READY, b"rw-stage-failure\r" if args.expect_write_error
                                             else b"rw-flush-failure\r")])
            next_line = 0
            while time.monotonic() - started < TIMEOUT:
                require(guest.poll() is None, f"unexpected autonomous ordinary guest exit={guest.returncode}")
                with serial.open("rb") as source_log:
                    raw = source_log.read(LIMIT + 1)
                require(len(raw) <= LIMIT, "guest serial exceeds finite test budget")
                records = lines(raw)
                if sent < len(inputs):
                    required, command = inputs[sent]
                    # The interactive prompt is intentionally unterminated
                    # until the next input. Complete diagnostics below still
                    # require newline-terminated records.
                    input_records = records + [raw.rsplit(b"\n", 1)[-1].removesuffix(b"\r")]
                    try:
                        index = input_records.index(required, next_line)
                    except ValueError:
                        pass
                    else:
                        guest.stdin.write(command)
                        guest.stdin.flush()
                        sent += 1
                        next_line = index + 1
                if b"storage-probe-failed" in records or b"BNIX_EXCEPTION " in raw:
                    raise ValueError("ordinary probe or CPU fault")
                terminal = any(line.startswith(b"BNIX_PANIC ") for line in records[:-1])
                ready = b"BNIX_BOOT_OK" in records
                if terminal or ready:
                    require(sent == len(inputs), "guest terminated before expected input")
                    if precommit is not None:
                        precommit.check_serial(raw)
                    elif readonly:
                        check_reopen(raw, published=args.expect_final_flush_error or args.expect_late_final_success)
                    else:
                        check_failure(raw, args.expect_timeout, args.expect_write_error, args.expect_final_flush_error,
                                      args.expect_late_final_success)
                        if args.expect_timeout or args.expect_late_final_success:
                            observed_timeout = timeout_marker(raw)
                    observed = True
                    break
                time.sleep(0.05)
            require(observed, "ordinary guest did not reach exact terminal verdict before existing deadline")
            require(guest.poll() is None, "ordinary guest exited instead of waiting for host stop")
        finally:
            host_stopped = guest is not None and guest.poll() is None
            host_stop_ns = time.monotonic_ns() if host_stopped else None
            if guest is not None:
                stop(guest)
            try:
                server.wait(timeout=5)
            except subprocess.TimeoutExpired:
                stop(server)
            with (folder / "host-stop.json").open("x", encoding="utf-8") as record:
                json.dump({"terminal_observed": observed, "host_stopped": host_stopped,
                           "before_stop_mono_ns": host_stop_ns}, record)
                record.write("\n")
            with (folder / "result.txt").open("x", encoding="utf-8") as result:
                print(f"terminal_observed={int(observed)} host_stopped={int(host_stopped)} qemu_exit={guest.returncode if guest else None} "
                      f"nbd_exit={server.returncode} inputs={sent} elapsed={time.monotonic() - started:.2f}s"
                      if started is not None else "guest_not_started", file=result)
        require(server.returncode == 0, "NBD export did not end cleanly")
    trace = [json.loads(line) for line in (export / "trace.jsonl").read_text().splitlines()]
    timing = [json.loads(line) for line in (export / "timing.jsonl").read_text().splitlines()]
    qemu_trace = (folder / "qemu.trace").read_text()
    if precommit is not None:
        durable = export / "durable.raw"
        precommit.check_media(trace, timing, qemu_trace, load_initial(durable), host_stop_ns)
        return durable
    if (args.expect_final_flush_error or args.expect_late_final_success) and not readonly:
        check_final_flush_requests(trace, timing, qemu_trace, host_stop_ns, observed_timeout)
    elif args.expect_write_error and not readonly:
        check_write_requests(trace, timing, qemu_trace, host_stop_ns)
    else:
        check_requests(trace, readonly, timing, qemu_trace, host_stop_ns, observed_timeout)
    durable = export / "durable.raw"
    expected_digest = PUBLISHED_SHA if args.expect_final_flush_error or args.expect_late_final_success else ORIGINAL_SHA
    require(digest(load_initial(durable)) == expected_digest, "durable image differs from expected full media")
    return durable


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--write-iso", required=True, type=Path)
    parser.add_argument("--read-iso", required=True, type=Path)
    initial = parser.add_mutually_exclusive_group(required=True)
    initial.add_argument("--initial", type=Path, help="exact known original disposable raw file")
    initial.add_argument("--initial-dir", type=Path, help="scan bounded generated storage-write-service fixture directories")
    parser.add_argument("--run-dir", required=True, type=Path)
    parser.add_argument("--ovmf", type=Path, default=Path("/usr/share/OVMF"))
    parser.add_argument("--cpu", choices=("qemu64", "max"), action="append")
    fault = parser.add_mutually_exclusive_group()
    fault.add_argument("--expect-timeout", action="store_true",
                       help="hold the first FLUSH reply until the ordinary guest observes its existing deadline")
    fault.add_argument("--expect-write-error", action="store_true",
                       help="reject the second staged WRITE with a completed I/O error")
    fault.add_argument("--expect-final-flush-error", action="store_true",
                       help="sync final FLUSH, return EIO, and require the published read-only reopen ISO")
    fault.add_argument("--expect-late-final-success", action="store_true",
                       help="hold the durable final success until guest timeout, then reopen the published image")
    args = parser.parse_args()
    try:
        args.qemu = shutil.which("qemu-system-x86_64")
        require(args.qemu, "QEMU is required")
        args.run_dir = args.run_dir.absolute()
        require(len(str(args.run_dir).encode()) < 65, "use a short private Linux evidence path for UNIX sockets")
        for path in (args.write_iso, args.read_iso, args.ovmf, args.run_dir):
            require("," not in str(path) and "\n" not in str(path), "unsupported QEMU path characters")
        if args.initial_dir is not None:
            selected, source, candidates, matches = select_initial(args.initial_dir)
        else:
            selected, source, candidates, matches = args.initial, load_initial(args.initial), 1, 1
        require(len(source) == 4096 * SECTOR and digest(source) == ORIGINAL_SHA,
                "initial ordinary tag0x38 fixture identity differs")
        images = {args.write_iso: file_digest(args.write_iso), args.read_iso: file_digest(args.read_iso)}
        args.run_dir.mkdir(mode=0o700)
        pristine = args.run_dir / "initial.raw"
        with pristine.open("xb") as output:
            output.write(source)
        with (args.run_dir / "inputs.json").open("x") as output:
            json.dump({"initial_sha256": ORIGINAL_SHA, "expected_failure": ("final-flush-late-success" if args.expect_late_final_success else
                                            "final-flush-durable-eio" if args.expect_final_flush_error else
                                            "write-eio" if args.expect_write_error else
                                            "deadline" if args.expect_timeout else "eio"),
                       "initial_selected_path": str(selected), "initial_candidates": candidates,
                       "initial_matching_candidates": matches,
                       "iso_sha256": {str(path): value for path, value in images.items()}}, output, indent=2)
            output.write("\n")
        for cpu in args.cpu or ("qemu64", "max"):
            durable = launch(args, args.run_dir / f"{cpu}-failure", pristine, args.write_iso, cpu, False)
            launch(args, args.run_dir / f"{cpu}-reopen", durable, args.read_iso, cpu, True)
            failure = ("durable final FLUSH with late success after timeout" if args.expect_late_final_success else
                       "durable final FLUSH with explicit EIO acknowledgment" if args.expect_final_flush_error else
                       "explicit staged WRITE EIO" if args.expect_write_error else
                       "outstanding FLUSH deadline timeout" if args.expect_timeout else "explicit FLUSH EIO")
            print(f"PASS {cpu} {failure}, poisoned retirement and immutable fresh reopen", flush=True)
        require(all(file_digest(path) == value for path, value in images.items())
                and digest(load_initial(pristine)) == ORIGINAL_SHA
                and digest(load_initial(selected)) == ORIGINAL_SHA,
                "source ISO or pristine raw fixture changed")
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        print(f"native-volume-release-failure: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
