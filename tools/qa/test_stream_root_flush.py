"""Independent streaming metadata and old payload evidence checks."""

import hashlib
import io
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

import stream_root_flush as audit


class RootFlush(unittest.TestCase):
    def test_exact_metadata_and_guards(self):
        # Pinned contiguous byte ranges from retained CI evidence 18162446410.
        pages = audit.metadata()
        for first, end, digest in (
            (0, 7, "ecb5a98e7e9d9d21d689bbbae75a87a619a1879ceee8af717b87cc943971277e"),
            (132305, 132308, "fea3f6b8fc9b395d3dfee7ab6048bdde0ded3fc1243bfaaeb067270ea69ec112"),
        ):
            actual = b"".join(pages[i] for i in range(first, end))
            self.assertEqual(hashlib.sha256(actual).hexdigest(), digest)
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "disk.raw"
            with path.open("xb") as file:
                file.truncate(audit.trace.DISK_SIZE)
                for lba, data in pages.items():
                    file.seek((audit.trace.FIRST + lba) * 512)
                    file.write(data)
                for lba, value in zip((63, 32832, 33999, 66768), b"GHIJ"):
                    file.seek((audit.trace.FIRST + lba) * 512)
                    file.write(bytes([value]) * 512)
            with path.open("rb") as file:
                audit.check_pages(file)
            for lba in [*pages, *audit.GUARDS, 7, 33998, 139999]:
                with self.subTest(lba=lba):
                    # Corrupt only padding on metadata so a valid CRC is insufficient.
                    with path.open("r+b") as file:
                        file.seek((audit.trace.FIRST + lba) * 512 + 511)
                        original = file.read(1)
                        file.seek(-1, 1)
                        file.write(bytes([original[0] ^ 1]))
                        with self.assertRaisesRegex(ValueError, "mismatch|gap"):
                            audit.check_pages(file)
                        file.seek((audit.trace.FIRST + lba) * 512 + 511)
                        file.write(original)

    def test_fragment_order_and_offset_survive_the_physical_jump(self):
        logical = bytes((31 * i + 17 * (i // 257)) % 256 for i in range(1024))
        image = logical[512:] + logical[:512]
        with patch.object(audit.trace, "FIRST", 0), patch.object(audit, "OLD", ((1, 2), (0, 1))):
            self.assertEqual(audit.retained(io.BytesIO(image)), hashlib.sha256(logical).hexdigest())
            for bad in [logical, bytes(512) + image[512:], image[:-1]]:
                with self.assertRaises(ValueError):
                    audit.retained(io.BytesIO(bad))

    def test_staged_payload_requires_all_pattern_blocks(self):
        with patch.object(audit.trace, "media", return_value={"pattern_blocks": 65535}):
            with self.assertRaisesRegex(ValueError, "incomplete staged payload"):
                audit.verify(io.BytesIO())

    def test_regular_evidence_only(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "disk.raw"
            path.write_bytes(b"short")
            link = Path(tmp) / "alias.raw"
            link.symlink_to(path)
            for candidate in (path, link, Path(tmp)):
                with self.subTest(candidate=candidate), self.assertRaises(ValueError):
                    with audit.trace.regular(candidate, audit.trace.DISK_SIZE) as file:
                        audit.verify(file)
            self.assertEqual(path.read_bytes(), b"short")


if __name__ == "__main__":
    unittest.main()
