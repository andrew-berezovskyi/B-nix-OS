"""Protocol and crash-model checks for the disposable NBD server."""

import json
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


def connect(path):
    channel = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    channel.settimeout(3)
    try:
        channel.connect(str(path))
        assert struct.unpack(">QQH", receive(channel, 18)) == (0x4E42444D41474943, OPTION_MAGIC, 3)
        channel.sendall(struct.pack(">IQII", 3, OPTION_MAGIC, 7, 6) + bytes(6))
        _, option, reply, length = struct.unpack(">QIII", receive(channel, 20))
        assert (option, reply, length) == (7, 3, 12)
        kind, size, flags = struct.unpack(">HQH", receive(channel, length))
        assert kind == 0 and size == len(ORIGINAL) and flags & 4
        assert struct.unpack(">QIII", receive(channel, 20))[1:] == (7, 1, 0)
        return channel
    except BaseException:
        channel.close()
        raise


class DurabilityTest(unittest.TestCase):
    @contextmanager
    def fixture(self, root, name, initial, *arguments):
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
                self.assertEqual(process.returncode, 0, stderr)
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

    @unittest.skipUnless(shutil.which("qemu-io"), "QEMU qemu-io is not installed")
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


if __name__ == "__main__":
    unittest.main()
