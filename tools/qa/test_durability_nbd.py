"""Protocol and crash-model checks for the disposable NBD server."""

import errno
import json
import select
import shutil
import socket
import struct
import subprocess
import sys
import tempfile
import time
import unittest
from contextlib import contextmanager
from pathlib import Path

SERVER = Path(__file__).with_name("durability_nbd.py")
OPTION_MAGIC = 0x49484156454F5054
SECTOR = 512
ORIGINAL = bytes(4 * SECTOR)
ROOT = bytes([0x41]) * SECTOR
CHECKPOINT = bytes([0x92]) * SECTOR
TIMEOUT_MARKER = (b"BNIX_VIRTIO_FLUSH_TIMING begin_tsc=1000 end_tsc=Some(25001001) polls=20 "
                  b"used_start=65535 used_last=Some(65535) status=None result=Timeout "
                  b"deadline_tsc=Some(25001000) timeout=Some(Deadline) deadline_resampled=1")


def receive(channel, size):
    data = bytearray()
    while len(data) < size:
        chunk = channel.recv(size - len(data))
        if not chunk:
            raise EOFError
        data.extend(chunk)
    return bytes(data)


def exchange(channel, command, offset=0, size=0, data=b""):
    channel.sendall(struct.pack(">IHHQQI", 0x25609513, 0, command, 7, offset, size) + data)
    error = None
    if command != 2:
        magic, error, handle = struct.unpack(">IIQ", receive(channel, 16))
        assert magic == 0x67446698 and handle == 7
        if command == 0 and not error:
            return receive(channel, size)
    return error


def connect(path, expected_size=len(ORIGINAL)):
    channel = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    channel.settimeout(3)
    try:
        channel.connect(str(path))
        assert struct.unpack(">QQH", receive(channel, 18)) == (0x4E42444D41474943, OPTION_MAGIC, 3)
        channel.sendall(struct.pack(">IQII", 3, OPTION_MAGIC, 7, 6) + bytes(6))
        _, option, reply, length = struct.unpack(">QIII", receive(channel, 20))
        assert (option, reply, length) == (7, 3, 12)
        kind, size, flags = struct.unpack(">HQH", receive(channel, length))
        assert kind == 0 and size == expected_size and flags & 4
        assert struct.unpack(">QIII", receive(channel, 20))[1:] == (7, 1, 0)
        return channel
    except BaseException:
        channel.close()
        raise


class DurabilityTest(unittest.TestCase):
    def test_dirty_spans_cover_only_the_written_bytes(self):
        from durability_nbd import dirty_spans
        self.assertEqual(list(dirty_spans([])), [])
        spans = [(9, 12), (2, 6), (4, 7), (2, 3), (12, 14), (2, 6)]
        self.assertEqual(list(dirty_spans(spans)), [(2, 7), (9, 14)])
        self.assertEqual(list(dirty_spans([(i * SECTOR, (i + 1) * SECTOR)
                                           for i in range(82, 77, -1)])),
                         [(78 * SECTOR, 83 * SECTOR)])

    def test_overlapping_epochs_and_clean_flush_preserve_unrelated_bytes(self):
        with tempfile.TemporaryDirectory() as name:
            root = Path(name)
            original = root / "fresh.raw"
            expected = bytearray(bytes(range(256)) * 8)
            original.write_bytes(expected)
            with self.fixture(root, "epochs", original, "--timing") as (folder, path):
                durable = folder / "durable.raw"
                with connect(path) as channel:
                    for epoch in [[(2045, b"end"), (511, b"abcd"), (509, b"XYZ")],
                                  [], [(0, b"first"), (514, b"last")]]:
                        old = bytes(expected)
                        for start, payload in epoch:
                            self.assertEqual(exchange(channel, 1, start, len(payload), payload), 0)
                            expected[start:start + len(payload)] = payload
                        self.assertEqual(durable.read_bytes(), old)
                        self.assertEqual(exchange(channel, 3), 0)
                        self.assertEqual(durable.read_bytes(), expected)
                    exchange(channel, 2)
            events = [json.loads(line)["event"] for line in
                      (folder / "timing.jsonl").read_text().splitlines()]
            self.assertEqual(events.count("fsync_start"), 3)
            self.assertEqual(events.count("fsync_end"), 3)

    @contextmanager
    def fixture(self, root, name, initial, *arguments, expected_error=None):
        folder = root / name
        channel_path = folder / "export.sock"
        with subprocess.Popen(
            [sys.executable, str(SERVER), "--initial", str(initial), "--run-dir", str(folder),
             "--timeout", "3", *arguments],
            stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True,
        ) as process:
            try:
                deadline = time.monotonic() + 3
                while not channel_path.exists() and time.monotonic() < deadline and process.poll() is None:
                    time.sleep(0.01)
                self.assertTrue(channel_path.exists(), "fixture failed to bind its private socket")
                yield folder, channel_path
                _, stderr = process.communicate(timeout=5)
                if expected_error is None:
                    self.assertEqual(process.returncode, 0, stderr)
                else:
                    self.assertEqual(process.returncode, 1, stderr)
                    self.assertIn(expected_error, stderr)
            finally:
                if process.poll() is None:
                    process.kill()

    def test_all_ordered_cuts_and_readonly_reopen(self):
        commands = [(1, 2 * SECTOR, SECTOR, ROOT), (3, 0, 0, b""),
                    (1, 0, SECTOR, CHECKPOINT), (3, 0, 0, b"")]
        with tempfile.TemporaryDirectory() as name:
            root = Path(name)
            original = root / "fresh.raw"
            original.write_bytes(ORIGINAL)
            for boundary in ("before", "after"):
                for ordinal in range(1, 5):
                    with self.subTest(boundary=boundary, ordinal=ordinal):
                        label = f"{boundary}-{ordinal}"
                        with self.fixture(root, label, original, f"--cut-{boundary}", str(ordinal)) as (folder, path):
                            with connect(path) as channel:
                                for index, command in enumerate(commands[:ordinal], 1):
                                    if index == ordinal:
                                        with self.assertRaises(EOFError):
                                            exchange(channel, *command)
                                    else:
                                        self.assertEqual(exchange(channel, *command), 0)
                        trace = [json.loads(line) for line in (folder / "trace.jsonl").read_text().splitlines()]
                        self.assertEqual(
                            [event["operation"] for event in trace if event["event"] == "request"],
                            ["write", "flush", "write", "flush"][:ordinal],
                        )
                        self.assertEqual(len([event for event in trace if event["event"] == "reply"]), ordinal - 1)
                        self.assertEqual(trace[-2]["boundary"], boundary)
                        expected = bytearray(ORIGINAL)
                        if ordinal > 2 or (ordinal == 2 and boundary == "after"):
                            expected[2 * SECTOR:3 * SECTOR] = ROOT
                        if ordinal == 4 and boundary == "after":
                            expected[:SECTOR] = CHECKPOINT
                        durable = folder / "durable.raw"
                        self.assertEqual(durable.read_bytes(), expected)
                        with self.fixture(root, f"{label}-reopen", durable, "--readonly") as (reopened, path):
                            with connect(path) as channel:
                                self.assertEqual(exchange(channel, 0, 0, len(ORIGINAL)), expected)
                                self.assertNotEqual(exchange(channel, 1, 0, SECTOR, ROOT), 0)
                                exchange(channel, 2)
                        self.assertEqual((reopened / "durable.raw").read_bytes(), expected)
            self.assertEqual(original.read_bytes(), ORIGINAL)

    def test_timing_sidecar_preserves_trace_and_flush_boundaries(self):
        with tempfile.TemporaryDirectory() as name:
            root = Path(name)
            original = root / "fresh.raw"
            original.write_bytes(ORIGINAL)
            for boundary in ("before", "after"):
                without_timing = None
                for timing in (False, True):
                    options = ("--timing",) if timing else ()
                    with self.fixture(root, f"{boundary}-{timing}", original,
                                      f"--cut-{boundary}", "2", *options) as (folder, path):
                        with connect(path) as channel:
                            self.assertEqual(exchange(channel, 1, 2 * SECTOR, SECTOR, ROOT), 0)
                            with self.assertRaises(EOFError):
                                exchange(channel, 3)
                    trace = (folder / "trace.jsonl").read_bytes()
                    sidecar = folder / "timing.jsonl"
                    if not timing:
                        without_timing = trace
                        self.assertFalse(sidecar.exists())
                        continue
                    self.assertEqual(trace, without_timing)
                    events = [json.loads(line) for line in sidecar.read_text().splitlines()]
                    self.assertEqual([event["mono_ns"] for event in events],
                                     sorted(event["mono_ns"] for event in events))
                    self.assertEqual(
                        [event["event"] for event in events if event.get("ordinal") == 2],
                        ["request", "cut"] if boundary == "before" else
                        ["request", "fsync_start", "fsync_end", "cut"],
                    )
                    self.assertEqual([event["event"] for event in events[-2:]],
                                     ["channel_close_start", "channel_close_end"])
                    self.assertTrue(all(event["handle"] == "0000000000000007"
                                        for event in events if "ordinal" in event))
                    expected = ORIGINAL if boundary == "before" else bytes(1024) + ROOT + bytes(512)
                    self.assertEqual((folder / "durable.raw").read_bytes(), expected)
            self.assertEqual(original.read_bytes(), ORIGINAL)

    # Model the ordinary request order with distinct, synthetic sector bytes.
    # The guest suite independently checks the complete tag 0x3a image.
    def publish_native(self, channel, durable, initial):
        expected = bytearray(initial)
        slot = 64 * SECTOR
        for lba in range(78, 83):
            data = bytes([lba]) * SECTOR
            self.assertEqual(exchange(channel, 1, lba * SECTOR, SECTOR, data), 0)
            expected[lba * SECTOR:(lba + 1) * SECTOR] = data
        self.assertEqual(exchange(channel, 3), 0)
        self.assertEqual(durable.read_bytes(), expected)
        for lba in (82, 81, 73, 80, 64, 65):
            self.assertEqual(exchange(channel, 0, lba * SECTOR, SECTOR),
                             expected[lba * SECTOR:(lba + 1) * SECTOR])
        self.assertEqual(exchange(channel, 1, slot, SECTOR, CHECKPOINT), 0)
        self.assertEqual(durable.read_bytes(), expected)
        self.assertEqual(exchange(channel, 3), 0)
        expected[slot:slot + SECTOR] = CHECKPOINT
        self.assertEqual(durable.read_bytes(), expected)
        return expected

    def test_precommit_read_still_fails_before_the_slot_write(self):
        with tempfile.TemporaryDirectory() as name:
            root = Path(name)
            initial = bytes(84 * SECTOR)
            original = root / "base.raw"
            original.write_bytes(initial)
            with self.fixture(root, "early", original, "--fail-precommit-read") as (folder, path):
                with connect(path, len(initial)) as channel:
                    for lba in range(78, 83):
                        self.assertEqual(exchange(channel, 1, lba * SECTOR, SECTOR, ROOT), 0)
                    self.assertEqual(exchange(channel, 3), 0)
                    self.assertEqual(exchange(channel, 0, 64 * SECTOR, SECTOR), errno.EIO)
                    exchange(channel, 2)
            trace = [json.loads(line) for line in (folder / "trace.jsonl").read_text().splitlines()]
            self.assertEqual(trace[-2], dict(event="precommit_eio", offset=64 * SECTOR, length=SECTOR))
            self.assertEqual(trace[-1]["mutations"], 6)
            self.assertEqual((folder / "durable.raw").read_bytes(), bytes(78 * SECTOR) + ROOT * 5 + bytes(SECTOR))

    def test_postcommit_read_error_follows_both_successful_barriers(self):
        with tempfile.TemporaryDirectory() as name:
            root = Path(name)
            original = root / "base.raw"
            initial = bytes([0x39]) * (84 * SECTOR)
            original.write_bytes(initial)
            with self.fixture(root, "read-error", original, "--timing", "--fail-postcommit-read") as (folder, path):
                durable = folder / "durable.raw"
                with connect(path, len(initial)) as channel:
                    expected = self.publish_native(channel, durable, initial)
                    self.assertEqual(exchange(channel, 0, 64 * SECTOR, SECTOR), errno.EIO)
                    self.assertEqual(exchange(channel, 3), errno.EIO)
                    self.assertEqual(exchange(channel, 3), errno.EIO)
                    exchange(channel, 2)
            trace = [json.loads(line) for line in (folder / "trace.jsonl").read_text().splitlines()]
            self.assertEqual([e["ordinal"] for e in trace if e["event"] == "reply"], list(range(1, 9)))
            self.assertEqual([e["ordinal"] for e in trace if e.get("durable")], [6, 8])
            self.assertEqual(trace[-5:], [
                dict(event="reply", ordinal=8, operation="flush"),
                dict(event="postcommit_eio", offset=64 * SECTOR, length=SECTOR),
                dict(event="drain_refused", errno=errno.EIO),
                dict(event="drain_refused", errno=errno.EIO),
                dict(event="end", result="disconnect", mutations=8),
            ])
            timing = [json.loads(line) for line in (folder / "timing.jsonl").read_text().splitlines()]
            self.assertEqual([e["ordinal"] for e in timing if e["event"] == "fsync_end"], [6, 8])
            self.assertEqual([e["event"] for e in timing if e.get("ordinal") == 8][-3:],
                             ["fsync_end", "reply_start", "reply_end"])
            self.assertEqual(durable.read_bytes(), expected)
            with self.fixture(root, "reopen", durable, "--observe-only") as (_, path):
                with connect(path, len(initial)) as channel:
                    self.assertEqual(exchange(channel, 0, 0, len(initial)), expected)
                    exchange(channel, 2)
            self.assertEqual(original.read_bytes(), initial)

    def test_postcommit_fault_rejects_wrong_prefix_or_missing_slot_read(self):
        with tempfile.TemporaryDirectory() as name:
            root = Path(name)
            initial = bytes(84 * SECTOR)
            original = root / "base.raw"
            original.write_bytes(initial)
            for label, args, message in [
                ("early", (3,), "unexpected mutation"),
                ("wrong-slot", (1, 65 * SECTOR, SECTOR, ROOT), "unexpected mutation"),
                ("wrong-width", (1, 78 * SECTOR, 2 * SECTOR, ROOT * 2), "unexpected mutation"),
                ("short-read", (0, 64 * SECTOR, SECTOR - 1), "unexpected checkpoint read size"),
                ("overlap", (0, 63 * SECTOR, 2 * SECTOR), "unexpected overlapping"),
                ("ninth", (3,), "unexpected mutation"),
                ("missing", (2,), "missing post-barrier"),
                ("retry", (0, 64 * SECTOR, SECTOR), "after terminal postcommit"),
                ("late-write", (1, 64 * SECTOR, SECTOR, ROOT), "after terminal postcommit"),
            ]:
                with self.subTest(label=label), self.fixture(
                        root, label, original, "--fail-postcommit-read", expected_error=message) as (folder, path):
                    durable = folder / "durable.raw"
                    expected = initial
                    with connect(path, len(initial)) as channel:
                        if label not in ("early", "wrong-slot", "wrong-width"):
                            expected = self.publish_native(channel, durable, initial)
                        if label in ("retry", "late-write"):
                            self.assertEqual(exchange(channel, 0, 64 * SECTOR, SECTOR), errno.EIO)
                        if label == "missing":
                            exchange(channel, *args)
                        else:
                            with self.assertRaises(EOFError):
                                exchange(channel, *args)
                    self.assertEqual(durable.read_bytes(), expected)

    def test_postcommit_mode_is_exclusive_and_requires_writable_export(self):
        with tempfile.TemporaryDirectory() as name:
            root = Path(name)
            for option in ("--fail-precommit-read", "--fail-final-flush-after-durable", "--observe-only", "--readonly"):
                result = subprocess.run([sys.executable, str(SERVER), "--initial", str(root / "absent"),
                                         "--run-dir", str(root / "unused"), "--fail-postcommit-read", option],
                                        capture_output=True, timeout=5)
                self.assertEqual(result.returncode, 2)
                self.assertFalse((root / "unused").exists())

    def test_durable_final_flush_error_keeps_new_image_without_success_ack(self):
        with tempfile.TemporaryDirectory() as name:
            root = Path(name)
            original = root / "fresh.raw"
            original.write_bytes(ORIGINAL)
            with self.fixture(root, "final-ack", original, "--timing", "--fail-final-flush-after-durable") as (folder, path):
                with connect(path) as channel:
                    for _ in range(5):
                        self.assertEqual(exchange(channel, 1, 2 * SECTOR, SECTOR, ROOT), 0)
                    self.assertEqual(exchange(channel, 3), 0)
                    staged_root = bytes(2 * SECTOR) + ROOT + bytes(SECTOR)
                    self.assertEqual((folder / "durable.raw").read_bytes(), staged_root)
                    self.assertEqual(exchange(channel, 1, 0, SECTOR, CHECKPOINT), 0)
                    self.assertEqual((folder / "durable.raw").read_bytes(), staged_root)
                    self.assertEqual(exchange(channel, 3), errno.EIO)
                    published = CHECKPOINT + bytes(SECTOR) + ROOT + bytes(SECTOR)
                    self.assertEqual((folder / "durable.raw").read_bytes(), published)
                    self.assertEqual(exchange(channel, 1, SECTOR, SECTOR, ROOT), errno.EIO)
                    self.assertEqual(exchange(channel, 3), errno.EIO)
                    self.assertIsNone(exchange(channel, 2))
            trace = [json.loads(line) for line in (folder / "trace.jsonl").read_text().splitlines()]
            self.assertEqual([e["ordinal"] for e in trace if e["event"] == "applied"], list(range(1, 9)))
            self.assertEqual([e["ordinal"] for e in trace if e["event"] == "applied" and e["durable"]], [6, 8])
            self.assertEqual([e["ordinal"] for e in trace if e["event"] == "reply"], list(range(1, 8)))
            self.assertEqual([e["first_final_flush"] for e in trace if e["event"] == "error_reply"], [1, 0, 0])
            timing = [json.loads(line) for line in (folder / "timing.jsonl").read_text().splitlines()]
            self.assertEqual([e["ordinal"] for e in timing if e["event"] == "fsync_end"], [6, 8])
            sync_end = next(e["mono_ns"] for e in timing if e["event"] == "fsync_end" and e["ordinal"] == 8)
            reply_start = next(e["mono_ns"] for e in timing if e["event"] == "error_reply_start" and e["ordinal"] == 8)
            self.assertLessEqual(sync_end, reply_start)
            with self.fixture(root, "fresh-reopen", folder / "durable.raw", "--readonly") as (reopened, path):
                with connect(path) as channel:
                    self.assertEqual(exchange(channel, 0, 0, len(ORIGINAL)), published)
                    self.assertIsNone(exchange(channel, 2))
            self.assertEqual((reopened / "durable.raw").read_bytes(), published)
            self.assertEqual(original.read_bytes(), ORIGINAL)

    def test_late_success_requires_final_sync_and_complete_timeout_before_reply(self):
        with tempfile.TemporaryDirectory() as name:
            root = Path(name)
            original = root / "fresh.raw"
            original.write_bytes(ORIGINAL)
            serial = root / "serial.log"
            serial.touch()
            with self.fixture(root, "late", original, "--timing", "--delay-final-success", str(serial)) as (folder, path):
                with connect(path) as channel:
                    for _ in range(5):
                        self.assertEqual(exchange(channel, 1, 2 * SECTOR, SECTOR, ROOT), 0)
                    self.assertEqual(exchange(channel, 3), 0)
                    self.assertEqual(exchange(channel, 1, 0, SECTOR, CHECKPOINT), 0)
                    channel.sendall(struct.pack(">IHHQQI", 0x25609513, 0, 3, 77, 0, 0))
                    with serial.open("ab", buffering=0) as log:
                        log.write(TIMEOUT_MARKER)
                        deadline = time.monotonic() + 2
                        while "flush_hold_start" not in (folder / "timing.jsonl").read_text():
                            self.assertLess(time.monotonic(), deadline)
                            time.sleep(0.01)
                        published = CHECKPOINT + bytes(SECTOR) + ROOT + bytes(SECTOR)
                        self.assertEqual((folder / "durable.raw").read_bytes(), published)
                        self.assertFalse(select.select([channel], [], [], 0)[0])
                        log.write(b"\n")
                    self.assertEqual(struct.unpack(">IIQ", receive(channel, 16)), (0x67446698, 0, 77))
                    self.assertEqual(exchange(channel, 1, SECTOR, SECTOR, ROOT), errno.EIO)
                    self.assertEqual(exchange(channel, 3), errno.EIO)
                    self.assertIsNone(exchange(channel, 2))
            self.assertEqual((folder / "durable.raw").read_bytes(), published)
            self.assertEqual(original.read_bytes(), ORIGINAL)

    def test_second_write_error_preserves_staged_and_durable_boundaries(self):
        with tempfile.TemporaryDirectory() as name:
            root = Path(name)
            original = root / "fresh.raw"
            original.write_bytes(ORIGINAL)
            with self.fixture(root, "write-error", original, "--timing", "--fail-second-write") as (folder, path):
                with connect(path) as channel:
                    self.assertEqual(exchange(channel, 1, 2 * SECTOR, SECTOR, ROOT), 0)
                    self.assertEqual(exchange(channel, 1, 0, SECTOR, CHECKPOINT), errno.EIO)
                    self.assertEqual(exchange(channel, 0, 0, SECTOR), ORIGINAL[:SECTOR])
                    self.assertEqual(exchange(channel, 0, 2 * SECTOR, SECTOR), ROOT)
                    self.assertEqual(exchange(channel, 1, SECTOR, SECTOR, CHECKPOINT), errno.EIO)
                    self.assertEqual(exchange(channel, 3), errno.EIO)
                    self.assertIsNone(exchange(channel, 2))
            trace = [json.loads(line) for line in (folder / "trace.jsonl").read_text().splitlines()]
            self.assertEqual([e for e in trace if e["event"] == "applied"],
                             [{"event": "applied", "ordinal": 1, "operation": "write", "durable": False}])
            self.assertEqual([e["first_write"] for e in trace if e["event"] == "error_reply"], [1, 0, 0])
            self.assertEqual((folder / "durable.raw").read_bytes(), ORIGINAL)
            self.assertEqual(original.read_bytes(), ORIGINAL)

    def test_explicit_flush_eio_keeps_transport_live_without_publication(self):
        with tempfile.TemporaryDirectory() as name:
            root = Path(name)
            original = root / "fresh.raw"
            original.write_bytes(ORIGINAL)
            with self.fixture(root, "fault", original,
                              "--fail-first-flush", "--timing") as (folder, path):
                with connect(path) as channel:
                    self.assertEqual(exchange(channel, 1, 2 * SECTOR, SECTOR, ROOT), 0)
                    self.assertEqual(exchange(channel, 3), errno.EIO)
                    self.assertEqual(exchange(channel, 0, 2 * SECTOR, SECTOR), ROOT)
                    self.assertEqual(exchange(channel, 1, 0, SECTOR, CHECKPOINT), errno.EIO)
                    self.assertEqual(exchange(channel, 3), errno.EIO)
                    self.assertEqual(exchange(channel, 0, 0, SECTOR), bytes(SECTOR))
                    exchange(channel, 2)
            trace = [json.loads(line) for line in (folder / "trace.jsonl").read_text().splitlines()]
            self.assertEqual([event["ordinal"] for event in trace if event["event"] == "applied"], [1])
            self.assertEqual([event["ordinal"] for event in trace if event["event"] == "reply"], [1])
            self.assertEqual(
                [(event["ordinal"], event["operation"], event["errno"], event["first_flush"])
                 for event in trace if event["event"] == "error_reply"],
                [(2, "flush", errno.EIO, 1), (3, "write", errno.EIO, 0), (4, "flush", errno.EIO, 0)],
            )
            self.assertEqual(trace[-1]["result"], "disconnect")
            self.assertEqual((folder / "durable.raw").read_bytes(), ORIGINAL)
            self.assertEqual(original.read_bytes(), ORIGINAL)
            with self.fixture(root, "reopen", folder / "durable.raw", "--readonly") as (reopen, path):
                with connect(path) as channel:
                    self.assertEqual(exchange(channel, 0, 0, len(ORIGINAL)), ORIGINAL)
                    exchange(channel, 2)
            self.assertEqual((reopen / "durable.raw").read_bytes(), ORIGINAL)

    @unittest.skipUnless(shutil.which("qemu-io"), "QEMU qemu-io is not installed")
    def test_timeout_mode_waits_for_complete_deadline_record_and_keeps_media(self):
        from durability_nbd import timeout_marker, await_timeout, open_timeout_serial
        import io
        self.assertIsNone(timeout_marker(TIMEOUT_MARKER))
        self.assertEqual(timeout_marker(TIMEOUT_MARKER + b"\r\n"), TIMEOUT_MARKER)
        last = TIMEOUT_MARKER.replace(b"polls=20", b"polls=16777216")
        self.assertEqual(timeout_marker(last + b"\n"), last)
        with self.assertRaises(ValueError):
            await_timeout(io.BytesIO(), watchdog_ns=0)
        for bad in [TIMEOUT_MARKER.replace(b"Some(65535)", b"Some(0)"),
                    TIMEOUT_MARKER.replace(b"polls=20", b"polls=4294967296"),
                    TIMEOUT_MARKER.replace(b"polls=20", b"polls=16777217"),
                    TIMEOUT_MARKER.replace(b"Some(25001001)", b"Some(25000999)"),
                    TIMEOUT_MARKER.replace(b"status=None", b"status=Some(1)"),
                    TIMEOUT_MARKER.replace(b"resampled=1", b"resampled=0"),
                    TIMEOUT_MARKER + b"\n" + TIMEOUT_MARKER]:
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                timeout_marker(bad + b"\n")
        with tempfile.TemporaryDirectory() as name:
            root = Path(name)
            original = root / "fresh.raw"
            original.write_bytes(ORIGINAL)
            serial = root / "guest.serial.log"
            serial.touch()
            stale = root / "stale.log"
            stale.write_bytes(TIMEOUT_MARKER + b"\n")
            alias = root / "alias.log"
            alias.symlink_to(serial)
            for path in (stale, alias):
                with self.assertRaises(ValueError):
                    open_timeout_serial(path)
            with self.fixture(root, "timeout", original, "--timing", "--fail-first-flush-after-timeout",
                              str(serial)) as (folder, path):
                with connect(path) as channel:
                    self.assertEqual(exchange(channel, 1, 2 * SECTOR, SECTOR, ROOT), 0)
                    channel.sendall(struct.pack(">IHHQQI", 0x25609513, 0, 3, 7, 0, 0))
                    channel.settimeout(0.05)
                    with self.assertRaises(socket.timeout):
                        channel.recv(1)
                    serial.write_bytes(TIMEOUT_MARKER)
                    with self.assertRaises(socket.timeout):
                        channel.recv(1)
                    with serial.open("ab") as stream:
                        stream.write(b"\r\n")
                    channel.settimeout(3)
                    self.assertEqual(struct.unpack(">IIQ", receive(channel, 16)), (0x67446698, errno.EIO, 7))
                    self.assertEqual(exchange(channel, 3), errno.EIO)
                    self.assertIsNone(exchange(channel, 2))
            self.assertEqual((folder / "durable.raw").read_bytes(), ORIGINAL)
            self.assertEqual(original.read_bytes(), ORIGINAL)
            timing = [json.loads(line) for line in (folder / "timing.jsonl").read_text().splitlines()]
            hold = next(e for e in timing if e["event"] == "flush_hold_start")
            observation = next(e for e in timing if e["event"] == "flush_timeout_observed")
            reply = next(e for e in timing if e["event"] == "error_reply_start")
            self.assertEqual([e["ordinal"] for e in (hold, observation, reply)], [2, 2, 2])
            self.assertEqual(observation["marker"], TIMEOUT_MARKER.decode())
            self.assertLess(hold["mono_ns"], observation["mono_ns"])
            self.assertLessEqual(observation["mono_ns"], reply["mono_ns"])
            trace = [json.loads(line) for line in (folder / "trace.jsonl").read_text().splitlines()]
            self.assertEqual([e["ordinal"] for e in trace if e["event"] == "applied"], [1])

    def test_qemu_client_write_flush_and_read(self):
        with tempfile.TemporaryDirectory() as name:
            root = Path(name)
            original = root / "fresh.raw"
            original.write_bytes(ORIGINAL)
            with self.fixture(root, "qemu", original) as (folder, path):
                result = subprocess.run(
                    ["qemu-io", "-f", "raw", "-c", "write -P 0x41 1024 512", "-c", "flush",
                     "-c", "read -P 0x41 1024 512", f"nbd:unix:{path}"],
                    capture_output=True, text=True, timeout=5,
                )
                self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertEqual((folder / "durable.raw").read_bytes(), bytes(1024) + ROOT + bytes(512))
            self.assertEqual(original.read_bytes(), ORIGINAL)


class OrdinaryReleaseVerdictTest(unittest.TestCase):
    def test_bounded_exact_initial_fixture_selection(self):
        import hashlib
        from unittest.mock import patch
        import native_volume_release_failure as replay

        with tempfile.TemporaryDirectory() as name:
            root = Path(name)
            data = bytes([0xa5]) * (4096 * SECTOR)
            other = bytes([0x5a]) * len(data)
            with patch.object(replay, "ORIGINAL_SHA", hashlib.sha256(data).hexdigest()):
                for label, contents in (("disk-z", data), ("disk-a", data), ("disk-b", other)):
                    child = root / label
                    child.mkdir()
                    (child / "write-probe.raw").write_bytes(contents)
                selected, observed, candidates, matches = replay.select_initial(root)
                self.assertEqual((selected.parent.name, observed, candidates, matches),
                                 ("disk-a", data, 3, 2))
                self.assertEqual((root / "disk-b/write-probe.raw").read_bytes(), other)
                (root / "disk-link").symlink_to(root / "disk-a", target_is_directory=True)
                with self.assertRaises(ValueError):
                    replay.select_initial(root)
                (root / "disk-link").unlink()
                (root / "disk-b/write-probe.raw").write_bytes(b"truncated")
                with self.assertRaises(ValueError):
                    replay.select_initial(root)
                (root / "disk-b/write-probe.raw").write_bytes(other)
                (root / "disk-a/write-probe.raw").unlink()
                (root / "disk-a/write-probe.raw").symlink_to(root / "disk-z/write-probe.raw")
                with self.assertRaises(ValueError):
                    replay.select_initial(root)
                (root / "disk-a/write-probe.raw").unlink()
                (root / "disk-a/write-probe.raw").write_bytes(other)
                (root / "disk-z/write-probe.raw").write_bytes(other)
                with self.assertRaises(ValueError):
                    replay.select_initial(root)
                (root / "disk-a/write-probe.raw").write_bytes(data)
                for index in range(30):
                    child = root / f"disk-extra-{index}"
                    child.mkdir()
                    with (child / "write-probe.raw").open("xb") as output:
                        output.truncate(len(data))
                with self.assertRaises(ValueError):
                    replay.select_initial(root)

    def test_explicit_error_guest_requires_request_error_and_exact_teardown(self):
        from native_volume_release_failure import (
            check_failure, BOOT_REGISTRY, DEVICE_RELEASE, FAILED, HOTPLUG_READY, INIT_RETIRED, INIT_STARTED,
            PANIC_MESSAGE, PRIMARY, RELEASE, ROUTE,
        )
        flush = (b"BNIX_VIRTIO_FLUSH_TIMING begin_tsc=1 end_tsc=Some(2) polls=1 "
                 b"used_start=65535 used_last=Some(0) status=Some(1) result=RequestError "
                 b"deadline_tsc=Some(3) timeout=None deadline_resampled=0")
        memory = b"BNIX_PCI_HOTPLUG_WINDOW kind=memory base=0000000081000000 end=0000000081100000"
        prefetch = b"BNIX_PCI_HOTPLUG_WINDOW kind=prefetch base=000000c000000000 end=000000c000100000"
        claim = (b"BNIX_STORAGE_DEVICE_CLAIM generation=1 bdf=01:00.0 vendor=1af4 device=1042 first=01 last=02 "
                 b"memory_start=0000000081000000 memory_end=0000000081100000 prefetch_start=000000c000000000 prefetch_end=000000c000100000 active=1")
        records = [
            BOOT_REGISTRY, ROUTE, memory, prefetch, HOTPLUG_READY, claim, INIT_STARTED,
            flush,
            b"BNIX_STORAGE_SCOPED_FLUSH_FAILURE phase=root completed_writes=5 completed_flushes=0 attempted_flushes=1 poisoned=1 error=Request(Io)",
            b"storage-rw-flush-failure-ok",
            b"init: native child reaped status=23",
            INIT_RETIRED,
            b"BNIX_STORAGE_NATIVE_EXIT_FAILURE recovery_required=1 owners=1 retired=1 live_owners=0 live_descriptors=0 retired_open=1",
            RELEASE + b"1 owners=0 descriptors=0", PRIMARY, DEVICE_RELEASE, FAILED,
            b"BNIX_PANIC panicked at kernel/src/main.rs:175:40:",
            PANIC_MESSAGE,
        ]
        raw = b"\n".join(records) + b"\n"
        check_failure(raw)
        stage = (raw.replace(flush + b"\n", b"")
                 .replace(b"BNIX_STORAGE_SCOPED_FLUSH_FAILURE phase=root completed_writes=5 completed_flushes=0 attempted_flushes=1",
                          b"BNIX_STORAGE_SCOPED_WRITE_FAILURE lba=15 completed_writes=1 completed_flushes=0 attempted_writes=2")
                 .replace(b"storage-rw-flush-failure-ok", b"storage-rw-stage-failure-ok"))
        check_failure(stage, expect_write_error=True)
        final = raw.replace(b"phase=root completed_writes=5 completed_flushes=0 attempted_flushes=1",
                            b"phase=checkpoint completed_writes=6 completed_flushes=1 attempted_flushes=2")
        check_failure(final, expect_final_flush_error=True)
        late = final.replace(b"end_tsc=Some(2)", b"end_tsc=Some(4)")
        check_failure(late, expect_final_flush_error=True)
        check_failure(late.replace(b"resampled=0", b"resampled=1"), expect_final_flush_error=True)
        for changed in (raw, final.replace(b"Request(Io)", b"Timeout"),
                        final.replace(b"completed_flushes=1", b"completed_flushes=0"),
                        final.replace(RELEASE + b"1", RELEASE + b"0"), final + b"BNIX_BOOT_OK\n"):
            with self.assertRaises(ValueError):
                check_failure(changed, expect_final_flush_error=True)
        with self.assertRaises(ValueError):
            check_failure(final)
        from native_volume_release_failure import (
            check_reopen, ORIGINAL as ORIGINAL_REPORT, PUBLISHED, PUBLISHED_RELEASE, PUBLISHED_REOPEN, REOPENED,
        )
        reopen = b"\n".join([
            BOOT_REGISTRY, ROUTE, memory, prefetch, HOTPLUG_READY, claim, INIT_STARTED, PUBLISHED,
            b"init: native child reaped status=23", INIT_RETIRED, PUBLISHED_RELEASE + b"0 owners=0 descriptors=0",
            b"BNIX_STORAGE_NATIVE_FILES owners=1 retired=1 archive_opens=0 persistent_opens=1 persistent_read_bytes=600 retired_open=0 descriptors=0",
            DEVICE_RELEASE, PUBLISHED_REOPEN, b"BNIX_BOOT_OK",
        ]) + b"\n"
        check_reopen(reopen, published=True)
        old_reopen = (reopen.replace(PUBLISHED, ORIGINAL_REPORT)
                      .replace(PUBLISHED_RELEASE, RELEASE)
                      .replace(PUBLISHED_REOPEN, REOPENED))
        check_reopen(old_reopen)
        for changed in (old_reopen, reopen.replace(PUBLISHED, ORIGINAL_REPORT),
                        reopen.replace(PUBLISHED_RELEASE, RELEASE), reopen.replace(PUBLISHED_REOPEN, REOPENED)):
            with self.assertRaises(ValueError):
                check_reopen(changed, published=True)
        for changed in (raw, stage.replace(b"error=Request(Io)", b"error=Timeout"),
                        stage.replace(b"completed_writes=1", b"completed_writes=2"),
                        stage.replace(b"lba=15", b"lba=14"),
                        stage.replace(b"retired_open=1", b"retired_open=0"),
                        stage + flush + b"\n", stage + b"BNIX_BOOT_OK\n"):
            with self.assertRaises(ValueError):
                check_failure(changed, expect_write_error=True)
        clock = b"BNIX_VIRTIO_FLUSH_CLOCK pit_divisor=11932 samples=1000000,1000010 deadline_ticks=25000000"
        sample = b"BNIX_VIRTIO_POST_TIMEOUT before_tsc=Some(25001003) used=Some(65535) after_tsc=Some(25001004)"
        delayed = raw.replace(flush, b"\n".join([clock, TIMEOUT_MARKER, sample])).replace(
            b"error=Request(Io)", b"error=Timeout")
        check_failure(delayed, expect_timeout=True)
        late = final.replace(flush, b"\n".join([clock, TIMEOUT_MARKER, sample])).replace(
            b"error=Request(Io)", b"error=Timeout")
        check_failure(late, expect_late_final_success=True)
        for invalid in (delayed, final, late.replace(b"retired=1", b"retired=0"),
                        late.replace(b"live_descriptors=0", b"live_descriptors=1"),
                        late + b"BNIX_BOOT_OK\n"):
            with self.assertRaises(ValueError):
                check_failure(invalid, expect_late_final_success=True)
        check_failure(delayed.replace(b" used=Some(65535)", b" used=Some(0)"), expect_timeout=True)
        for invalid, mode in [(raw, True), (delayed, False),
                              (delayed.replace(sample, b""), True),
                              (delayed + sample + b"\n", True),
                              (delayed.replace(b"25001003", b"25001000"), True),
                              (delayed.replace(b"25001004", b"25001002"), True),
                              (delayed.replace(b"25001004", b"18446744073709551616"), True),
                              (delayed.replace(b" used=Some(65535)", b" used=Some(1)"), True),
                              (raw + sample + b"\n", False),
                              (delayed.replace(b"status=None", b"status=Some(1)"), True),
                              (delayed.replace(b"deadline_ticks=25000000", b"deadline_ticks=100000000"), True),
                              (delayed.replace(clock + b"\n", b""), True),
                              (delayed.replace(b"retired_open=1", b"retired_open=0"), True)]:
            with self.assertRaises(ValueError):
                check_failure(invalid, expect_timeout=mode)
        for old, changed in [
            (b"result=RequestError", b"result=Timeout"),
            (b"deadline_resampled=0", b"deadline_resampled=1"),
            (b"timeout=None", b"timeout=Some(Deadline)"),
            (b"polls=1 ", b"polls=0 "),
            (b"polls=1 ", b"polls=16777217 "),
            (b"used_start=65535", b"used_start=131071"),
            (b"end_tsc=Some(2)", b"end_tsc=Some(0)"),
            (b"deadline_resampled=0", b"deadline_resampled=0 result=Timeout"),
            (b"used_last=Some(0)", b"used_last=Some(65535)"),
            (b"error=Request(Io)", b"error=Timeout"),
            (RELEASE + b"1", RELEASE + b"0"),
            (b"retired_open=1", b"retired_open=0"),
            (b"frames_restored=1", b"frames_restored=0"),
            (b"memory_start=0000000081000000", b"memory_start=0000000081000001"),
            (b"selector_restored=1 active=0", b"selector_restored=0 active=0"),
        ]:
            with self.subTest(changed=changed), self.assertRaises(ValueError):
                check_failure(raw.replace(old, changed))
        with self.assertRaises(ValueError):
            check_failure(raw + b"BNIX_BOOT_OK\n")
        with self.assertRaises(ValueError):
            check_failure(raw + RELEASE + b"1 owners=0 descriptors=0\n")
        retired = records.index(DEVICE_RELEASE)
        primary = records.index(PRIMARY)
        records[retired], records[primary] = records[primary], records[retired]
        with self.assertRaises(ValueError):
            check_failure(b"\n".join(records) + b"\n")

    def test_exact_final_durable_flush_error_chronology_and_reopen(self):
        from native_volume_release_failure import check_final_flush_requests
        expected = [("write", lba * SECTOR, SECTOR) for lba in range(78, 83)]
        expected += [("flush", 0, 0), ("write", 64 * SECTOR, SECTOR), ("flush", 0, 0),
                     ("flush", 0, 0), ("flush", 0, 0)]
        requests = [{"event": "request", "ordinal": i, "operation": operation,
                     "offset": offset, "length": size} for i, (operation, offset, size) in enumerate(expected, 1)]
        trace = requests + [{"event": "applied", "ordinal": i, "operation": op, "durable": op == "flush"}
                            for i, (op, _, _) in enumerate(expected[:8], 1)]
        trace += [{"event": "reply", "ordinal": i, "operation": op}
                  for i, (op, _, _) in enumerate(expected[:7], 1)]
        trace += [{"event": "error_reply", "ordinal": i, "operation": "flush", "errno": errno.EIO,
                   "first_final_flush": int(i == 8)} for i in (8, 9, 10)]
        trace += [{"event": "end", "result": "disconnect", "mutations": 10}]
        timing = [{"event": "request", "ordinal": e["ordinal"], "operation": e["operation"],
                   "mono_ns": e["ordinal"] * 100, "handle": "1"} for e in requests]
        timing += [{"event": "reply_end", "ordinal": e["ordinal"], "operation": e["operation"],
                    "mono_ns": e["ordinal"] * 100 + 30, "handle": "1"} for e in requests[:7]]
        timing += [{"event": event, "ordinal": ordinal, "operation": "flush", "handle": "1",
                    "mono_ns": ordinal * 100 + delta}
                   for ordinal in (6, 8) for event, delta in (("fsync_start", 5), ("fsync_end", 15))]
        timing += [{"event": "error_reply_end", "ordinal": ordinal, "operation": "flush", "handle": "1",
                    "mono_ns": ordinal * 100 + 30, "errno": errno.EIO} for ordinal in (8, 9, 10)]
        timing += [{"event": "error_reply_start", "ordinal": 8, "operation": "flush", "handle": "1",
                    "mono_ns": 820, "errno": errno.EIO}]
        writes = [f"nbd_send_request Sending request: {{ .from = {lba * SECTOR}, .len = 512, .type = 1 (write) }}"
                  for lba in (78, 79, 80, 81, 82, 64)]
        flush = "nbd_send_request Sending request: { .from = 0, .len = 0, .type = 3 (flush) }"
        reply = "nbd_receive_simple_reply Got simple reply: { .error = 5 (EIO) }"
        qemu = "\n".join(writes[:5] + [flush, writes[5], flush, reply,
                         "virtio_blk_req_complete vdev 0 req 0 status 1", flush, reply, flush, reply,
                         "nbd_send_request Sending request: { .type = 2 (disconnect) }"])
        check_final_flush_requests(trace, timing, qemu, 850)
        late_trace = [{key: value for key, value in dict(e, event="reply").items()
                       if key not in ("errno", "first_final_flush")}
                      if e["event"] == "error_reply" and e["ordinal"] == 8 else e for e in trace]
        late_timing = [{**e, "event": e["event"].removeprefix("error_")}
                       if e["ordinal"] == 8 and e["event"].startswith("error_reply") else e
                       for e in timing]
        for event in late_timing:
            if event["ordinal"] == 8 and event["event"].startswith("reply"):
                event.pop("errno")
        late_timing += [
            dict(event="flush_hold_start", ordinal=8, operation="flush", handle="1", mono_ns=816),
            dict(event="flush_timeout_observed", ordinal=8, operation="flush", handle="1",
                 mono_ns=819, marker=TIMEOUT_MARKER.decode("ascii")),
        ]
        success = qemu.replace(" .error = 5 (EIO)", " .error = 0 (Success)", 1).replace("status 1", "status 0")
        check_final_flush_requests(late_trace, late_timing, success, 850, TIMEOUT_MARKER)
        for change in ({"ordinal": 6}, {"handle": "2"}, {"marker": "partial"},
                       {"mono_ns": 814}, {"mono_ns": 821}):
            with self.assertRaises(ValueError):
                check_final_flush_requests(late_trace, late_timing[:-1] + [{**late_timing[-1], **change}],
                                           success, 850, TIMEOUT_MARKER)
        for bad in (qemu, success.replace(" .error = 0 (Success)", " .error = 5 (EIO)", 1),
                    success.replace("virtio_blk_req_complete", "virtio_queue_notify x\nvirtio_blk_req_complete")):
            with self.assertRaises(ValueError):
                check_final_flush_requests(late_trace, late_timing, bad, 850, TIMEOUT_MARKER)
        with self.assertRaises(ValueError):
            check_final_flush_requests(late_trace, late_timing, success, 850)
        for bad in (qemu.replace(writes[5], writes[0]),
                    qemu.replace(flush + "\n" + writes[5], writes[5] + "\n" + flush),
                    qemu.replace(".len = 512", ".len = 256", 1)):
            with self.assertRaisesRegex(ValueError, "QEMU publication order"):
                check_final_flush_requests(trace, timing, bad, 850)
        for bad in ([e for e in timing if not (e["event"] == "fsync_end" and e["ordinal"] == 8)],
                    [{**e, "mono_ns": 821} if e["event"] == "fsync_end" and e["ordinal"] == 8 else e for e in timing],
                    [{**e, "mono_ns": 849} if e["event"] == "request" and e["ordinal"] == 9 else e for e in timing]):
            with self.assertRaises(ValueError):
                check_final_flush_requests(trace, bad, qemu, 850)
        with self.assertRaises(ValueError):
            check_final_flush_requests(trace, timing, qemu, 950)
        with self.assertRaises(ValueError):
            check_final_flush_requests([e for e in trace if not (e["event"] == "applied" and e["ordinal"] == 8)],
                                       timing, qemu, 850)
        with self.assertRaises(ValueError):
            check_final_flush_requests(trace, timing, qemu + "\nvirtio_queue_notify vdev 0 n 0", 850)

    def test_exact_staged_write_failure_prefix_and_teardown(self):
        from native_volume_release_failure import check_write_requests
        requests = [{"event": "request", "ordinal": i, "operation": op,
                     "offset": off, "length": size} for i, (op, off, size) in enumerate(
            [("write", 78 * SECTOR, SECTOR), ("write", 79 * SECTOR, SECTOR),
             ("flush", 0, 0), ("flush", 0, 0)], 1)]
        trace = requests + [
            {"event": "applied", "ordinal": 1, "operation": "write", "durable": False},
            {"event": "reply", "ordinal": 1, "operation": "write"},
        ] + [{"event": "error_reply", "ordinal": ordinal, "operation": op,
              "errno": errno.EIO, "first_write": int(ordinal == 2)}
             for ordinal, op in ((2, "write"), (3, "flush"), (4, "flush"))] + [
                 {"event": "end", "result": "disconnect", "mutations": 4}]
        timing = [{"event": "request", "ordinal": item["ordinal"], "operation": item["operation"],
                   "mono_ns": item["ordinal"] * 100, "handle": "1"} for item in requests]
        timing += [{"event": "reply_end", "ordinal": 1, "operation": "write", "mono_ns": 101, "handle": "1"}]
        timing += [{"event": "error_reply_end", "ordinal": e["ordinal"], "operation": e["operation"],
                    "mono_ns": e["ordinal"] * 100 + 1, "handle": "1", "errno": errno.EIO}
                   for e in requests[1:]]
        write = "nbd_send_request Sending request: { .type = 1 (write) }"
        flush = "nbd_send_request Sending request: { .type = 3 (flush) }"
        reply = "nbd_receive_simple_reply Got simple reply: { .error = 5 (EIO) }"
        qemu = "\n".join([write, "virtio_blk_req_complete vdev 0 req 0 status 0", write, reply,
                          "virtio_blk_req_complete vdev 0 req 0 status 1", flush, reply, flush, reply,
                          "nbd_send_request Sending request: { .type = 2 (disconnect) }"])
        check_write_requests(trace, timing, qemu, 250)
        with self.assertRaises(ValueError):
            check_write_requests(trace, timing, qemu, 350)
        with self.assertRaises(ValueError):
            check_write_requests(trace, timing, qemu, None)
        with self.assertRaises(ValueError):
            check_write_requests(trace[:-1] + [{"event": "applied", "ordinal": 2,
                                               "operation": "write", "durable": False}, trace[-1]],
                                 timing, qemu, 250)
        with self.assertRaises(ValueError):
            check_write_requests([*trace[:-1], requests[-1], trace[-1]], timing, qemu, 250)
        with self.assertRaises(ValueError):
            check_write_requests(trace, timing, qemu.replace(write, flush, 1), 250)
        with self.assertRaises(ValueError):
            check_write_requests(trace, timing, qemu + "\nvirtio_queue_notify vdev 0 n 0", 250)

    def test_exact_mutation_prefix_and_no_successful_failed_barrier(self):
        from native_volume_release_failure import check_requests
        requests = [{"event": "request", "ordinal": i, "operation": "write",
                     "offset": lba * SECTOR, "length": SECTOR}
                    for i, lba in enumerate(range(78, 83), 1)]
        requests += [{"event": "request", "ordinal": ordinal, "operation": "flush", "offset": 0, "length": 0}
                     for ordinal in (6, 7, 8)]
        trace = requests + [{"event": name, "ordinal": i}
                            for name in ("applied", "reply") for i in range(1, 6)]
        trace += [{"event": "error_reply", "ordinal": ordinal, "operation": "flush",
                   "errno": errno.EIO, "first_flush": int(ordinal == 6)} for ordinal in (6, 7, 8)]
        trace += [{"event": "end", "result": "disconnect", "mutations": 8}]
        boundary = 650
        timing = [{"event": "request", "ordinal": ordinal, "mono_ns": ordinal * 100, "handle": "1"}
                  for ordinal in range(1, 9)]
        timing.extend({"event": "error_reply_end", "ordinal": ordinal, "mono_ns": ordinal * 100 + 1,
                       "handle": "1", "errno": errno.EIO} for ordinal in (6, 7, 8))
        send = "nbd_send_request Sending request: { .type = 3 (flush) }"
        reply = "nbd_receive_simple_reply Got simple reply: { .error = 5 (EIO) }"
        qemu = "\n".join([
            "virtio_queue_notify vdev 0 n 0", send, reply,
            "virtio_blk_req_complete vdev 0 req 0 status 1", send, reply, send, reply,
            "nbd_send_request Sending request: { .type = 2 (disconnect) }",
        ])
        check_requests(trace, False, timing, qemu, boundary)
        proof = [{"event": event, "ordinal": 6, "operation": "flush", "handle": "1", "mono_ns": timestamp}
                 for event, timestamp in [("flush_hold_start", 600), ("flush_timeout_observed", 601),
                                          ("error_reply_start", 601)]]
        proof[1]["marker"] = TIMEOUT_MARKER.decode()
        delayed_timing = timing + proof
        check_requests(trace, False, delayed_timing, qemu, boundary, TIMEOUT_MARKER)
        for modified in [timing, delayed_timing[:-1], timing + [proof[0], {**proof[1], "mono_ns": 602}, proof[2]],
                         timing + [proof[0], {**proof[1], "handle": "2"}, proof[2]]]:
            with self.assertRaises(ValueError):
                check_requests(trace, False, modified, qemu, boundary, TIMEOUT_MARKER)
        with self.assertRaises(ValueError):
            check_requests(trace, False, delayed_timing, qemu, boundary)
        with self.assertRaises(ValueError):
            check_requests(trace, False, delayed_timing,
                           qemu.replace(send, send + "\nvirtio_queue_notify vdev 0 n 0", 1),
                           boundary, TIMEOUT_MARKER)
        with self.assertRaises(ValueError):
            check_requests(trace, False, timing, qemu, 750)
        with self.assertRaises(ValueError):
            check_requests(trace, False, timing, qemu)
        with self.assertRaises(ValueError):
            check_requests(trace[:-1] + [{"event": "applied", "ordinal": 6}, trace[-1]],
                           False, timing, qemu, boundary)
        with self.assertRaises(ValueError):
            check_requests(trace[:-1] + [requests[-1], trace[-1]], False, timing, qemu, boundary)
        changed = [dict(event) for event in trace]
        changed[6]["operation"] = "write"
        with self.assertRaises(ValueError):
            check_requests(changed, False, timing, qemu, boundary)
        with self.assertRaises(ValueError):
            check_requests(trace, False, timing, qemu + "\nvirtio_queue_notify vdev 0 n 0", boundary)
        check_requests([{"event": "read", "offset": 0, "length": SECTOR}], True)
        with self.assertRaises(ValueError):
            check_requests([{"event": "read", "offset": 0, "length": SECTOR}, requests[-1]], True)


if __name__ == "__main__":
    unittest.main()
