#!/usr/bin/env python3
"""Offline BNIX streaming, unlink or native evidence. Exit 0 means analysis completed only.

Use --fixture native-multi for one ordinary native-multi guest. Specify its
own disk explicitly when known. Use --fixture native-restart --step 1..8
for one boot with fresh counters. A raw snapshot must belong to that step,
not to a later guest reusing the same disk. Use --unlink-dir for an unlink
pair, or supply the phase-specific serial and optionally its result, QEMU log
and disposable write-probe.raw. Use --phase reopen for a fresh read-only boot.
The plain text QEMU backend has no common clock with the guest. A status-only
completion can be consistent with a block barrier. virtqueue_flush traces the
publication path. It cannot establish guest index visibility or durability.
"""

import argparse
from collections import Counter
from contextlib import contextmanager
import hashlib
import json
import os
from pathlib import Path
import re
import stat
import sys

import nested_create_media

SECTOR = 512
FIRST = 2048
DATA = FIRST + 66769
SECTORS = 65536
ROOT_WRITES = SECTORS + 3
DISK_SIZE = 143360 * SECTOR
UNLINK_SIZE = 4096 * SECTOR

# One healthy native-multi boot edits the same fixture eight times. These
# single-sector writes are partition-relative, including the final slot write
# in each row. Untyped status-only requests belong just before and after it.
NATIVE_STEPS = (
    ("create-work", (16, 14, 15, 17, 0)),
    ("write-hello", (2, 3, 4, 5, 1)),
    ("mkdir-folder", (8, 6, 7, 9, 0)),
    ("patch-range", (15, 16, 17, 18, 19, 1)),
    ("rename-work", (4, 5, 0)),
    ("create-trash", (22, 20, 21, 23, 1)),
    ("unlink-trash", (24, 25, 26, 0)),
    ("rmdir-folder", (2, 3, 4, 1)),
)
# Generation 12 pristine and the eight pinned whole-file RESTART_DIGESTS
# from xtask/src/vm/production.rs. A byte observation is not an acknowledgment.
NATIVE_DIGESTS = (
    "716f42d060f3ded8518602e7ba530fe74eddd256aa65d5395b0da0b6d60994df",
    "78438914cb49bf34f752b66494669d2d01ad012a0b4678b78adf6f0910afdb0a",
    "4f8efec6d77b9e34867d5fdbfe936d774a7381660630c0ab09ed188d80d1d4d5",
    "aed47bd4c308d4e829967e78b66a42e0af41c8b59edf61a9cb99182af4a23871",
    "91b8a682ea0571c0c9a0016a3f6f3e970d793b76ef66506d3992d3109259633a",
    "9b169321680aa49a5732ae1477104b8681cb55175a831358f876e04c6eb34157",
    "41668c471de228fb50b96e6124f62cf5f2852a59a258aca332184806adf22d5f",
    "b47e8b0079399b5320bae5c5c6bdeaf8099426199e5fe87bb1e1d1adf4da044e",
    "4b6f498b823752e06fbdcf805d05679cfb73d17a218f672051ad613723739e4f",
)

# Generation 18 plus exactly the three unlink stage sectors (88..90)
# from generation 19, before publishing sector 64. Neither slot was changed.
STAGED_SEVENTH = "1d6df29f7865fa85f2e98d5f445f599e0cb88ed4a2147b793ebe551483d0f76c"


def native_plan(fixture, step):
    """Use global generations but count writes, publications and commits per boot."""
    if fixture == "native-restart":
        if step not in range(1, 9):
            raise ValueError("native-restart needs a single --step 1..8")
        rows = (step,)
    elif step is not None:
        raise ValueError("--step applies only to native-restart")
    elif fixture == "native-multi":
        rows = range(1, 9)
    elif fixture == "native-nested-dir":
        writes = [81, 79, 80, 82, 83, 64, 84, 85, 86, 87, 65]
        return writes, {
            count: dict(operation=("nested-mkdir", "nested-rmdir")[index // 2],
                        phase=("root", "checkpoint")[index % 2],
                        completed_commits=index // 2, completed_flushes=index,
                        attempted_generation=13 + index // 2)
            for index, count in enumerate((5, 6, 10, 11))
        }
    elif fixture == "native-nested-create":
        # Empty file inode, leaf, parent, index, root and slot zero.
        boundary = {"operation": "nested-create", "completed_commits": 0,
                    "attempted_generation": 13}
        return [81, 79, 80, 82, 83, 64], {
            5: dict(boundary, phase="root", completed_flushes=0),
            6: dict(boundary, phase="checkpoint", completed_flushes=1),
        }
    else:
        return (), {}
    writes, plan = [], {}
    for commits, number in enumerate(rows):
        operation, row = NATIVE_STEPS[number - 1]
        writes.extend(64 + sector for sector in row)
        for index, phase in enumerate(("root", "checkpoint")):
            plan[len(writes) - 1 + index] = {
                "operation": operation, "phase": phase, "completed_commits": commits,
                "completed_flushes": commits * 2 + index, "attempted_generation": 12 + number}
    return writes, plan


def restart_identity(step, phase, serial, report):
    """Do not attribute named evidence from another job or generation to this boot."""
    prefix = f"native-restart-{step}-{phase}-"
    for job in re.findall(r"^(?:PASS|FAIL) (\S+)", report, re.M):
        if job.startswith("native-") and job not in (prefix + "max", prefix + "qemu64"):
            raise ValueError("runner job disagrees with restart step or phase")
    for line in serial.splitlines():
        if line.startswith(("BNIX_STORAGE_NATIVE_SERVICE outcome=ready ",
                            "BNIX_STORAGE_SERVICE outcome=native-reopened ")):
            commit = line.startswith("BNIX_STORAGE_NATIVE_SERVICE ")
            fields = dict(word.split("=", 1) for word in line.split() if "=" in word)
            if commit != (phase == "commit") or fields.get("generation") != str(12 + step):
                raise ValueError("service marker disagrees with restart step or phase")
            if commit:
                expected = {"initial_generation": 11 + step, "commits": 1,
                            "writes": len(NATIVE_STEPS[step - 1][1]), "flushes": 2}
                if any(fields.get(k) != str(v) for k, v in expected.items()):
                    raise ValueError("service counters disagree with one restart commit")
        if line.startswith("BNIX_STORAGE_VOLUME_RELEASE "):
            expected = 11 + step if " recovery_required=1 " in line else 12 + step
            if f"generation={expected}" not in line.split():
                raise ValueError("released generation disagrees with restart step")


@contextmanager
def regular(path, maximum):
    """Open only retained regular evidence, never a disk endpoint."""
    info = path.lstat()
    if not stat.S_ISREG(info.st_mode) or info.st_size > maximum:
        raise ValueError(f"expected a bounded regular file: {path}")
    with os.fdopen(os.open(path, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK), "rb") as file:
        pinned = os.fstat(file.fileno())
        if not stat.S_ISREG(pinned.st_mode) or not os.path.samestat(info, pinned):
            raise ValueError(f"evidence changed while opening: {path}")
        yield file
        end = os.fstat(file.fileno())
        if (end.st_size, end.st_mtime_ns) != (info.st_size, info.st_mtime_ns):
            raise ValueError(f"evidence changed while reading: {path}")


def post_timeout(lines, deadline):
    """Describe the single later sample without changing the terminal verdict."""
    samples = [i for i, line in enumerate(lines) if line.startswith("BNIX_VIRTIO_POST_TIMEOUT")]
    if not samples:
        return {"state": "absent"}
    invalid = {"state": "inconsistent"}
    if not deadline or len(samples) != 1 or not samples[0] or lines[samples[0] - 1] != deadline:
        return invalid
    match = re.fullmatch(
        r"BNIX_VIRTIO_POST_TIMEOUT before_tsc=Some\(([0-9]{1,20})\) "
        r"used=Some\(([0-9]{1,5})\) after_tsc=Some\(([0-9]{1,20})\)", lines[samples[0]])
    if not match:
        return invalid
    before, used, after = map(int, match.groups())
    end = int(re.search(r" end_tsc=Some\((\d+)\)", deadline)[1])
    initial = int(re.search(r" used_start=(\d+) ", deadline)[1])
    if not (end <= before <= after < 1 << 64 and initial < 65536
            and used in (initial, (initial + 1) % 65536)):
        return invalid
    return {"state": "unchanged" if used == initial else "advanced-once",
            "before_tsc": before, "after_tsc": after, "used": used, "used_start": initial}


def guest(serial, report, phase, fixture="streaming", step=None):
    """Keep launcher cutoff and guest barrier failure as independent facts."""
    host = re.fullmatch(r"timeout after [0-9]+(?:\.[0-9]+)?s", report.strip())
    errors = re.findall(
        r"^Streaming write: AfterStage \{ error: Publish\(Device \{ phase: "
        r"(RootFlush|CheckpointFlush), error: ([A-Za-z]+(?:\([A-Za-z]+\))?) \}\), "
        r"completed_data_blocks: ([0-9]+) \}$", serial, re.M
    )
    prefix = "Streaming write: AfterStage "
    marker = "BNIX_VIRTIO_STREAMING "
    operation = phase
    if fixture == "unlink":
        # The failure line names the operation family only. Select this mode
        # from the unlink job evidence, never infer it from a timeout.
        prefix = "Namespace edit: Publish("
        marker = "BNIX_VIRTIO_NAMESPACE_EDIT "
        operation = "unlink" if phase == "commit" else "unlink-reopen"
        errors = re.findall(
            r"^Namespace edit: Publish\(Device \{ phase: (RootFlush|CheckpointFlush), "
            r"error: ([A-Za-z]+(?:\([A-Za-z]+\))?) \}\)$", serial, re.M
        )
    _, plan = native_plan(fixture, step)
    native = bool(plan)
    if step is not None:
        restart_identity(step, phase, serial, report)
    if native:
        prefix = "BNIX_STORAGE_NATIVE_FLUSH_FAILURE "
        marker = "BNIX_STORAGE_NATIVE_SERVICE " if phase == "commit" else "BNIX_STORAGE_SERVICE "
        if fixture in ("native-nested-create", "native-nested-dir"):
            job = fixture + "-" + ("reopen-" if phase == "reopen" else "")
            for label in re.findall(r"^(?:PASS|FAIL) (\S+)", report, re.M):
                if label not in (job + "max", job + "qemu64"):
                    raise ValueError("runner disagrees with nested operation phase")
            if phase == "commit":
                marker = ("BNIX_STORAGE_NESTED_CREATE_SERVICE " if fixture == "native-nested-create"
                          else "BNIX_STORAGE_NATIVE_NESTED_DIR_SERVICE ")
        errors = re.findall(
            r"^BNIX_STORAGE_NATIVE_FLUSH_FAILURE phase=(root|checkpoint) completed_writes=([0-9]{1,20}) "
            r"completed_flushes=([0-9]{1,20}) completed_commits=([0-9]{1,20}) error=(\S+)$", serial, re.M
        )
    timings = [line for line in serial.splitlines()
               if line.startswith("BNIX_VIRTIO_FLUSH_TIMING ")]
    deadlines = []
    for line in timings:
        match = re.fullmatch(
            r"BNIX_VIRTIO_FLUSH_TIMING begin_tsc=([0-9]{1,20}) end_tsc=Some\(([0-9]{1,20})\) "
            r"polls=([0-9]{1,10}) used_start=([0-9]{1,5}) used_last=Some\(([0-9]{1,5})\) "
            r"status=None result=Timeout deadline_tsc=Some\(([0-9]{1,20})\) "
            r"timeout=Some\(Deadline\) deadline_resampled=1", line
        )
        if match:
            start, end, polls, used, last, deadline = map(int, match.groups())
            # notify_and_wait can still observe the deadline on the final watchdog poll.
            if start < deadline <= end < 2**64 and 0 < polls <= 1 << 24 and used == last < 2**16:
                deadlines.append(line)
    barriers = [error[0] for error in errors]
    contradiction = bool(errors and (phase != "commit" or len(errors) != 1
                                     or (fixture == "streaming" and int(errors[0][2]) != SECTORS)))
    if native:
        lines = serial.splitlines()
        contradiction = sum(line.startswith(prefix) for line in lines) != len(errors)
        if errors:
            kind, count, flushes, commits, error = errors[0]
            boundary = plan.get(int(count))
            contradiction |= (len(errors) != 1 or phase != "commit" or not boundary
                              or (kind, int(flushes), int(commits)) != (
                                  boundary["phase"], boundary["completed_flushes"], boundary["completed_commits"])
                              or "BNIX_BOOT_OK" in lines
                              or any(line in ("storage-rw-native-ok", "storage-rw-nested-dir-ok",
                                              "storage-rw-nested-create-ok") for line in lines)
                              or any(line.startswith(marker + "outcome=ready ") for line in lines))
            errors = [(kind, error)]
    token = f" phase={operation} "
    if native:
        token = " outcome=ready " if phase == "commit" else " outcome=native-reopened "
        if phase == "reopen" and fixture == "native-nested-create":
            token = " outcome=nested-create-reopened "
        if phase == "reopen" and fixture == "native-nested-dir":
            token = " outcome=native-nested-dir-reopened "
    if contradiction:
        result = "inconsistent-guest-evidence"
    elif errors:
        result = "guest-publication-error"
        if (errors[0][1] == "Timeout" and len(deadlines) == 1 and timings[-1] == deadlines[0]
                and serial.index(deadlines[0]) < serial.index(prefix)):
            result = "guest-barrier-deadline"
    elif host:
        result = "host-cutoff"
    elif any(line.startswith(marker) and token in line for line in serial.splitlines()):
        result = "guest-marker-observed"
    else:
        result = "unclassified"
    verdict = {"classification": result, "runner": report.strip(), "host_cutoff": bool(host),
               "guest_barriers": barriers, "guest_errors": errors,
               "flush_timing": timings, "boot_ok": "BNIX_BOOT_OK" in serial.splitlines(),
               "panic": "BNIX_PANIC " in serial, "streaming_marker": any(
                   line.startswith("BNIX_VIRTIO_STREAMING ") for line in serial.splitlines())}

    verdict["post_timeout"] = post_timeout(
        serial.splitlines(), deadlines[0] if result == "guest-barrier-deadline" else None)
    if native and errors and not contradiction:
        verdict["native_barrier"] = dict(boundary, completed_writes=int(count),
                                        ordinal=int(flushes) + 1)
        if result == "guest-barrier-deadline":
            verdict["native_barrier"]["used_start"] = int(
                re.search(r" used_start=(\d+) ", deadlines[0])[1])
    return verdict


class DeadlineUART:
    """Match the exact complete guest report in QEMU 8.2.2 serial_write events."""

    def __init__(self, observation):
        self.expected = None
        self.sample = None
        self.sample_count = 0
        self.sample_end = None
        self.previous_deadline = False
        if observation and observation["classification"] == "guest-barrier-deadline":
            self.expected = observation["flush_timing"][-1].encode("ascii")
            post = observation.get("post_timeout", {})
            if post.get("state") in ("unchanged", "advanced-once"):
                self.sample = (
                    f"BNIX_VIRTIO_POST_TIMEOUT before_tsc=Some({post['before_tsc']}) "
                    f"used=Some({post['used']}) after_tsc=Some({post['after_tsc']})"
                ).encode("ascii")
        self.divisor_latch = False
        self.invalid = False
        self.buffer = bytearray()
        self.matches = []
        self.start = None

    def write(self, line, number):
        if not self.expected or self.invalid:
            return
        match = re.fullmatch(r"serial_write write addr 0x0([0-7]) val 0x([0-9a-fA-F]{2})", line)
        if not match:
            self.invalid = True
            return
        offset, value = int(match[1]), int(match[2], 16)
        if offset == 3:
            self.divisor_latch = bool(value & 0x80)
        if offset != 0 or self.divisor_latch:
            return
        if not self.buffer:
            self.start = number
        if value == 10:
            row = self.buffer.removesuffix(b"\r")
            if row.startswith(b"BNIX_VIRTIO_POST_TIMEOUT"):
                self.sample_count += 1
                if self.previous_deadline and row == self.sample:
                    self.sample_end = number
            self.previous_deadline = row == self.expected
            if self.previous_deadline:
                self.matches.append(self.start)
            self.buffer.clear()
        elif len(self.buffer) <= len(self.expected) + 1:
            self.buffer.append(value)

    def correlate(self, requests, observation, invalid, root_writes):
        # Compare trace line numbers only. Neither host/guest clock alignment
        # nor an earlier host event establishes what the guest saw in time.
        evidence = {"ordering": "indeterminate", "later_events": {}}
        if not self.expected or self.invalid or len(self.matches) != 1 or invalid:
            return evidence
        first = self.matches[0]
        phase = observation["guest_barriers"][0]
        count = observation.get("native_barrier", {}).get(
            "completed_writes", root_writes + int(phase == "CheckpointFlush"))
        evidence.update(first_byte_line=first, barrier=phase)
        for request in requests:
            if request["after_writes"] != count:
                continue
            later = {name: n for name, n in request["events"].items() if n > first}
            if later:
                evidence.update(ordering="event-logged-after-report-start", later_events=later)
                if self.sample_end is not None and self.sample_count == 1:
                    evidence.update(sample_end_line=self.sample_end, after_sample={
                        name: n for name, n in later.items() if n > self.sample_end
                    })
        return evidence


HOST_STAMP = re.compile(r"[0-9]{1,20}@([0-9]{1,20})\.([0-9]{6}):")
CLOCK_EVENTS = ("virtio_queue_notify", "thread_pool_submit", "thread_pool_complete",
                "virtio_blk_req_complete", "virtqueue_fill", "virtqueue_flush")


def trace_requests(lines, phase, observation=None, fixture="streaming", step=None):
    """Follow one serial VirtIO request at a time from notification to publication."""
    # Unlink stages leaf, inode index and root at relative LBAs 14..16
    # before publishing slot zero of the partition beginning at LBA 64.
    data_lba, root_writes, slot = (78, 3, 64) if fixture == "unlink" else (DATA, ROOT_WRITES, FIRST)
    schedule, plan = native_plan(fixture, step)
    native = bool(plan)
    barriers = list(plan) if native else [root_writes, root_writes + 1]
    uart = DeadlineUART(observation)
    events = Counter()
    faults = Counter()
    active = None
    writes = 0
    published_writes = 0
    empty_notifications = 0
    last_publication = None
    first_mismatch = None
    candidates = []
    pool = set()
    tail = []
    digest = hashlib.sha256()
    partial = False
    timed = True
    windows = []
    clock = {}
    for number, data in enumerate(lines, 1):
        digest.update(data)
        if not data.endswith(b"\n"):
            partial = True
            break
        line = data.decode("ascii", errors="replace").strip()
        stamp = HOST_STAMP.match(line)
        if stamp:
            line = line[stamp.end():]
        else:
            timed = False
        event = line.partition(" ")[0]
        if timed and event in CLOCK_EVENTS:
            if event == "virtio_queue_notify":
                clock = {}
            # Retain only the current notification and its possible status
            # request. Never buffer the entire large write trace.
            if event == "virtio_queue_notify" or (active and active["op"] == "unknown"):
                # Multiple pool requests cannot be attributed to one sync.
                micros = int(stamp[1]) * 1_000_000 + int(stamp[2])
                clock[event] = None if event in clock else (number, micros)
        if event == "serial_write":
            uart.write(line, number)
            continue
        events[event] += 1
        tail = tail[-6:] + [line]
        if event == "virtio_queue_notify":
            if active and (active["op"] != "unknown" or active["status"] is not None):
                faults["unfinished_before_next_notification"] += 1
            elif active:
                empty_notifications += 1
            match = re.search(r" n 0 vq (\S+)$", line)
            if not match:
                faults["unexpected_queue"] += 1
                active = None
                continue
            active = {"line": number, "queue": match[1], "op": "unknown",
                      "status": None, "fill": None, "events": {}}
        elif event in ("virtio_blk_handle_write", "virtio_blk_handle_read"):
            match = re.search(r" req (\S+) sector (\d+) nsectors (\d+)$", line)
            if not active or not match or active["op"] != "unknown" or active["status"] is not None:
                faults["unexpected_handle"] += 1
                continue
            request, lba, count = match.groups()
            lba, count = int(lba), int(count)
            active.update(op=event.removeprefix("virtio_blk_handle_"), req=request,
                          lba=lba, count=count)
            if active["op"] == "write":
                if native:
                    expected = schedule[writes] if writes < len(schedule) else None
                    if writes in plan and len(candidates) != barriers.index(writes) + 1:
                        faults["missing_prior_barrier"] += 1
                else:
                    expected = data_lba + writes if writes < root_writes else slot
                    if writes > root_writes:
                        expected = None
                if first_mismatch is None and (phase == "reopen" or lba != expected or count != 1):
                    first_mismatch = {"ordinal": writes + 1, "lba": lba, "count": count}
                writes += 1
        elif event == "virtio_blk_req_complete":
            match = re.search(r" req (\S+) status (\d+)$", line)
            if not active or not match or active["status"] is not None:
                faults["unexpected_completion"] += 1
                continue
            request, status = match.groups()
            if request != active.get("req", request):
                faults["request_identity"] += 1
            active["events"][event] = number
            active.update(req=request, status=int(status))
            if active["status"]:
                faults["device_status"] += 1
        elif event == "virtqueue_fill":
            match = re.search(r" vq (\S+) elem (\S+) len (\d+) idx 0$", line)
            if not active or not match or active["status"] is None or active["fill"] is not None:
                faults["unexpected_fill"] += 1
                continue
            queue, elem, length = match.groups()
            active["events"][event] = number
            active["fill"] = int(length)
            if active["queue"] != queue or active["req"] != elem:
                faults["ring_identity"] += 1
            if int(length) != (1 + 512 * active["count"] if active["op"] == "read" else 1):
                faults["used_length"] += 1
        elif event == "virtqueue_flush":
            if not active or active["fill"] is None or not line.endswith(
                    f" vq {active['queue']} count 1"):
                faults["unexpected_ring_publication"] += 1
                continue
            active["events"][event] = number
            last_publication = number
            if active["op"] == "write":
                published_writes += 1
            if active["op"] == "unknown":
                if len(candidates) <= len(barriers):
                    windows.append(clock)
                    candidates.append({"after_writes": writes, "line": number,
                                       "used_before": (events["virtqueue_flush"] - 1) & 0xffff,
                                       "events": active["events"],
                                       "status": active["status"], "notification": active["line"]})
                else:
                    faults["excess_untyped_requests"] += 1
            active = None
        elif event in ("thread_pool_submit", "thread_pool_complete"):
            # QEMU pool request addresses are reused. Opaque may change on completion.
            match = re.search(r" pool (\S+) req (\S+) opaque \S+(?: ret (-?\d+))?$", line)
            if not match:
                faults["pool_format"] += 1
                continue
            key = match[1], match[2]
            if active and active["op"] == "unknown" and active["status"] is None:
                if event == "thread_pool_submit" and not pool:
                    active["pool_key"] = key
                    active["events"][event] = number
                elif event == "thread_pool_complete" and active.get("pool_key") == key:
                    active["events"][event] = number
            if event == "thread_pool_submit":
                if key in pool or match[3] is not None:
                    faults["pool_submit"] += 1
                pool.add(key)
            elif key not in pool or match[3] is None:
                faults["pool_completion"] += 1
            else:
                pool.remove(key)
                if int(match[3]):
                    faults["backend_error"] += 1
        elif event == "file_flush_fdatasync_failed":
            faults["backend_sync_failure"] += 1
    if phase == "reopen" and candidates:
        faults["untyped_reopen"] += 1
    if candidates and [e["after_writes"] for e in candidates] != barriers[:len(candidates)]:
        faults["untyped_order"] += 1
    native_target = None
    target = (observation or {}).get("native_barrier")
    if native and target:
        ordinal = target["ordinal"]
        count = target["completed_writes"]
        if len(candidates) >= ordinal:
            native_target = candidates[ordinal - 1]
            if (len(candidates) != ordinal or writes != count or active is not None
                    or native_target["line"] != last_publication):
                faults["unexpected_suffix"] += 1
            if native_target["after_writes"] != count:
                faults["wrong_failure_boundary"] += 1
            if "used_start" in target and native_target["used_before"] != target["used_start"]:
                faults["guest_cursor_mismatch"] += 1
    if faults or first_mismatch:
        state = "inconsistent"
    elif partial or active:
        state = "truncated-line" if partial else "open-request-at-cutoff"
    elif pool:
        state = "open-backend-at-cutoff"
    elif not events["virtqueue_flush"]:
        state = "no-ring-evidence"
    elif phase == "reopen":
        state = "read-only-observed"
    elif native:
        state = "native-publication-prefix"
        if len(candidates) == len(barriers):
            count = {2: "two", 4: "four", 16: "sixteen"}[len(barriers)]
            state = f"{count}-status-only-publications"
    elif writes < root_writes:
        state = "prefix-before-root-barrier"
    elif len(candidates) == 2:
        state = "two-status-only-publications"
    elif writes > root_writes and not candidates:
        state = "missing-root-publication"
    else:
        state = "partial-publication"
    observations = candidates.copy()
    if active and active["op"] == "unknown":
        observations.append({"after_writes": writes, "notification": active["line"],
                             "events": active["events"]})
    invalid = bool(faults or first_mismatch or partial)
    if timed and not invalid:
        for item, window in zip(candidates, windows, strict=True):
            # gettimeofday measures wall time in the QEMU process. A pool
            # callback includes dispatch latency and is not a sync syscall.
            rows = item["events"]
            if not all(window.get(event) for event in CLOCK_EVENTS):
                continue
            numbers, times = zip(*(window[event] for event in CLOCK_EVENTS))
            expected = (item["notification"], *(rows.get(key) for key in CLOCK_EVENTS[1:]))
            if (numbers == expected and numbers == tuple(sorted(numbers))
                    and times == tuple(sorted(times))):
                start, submit, callback, _, _, ring = times
                item["host_elapsed_us"] = {
                    "notify_to_ring": ring - start,
                    "pool_submit_to_callback": callback - submit,
                    "callback_to_ring": ring - callback,
                }
    result = {"uart_deadline": uart.correlate(observations, observation, invalid, root_writes),
              "shape": state, "pending_pool": len(pool), "tail": tail,
              "sha256": digest.hexdigest(), "events": dict(events),
              "empty_notifications": empty_notifications,
              "writes": writes, "ring_published_writes": published_writes,
              "untyped_status_only": candidates, "unfinished": active,
              "unterminated_last_line": partial, "issues": dict(faults),
              "first_write_mismatch": first_mismatch}
    if native:
        # No typed handle is logged for FLUSH. This identifies a matching
        # status-only ring observation, not a guest or durability verdict.
        result["native_candidate"] = None if invalid else native_target
    return result


def media(file, fixture="streaming", step=None):
    """Observe bytes only. Stop short of asserting a valid checkpoint or recovery."""
    if fixture == "native-nested-create":
        return nested_create_media.verify(file)
    sha = hashlib.sha256()
    for block in iter(lambda: file.read(1024 * 1024), b""):
        sha.update(block)
    if fixture == "native-nested-dir":
        # Exact full-image oracles from virtio_namespace/nested_service.rs.
        if file.tell() != UNLINK_SIZE:
            raise ValueError("unexpected native-nested-dir fixture size")
        states = {
            "45976babc60f96f132eac8d8bf04575c3c456c101d798daf3a2ef1446e9f998c": 12,
            "50e7d9620d977051bc8e83665425c2db7fce3a20d66f4aac97ee456812af7c31": 13,
            "3641d1a855f243827393a5a20982172ae5ab035f34b7161535d03c4d8fdf51fd": 14,
        }
        return {"sha256": sha.hexdigest(), "size_bytes": file.tell(),
                "exact_directory_image": states.get(sha.hexdigest())}
    unlink = fixture == "unlink"
    native = fixture in ("native-multi", "native-restart")
    if file.tell() != (UNLINK_SIZE if unlink or native else DISK_SIZE):
        raise ValueError(f"unexpected {fixture} fixture size")

    def block(lba):
        file.seek(lba * SECTOR)
        return file.read(SECTOR)

    generation = []
    first = 64 if unlink or native else FIRST
    tag = "3a" if native else "38" if unlink else "39"
    for slot in (first, first + 1):
        sector = block(slot)
        if sector[:8] != b"BNIXROOT" or sector[40:56] != bytes.fromhex(
                f"0300{tag}b4696e00408000000000000001"):
            raise ValueError(f"not the {fixture} checkpoint fixture")
        generation.append([int.from_bytes(sector[i:i + 8], "little") for i in (24, 32)])
    if native:
        digest = sha.hexdigest()
        generation_id = 12 + NATIVE_DIGESTS.index(digest) if digest in NATIVE_DIGESTS else None
        result = {"sha256": digest, "slot_generation_root_fields": generation,
                  "whole_fixture_generation": generation_id}
        if fixture == "native-restart":
            if step not in range(1, 9):
                raise ValueError("native-restart needs a single --step 1..8")
            if digest == STAGED_SEVENTH and step == 7:
                result["restart_bytes"] = "step-7-staged-with-generation-18-slots"
            elif generation_id == 11 + step:
                result["restart_bytes"] = "exact-prior"
            elif generation_id == 12 + step:
                result["restart_bytes"] = "exact-published"
            elif generation_id is not None or digest == STAGED_SEVENTH:
                raise ValueError(f"media SHA-256 {digest} disagrees with restart step {step}")
            else:
                result["restart_bytes"] = "unknown"
        return result
    if unlink:
        return {"sha256": sha.hexdigest(), "slot_generation_root_fields": generation,
                "staged_sector_sha256": {i: hashlib.sha256(block(i)).hexdigest()
                                         for i in (78, 79, 80)}}
    # Compare all sectors, including the tail beyond the first mismatch.
    file.seek(DATA * SECTOR)
    prefix = matches = empty = 0
    for i in range(SECTORS):
        actual = file.read(SECTOR)
        if actual == bytes(SECTOR):
            empty += 1
            continue
        expected = bytes((j * 23 + j // 257 * 11 + j // 1048576 * 7 + 145) & 255
                         for j in range(i * SECTOR, (i + 1) * SECTOR))
        if actual == expected:
            matches += 1
            if i == prefix:
                prefix += 1
    return {"sha256": sha.hexdigest(), "pattern_prefix_blocks": prefix,
            "pattern_blocks": matches, "zero_blocks": empty,
            "other_blocks": SECTORS - matches - empty, "slot_generation_root_fields": generation,
            "metadata_nonzero": [any(block(DATA + i)) for i in range(SECTORS, SECTORS + 3)]}


def read_log(path):
    with regular(path, 1024 * 1024) as file:
        return file.read().decode("utf-8", errors="replace").replace("\r", "")


def unlink_report(directory):
    """Summarize a single runner directory. Missing inputs stay explicit."""
    phases = {}
    report = {"fixture": "unlink", "diagnostic_only": True, "phases": phases,
              "media": None, "media_phase": None, "media_status": "missing"}
    if not stat.S_ISDIR(directory.lstat().st_mode):
        raise ValueError("expected an unlink evidence directory")
    paths = set(directory.iterdir())
    for phase in ("commit", "reopen"):
        prefix = f"virtio-unlink-{phase}."
        errors = {}

        def observe(suffix, load):
            path = directory / (prefix + suffix)
            if path not in paths:
                errors[suffix] = "missing"
                return None
            try:
                return load(path)
            except (OSError, ValueError) as error:
                errors[suffix] = str(error)
                return None

        serial = observe("serial.log", read_log)
        result = observe("result.txt", read_log)
        observation = guest(serial or "", result or "", phase, "unlink")

        def inspect(path):
            with regular(path, 512 * 1024 * 1024) as file:
                return trace_requests(file, phase, observation, "unlink")

        phases[phase] = {"guest": observation, "trace": observe("qemu.trace.log", inspect),
                         "unavailable": errors}

    # The runner retains one final file. Even an incomplete reopen precludes
    # assigning that observation to the earlier writer. Never use timestamps.
    disks = sorted(p for p in paths if p.match("disk-*"))
    report["disk_directories"] = [p.name for p in disks]
    if len(disks) > 1:
        report["media_status"] = "ambiguous"
    elif disks:
        try:
            if not stat.S_ISDIR(disks[0].lstat().st_mode):
                raise ValueError("expected a regular fixture directory")
            with regular(disks[0] / "write-probe.raw", UNLINK_SIZE) as file:
                report["media"] = media(file, "unlink")
            report["media_status"] = "observed"
            for phase in ("reopen", "commit"):
                if any(p.name.startswith(f"virtio-unlink-{phase}.") for p in paths):
                    report["media_phase"] = phase
                    break
        except (OSError, ValueError) as error:
            report["media_status"] = "unavailable"
            report["media_error"] = str(error)
    return report


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--fixture", choices=("streaming", "unlink", "native-multi",
                                              "native-restart", "native-nested-create", "native-nested-dir"))
    parser.add_argument("--step", type=int, choices=range(1, 9), help="native-restart operation number")
    parser.add_argument("--phase", choices=("commit", "reopen"))
    source = parser.add_mutually_exclusive_group(required=True)
    source.add_argument("--serial", type=Path)
    source.add_argument("--unlink-dir", type=Path, help="inspect a retained virtio-unlink directory")
    for name in ("trace", "raw", "result"):
        parser.add_argument("--" + name, type=Path)
    args = parser.parse_args(argv)
    if (args.fixture == "native-restart") != (args.step is not None):
        parser.error("--fixture native-restart requires --step 1..8 and only this fixture takes it")
    try:
        if args.unlink_dir is not None:
            if args.raw or args.trace or args.result or args.fixture or args.phase:
                parser.error("--unlink-dir selects both unlink phases and their own inputs")
            print(json.dumps(unlink_report(args.unlink_dir), sort_keys=True))
            return 0

        args.phase = args.phase or "commit"
        args.fixture = args.fixture or "streaming"
        observation = guest(read_log(args.serial), read_log(args.result) if args.result else "",
                            args.phase, args.fixture, args.step)
        evidence = {"phase": args.phase, "fixture": args.fixture, "guest": observation,
                    "trace": None, "media": None, "diagnostic_only": True}
        if args.step is not None:
            evidence["step"] = args.step
            evidence["operation"] = NATIVE_STEPS[args.step - 1][0]
        if args.trace:
            with regular(args.trace, 512 * 1024 * 1024) as file:
                evidence["trace"] = trace_requests(file, args.phase, observation,
                                                   args.fixture, args.step)
        if args.raw:
            with regular(args.raw, DISK_SIZE if args.fixture == "streaming" else UNLINK_SIZE) as file:
                evidence["media"] = media(file, args.fixture, args.step)
        print(json.dumps(evidence, sort_keys=True))
        return 0
    except (OSError, ValueError) as error:
        print(f"stream evidence: {error}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    raise SystemExit(main())
