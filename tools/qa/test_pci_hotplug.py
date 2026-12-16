import json
import runpy
import socket
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import Mock
from pathlib import Path

HELPER = Path(__file__).with_name("pci-hotplug.py")
READY = b"BNIX_PCI_HOTPLUG_READY bridge=00:06.0 bus=02 target=02:00.0\n"


class HotplugTest(unittest.TestCase):
    def launch(self, root, attach="true", timeout="2"):
        return subprocess.Popen(
            [
                sys.executable, str(HELPER), "--socket", str(root / "qmp.sock"),
                "--serial", str(root / "serial.log"), "--attach", attach,
                "--timeout", timeout,
            ],
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
        )

    def test_waits_for_matching_complete_marker_and_sends_exactly_one_device(self):
        with tempfile.TemporaryDirectory() as name:
            root = Path(name)
            serial = root / "serial.log"
            serial.write_bytes(READY.replace(b"target=02", b"target=03") + READY[:-1])
            with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as server:
                server.bind(str(root / "qmp.sock"))
                server.listen(1)
                server.settimeout(0.2)
                with self.launch(root) as helper:
                    with self.assertRaises(TimeoutError):
                        server.accept()
                    with serial.open("ab") as log:
                        log.write(b"\n")
                    server.settimeout(2)
                    client, _ = server.accept()
                    with client, client.makefile("rwb") as stream:
                        client.settimeout(2)
                        stream.write(b'{"QMP":{"version":{},"capabilities":[]}}\r\n')
                        stream.flush()
                        self.assertEqual(
                            json.loads(stream.readline()),
                            {"execute": "qmp_capabilities", "id": "qmp_capabilities"},
                        )
                        stream.write(
                            b'{"event":"RESET"}\r\n{"return":{},"id":"qmp_capabilities"}\r\n'
                        )
                        stream.flush()
                        self.assertEqual(
                            json.loads(stream.readline()),
                            {
                                "execute": "device_add",
                                "id": "device_add",
                                "arguments": {
                                    "driver": "virtio-blk-pci",
                                    "bus": "p416rp", "addr": "0x0",
                                    "drive": "pci-probe",
                                    "disable-legacy": "on",
                                    "id": "p416virtio",
                                },
                            },
                        )
                        stream.write(b'{"return":{},"id":"device_add"}\r\n')
                        stream.flush()
                        self.assertEqual(stream.readline(), b"")
                    stdout, stderr = helper.communicate(timeout=3)
                    self.assertEqual(helper.returncode, 0, stderr)
                    self.assertIn("device attached", stdout)

    def test_only_disconnect_after_device_add_send_is_ambiguous(self):
        scope = runpy.run_path(str(HELPER))
        qmp_type = scope["Qmp"]
        lost = scope["DeviceAddReplyLost"]
        for disconnect in (b"", ConnectionResetError("monitor reset")):
            with self.subTest(disconnect=disconnect):
                channel = Mock()
                channel.recv.side_effect = [b'{"event":"SHUTDOWN"}\n', disconnect]
                with self.assertRaises(lost):
                    qmp_type(channel, float("inf")).command("device_add")
                channel.sendall.assert_called_once()

        for disconnect in (b"", ConnectionResetError("monitor reset")):
            with self.subTest(capabilities=disconnect):
                channel = Mock()
                channel.recv.side_effect = [disconnect]
                with self.assertRaises(scope["QmpDisconnected"]):
                    qmp_type(channel, float("inf")).command("qmp_capabilities")

        channel = Mock()
        channel.sendall.side_effect = ConnectionResetError("monitor reset during send")
        with self.assertRaises(ConnectionResetError):
            qmp_type(channel, float("inf")).command("device_add")
        channel.recv.assert_not_called()

        for messages, kind in (
            ([TimeoutError("deadline expired")], TimeoutError),
            ([b'{"return":', b""], ValueError),
            ([b'{"return":{},"id":"unexpected"}\n'], ValueError),
            ([b'{"error":{"class":"GenericError"},"id":"device_add"}\n'], ValueError),
        ):
            with self.subTest(messages=messages):
                channel = Mock()
                channel.recv.side_effect = messages
                with self.assertRaises(kind) as failure:
                    qmp_type(channel, float("inf")).command("device_add")
                self.assertNotIsInstance(failure.exception, lost)

    def test_lost_device_add_reply_has_reserved_status(self):
        with tempfile.TemporaryDirectory() as name:
            root = Path(name)
            (root / "serial.log").write_bytes(READY)
            with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as server:
                server.bind(str(root / "qmp.sock"))
                server.listen(1)
                server.settimeout(2)
                with self.launch(root) as helper:
                    client, _ = server.accept()
                    with client, client.makefile("rwb") as stream:
                        client.settimeout(2)
                        stream.write(b'{"QMP":{}}\n')
                        stream.flush()
                        self.assertEqual(json.loads(stream.readline())["id"], "qmp_capabilities")
                        stream.write(b'{"return":{},"id":"qmp_capabilities"}\n')
                        stream.flush()
                        self.assertEqual(json.loads(stream.readline())["id"], "device_add")
                    stdout, stderr = helper.communicate(timeout=3)
                    self.assertEqual(helper.returncode, 3, stderr)
                    self.assertFalse(stdout)
                    self.assertIn("device_add sent, reply lost", stderr)

    def test_unexpected_reply_and_readiness_timeout_fail(self):
        with tempfile.TemporaryDirectory() as name:
            root = Path(name)
            with self.launch(root, timeout="0.15") as helper:
                _, stderr = helper.communicate(timeout=2)
                self.assertEqual(helper.returncode, 1)
                self.assertIn("deadline expired", stderr)
            (root / "serial.log").write_bytes(READY)
            with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as server:
                server.bind(str(root / "qmp.sock"))
                server.listen(1)
                server.settimeout(2)
                with self.launch(root) as helper:
                    client, _ = server.accept()
                    with client, client.makefile("rwb") as stream:
                        client.settimeout(2)
                        stream.write(b'{"QMP":{}}\n')
                        stream.flush()
                        self.assertEqual(json.loads(stream.readline())["id"], "qmp_capabilities")
                        stream.write(b'{"return":{},"id":"unexpected"}\n')
                        stream.flush()
                        self.assertEqual(stream.readline(), b"")
                    stdout, stderr = helper.communicate(timeout=3)
                    self.assertEqual(helper.returncode, 1)
                    self.assertFalse(stdout)
                    self.assertIn("unexpected QMP reply", stderr)
            with self.launch(root, attach="false") as helper:
                stdout, stderr = helper.communicate(timeout=2)
                self.assertEqual(helper.returncode, 0)
                self.assertFalse(stdout or stderr)


if __name__ == "__main__":
    unittest.main()
