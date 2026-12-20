import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

import native_full_volume as fixture


class FullVolumeTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.image = fixture.encode_fixture()

    def test_full_volume_and_exact_digest(self):
        self.assertEqual(fixture.crc32c(b"123456789"), 0xE3069283)
        self.assertEqual(fixture.verify_image(self.image), fixture.EXPECTED_SHA256)
        self.assertEqual(fixture.BLOCKS, 1984)
        self.assertEqual(fixture.FILLER_SIZE, 1010688)

    def test_checksum_and_payload_changes_are_rejected(self):
        for lba, offset in [(1, 16), (64, 60), (66, 80), (70, 72), (72, 0), (2047, 511)]:
            with self.subTest(lba=lba):
                changed = bytearray(self.image)
                changed[lba * fixture.SECTOR + offset] ^= 1
                with self.assertRaises(ValueError):
                    fixture.verify_image(changed)

    def test_unclaimed_disk_bytes_are_still_covered(self):
        changed = bytearray(self.image)
        changed[2050 * fixture.SECTOR] = 42
        with self.assertRaisesRegex(ValueError, "complete image SHA-256 differs"):
            fixture.verify_image(changed)

    def test_wrong_length_is_rejected(self):
        with self.assertRaisesRegex(ValueError, "incorrect regular image size"):
            fixture.verify_image(self.image[:-1])

    def test_cli_fresh_only_and_exact_regular_readback(self):
        with tempfile.TemporaryDirectory() as directory:
            output = Path(directory) / "volume.raw"
            command = [sys.executable, str(Path(fixture.__file__))]
            first = subprocess.run([*command, "--create", str(output)], capture_output=True)
            self.assertEqual(first.returncode, 0, first.stderr)
            self.assertEqual(output.read_bytes(), self.image)
            second = subprocess.run([*command, "--create", str(output)], capture_output=True)
            self.assertNotEqual(second.returncode, 0)
            self.assertEqual(output.read_bytes(), self.image)
            check = subprocess.run([*command, "--verify", str(output)], capture_output=True)
            self.assertEqual(check.returncode, 0, check.stderr)
            self.assertIn(fixture.EXPECTED_SHA256.encode(), check.stdout)
            if hasattr(os, "symlink"):
                link = Path(directory) / "linked.raw"
                try:
                    link.symlink_to(output)
                except OSError:
                    return  # Windows hosts without symbolic link permission.
                self.assertNotEqual(subprocess.run([*command, "--verify", str(link)], capture_output=True).returncode, 0)
                self.assertEqual(output.read_bytes(), self.image)


if __name__ == "__main__":
    unittest.main()
