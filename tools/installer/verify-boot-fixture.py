#!/usr/bin/env python3
"""Read back the exact disposable B-nix GPT/FAT32 boot fixture."""
import argparse
import hashlib
import os
from pathlib import Path
import select
import stat
import struct
import subprocess
import sys
import tempfile
import time


MIB = 1024 * 1024
DISK_BYTES = 128 * MIB
SECTOR_BYTES = 512
GPT_ARRAY_SECTORS = 32
ESP_OFFSET = 2048 * SECTOR_BYTES
ESP_BYTES = 64 * MIB
TOOL_TIMEOUT = 30
READ_CHUNK = 64 * 1024
INVENTORY_HEADER = b"BNIXEFIV\x01" + bytes(7)
BOOT_FILES = (
    "EFI/BOOT/BOOTX64.EFI",
    "boot/limine/limine.conf",
    "boot/bnix-kernel",
    "boot/initramfs.bnix",
)


def open_fixture(path):
    # Inspect the named object without opening a device, FIFO or symlink for I/O.
    handle = os.open(path, os.O_PATH | os.O_NOFOLLOW)
    try:
        metadata = os.fstat(handle)
        if not stat.S_ISREG(metadata.st_mode) or metadata.st_size != DISK_BYTES:
            raise ValueError(f"{path}: expected a {DISK_BYTES}-byte regular fixture file")
        return os.open(f"/proc/self/fd/{handle}", os.O_RDONLY)
    finally:
        os.close(handle)


def read_exact(image, offset, length):
    data = os.pread(image, length, offset)
    if len(data) != length:
        raise ValueError(f"short fixture read at byte {offset}")
    return data


def compare_layout(image, reference, diagnostics):
    backup_bytes = (GPT_ARRAY_SECTORS + 1) * SECTOR_BYTES
    regions = (
        ("protective MBR", 0, SECTOR_BYTES),
        ("primary GPT", SECTOR_BYTES, backup_bytes),
        ("backup GPT", DISK_BYTES - backup_bytes, backup_bytes),
    )
    for region, offset, length in regions:
        if read_exact(image, offset, length) != read_exact(reference, offset, length):
            raise ValueError(f"{region} differs from the boot fixture layout")
        print(f"Verified {region} bytes", file=diagnostics)


def copy_esp(image, path):
    # Expose only the validated ESP extent to mtools, including for a damaged FAT.
    zero = bytes(MIB)
    with path.open("xb") as esp:
        for offset in range(ESP_OFFSET, ESP_OFFSET + ESP_BYTES, MIB):
            data = read_exact(image, offset, MIB)
            if data == zero:
                esp.seek(MIB, os.SEEK_CUR)
            else:
                esp.write(data)
        esp.truncate(ESP_BYTES)


def open_boot_source(path):
    # Preserve normal-tree symlinks while pinning the resolved regular input.
    handle = os.open(path, os.O_PATH)
    try:
        metadata = os.fstat(handle)
        if not stat.S_ISREG(metadata.st_mode):
            raise ValueError("boot tree payload must be a regular file")
        return os.open(f"/proc/self/fd/{handle}", os.O_RDONLY)
    finally:
        os.close(handle)


def stamp(metadata):
    return metadata.st_size, metadata.st_mtime_ns, metadata.st_ctime_ns


def compare_esp_file(directory, tree, name, diagnostics):
    source = tree / name
    with os.fdopen(open_boot_source(source), "rb") as expected, subprocess.Popen(
        ["mtype", "-i", "esp.raw", f"::/{name}"],
        stdout=subprocess.PIPE,
        cwd=directory,
    ) as reader:
        before = os.fstat(expected.fileno())
        deadline = time.monotonic() + TOOL_TIMEOUT
        measured = 0
        digest = hashlib.sha256()
        try:
            while True:
                remaining = deadline - time.monotonic()
                if remaining <= 0 or not select.select([reader.stdout], [], [], remaining)[0]:
                    raise ValueError(f"ESP readback timed out: {name}")
                chunk = os.read(reader.stdout.fileno(), READ_CHUNK)
                if not chunk:
                    break
                measured += len(chunk)
                if measured > ESP_BYTES or expected.read(len(chunk)) != chunk:
                    raise ValueError(f"ESP payload differs or is unreadable: {name}")
                digest.update(chunk)
            if (
                expected.read(1)
                or reader.wait(timeout=max(0, deadline - time.monotonic()))
                or stamp(before) != stamp(os.fstat(expected.fileno()))
            ):
                raise ValueError(f"ESP payload differs or is unreadable: {name}")
        finally:
            if reader.poll() is None:
                reader.kill()
    print(f"Verified ESP bytes for {name}", file=diagnostics)
    return measured, digest.digest()


def verify(path, xtask, tree, diagnostics):
    image = open_fixture(path)
    try:
        before = os.fstat(image)
        with tempfile.TemporaryDirectory(prefix="bnix-fixture-readback-") as temporary:
            directory = Path(temporary)
            reference_path = directory / "reference.raw"
            subprocess.run(
                [xtask, "installer-gpt-fixture", reference_path, "boot"],
                check=True,
                timeout=TOOL_TIMEOUT,
                stdout=diagnostics,
            )
            reference = open_fixture(reference_path)
            try:
                compare_layout(image, reference, diagnostics)
            finally:
                os.close(reference)
            copy_esp(image, directory / "esp.raw")
            measurements = [
                compare_esp_file(directory, tree, name, diagnostics)
                for name in BOOT_FILES
            ]
        if stamp(before) != stamp(os.fstat(image)):
            raise ValueError("boot fixture changed during verification")
        return measurements
    finally:
        os.close(image)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--inventory", action="store_true", help="emit the fixed binary EFI inventory")
    parser.add_argument("xtask", type=Path)
    parser.add_argument("boot_tree", type=Path)
    parser.add_argument("raw", type=Path)
    args = parser.parse_args()
    try:
        measurements = verify(
            args.raw,
            args.xtask.resolve(strict=True),
            args.boot_tree.resolve(strict=True),
            sys.stderr if args.inventory else sys.stdout,
        )
        if args.inventory:
            if any(not length for length, _ in measurements) or sum(
                length for length, _ in measurements
            ) > ESP_BYTES:
                raise ValueError("boot inventory requires four nonempty payloads within the ESP")
            report = INVENTORY_HEADER + b"".join(
                struct.pack("<QQ32s", file_id, length, digest)
                for file_id, (length, digest) in enumerate(measurements, start=1)
            )
            sys.stdout.buffer.write(report)
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        parser.exit(1, f"Boot fixture readback failed: {error}\n")


if __name__ == "__main__":
    main()
