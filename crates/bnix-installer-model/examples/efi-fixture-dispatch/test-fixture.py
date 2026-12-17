#!/usr/bin/env python3
"""Replay measured EFI bytes through the read-only fixture approval model."""
import argparse
import hashlib
from pathlib import Path
import shutil
import struct
import subprocess
import sys
import tempfile


PATHS = (
    "EFI/BOOT/BOOTX64.EFI",
    "boot/limine/limine.conf",
    "boot/bnix-kernel",
    "boot/initramfs.bnix",
)


def digest(path):
    with path.open("rb") as file:
        return hashlib.file_digest(file, "sha256").hexdigest()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("example", type=Path)
    parser.add_argument("xtask", type=Path)
    parser.add_argument("boot_tree", type=Path)
    parser.add_argument("--sha256sum", type=Path, required=True)
    args = parser.parse_args()
    example, xtask, boot_tree, sha256sum = (
        path.resolve(strict=True)
        for path in (args.example, args.xtask, args.boot_tree, args.sha256sum)
    )
    repo = Path(__file__).resolve().parents[4]
    tools = repo / "tools/installer"
    with tempfile.TemporaryDirectory(prefix="bnix-efi-dispatch-") as directory:
        directory = Path(directory)
        media = directory / "prepared.raw"
        inventory = directory / "measured.bin"
        stage = directory / "staged"
        target = directory / "disposable.raw"
        with target.open("xb") as raw:
            raw.truncate(128 * 1024 * 1024)
        subprocess.run(
            ["bash", tools / "prepare-boot-fixture.sh", xtask, boot_tree, media],
            check=True,
            timeout=60,
        )
        with inventory.open("xb") as report:
            subprocess.run(
                [sys.executable, tools / "verify-boot-fixture.py", "--inventory", xtask, boot_tree, media],
                stdout=report,
                check=True,
                timeout=60,
            )
        for path in PATHS:
            (stage / path).parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(boot_tree / path, stage / path)

        def run(mode, *appended, raw=target, reserve=1024 * 1024, expected=None, program=sha256sum):
            result = subprocess.run(
                [example, mode, program, raw, inventory, str(reserve), *appended],
                text=True,
                capture_output=True,
                timeout=30,
            )
            if expected is None:
                assert result.returncode == 0, result.stderr
                return result.stdout.strip()
            assert result.returncode != 0 and expected in result.stderr, result.stderr
            assert not result.stdout, result.stdout

        baseline = [digest(path) for path in (target, media, inventory)]
        review = run("review")
        assert review.count("sha256=") == 4, review
        token = review.splitlines()[-1].removeprefix("review=")
        assert len(token) == 64, token
        ready = run("verify", stage, token)
        required = sum(((stage / path).stat().st_size + 511) // 512 * 512 for path in PATHS)
        required += 1024 * 1024
        assert ready.startswith("verified disposable EFI copy ticket "), ready
        assert f"files=4 required_bytes={required} " in ready, ready
        assert [digest(path) for path in (target, media, inventory)] == baseline

        def evidence(approved=token, error=None):
            result = subprocess.run(
                [example, "evidence", sha256sum, target, inventory, str(1024 * 1024), stage, approved],
                capture_output=True,
                timeout=30,
            )
            if error is None:
                assert result.returncode == 0, result.stderr
                return result.stdout
            assert result.returncode != 0 and error in result.stderr.decode(), result.stderr
            assert not result.stdout

        def inspect(record, error=None):
            result = subprocess.run(
                [example, "inspect", sha256sum], input=record, capture_output=True, timeout=30
            )
            if error is None:
                assert result.returncode == 0, result.stderr
                return result.stdout.decode().strip()
            assert result.returncode != 0 and error.encode() in result.stderr, result.stderr
            assert not result.stdout

        record = evidence()
        assert record == evidence()
        assert len(record) == 336 and record[:16] == b"BNIXEFID\x01" + bytes(7)
        expected = target.stat()
        words = (
            expected.st_dev, expected.st_ino, expected.st_size, 1024 * 1024,
            *divmod(expected.st_mtime_ns, 1_000_000_000),
            *divmod(expected.st_ctime_ns, 1_000_000_000),
        )
        canon = b"B-nix EFI fixture review v1\x00" + struct.pack("<QQQQqqqq", *words) + inventory.read_bytes()
        assert hashlib.sha256(canon).hexdigest() == token
        assert record[96:128] == bytes.fromhex(token)
        assert record[128:] == inventory.read_bytes()
        inspected = inspect(record)
        assert inspected.startswith("verified EFI fixture evidence "), inspected
        assert f"required_bytes={required} " in inspected and f"review={token}" in inspected
        assert inspected.count("sha256=") == 4

        inspect(record[:-1], "Size")
        inspect(record + b"\x00", "Size")
        inspect(record[:8] + b"\x02" + record[9:], "Format")
        invalid = bytearray(record)
        struct.pack_into("<QQ", invalid, 48, required + 512, expected.st_size - required - 512)
        inspect(invalid, "Fit")
        invalid = bytearray(record)
        struct.pack_into("<Q", invalid, 32, 700)
        inspect(invalid, "Target")
        invalid = bytearray(record)
        invalid[96] ^= 1
        inspect(invalid, "Digest")
        inspect(record[:-1] + bytes([record[-1] ^ 1]), "Digest")

        changed_file = stage / PATHS[1]
        original = changed_file.read_bytes()
        changed_file.write_bytes(bytes([original[0] ^ 1]) + original[1:])
        run("verify", stage, token, expected="Digest")
        evidence(error="Digest")
        changed_file.write_bytes(original + b"x")
        run("verify", stage, token, expected="file length")
        changed_file.unlink()
        run("verify", stage, token, expected="staged EFI file")
        changed_file.symlink_to(boot_tree / PATHS[1])
        run("verify", stage, token, expected="local regular fixture file")
        changed_file.unlink()
        changed_file.write_bytes(original)
        run("verify", stage, token, reserve=0, expected="review token does not match")
        exact_report = inventory.read_bytes()
        inventory.write_bytes(exact_report[:-1] + bytes([exact_report[-1] ^ 1]))
        run("verify", stage, token, expected="review token does not match")
        inventory.write_bytes(exact_report)
        assert [digest(path) for path in (target, media, inventory)] == baseline

        short = directory / "small.raw"
        with short.open("xb") as raw:
            raw.truncate(512)
        run("verify", stage, token, raw=short, expected="review token does not match")
        short_token = run("review", raw=short).splitlines()[-1].removeprefix("review=")
        run("verify", stage, short_token, raw=short, expected="InsufficientCapacity")

        initial_target = directory / "target.initial"
        target.rename(initial_target)
        with target.open("xb") as raw:
            raw.truncate(128 * 1024 * 1024)
        run("verify", stage, token, expected="review token does not match")
        # Hold the in-progress verification at its first staged-file hash
        # and change only this test's disposable target before revalidation.
        race_token = run("review").splitlines()[-1].removeprefix("review=")
        counter = directory / "digest-counter"
        wrapper = directory / "race-sha256sum"
        wrapper.write_text(
            f"#!{sys.executable}\n"
            "import os, sys\nfrom pathlib import Path\n"
            f"counter = Path({str(counter)!r})\n"
            "calls = int(counter.read_text()) + 1 if counter.exists() else 1\n"
            "counter.write_text(str(calls))\n"
            f"if calls == 2: os.truncate({str(target)!r}, 64 * 1024 * 1024)\n"
            f"os.execv({str(sha256sum)!r}, [{str(sha256sum)!r}, *sys.argv[1:]])\n"
        )
        wrapper.chmod(0o700)
        run("verify", stage, race_token, program=wrapper, expected="target changed during verification")
        assert target.stat().st_size == 64 * 1024 * 1024
        assert [digest(path) for path in (media, inventory)] == baseline[1:]
        evidence(error="review token does not match")
        print(ready)
        print("Round-tripped deterministic 336-byte evidence under separate CLI verification")
        print("Refused altered, missing, symlinked and oversized staged EFI files")
        print("Refused altered review evidence, a new or changed target and insufficient target capacity")


if __name__ == "__main__":
    main()
