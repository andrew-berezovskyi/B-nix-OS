#!/usr/bin/env python3
"""Replay native file replacement through every ordered NBD durability cut.

The unchanged root-crash launcher supplies isolated QEMU, OVMF and Unix NBD
processes. This module owns only the file-specific raw v1 byte oracle, fixture
capture, exact failure/recovery markers, and before/after matrix.
"""

import argparse
import os
import shlex
import shutil
import stat
import struct
import subprocess
import sys
import zlib
from pathlib import Path

from virtio_root_crash import CHECKPOINT_LBA, SECTOR, SIZE, TEARDOWN, crc32c, image, launch, require

OPERATIONS = (78, 79, 80, 81, 82, None, CHECKPOINT_LBA, None)
PREFIX = "BNIX_VIRTIO_REPLACEMENT "


def sector(data, lba):
    return data[lba * SECTOR:(lba + 1) * SECTOR]


def checked_record(raw, end):
    require(struct.unpack_from("<I", raw, end)[0] == zlib.crc32(raw[:end]),
            "original metadata checksum differs")
    require(raw[end + 4:] == bytes(SECTOR - end - 4), "original metadata padding differs")
    return bytearray(raw)


def checksum(raw, end):
    struct.pack_into("<I", raw, end, zlib.crc32(raw[:end]))
    return raw


def expected_publication(original):
    """Compute independently encoded v1 publication from the immutable old fixture."""
    updated = bytearray(original)
    for lba, generation, root_lba in ((64, 7, 2), (65, 12, 8)):
        record = sector(original, lba)
        require(record[:8] == b"BNIXROOT" and struct.unpack_from("<H", record, 8)[0] == 1,
                "expected version-one checkpoint")
        require(struct.unpack_from("<QQ", record, 24) == (generation, root_lba),
                "original checkpoint identity differs")
        require(struct.unpack_from("<II", record, 56) ==
                (crc32c(sector(original, 64 + root_lba)), zlib.crc32(record[:60])),
                "original checkpoint checksum differs")
    require(original[78 * SECTOR:83 * SECTOR] == bytes(SECTOR * 5),
            "replacement allocation is not initially free and zero")
    content = bytes((index * 41 + 0xa9) % 256 for index in range(700))
    updated[78 * SECTOR:80 * SECTOR] = content + bytes(2 * SECTOR - len(content))

    inode = checked_record(sector(original, 75), 72)
    require(inode[:8] == b"BNIXFIL0" and struct.unpack_from("<QQIIHHIQQ", inode, 8) ==
            (9, 600, 1001, 2002, 0o640, 1, 512, 192, 11), "original inode identity differs")
    require(struct.unpack_from("<QQ", inode, 56) == (12, 14), "original inode extent differs")
    struct.pack_into("<Q", inode, 16, 700)
    struct.pack_into("<Q", inode, 48, 16)
    struct.pack_into("<QQ", inode, 56, 14, 16)
    updated[80 * SECTOR:81 * SECTOR] = checksum(inode, 72)

    index = checked_record(sector(original, 74), 48)
    require(index[:8] == b"BNIXIDX0" and struct.unpack_from("<QQQ", index, 24) == (10, 9, 11),
            "original index identity differs")
    struct.pack_into("<Q", index, 24, 17)
    struct.pack_into("<Q", index, 40, 16)
    updated[81 * SECTOR:82 * SECTOR] = checksum(index, 48)

    root = checked_record(sector(original, 72), 80)
    require(root[:8] == b"BNIXVOL0" and struct.unpack_from("<Q", root, 24)[0] == 8
            and struct.unpack_from("<QQQQ", root, 48) == (9, 10, 10, 11),
            "original root identity differs")
    struct.pack_into("<Q", root, 24, 18)
    struct.pack_into("<QQ", root, 64, 17, 18)
    root = checksum(root, 80)
    updated[82 * SECTOR:83 * SECTOR] = root

    checkpoint = bytearray(sector(original, CHECKPOINT_LBA))
    struct.pack_into("<QQ", checkpoint, 24, 13, 18)
    struct.pack_into("<I", checkpoint, 56, crc32c(root))
    struct.pack_into("<I", checkpoint, 60, zlib.crc32(checkpoint[:60]))
    updated[CHECKPOINT_LBA * SECTOR:(CHECKPOINT_LBA + 1) * SECTOR] = checkpoint
    differences = [lba for lba in range(SIZE // SECTOR) if sector(original, lba) != sector(updated, lba)]
    require(differences == sorted(lba for lba in OPERATIONS if lba is not None),
            "independent publication changed unexpected sectors")
    return updated


def flushed_lbas(boundary, ordinal):
    applied = OPERATIONS[:ordinal if boundary == "after" else ordinal - 1]
    last_flush = max((position for position, lba in enumerate(applied, 1) if lba is None), default=0)
    return sorted(lba for lba in applied[:last_flush] if lba is not None)


def expected_bytes(original, published, changed):
    expected = bytearray(original)
    for lba in changed:
        expected[lba * SECTOR:(lba + 1) * SECTOR] = sector(published, lba)
    return expected


def exact_failure(ordinal):
    if ordinal <= 3:
        part = "Inode" if ordinal == 3 else "Data"
        return f"File replacement staging: Device {{ part: {part}, lba: {13 + ordinal}, error: Request(Io) }}"
    if ordinal == 4:
        return "File replacement index write: Request(Io)"
    phase = ("RootWrite", "RootFlush", "CheckpointWrite", "CheckpointFlush")[ordinal - 5]
    return f"File replacement publication: Device {{ phase: {phase}, error: Request(Io) }}"


def check_cut(result, boundary, ordinal):
    qemu_exit, nbd_exit, events, serial, durable = result
    require(qemu_exit == 35 and nbd_exit == 0, f"unexpected cut result QEMU={qemu_exit} NBD={nbd_exit}")
    require(PREFIX not in serial and exact_failure(ordinal) in serial.splitlines(),
            f"missing exact failure: {exact_failure(ordinal)}")
    requests = [(item["operation"], item["offset"], item["length"])
                for item in events if item["event"] == "request"]
    expected = [("flush", 0, 0) if lba is None else ("write", lba * SECTOR, SECTOR)
                for lba in OPERATIONS[:ordinal]]
    require(requests == expected, f"unexpected NBD operation prefix: {requests}")
    cuts = [item for item in events if item["event"] == "cut"]
    require(len(cuts) == 1 and cuts[0]["ordinal"] == ordinal and cuts[0]["boundary"] == boundary,
            "missing exact NBD cut")
    replies = [item["ordinal"] for item in events if item["event"] == "reply"]
    require(replies == list(range(1, ordinal)), f"unexpected reply ordinals: {replies}")
    applied = [item["ordinal"] for item in events if item["event"] == "applied"]
    applied_count = ordinal if boundary == "after" else ordinal - 1
    require(applied == list(range(1, applied_count + 1)), f"unexpected applied ordinals: {applied}")
    return durable


def reopen_marker(serial, changed):
    lines = [line for line in serial.splitlines() if line.startswith(PREFIX)]
    common = f"{PREFIX}bdf=01:00.0 phase=reopen partition=1 first=64 last=255 "
    if CHECKPOINT_LBA in changed:
        detail = ("slot=0 generation=13 root_lba=18 previous_generation=12 previous_root=8 "
                  "bytes=700 old_trees_match=1 file_match=1 ")
    else:
        detail = ("slot=1 generation=12 root_lba=8 previous_generation=7 previous_root=2 "
                  f"bytes=600 old_trees_match=1 file_match=1 staged={int(bool(changed))} ")
    return lines == [common + detail + TEARDOWN]


def capture_qemu(arguments):
    directory = Path(os.environ["BNIX_FILE_CRASH_CAPTURE"])
    for argument in arguments:
        if argument.startswith("if=none,id=pci-probe,format=raw,") and argument.endswith("write-probe.raw"):
            disk = Path(argument.split(",file=", 1)[1])
            iso = Path(arguments[arguments.index("-cdrom") + 1])
            phase = "reopen" if ",readonly=on," in argument else "commit"
            if (directory / f"{phase}.iso").exists():
                break
            with iso.open("rb") as source, (directory / f"{phase}.iso").open("xb") as saved:
                shutil.copyfileobj(source, saved)
            fixture = "published.raw" if phase == "reopen" else "initial.raw"
            with (directory / fixture).open("xb") as saved:
                saved.write(image(disk))
            break
    qemu = os.environ["BNIX_FILE_CRASH_QEMU"]
    os.execv(qemu, [qemu, *arguments])


def prepare(directory):
    qemu = shutil.which("qemu-system-x86_64")
    require(qemu is not None, "qemu-system-x86_64 is required")
    directory.mkdir(mode=0o700)
    binary = directory / "qemu-system-x86_64"
    with binary.open("x", encoding="utf-8") as script:
        script.write(f"#!/bin/sh\nexec {shlex.quote(sys.executable)} {shlex.quote(str(Path(__file__).resolve()))} --capture-qemu \"$@\"\n")
    binary.chmod(0o700)
    env = {
        **os.environ,
        "BNIX_FILE_CRASH_CAPTURE": str(directory),
        "BNIX_FILE_CRASH_QEMU": qemu,
        "PATH": f"{directory}{os.pathsep}{os.environ['PATH']}",
    }
    with (directory / "prepare.log").open("xb") as log:
        completed = subprocess.run(["cargo", "xtask", "test", "--suite", "virtio-replacement"],
                                   env=env, stdout=log, stderr=subprocess.STDOUT, timeout=300)
    require(completed.returncode == 0, "healthy replacement suite failed")
    for name in ("commit.iso", "reopen.iso", "initial.raw", "published.raw"):
        require((directory / name).is_file(), f"healthy suite did not capture {name}")
    require(image(directory / "published.raw") == expected_publication(image(directory / "initial.raw")),
            "healthy replacement differs from independent version-one byte oracle")
    print(f"captured and verified healthy file replacement fixture: {directory}")


def replay(args):
    media = (args.commit_iso, args.reopen_iso, args.ovmf / "OVMF_CODE_4M.fd",
             args.ovmf / "OVMF_VARS_4M.fd")
    require(all(stat.S_ISREG(path.lstat().st_mode) for path in media),
            "ISOs and firmware must be regular files")
    original = image(args.initial)
    published = expected_publication(original)
    require(image(args.published) == published, "healthy publication differs from independent oracle")
    require(len(os.fsencode(args.run_dir / "before-1-commit/nbd/export.sock")) < 108,
            "run directory path too long for Unix socket")
    args.run_dir.mkdir(mode=0o700)
    for boundary in ("before", "after"):
        for ordinal in range(1, len(OPERATIONS) + 1):
            label = f"{boundary}-{ordinal}"
            cut = launch(args, args.run_dir / f"{label}-commit", args.initial, args.commit_iso,
                         (boundary, ordinal))
            durable = check_cut(cut, boundary, ordinal)
            changed = flushed_lbas(boundary, ordinal)
            expected = expected_bytes(original, published, changed)
            require(image(durable) == expected, f"durable bytes differ: {label}")
            qemu, nbd, events, serial, readonly = launch(args, args.run_dir / f"{label}-reopen", durable, args.reopen_iso)
            require(qemu == 33 and nbd == 0, f"unexpected reopen exits QEMU={qemu} NBD={nbd}")
            require(reopen_marker(serial, changed), f"missing exact native recovery marker: {label}")
            require(not any(item["event"] in ("request", "write_refused") for item in events),
                    f"readonly reopen issued mutation: {label}")
            require(image(readonly) == image(durable) == expected, f"reopen changed bytes: {label}")
            generation = 13 if CHECKPOINT_LBA in changed else 12
            print(f"{label}: commit=35 reopen=33 generation={generation} changed_lbas={changed}", flush=True)
    require(image(args.initial) == original and image(args.published) == published,
            "test changed input fixtures")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--prepare-dir", type=Path)
    parser.add_argument("--commit-iso", type=Path)
    parser.add_argument("--reopen-iso", type=Path)
    parser.add_argument("--initial", type=Path)
    parser.add_argument("--published", type=Path)
    parser.add_argument("--run-dir", type=Path)
    parser.add_argument("--ovmf", type=Path, default=Path("/usr/share/OVMF"))
    args = parser.parse_args()
    replay_paths = ("commit_iso", "reopen_iso", "initial", "published", "run_dir")
    try:
        if args.prepare_dir is not None:
            require(not any(getattr(args, field) for field in replay_paths), "prepare and replay are exclusive")
            prepare(args.prepare_dir.absolute())
            return 0
        require(all(getattr(args, field) for field in replay_paths), "all replay paths must be supplied")
        for field in (*replay_paths, "ovmf"):
            path = getattr(args, field).absolute()
            require(not any(character in str(path) for character in ",\n\r"), "invalid QEMU fixture path")
            setattr(args, field, path)
        replay(args)
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        print(f"virtio-file-crash: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    if sys.argv[1:2] == ["--capture-qemu"]:
        capture_qemu(sys.argv[2:])
    raise SystemExit(main())