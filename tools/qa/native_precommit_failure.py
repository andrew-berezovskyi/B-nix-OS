"""Ordinary tag 0x3a guest. Fail the first checkpoint READ after RootFlush, then reopen."""

import argparse
import errno
import re
from pathlib import Path
import shutil

import native_volume_release_failure as base
from native_volume_release_failure import require
from stream_trace import NATIVE_DIGESTS

# Independently constructed from the pristine native image. Only the two data
# sectors, inode, directory index and root at LBAs 78..82 change. Neither slot moves.
STAGED_SHA = "29d070535d52eccfa9db7936c50bd0d1668149224be497f0093972de9b70cd66"
RELEASE = b"BNIX_STORAGE_VOLUME_RELEASE generation=12 root_lba=8 root_crc=fd7e06f5 recovery_required="
FAILED = base.FAILED.replace(b"WRITE_SERVICE", b"NATIVE_SERVICE")


class Probe:
    def __init__(self, reopen):
        self.reopen = reopen
        self.mode = "--observe-only" if reopen else "--fail-precommit-read"

    def inputs(self):
        if not self.reopen:
            return [(base.INITIAL_READY, b"rw-stage-failure\r")]
        return [(base.INITIAL_READY, b"cat /mnt/rootfs/report\r"),
                (base.ORIGINAL.rsplit(b"\n", 1)[-1] + b"bnix> ", b"exit 23\r")]

    def check_serial(self, raw):
        records = base.lines(raw)
        claim = base.device_claim(records)
        heap = [line for line in records if line.startswith(b"BNIX_STORAGE_GUARD_HEAP ")]
        require(len(heap) == 2, "expected one allocation and one retirement")
        for line, phase, direction in zip(heap, (b"allocate", b"retire"), (1, -1)):
            match = re.fullmatch(rb"BNIX_STORAGE_GUARD_HEAP phase=" + phase +
                                 rb" live_before=(\d+) live_after=(\d+) allocations_before=(\d+) allocations_after=(\d+)", line)
            require(match and int(match[2]) - int(match[1]) == direction * 1024
                    and int(match[4]) - int(match[3]) == direction * 4, "guard memory delta mismatch")
        base.ordered(records, [claim, heap[0], base.INIT_STARTED, base.INIT_RETIRED, heap[1], base.DEVICE_RELEASE])
        if not self.reopen:
            base.check_terminal_failure(raw, records, claim, [b"storage-rw-stage-failure-ok"],
                                        release=RELEASE, failed=FAILED)
            require(b"BNIX_STORAGE_NATIVE_SERVICE outcome=ready" not in raw, "failed volume became ready")
            return
        base.ordered(records, [
            claim, base.INIT_STARTED, b"init: native child reaped status=23", base.INIT_RETIRED,
            RELEASE + b"0 owners=0 descriptors=0",
            b"BNIX_STORAGE_NATIVE_WRITE_FILES owners=1 retired=1 archive_opens=0 persistent_opens=1 "
            b"persistent_read_bytes=600 persistent_written_bytes=0 retired_open=0 descriptors=0",
            base.DEVICE_RELEASE,
            b"BNIX_STORAGE_NATIVE_SERVICE outcome=ready bdf=01:00.0 initial_generation=12 generation=12 "
            b"slot=1 previous_generation=7 root_lba=8 directories=1 files=1 file_bytes=600 "
            b"commits=0 writes=0 flushes=0 readonly=0 " + base.TEARDOWN, b"BNIX_BOOT_OK",
        ])
        require(raw.count(base.ORIGINAL) == 1, "reopened report differs from original")
        require(not any(m in raw for m in (b"BNIX_EXCEPTION ", b"BNIX_PANIC ", b"outcome=failed",
                                           b"BNIX_STORAGE_NATIVE_EXIT_FAILURE")), "unexpected restart failure")

    def check_media(self, trace, timing, qemu_trace, durable, host_stop_ns):
        require(base.digest(durable) == STAGED_SHA, "unexpected full post-barrier media")
        self.check_transcript(trace, timing, qemu_trace, host_stop_ns)

    def check_transcript(self, trace, timing, qemu_trace, host_stop_ns):
        require(len(trace) >= 5 and trace[0] == dict(event="ready", bytes=4096 * 512, readonly=False)
                and trace[-1] == dict(event="end", result="disconnect", mutations=0 if self.reopen else 6),
                "unexpected export endpoints")
        operations = [e for e in trace[1:-1] if e["event"] != "read"]
        require(len(trace) > len(operations) + 2, "no physical READs")
        expected = []
        if not self.reopen:
            for n, sector in enumerate([78, 79, 80, 81, 82, 0], 1):
                key = dict(ordinal=n, operation="write" if sector else "flush")
                expected.extend([dict(event="request", offset=sector * 512, length=512 if sector else 0, **key),
                                 dict(event="applied", durable=not sector, **key), dict(event="reply", **key)])
            expected.append(dict(event="precommit_eio", offset=64 * 512, length=512))
            reads = [dict(event="read", offset=sector * 512, length=512) for sector in (82, 81, 73, 80)]
            require(trace[-9:-3] == expected[-2:-1] + reads + expected[-1:],
                    "missing successful root barrier, prospective scan or exact final READ failure")
        drains = [e["mono_ns"] for e in timing if e["event"] == "drain_refused"]
        require(len(drains) == 2 and host_stop_ns < drains[0] < drains[1], "unexpected drain before host stop")
        expected.extend([dict(event="drain_refused", errno=errno.EIO)] * 2)
        require(trace[-3:-1] == expected[-2:], "I/O after first drain")
        require(operations == expected, "changed mutation sequence, publication or missing EIO")
        replies = [e["ordinal"] for e in timing if e["event"] == "reply_end"]
        require(replies == ([] if self.reopen else list(range(1, 7))), "wrong successful response prefix")
        barrier = [e for e in timing if e["event"].startswith("fsync_") or e.get("ordinal") == 6]
        require([e["event"] for e in barrier] == ([] if self.reopen else [
            "request", "fsync_start", "fsync_end", "reply_start", "reply_end"])
            and all(e["ordinal"] == 6 and e["operation"] == "flush" for e in barrier)
            and all(a["mono_ns"] <= b["mono_ns"] < host_stop_ns for a, b in zip(barrier, barrier[1:])),
            "missing successful root fsync before stop")
        events = qemu_trace.splitlines()
        completions = [i for i, line in enumerate(events) if line.startswith("virtio_blk_req_complete ")]
        require(completions and all(events[i].endswith(" status 0") for i in completions[:-1]),
                "missing completions or early I/O error")
        end = completions[-1]
        require(events[end].endswith(" status 0" if self.reopen else " status 1")
                and sum(" .error = 5 (EIO)" in line for line in events[:end]) == int(not self.reopen),
                "unexpected device verdict")
        require(not any(line.startswith("virtio_queue_notify ") for line in events[end + 1:]),
                "request after terminal completion")
        if not self.reopen:
            requests = [line for line in events[:end] if line.startswith("nbd_send_request ")]
            require(requests and " .from = 32768, .len = 512," in requests[-1]
                    and " .type = 0 (read)" in requests[-1], "wrong final device request")
        suffix = events[end + 1:]
        sends = [line for line in suffix if line.startswith("nbd_send_request ")]
        replies = [line for line in suffix if line.startswith("nbd_receive_simple_reply ")]
        require(len(sends) == 3 and all(" .type = 3 (flush)" in line for line in sends[:2])
                and " .type = 2 (disconnect)" in sends[2] and len(replies) == 2
                and all(" .error = 5 (EIO)" in line for line in replies), "unverified QEMU drain")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--iso", required=True, type=Path)
    parser.add_argument("--initial-dir", required=True, type=Path)
    parser.add_argument("--run-dir", required=True, type=Path)
    parser.add_argument("--ovmf", default=Path("/usr/share/OVMF"), type=Path)
    args = parser.parse_args()
    args.qemu = shutil.which("qemu-system-x86_64")
    args.run_dir = args.run_dir.absolute()
    require(args.qemu and len(bytes(args.run_dir)) < 65, "need QEMU and a short private Linux evidence path")
    for path in (args.iso, args.ovmf, args.run_dir):
        require("," not in str(path) and "\n" not in str(path), "unsupported QEMU path characters")
    _, initial, _, _ = base.select_initial(args.initial_dir, NATIVE_DIGESTS[0])
    iso_digest = base.file_digest(args.iso)
    args.run_dir.mkdir(mode=0o700)
    source = args.run_dir / "pristine.raw"
    with source.open("xb") as image:
        image.write(initial)
    for cpu in ("qemu64", "max"):
        failed = base.launch(args, args.run_dir / (cpu + "-fail"), source, args.iso, cpu, precommit=Probe(False))
        reopened = base.launch(args, args.run_dir / (cpu + "-reopen"), failed, args.iso, cpu, precommit=Probe(True))
        require(base.file_digest(source) == NATIVE_DIGESTS[0] and base.file_digest(args.iso) == iso_digest
                and base.file_digest(failed) == base.file_digest(reopened) == STAGED_SHA, "evidence changed")
        print(f"PASS precommit-read-eio-{cpu} generation=12 previous=7 staged={STAGED_SHA} iso={iso_digest}")


if __name__ == "__main__":
    main()
