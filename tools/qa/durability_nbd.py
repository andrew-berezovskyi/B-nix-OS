#!/usr/bin/env python3
"""Serve one disposable raw image through a deterministic NBD write cache."""

import argparse
import errno
import json
import os
import re
import socket
import stat
import struct
import sys
from contextlib import nullcontext
from time import monotonic_ns, sleep
from pathlib import Path

NBD_MAGIC = 0x4E42444D41474943
OPTION_MAGIC = 0x49484156454F5054
OPTION_REPLY_MAGIC = 0x3E889045565A9
REQUEST_MAGIC = 0x25609513
REPLY_MAGIC = 0x67446698
FIXED_NEWSTYLE = 1
NO_ZEROES = 2
HAS_FLAGS = 1
READ_ONLY = 2
SEND_FLUSH = 4
OPT_EXPORT_NAME, OPT_ABORT, OPT_INFO, OPT_GO = 1, 2, 6, 7
REP_ACK, REP_INFO, REP_UNSUPPORTED, REP_INVALID = 1, 3, 0x80000001, 0x80000003
READ, WRITE, DISCONNECT, FLUSH = range(4)
MAX_IMAGE = 128 * 1024 * 1024
MAX_REQUEST = 1024 * 1024
MAX_OPTIONS = 32
MAX_REQUESTS = 250_000
MAX_TIMEOUT_SERIAL = 256 * 1024
FLUSH_HOLD_NS = 5_000_000_000  # Host-only watchdog; the guest deadline is unchanged.

# Ordinary tag 0x3a range publication. Count only mutations. READs also
# occur during admission and the prospective scan before the slot write.
POSTCOMMIT_SEQUENCE = (
    *((WRITE, lba * 512, 512) for lba in range(78, 83)),
    (FLUSH, 0, 0), (WRITE, 64 * 512, 512), (FLUSH, 0, 0),
)


def read_exact(channel, length):
    buffer = bytearray()
    while len(buffer) < length:
        chunk = channel.recv(length - len(buffer))
        if not chunk:
            raise EOFError("NBD peer closed")
        buffer.extend(chunk)
    return buffer


def option_reply(channel, option, reply, payload=b""):
    channel.sendall(struct.pack(">QIII", OPTION_REPLY_MAGIC, option, reply, len(payload)) + payload)


def negotiate(channel, size, readonly):
    channel.sendall(struct.pack(">QQH", NBD_MAGIC, OPTION_MAGIC, FIXED_NEWSTYLE | NO_ZEROES))
    flags, = struct.unpack(">I", read_exact(channel, 4))
    if not flags & FIXED_NEWSTYLE or flags & ~(FIXED_NEWSTYLE | NO_ZEROES):
        raise ValueError("invalid NBD client flags")
    exported = HAS_FLAGS | SEND_FLUSH | (READ_ONLY if readonly else 0)
    for _ in range(MAX_OPTIONS):
        magic, option, length = struct.unpack(">QII", read_exact(channel, 16))
        if magic != OPTION_MAGIC or length > 4096:
            raise ValueError("invalid or oversized NBD option")
        data = read_exact(channel, length)
        if option in (OPT_INFO, OPT_GO):
            if length < 6:
                option_reply(channel, option, REP_INVALID)
                continue
            name_length, requests = struct.unpack(">IH", data[:6])
            if name_length != 0 or len(data) != 6 + requests * 2:
                option_reply(channel, option, REP_INVALID)
                continue
            option_reply(channel, option, REP_INFO, struct.pack(">HQH", 0, size, exported))
            if any(data[index:index + 2] == b"\0\x03" for index in range(6, len(data), 2)):
                option_reply(channel, option, REP_INFO, struct.pack(">HIII", 3, 1, 4096, MAX_REQUEST))
            option_reply(channel, option, REP_ACK)
            if option == OPT_GO:
                return True
        elif option == OPT_EXPORT_NAME and not data:
            padding = b"" if flags & NO_ZEROES else bytes(124)
            channel.sendall(struct.pack(">QH", size, exported) + padding)
            return True
        elif option == OPT_ABORT:
            option_reply(channel, option, REP_ACK if not data else REP_INVALID)
            return False
        else:
            option_reply(channel, option, REP_UNSUPPORTED)
    raise ValueError("too many NBD options")


def timeout_marker(raw):
    """Return a genuine complete terminal observation, never a prompt fragment."""
    if len(raw) > MAX_TIMEOUT_SERIAL:
        raise ValueError("timeout observation exceeds serial budget")
    records = [line.removesuffix(b"\r") for line in raw.split(b"\n")[:-1]
               if line.startswith(b"BNIX_VIRTIO_FLUSH_TIMING ")]
    if not records:
        return None
    if len(records) != 1:
        raise ValueError("expected exactly one terminal FLUSH observation")
    match = re.fullmatch(
        rb"BNIX_VIRTIO_FLUSH_TIMING begin_tsc=(\d+) end_tsc=Some\((\d+)\) polls=(\d+) "
        rb"used_start=(\d+) used_last=Some\((\d+)\) status=None result=Timeout "
        rb"deadline_tsc=Some\((\d+)\) timeout=Some\(Deadline\) deadline_resampled=1", records[0])
    if match is None:
        raise ValueError("expected the exact guest deadline timeout observation")
    begin, end, polls, used_start, used_last, deadline = map(int, match.groups())
    # Match the inclusive CLOCK_WATCHDOG_POLLS in bnix-virtio-pci.
    if not (0 < begin < deadline <= end < 2**64 and 0 < polls <= 1 << 24
            and 0 <= used_start == used_last < 65536):
        raise ValueError("invalid exact guest deadline or used-index observation")
    return records[0]


def open_timeout_serial(path):
    # Pin only the initially empty regular log created by the private runner.
    fd = os.open(path, os.O_PATH | os.O_NOFOLLOW)
    try:
        info = os.fstat(fd)
        if not stat.S_ISREG(info.st_mode) or info.st_size:
            raise ValueError("timeout observation requires a fresh empty regular serial log")
        return open(f"/proc/self/fd/{fd}", "rb")
    finally:
        os.close(fd)


def await_timeout(serial, watchdog_ns=FLUSH_HOLD_NS):
    deadline = monotonic_ns() + watchdog_ns
    while monotonic_ns() < deadline:
        serial.seek(0)
        marker = timeout_marker(serial.read(MAX_TIMEOUT_SERIAL + 1))
        if marker is not None:
            return marker
        sleep(0.01)
    raise ValueError("host watchdog expired waiting for the guest terminal FLUSH timeout")


def dirty_spans(ranges):
    """Merge adjacent or overlapping byte intervals in a single bounded epoch."""
    if not ranges:
        return
    ranges.sort()
    start, end = ranges[0]
    for left, right in ranges[1:]:
        if left > end:
            yield start, end
            start = left
        end = max(end, right)
    yield start, end


class Export:
    def __init__(self, data, durable, trace, readonly, cut_before, cut_after, timing=None,
                 fail_first_flush=False, timeout_serial=None, fail_second_write=False,
                 fail_final_flush_after_durable=False, late_final_serial=None,
                 fail_precommit_read=False, observe_only=False, fail_postcommit_read=False):
        self.staged = data
        # At most MAX_REQUESTS intervals per connection. Only the staged
        # bytes are authoritative when writes overlap or arrive out of order.
        self.dirty = []
        self.durable = durable
        self.trace = trace
        self.readonly = readonly
        self.cut_before = cut_before
        self.cut_after = cut_after
        self.mutations = 0
        self.timing = timing
        self.fail_first_flush = fail_first_flush or timeout_serial is not None
        self.timeout_serial = timeout_serial
        self.failed_flush = False
        self.fail_second_write = fail_second_write
        self.failed_write = False
        self.fail_final_flush_after_durable = fail_final_flush_after_durable
        self.failed_final_flush = False
        self.late_final_serial = late_final_serial
        self.late_final_sent = False
        self.fail_precommit_read = fail_precommit_read
        self.fail_postcommit_read = fail_postcommit_read
        self.observe_only = observe_only
        self.root_synced = False
        self.read_failed = False

    def record(self, event, **fields):
        print(json.dumps({"event": event, **fields}), file=self.trace, flush=True)

    def reject_final_ack(self, channel, handle, ordinal, operation, timing_key):
        first_failure = not self.failed_final_flush and not self.late_final_sent
        self.failed_final_flush = True
        if timing_key:
            self.record_timing("error_reply_start", errno=errno.EIO, **timing_key)
        self.reply(channel, handle, errno.EIO)
        if timing_key:
            self.record_timing("error_reply_end", errno=errno.EIO, **timing_key)
        self.record("error_reply", ordinal=ordinal, operation=operation,
                    errno=errno.EIO, first_final_flush=int(first_failure))

    def record_timing(self, event, **fields):
        if self.timing is not None:
            print(json.dumps({"mono_ns": monotonic_ns(), "event": event, **fields}),
                  file=self.timing)

    def reply(self, channel, handle, error=0, data=b""):
        channel.sendall(struct.pack(">IIQ", REPLY_MAGIC, error, handle))
        if data:
            channel.sendall(data)

    def serve(self, channel):
        if not negotiate(channel, len(self.staged), self.readonly):
            return "aborted"
        for _ in range(MAX_REQUESTS):
            request = read_exact(channel, 28)
            magic, flags, command, handle, offset, length = struct.unpack(">IHHQQI", request)
            if magic != REQUEST_MAGIC or length > MAX_REQUEST:
                raise ValueError("invalid or oversized NBD request")
            payload = read_exact(channel, length) if command == WRITE else None
            if command == DISCONNECT and not (offset or length or flags):
                return "disconnect"
            if command in (READ, WRITE):
                valid = length > 0 and offset + length <= len(self.staged)
            else:
                valid = command == FLUSH and not (offset or length)
            if flags or not valid:
                self.reply(channel, handle, errno.EINVAL)
                continue
            if (self.read_failed or self.observe_only) and command == FLUSH:
                # The consumer must match these refused backend drains to the
                # host stop clock and exclude any further virtqueue activity.
                self.record_timing("drain_refused")
                self.record("drain_refused", errno=errno.EIO)
                self.reply(channel, handle, errno.EIO)
                continue
            if self.read_failed:
                phase = "postcommit" if self.fail_postcommit_read else "precommit"
                raise ValueError(f"physical I/O submitted after terminal {phase} EIO")
            if self.observe_only and command != READ:
                raise ValueError("unexpected mutation during native recovery")
            if command == READ:
                # The server consumes requests serially. Mutation eight can
                # reach this point only after the fsync and successful reply.
                postcommit = self.fail_postcommit_read and self.mutations == len(POSTCOMMIT_SEQUENCE)
                precommit = self.fail_precommit_read and self.root_synced
                if postcommit and offset < 64 * 512 < offset + length:
                    raise ValueError("unexpected overlapping postcommit read")
                if (precommit or postcommit) and offset == 64 * 512:
                    if length != 512:
                        raise ValueError("unexpected checkpoint read size")
                    self.record("postcommit_eio" if postcommit else "precommit_eio",
                                offset=offset, length=length)
                    self.reply(channel, handle, errno.EIO)
                    self.read_failed = True
                    continue
                self.record("read", offset=offset, length=length)
                self.reply(channel, handle, data=self.staged[offset:offset + length])
                continue
            if command == WRITE and self.readonly:
                self.record("write_refused", offset=offset, length=length)
                self.reply(channel, handle, errno.EPERM)
                continue

            if self.fail_precommit_read and self.root_synced:
                raise ValueError("mutation attempted before required precommit read")
            if self.fail_postcommit_read:
                if (self.mutations >= len(POSTCOMMIT_SEQUENCE)
                        or (command, offset, length) != POSTCOMMIT_SEQUENCE[self.mutations]):
                    raise ValueError("unexpected mutation before required postcommit read")
            self.mutations += 1
            ordinal = self.mutations
            operation = "write" if command == WRITE else "flush"
            self.record("request", ordinal=ordinal, operation=operation, offset=offset, length=length)
            if self.timing is not None:
                timing_key = {"ordinal": ordinal, "operation": operation, "handle": f"{handle:016x}"}
                self.record_timing("request", **timing_key)
            else:
                timing_key = {}
            if self.fail_final_flush_after_durable or self.late_final_serial is not None:
                if self.failed_final_flush or self.late_final_sent:
                    self.reject_final_ack(channel, handle, ordinal, operation, timing_key)
                    continue
                expected = FLUSH if ordinal in (6, 8) else WRITE
                if ordinal > 8 or command != expected:
                    raise ValueError("unexpected staged transaction before final durable FLUSH")
            if self.fail_second_write and not self.failed_write and ordinal <= 2 and command != WRITE:
                raise ValueError("expected two staged WRITE requests before the explicit error")
            if self.fail_second_write and (self.failed_write or ordinal == 2):
                # The first sector is only staged. The second is rejected
                # before applying any bytes, and subsequent mutations cannot
                # publish the cache during orderly transport shutdown.
                first_failure = not self.failed_write
                self.failed_write = True
                if timing_key:
                    self.record_timing("error_reply_start", errno=errno.EIO, **timing_key)
                self.reply(channel, handle, errno.EIO)
                if timing_key:
                    self.record_timing("error_reply_end", errno=errno.EIO, **timing_key)
                self.record("error_reply", ordinal=ordinal, operation=operation,
                            errno=errno.EIO, first_write=int(first_failure))
                continue
            if self.fail_first_flush and (self.failed_flush or command == FLUSH):
                # Explicit I/O rejection, distinct from a power cut. Keep
                # the channel live but refuse every subsequent mutation so
                # a later automatic flush cannot publish the staged cache.
                first_failure = not self.failed_flush
                self.failed_flush = True
                if first_failure and self.timeout_serial is not None:
                    self.record_timing("flush_hold_start", **timing_key)
                    marker = await_timeout(self.timeout_serial)
                    self.record_timing("flush_timeout_observed", marker=marker.decode("ascii"), **timing_key)
                if timing_key:
                    self.record_timing("error_reply_start", errno=errno.EIO, **timing_key)
                self.reply(channel, handle, errno.EIO)
                if timing_key:
                    self.record_timing("error_reply_end", errno=errno.EIO, **timing_key)
                self.record("error_reply", ordinal=ordinal, operation=operation,
                            errno=errno.EIO, first_flush=int(first_failure))
                continue
            if ordinal == self.cut_before:
                self.record("cut", ordinal=ordinal, operation=operation, boundary="before")
                if timing_key:
                    self.record_timing("cut", boundary="before", **timing_key)
                return "cut"
            if command == WRITE:
                self.staged[offset:offset + length] = payload
                self.dirty.append((offset, offset + length))
            elif not self.readonly:
                # durable.raw was initialized and synced before negotiation.
                # Avoid dirtying unrelated pages, even on a clean FLUSH.
                for start, end in dirty_spans(self.dirty):
                    self.durable.seek(start)
                    if self.durable.write(memoryview(self.staged)[start:end]) != end - start:
                        raise OSError("short durable image write")
                self.durable.flush()
                if timing_key:
                    self.record_timing("fsync_start", **timing_key)
                os.fsync(self.durable.fileno())
                if timing_key:
                    self.record_timing("fsync_end", **timing_key)
                self.dirty.clear()
            self.record("applied", ordinal=ordinal, operation=operation, durable=command == FLUSH)
            if self.fail_final_flush_after_durable and ordinal == 8:
                # The real fsync has succeeded. Return an error instead of a
                # successful acknowledgment, and never publish later requests.
                self.reject_final_ack(channel, handle, ordinal, operation, timing_key)
                continue
            if self.late_final_serial is not None and ordinal == 8:
                # Both epochs are durable. Withhold only the successful reply,
                # never the guest clock, the reset path or the disk sync.
                self.record_timing("flush_hold_start", **timing_key)
                self.timing.flush()
                marker = await_timeout(self.late_final_serial)
                self.record_timing("flush_timeout_observed", marker=marker.decode("ascii"), **timing_key)
            if ordinal == self.cut_after:
                self.record("cut", ordinal=ordinal, operation=operation, boundary="after")
                if timing_key:
                    self.record_timing("cut", boundary="after", **timing_key)
                return "cut"
            if timing_key:
                self.record_timing("reply_start", **timing_key)
            self.reply(channel, handle)
            if timing_key:
                self.record_timing("reply_end", **timing_key)
            self.record("reply", ordinal=ordinal, operation=operation)
            if self.fail_precommit_read and command == FLUSH:
                self.root_synced = True
            if self.late_final_serial is not None and ordinal == 8:
                self.late_final_sent = True
        raise ValueError("NBD request budget exhausted")


def load_initial(path):
    # O_PATH pins the inode without opening it for I/O. Reopen only a verified
    # regular inode, using the Linux descriptor path to avoid a path race.
    fd = os.open(path, os.O_PATH | os.O_NOFOLLOW)
    try:
        info = os.fstat(fd)
        if not stat.S_ISREG(info.st_mode) or not 0 < info.st_size <= MAX_IMAGE:
            raise ValueError("initial image must be a nonempty regular file of at most 128 MiB")
        with open(f"/proc/self/fd/{fd}", "rb") as source:
            data = bytearray(source.read(info.st_size + 1))
            if len(data) != info.st_size or len(data) % 512:
                raise ValueError("initial image must be stable and contain only complete sectors")
    finally:
        os.close(fd)
    return data


def run(args):
    staged = load_initial(args.initial)
    args.run_dir.mkdir(mode=0o700)
    socket_path = args.run_dir / "export.sock"
    with (
        (args.run_dir / "durable.raw").open("x+b") as durable,
        (args.run_dir / "trace.jsonl").open("x", encoding="utf-8") as trace,
        socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as listener,
        ((args.run_dir / "timing.jsonl").open("x", encoding="utf-8")
         if args.timing else nullcontext()) as timing,
        (open_timeout_serial(args.fail_first_flush_after_timeout)
         if args.fail_first_flush_after_timeout is not None else nullcontext()) as timeout_serial,
        (open_timeout_serial(args.delay_final_success)
         if args.delay_final_success is not None else nullcontext()) as late_final_serial,
    ):
        durable.write(staged)
        durable.flush()
        os.fsync(durable.fileno())
        export = Export(staged, durable, trace, args.readonly, args.cut_before, args.cut_after,
                        timing, args.fail_first_flush, timeout_serial, args.fail_second_write,
                        args.fail_final_flush_after_durable, late_final_serial,
                        args.fail_precommit_read, args.observe_only, args.fail_postcommit_read)
        listener.bind(os.fspath(socket_path))
        listener.listen(1)
        try:
            listener.settimeout(args.timeout)
            export.record("ready", bytes=len(staged), readonly=args.readonly)
            channel, _ = listener.accept()
            with channel:
                channel.settimeout(args.timeout)
                try:
                    result = export.serve(channel)
                except (EOFError, ConnectionResetError, BrokenPipeError):
                    result = "peer_closed"
                finally:
                    if timing is not None:
                        export.record_timing("channel_close_start")
            if timing is not None:
                export.record_timing("channel_close_end")
            export.record("end", result=result, mutations=export.mutations)
            if (args.cut_before or args.cut_after) and result != "cut":
                raise ValueError("session ended before requested cut")
            if (args.fail_first_flush or args.fail_first_flush_after_timeout) and not export.failed_flush:
                raise ValueError("session ended before requested FLUSH error")
            if args.fail_second_write and not export.failed_write:
                raise ValueError("session ended before requested staged WRITE error")
            if args.fail_final_flush_after_durable and not export.failed_final_flush:
                raise ValueError("session ended before requested final durable FLUSH error")
            if (args.fail_precommit_read or args.fail_postcommit_read) and not export.read_failed:
                raise ValueError("missing post-barrier checkpoint read")
            if args.delay_final_success and not export.late_final_sent:
                raise ValueError("session ended before the late final success reply")
        finally:
            socket_path.unlink()


def positive(value):
    result = int(value)
    if result < 1:
        raise argparse.ArgumentTypeError("value must be positive")
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--initial", required=True, type=Path)
    parser.add_argument("--run-dir", required=True, type=Path)
    parser.add_argument("--readonly", action="store_true")
    parser.add_argument("--timing", action="store_true",
                        help="record optional monotonic mutation timing in a separate file")
    parser.add_argument("--timeout", type=positive, default=30)
    cut = parser.add_mutually_exclusive_group()
    cut.add_argument("--cut-before", type=positive)
    cut.add_argument("--cut-after", type=positive)
    cut.add_argument("--fail-precommit-read", action="store_true",
                     help="after the first FLUSH, return EIO on native slot zero and reject further I/O")
    cut.add_argument("--fail-postcommit-read", action="store_true",
                     help="after both native FLUSH replies, return EIO on the first slot-zero READ")
    cut.add_argument("--observe-only", action="store_true",
                     help="retain the native writable device identity but refuse all mutations")
    cut.add_argument("--fail-first-flush", action="store_true",
                     help="reply EIO before applying the first FLUSH and refuse later mutations")
    cut.add_argument("--fail-first-flush-after-timeout", type=Path, metavar="FRESH_SERIAL_LOG",
                     help="hold first FLUSH until its guest deadline timeout, then reject it and later mutations")
    cut.add_argument("--fail-second-write", action="store_true",
                     help="reply EIO before applying the second staged WRITE and refuse later mutations")
    cut.add_argument("--fail-final-flush-after-durable", action="store_true",
                     help="sync the final ordered FLUSH then return EIO and refuse later mutations")
    cut.add_argument("--delay-final-success", type=Path, metavar="FRESH_SERIAL_LOG",
                     help="sync the final FLUSH, acknowledge only after guest timeout, reject later mutations")
    args = parser.parse_args()
    if args.readonly and (args.cut_before or args.cut_after or args.fail_first_flush
                          or args.fail_first_flush_after_timeout or args.fail_second_write
                          or args.fail_final_flush_after_durable or args.delay_final_success
                          or args.fail_precommit_read or args.fail_postcommit_read or args.observe_only):
        parser.error("fault modes require a writable export")
    if (args.fail_first_flush_after_timeout or args.delay_final_success) and not args.timing:
        parser.error("timeout mode requires monotonic timing evidence")
    try:
        run(args)
    except (ValueError, OSError) as error:
        print(f"durability-nbd: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
