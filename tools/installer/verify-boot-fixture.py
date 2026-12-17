#!/usr/bin/env python3
"""Read back the exact disposable B-nix GPT/FAT32 boot fixture."""
import argparse
import os
from pathlib import Path
import stat
import subprocess
import tempfile


MIB = 1024 * 1024
DISK_BYTES = 128 * MIB
SECTOR_BYTES = 512
GPT_ARRAY_SECTORS = 32
ESP_OFFSET = 2048 * SECTOR_BYTES
ESP_BYTES = 64 * MIB
TOOL_TIMEOUT = 30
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


def compare_layout(image, reference):
    backup_bytes = (GPT_ARRAY_SECTORS + 1) * SECTOR_BYTES
    regions = (
        ("protective MBR", 0, SECTOR_BYTES),
        ("primary GPT", SECTOR_BYTES, backup_bytes),
        ("backup GPT", DISK_BYTES - backup_bytes, backup_bytes),
    )
    for region, offset, length in regions:
        if read_exact(image, offset, length) != read_exact(reference, offset, length):
            raise ValueError(f"{region} differs from the boot fixture layout")
        print(f"Verified {region} bytes")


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


def compare_esp_file(directory, tree, name):
    source = tree / name
    if not source.is_file():
        raise ValueError(f"missing boot tree payload {name}")
    with subprocess.Popen(
        ["mtype", "-i", "esp.raw", f"::/{name}"],
        stdout=subprocess.PIPE,
        cwd=directory,
    ) as reader:
        try:
            comparison = subprocess.run(
                ["cmp", "--", source, "-"], stdin=reader.stdout, timeout=TOOL_TIMEOUT
            )
            reader.stdout.close()
            if comparison.returncode or reader.wait(timeout=TOOL_TIMEOUT):
                raise ValueError(f"ESP payload differs or is unreadable: {name}")
        finally:
            if reader.poll() is None:
                reader.kill()
    print(f"Verified ESP bytes for {name}")


def verify(path, xtask, tree):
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
            )
            reference = open_fixture(reference_path)
            try:
                compare_layout(image, reference)
            finally:
                os.close(reference)
            copy_esp(image, directory / "esp.raw")
            for name in BOOT_FILES:
                compare_esp_file(directory, tree, name)
        after = os.fstat(image)
        if (before.st_size, before.st_mtime_ns, before.st_ctime_ns) != (
            after.st_size, after.st_mtime_ns, after.st_ctime_ns
        ):
            raise ValueError("boot fixture changed during verification")
    finally:
        os.close(image)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("xtask", type=Path)
    parser.add_argument("boot_tree", type=Path)
    parser.add_argument("raw", type=Path)
    args = parser.parse_args()
    try:
        verify(args.raw, args.xtask.resolve(strict=True), args.boot_tree.resolve(strict=True))
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        parser.exit(1, f"Boot fixture readback failed: {error}\n")


if __name__ == "__main__":
    main()
