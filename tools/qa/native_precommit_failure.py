"""Ordinary tag 0x3a guest. Fail the first slot READ after a selected FLUSH, then reopen."""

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
# Starting with STAGED_SHA, replace only sector 64 with encode_record of
# <8sHHIQQQ16sI> BNIXROOT v1, 64, 512, 1984, 13, 18, guid(3), CRC32C(LBA 82).
PUBLISHED_SHA = "fc2d3cbe20253d8ad003267f37167fbb54c7646a612c2caf3ef67e90c4558c6e"
PUBLISHED_RELEASE = b"BNIX_STORAGE_VOLUME_RELEASE generation=13 root_lba=18 root_crc=19cb9e15 recovery_required="
PRECOMMIT_ERROR = (b"BNIX_STORAGE_NATIVE_READBACK_FAILURE phase=precommit completed_writes=5 "
                   b"completed_flushes=1 completed_commits=0 error=Request(Io)")
READBACK_ERROR = (b"BNIX_STORAGE_NATIVE_READBACK_FAILURE phase=checkpoint completed_writes=6 "
                  b"completed_flushes=1 completed_commits=0 error=Request(Io)")
FAILED = base.FAILED.replace(b"WRITE_SERVICE", b"NATIVE_SERVICE")


def check_published_reads(sectors):
    # The 600-byte report is read in 256, 256 and 88-byte chunks. Both
    # first reads hit LBA 78. Finish reopens the pair and scans old then new.
    if [lba for lba in sectors if lba in (78, 79)] != [78, 78, 79]:
        raise ValueError("unexpected published payload read sequence")
    require(sectors[-12:] == [64, 82, 65, 72, 72, 74, 73, 75, 82, 81, 73, 80],
            "missing final pair, previous inventory or published inventory")


class Probe:
    def __init__(self, reopen, postcommit=False):
        self.reopen = reopen
        self.postcommit = postcommit
        self.mode = "--observe-only" if reopen else (
            "--fail-postcommit-read" if postcommit else "--fail-precommit-read")
        self.published = postcommit and reopen
        self.release = PUBLISHED_RELEASE if self.published else RELEASE
        self.payload = base.PUBLISHED if self.published else base.ORIGINAL
        self.expected_sha = PUBLISHED_SHA if postcommit else STAGED_SHA

    def inputs(self):
        if not self.reopen:
            return [(base.INITIAL_READY, b"rw-stage-failure\r")]
        return [(base.INITIAL_READY, b"cat /mnt/rootfs/report\r"),
                (self.payload.rsplit(b"\n", 1)[-1] + b"bnix> ", b"exit 23\r")]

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
        for prefix in (b"BNIX_STORAGE_VOLUME_RELEASE", b"BNIX_STORAGE_NATIVE_SERVICE ",
                       b"BNIX_STORAGE_NATIVE_WRITE_FILES " if self.reopen else b"BNIX_STORAGE_NATIVE_EXIT_FAILURE "):
            require(sum(line.startswith(prefix) for line in records) == 1, "missing or duplicate owner verdict")
        release = self.release + (b"0" if self.reopen else b"1") + b" owners=0 descriptors=0"
        base.ordered(records, [claim, heap[0], base.INIT_STARTED, base.INIT_RETIRED, release,
                               heap[1], base.DEVICE_RELEASE])
        prefix = b"BNIX_STORAGE_NATIVE_READBACK_FAILURE"
        receipts = [line for line in records if line.startswith(prefix)]
        expected = READBACK_ERROR if self.postcommit else PRECOMMIT_ERROR
        require(receipts == ([] if self.reopen else [expected]) and raw.count(prefix) == len(receipts)
                and b"BNIX_STORAGE_NATIVE_FLUSH_FAILURE " not in raw,
                "checkpoint READ error was missing, duplicated or misattributed")
        if not self.reopen:
            base.check_terminal_failure(raw, records, claim, [expected, b"storage-rw-stage-failure-ok"],
                                        release=RELEASE, failed=FAILED)
            require(b"BNIX_STORAGE_NATIVE_SERVICE outcome=ready" not in raw, "failed volume became ready")
            return
        base.ordered(records, [
            claim, base.INIT_STARTED, b"init: native child reaped status=23", base.INIT_RETIRED,
            self.release + b"0 owners=0 descriptors=0",
            b"BNIX_STORAGE_NATIVE_WRITE_FILES owners=1 retired=1 archive_opens=0 persistent_opens=1 "
            b"persistent_read_bytes=600 persistent_written_bytes=0 retired_open=0 descriptors=0",
            base.DEVICE_RELEASE,
            b"BNIX_STORAGE_NATIVE_SERVICE outcome=ready bdf=01:00.0 "
            + (b"initial_generation=13 generation=13 slot=0 previous_generation=12 root_lba=18 "
               if self.published else b"initial_generation=12 generation=12 slot=1 previous_generation=7 root_lba=8 ")
            + b"directories=1 files=1 file_bytes=600 commits=0 writes=0 flushes=0 readonly=0 "
            + base.TEARDOWN, b"BNIX_BOOT_OK",
        ])
        require(raw.count(self.payload) == 1, "reopened report differs from the expected generation")
        require(not any(m in raw for m in (b"BNIX_EXCEPTION ", b"BNIX_PANIC ", b"outcome=failed",
                                           b"BNIX_STORAGE_NATIVE_EXIT_FAILURE")), "unexpected restart failure")

    def check_media(self, trace, timing, qemu_trace, durable, host_stop_ns):
        require(base.digest(durable) == self.expected_sha, "unexpected full post-barrier media")
        self.check_transcript(trace, timing, qemu_trace, host_stop_ns)

    def check_transcript(self, trace, timing, qemu_trace, host_stop_ns):
        count = 8 if self.postcommit else 6
        failure = "postcommit_eio" if self.postcommit else "precommit_eio"
        require(len(trace) >= 5 and trace[0] == dict(event="ready", bytes=4096 * 512, readonly=False)
                and trace[-1] == dict(event="end", result="disconnect", mutations=0 if self.reopen else count),
                "unexpected export endpoints")
        operations = [e for e in trace[1:-1] if e["event"] != "read"]
        require(len(trace) > len(operations) + 2, "no physical READs")
        expected = []
        if not self.reopen:
            for n, sector in enumerate([78, 79, 80, 81, 82, 0, 64, 0][:count], 1):
                key = dict(ordinal=n, operation="write" if sector else "flush")
                expected.extend([dict(event="request", offset=sector * 512, length=512 if sector else 0, **key),
                                 dict(event="applied", durable=not sector, **key), dict(event="reply", **key)])
            expected.append(dict(event=failure, offset=64 * 512, length=512))
            reads = [82, 81, 73, 80]
            if self.postcommit:
                reads.extend([64, 66, 65, 72])
            suffix = [expected[17]]  # Successful reply to the sixth mutation (root barrier).
            suffix.extend(dict(event="read", offset=lba * 512, length=512) for lba in reads)
            suffix.extend(expected[18:])
            require(trace[-len(suffix) - 3:-3] == suffix,
                    "missing successful root barrier, prospective scan or exact final READ failure")
        drains = [e["mono_ns"] for e in timing if e["event"] == "drain_refused"]
        require(len(drains) == 2 and host_stop_ns < drains[0] < drains[1], "unexpected drain before host stop")
        expected.extend([dict(event="drain_refused", errno=errno.EIO)] * 2)
        require(trace[-3:-1] == expected[-2:], "I/O after first drain")
        require(operations == expected, "changed mutation sequence, publication or missing EIO")
        replies = [e["ordinal"] for e in timing if e["event"] == "reply_end"]
        require(replies == ([] if self.reopen else list(range(1, count + 1))), "wrong successful response prefix")
        ordinals = (6, 8) if self.postcommit else (6,)
        barrier = [e for e in timing if e["event"].startswith("fsync_") or e.get("ordinal") in ordinals]
        clocks = ("request", "fsync_start", "fsync_end", "reply_start", "reply_end")
        require([(e["ordinal"], e["event"]) for e in barrier]
                == ([] if self.reopen else [(n, name) for n in ordinals for name in clocks])
                and all(e["operation"] == "flush" for e in barrier)
                and all(a["mono_ns"] <= b["mono_ns"] < host_stop_ns for a, b in zip(barrier, barrier[1:])),
                "missing successful ordered fsync before stop")
        # QEMU first probes sector zero with no virtqueue. Match every subsequent
        # guest operation in order, including reads before either commit barrier.
        requests = [e for e in trace if e["event"] in ("request", "read", failure)]
        sectors = [e["offset"] // 512 if e["event"] == "read" else None for e in requests]
        require(all(e["offset"] % 512 == 0 and e["length"] == 512
                    for e in requests if e["event"] == "read"), "unrecognized sector size")
        prefix = [*range(34), 4095, *range(4063, 4095), 64, 82 if self.published else 66, 65, 72]
        require(sectors[:len(prefix)] == prefix, "missing GPT, slot or root reads")
        if self.published:
            check_published_reads(sectors)
        elif self.reopen:
            require(not set(range(78, 83)).intersection(sectors)
                    and sectors[-20:] == [*range(66, 78), 66, 68, 67, 69, 72, 74, 73, 75],
                    "failed staging data visible or missing old generation inventory")
        self.match_device(requests, qemu_trace)

    @staticmethod
    def match_device(requests, qemu_trace):
        lines = iter(qemu_trace.splitlines())

        def take(prefix):
            line = next(lines, "")
            require(line.startswith(prefix + " "), f"expected QEMU event {prefix}")
            return line

        def command(offset, size, kind):
            wire = take("nbd_send_request")
            cookie = int(kind != "2 (disconnect)")
            require(wire.endswith(f" .from = {offset}, .len = {size}, .cookie = {cookie}, "
                                  f".flags = 0x0, .type = {kind} }}"), "different NBD operation")

        def response(error):
            result = "5 (EIO)" if error else "0 (success)"
            require(take("nbd_receive_simple_reply").endswith(f" .error = {result}, cookie = 1 }}"),
                    "missing device response")

        kinds = {"read": "0 (read)", "write": "1 (write)", "flush": "3 (flush)"}
        for i, request in enumerate(requests):
            if i:
                take("virtio_queue_notify")
                if i == 1:
                    take("virtio_queue_notify")
            error = request["event"] in ("precommit_eio", "postcommit_eio")
            command(request["offset"], request["length"], kinds[request.get("operation", "read")])
            response(error)
            if i:
                require(take("virtio_blk_req_complete").endswith(f" status {int(error)}"),
                        "missing or incorrect guest completion")
        for _ in range(2):
            command(0, 0, "3 (flush)")
            response(True)
        command(0, 0, "2 (disconnect)")
        require(next(lines, None) is None, "unexpected activity after disconnect")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--postcommit", action="store_true",
                        help="fail the physical readback after the successful checkpoint FLUSH")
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
        commit = Probe(False, args.postcommit)
        reopen = Probe(True, args.postcommit)
        failed = base.launch(args, args.run_dir / (cpu + "-fail"), source, args.iso, cpu, precommit=commit)
        reopened = base.launch(args, args.run_dir / (cpu + "-reopen"), failed, args.iso, cpu, precommit=reopen)
        require(base.file_digest(source) == NATIVE_DIGESTS[0] and base.file_digest(args.iso) == iso_digest
                and base.file_digest(failed) == base.file_digest(reopened) == commit.expected_sha, "evidence changed")
        if args.postcommit:
            print(f"PASS postcommit-read-eio-{cpu} generation=13 previous=12 published={PUBLISHED_SHA} iso={iso_digest}")
        else:
            print(f"PASS precommit-read-eio-{cpu} generation=12 previous=7 staged={STAGED_SHA} iso={iso_digest}")


if __name__ == "__main__":
    main()
