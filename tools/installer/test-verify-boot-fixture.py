#!/usr/bin/env python3
"""Exercise prepared media readback on a fresh disposable regular image."""
import argparse
import hashlib
import os
from pathlib import Path
import subprocess
import sys
import tempfile


def digest(path):
    with path.open("rb") as image:
        return hashlib.file_digest(image, "sha256").hexdigest()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("xtask", type=Path)
    parser.add_argument("boot_tree", type=Path)
    parser.add_argument("--decoder", type=Path, help="consume the inventory with Rust efi-inventory")
    args = parser.parse_args()
    xtask = args.xtask.resolve(strict=True)
    tree = args.boot_tree.resolve(strict=True)
    tools = Path(__file__).resolve().parent

    with tempfile.TemporaryDirectory(prefix="bnix-verify-media-") as temporary:
        directory = Path(temporary) / "caller@@8 media"
        directory.mkdir()
        image = directory / "boot.raw"
        subprocess.run(
            ["bash", tools / "prepare-boot-fixture.sh", xtask, tree, image],
            check=True,
            timeout=60,
        )

        def verify(path, expected_error=None):
            result = subprocess.run(
                [sys.executable, tools / "verify-boot-fixture.py", xtask, tree, path],
                capture_output=True,
                text=True,
                timeout=60,
            )
            if expected_error is None:
                assert result.returncode == 0, result.stderr
                assert result.stdout.count("Verified ESP bytes for ") == 4, result.stdout
            else:
                assert result.returncode != 0 and expected_error in result.stderr, result.stderr

        original = digest(image)
        verify(image)
        assert digest(image) == original
        def inventory():
            return subprocess.run(
                [sys.executable, tools / "verify-boot-fixture.py", "--inventory", xtask, tree, image],
                capture_output=True,
                timeout=60,
            )

        if args.decoder is not None:
            decoder = args.decoder.resolve(strict=True)
            first = inventory()
            assert first.returncode == 0, first.stderr
            assert first.stderr.count(b"Verified ESP bytes for ") == 4, first.stderr
            again = inventory()
            assert again.returncode == 0, again.stderr
            assert first.stdout == again.stdout
            decoded = subprocess.run(
                [decoder], input=first.stdout, capture_output=True, check=True, timeout=10
            ).stdout.decode().splitlines()
            paths = (
                "EFI/BOOT/BOOTX64.EFI",
                "boot/limine/limine.conf",
                "boot/bnix-kernel",
                "boot/initramfs.bnix",
            )
            expected = [
                f"{index}\t{path}\t{(tree / path).stat().st_size}\t{digest(tree / path)}"
                for index, path in enumerate(paths, start=1)
            ]
            assert decoded == expected, (decoded, expected)
            assert digest(image) == original
        alias = directory / "alias.raw"
        alias.symlink_to(image)
        verify(alias, "regular fixture file")
        fifo = directory / "fifo"
        os.mkfifo(fifo)
        verify(fifo, "regular fixture file")
        short = directory / "short.raw"
        with short.open("xb") as raw:
            raw.truncate(128 * 1024 * 1024 - 512)
        verify(short, "regular fixture file")
        for offset, diagnostic in (
            (0, "protective MBR"),
            (512, "primary GPT"),
            (128 * 1024 * 1024 - 512, "backup GPT"),
        ):
            with image.open("r+b", buffering=0) as raw:
                raw.seek(offset)
                previous = raw.read(1)
                raw.seek(offset)
                raw.write(bytes([previous[0] ^ 1]))
                verify(image, diagnostic)
                measured = inventory()
                assert measured.returncode != 0 and diagnostic.encode() in measured.stderr
                assert not measured.stdout
                raw.seek(offset)
                raw.write(previous)
        assert digest(image) == original

        wrong = directory / "wrong.conf"
        wrong.write_text("wrong fixture boot configuration\n")
        subprocess.run(
            ["mcopy", "-o", "-i", "boot.raw@@1048576", wrong, "::/boot/limine/limine.conf"],
            cwd=directory,
            check=True,
            timeout=30,
        )
        changed = digest(image)
        assert changed != original
        verify(image, "ESP payload differs or is unreadable: boot/limine/limine.conf")
        assert digest(image) == changed
        measured = inventory()
        assert measured.returncode != 0 and b"ESP payload differs or is unreadable" in measured.stderr
        assert not measured.stdout
        assert digest(image) == changed

    print("Prepared fixture readback passed")
    if args.decoder is not None:
        print("Typed Rust decoder matched all four measured EFI sizes and SHA-256 digests")
    print("Rejected symlink, FIFO, wrong size, damaged MBR, both damaged GPT copies, and changed ESP payload")


if __name__ == "__main__":
    main()
