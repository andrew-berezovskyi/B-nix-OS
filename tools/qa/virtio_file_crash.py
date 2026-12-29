#!/usr/bin/env python3
"""Replay native replacement, empty-file creation or unlink through ordered NBD cuts.

The unchanged root-crash launcher supplies isolated QEMU, OVMF and Unix NBD
processes. This module owns only the file-specific raw v1 byte oracle, fixture
capture, exact failure/recovery markers, and before/after matrix.
"""

import argparse
import os
import re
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
CREATE_OPERATIONS = (80, 78, 79, 81, None, CHECKPOINT_LBA, None)
UNLINK_OPERATIONS = (78, 79, 80, None, CHECKPOINT_LBA, None)
PREFIX = "BNIX_VIRTIO_REPLACEMENT "
NAMESPACE_PREFIX = "BNIX_VIRTIO_NAMESPACE_EDIT "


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


def check_initial(original):
    for lba, generation, root_lba in ((64, 7, 2), (65, 12, 8)):
        record = sector(original, lba)
        require(record[:8] == b"BNIXROOT" and struct.unpack_from("<H", record, 8)[0] == 1,
                "expected version-one checkpoint")
        require(struct.unpack_from("<QQ", record, 24) == (generation, root_lba),
                "original checkpoint identity differs")
        require(struct.unpack_from("<II", record, 56) ==
                (crc32c(sector(original, 64 + root_lba)), zlib.crc32(record[:60])),
                "original checkpoint checksum differs")


def expected_publication(original):
    """Compute independently encoded v1 publication from the immutable old fixture."""
    check_initial(original)
    updated = bytearray(original)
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


def expected_create(original):
    """Independently construct the COW leaf, index, empty inode and version-one root."""
    check_initial(original)
    require(original[78 * SECTOR:82 * SECTOR] == bytes(SECTOR * 4),
            "create allocation is not initially free and zero")
    updated = bytearray(original)

    previous_leaf = checked_record(sector(original, 73), 36)
    require(previous_leaf[:8] == b"BNIXDIR0"
            and struct.unpack_from("<QHH", previous_leaf, 8) == (1, 1, 16)
            and struct.unpack_from("<QBB", previous_leaf, 20) == (9, 1, 6)
            and previous_leaf[30:36] == b"report", "original directory leaf identity differs")
    leaf = bytearray(SECTOR)
    leaf[:20] = previous_leaf[:20]
    struct.pack_into("<HH", leaf, 16, 2, 31)
    struct.pack_into("<QBB", leaf, 20, 10, 1, 5)
    leaf[30:35] = b"empty"
    leaf[35:51] = previous_leaf[20:36]
    updated[78 * SECTOR:79 * SECTOR] = checksum(leaf, 51)

    previous_index = checked_record(sector(original, 74), 48)
    require(previous_index[:8] == b"BNIXIDX0"
            and struct.unpack_from("<QQQ", previous_index, 24) == (10, 9, 11),
            "original index identity differs")
    index = bytearray(SECTOR)
    index[:48] = previous_index[:48]
    struct.pack_into("<H", index, 12, 2)
    struct.pack_into("<Q", index, 24, 15)
    struct.pack_into("<QQ", index, 48, 10, 16)
    updated[79 * SECTOR:80 * SECTOR] = checksum(index, 64)

    previous_inode = checked_record(sector(original, 75), 72)
    require(previous_inode[:8] == b"BNIXFIL0" and struct.unpack_from("<QQIIHHIQQ", previous_inode, 8) ==
            (9, 600, 1001, 2002, 0o640, 1, 512, 192, 11), "original inode identity differs")
    inode = bytearray(SECTOR)
    inode[:56] = previous_inode[:56]
    struct.pack_into("<QQ", inode, 8, 10, 0)
    struct.pack_into("<H", inode, 34, 0)
    struct.pack_into("<Q", inode, 48, 16)
    updated[80 * SECTOR:81 * SECTOR] = checksum(inode, 56)

    root = checked_record(sector(original, 72), 80)
    require(root[:8] == b"BNIXVOL0" and struct.unpack_from("<Q", root, 24)[0] == 8
            and struct.unpack_from("<QQQQ", root, 48) == (9, 10, 10, 11),
            "original root identity differs")
    struct.pack_into("<Q", root, 24, 17)
    struct.pack_into("<QQQQ", root, 48, 14, 15, 15, 16)
    root = checksum(root, 80)
    updated[81 * SECTOR:82 * SECTOR] = root

    checkpoint = bytearray(sector(original, CHECKPOINT_LBA))
    struct.pack_into("<QQ", checkpoint, 24, 13, 17)
    struct.pack_into("<I", checkpoint, 56, crc32c(root))
    struct.pack_into("<I", checkpoint, 60, zlib.crc32(checkpoint[:60]))
    updated[CHECKPOINT_LBA * SECTOR:(CHECKPOINT_LBA + 1) * SECTOR] = checkpoint
    differences = [lba for lba in range(SIZE // SECTOR) if sector(original, lba) != sector(updated, lba)]
    require(differences == sorted(lba for lba in CREATE_OPERATIONS if lba is not None),
            "independent create publication changed unexpected sectors")
    return updated


def expected_unlink(original):
    """Remove the sole report from the new tree, preserving both retained trees."""
    check_initial(original)
    require(original[78 * SECTOR:81 * SECTOR] == bytes(3 * SECTOR),
            "unlink allocation is not initially free and zero")
    updated = bytearray(original)

    prior_leaf = checked_record(sector(original, 73), 36)
    require(sector(original, 67) == prior_leaf, "previous retained report leaf differs")
    require(prior_leaf[:8] == b"BNIXDIR0"
            and struct.unpack_from("<QHH", prior_leaf, 8) == (1, 1, 16)
            and struct.unpack_from("<QBB", prior_leaf, 20) == (9, 1, 6)
            and prior_leaf[30:36] == b"report", "original report leaf differs")
    # Keep both historical reports readable at their original physical locations.
    for metadata, first, step, seed in ((69, 6, 11, 0x65), (75, 12, 17, 0x42)):
        inode = checked_record(sector(original, metadata), 72)
        require(inode[:8] == b"BNIXFIL0" and struct.unpack_from("<QQIIHHIQQQQ", inode, 8) ==
                (9, 600, 1001, 2002, 0o640, 1, 512, 192, metadata - 64, first, first + 2),
                "retained report identity differs")
        payload = bytes((index * step + seed) % 256 for index in range(600))
        require(original[(64 + first) * SECTOR:(66 + first) * SECTOR] ==
                payload.ljust(2 * SECTOR, b"\0"), "retained report bytes differ")
    leaf = bytearray(SECTOR)
    leaf[:16] = prior_leaf[:16]
    updated[78 * SECTOR:79 * SECTOR] = checksum(leaf, 20)

    prior_index = checked_record(sector(original, 74), 48)
    require(prior_index[:8] == b"BNIXIDX0" and struct.unpack_from("<H", prior_index, 12)[0] == 1
            and struct.unpack_from("<QQQ", prior_index, 24) == (10, 9, 11),
            "original report index differs")
    index = bytearray(SECTOR)
    index[:24] = prior_index[:24]
    struct.pack_into("<H", index, 12, 0)
    struct.pack_into("<Q", index, 24, 15)
    updated[79 * SECTOR:80 * SECTOR] = checksum(index, 32)

    root = checked_record(sector(original, 72), 80)
    require(root[:8] == b"BNIXVOL0" and struct.unpack_from("<Q", root, 24)[0] == 8
            and struct.unpack_from("<QQQQ", root, 48) == (9, 10, 10, 11),
            "original root identity differs")
    struct.pack_into("<Q", root, 24, 16)
    struct.pack_into("<QQQQ", root, 48, 14, 15, 15, 16)
    updated[80 * SECTOR:81 * SECTOR] = checksum(root, 80)

    checkpoint = bytearray(sector(original, CHECKPOINT_LBA))
    struct.pack_into("<QQ", checkpoint, 24, 13, 16)
    struct.pack_into("<I", checkpoint, 56, crc32c(root))
    updated[64 * SECTOR:65 * SECTOR] = checksum(checkpoint, 60)
    differences = [lba for lba in range(SIZE // SECTOR) if sector(original, lba) != sector(updated, lba)]
    require(differences == [64, 78, 79, 80], "unexpected unlink publication sectors")
    return updated


def operations(profile):
    return {"replacement": OPERATIONS, "create": CREATE_OPERATIONS, "unlink": UNLINK_OPERATIONS}[profile]


def publication(profile, original):
    if profile == "unlink":
        return expected_unlink(original)
    return expected_create(original) if profile == "create" else expected_publication(original)


def flushed_lbas(boundary, ordinal, profile="replacement"):
    applied = operations(profile)[:ordinal if boundary == "after" else ordinal - 1]
    last_flush = max((position for position, lba in enumerate(applied, 1) if lba is None), default=0)
    return sorted(lba for lba in applied[:last_flush] if lba is not None)


def expected_bytes(original, published, changed):
    expected = bytearray(original)
    for lba in changed:
        expected[lba * SECTOR:(lba + 1) * SECTOR] = sector(published, lba)
    return expected


def exact_failure(ordinal, profile="replacement"):
    if profile in ("create", "unlink"):
        staging = (14, 15) if profile == "unlink" else (16, 14, 15)
        if ordinal <= len(staging):
            lba = staging[ordinal - 1]
            return f"Namespace edit: UncertainWrite {{ lba: {lba}, error: Request(Io) }}"
        phase = ("RootWrite", "RootFlush", "CheckpointWrite", "CheckpointFlush")[ordinal - len(staging) - 1]
        return f"Namespace edit: Publish(Device {{ phase: {phase}, error: Request(Io) }})"
    if ordinal <= 3:
        part = "Inode" if ordinal == 3 else "Data"
        return f"File replacement staging: Device {{ part: {part}, lba: {13 + ordinal}, error: Request(Io) }}"
    if ordinal == 4:
        return "File replacement index write: Request(Io)"
    phase = ("RootWrite", "RootFlush", "CheckpointWrite", "CheckpointFlush")[ordinal - 5]
    return f"File replacement publication: Device {{ phase: {phase}, error: Request(Io) }}"


def check_unlink_order(events, boundary, ordinal):
    """Require exactly the staged write/flush prefix and no reply for the cut request."""
    require(boundary in ("before", "after") and 1 <= ordinal <= len(UNLINK_OPERATIONS),
            "invalid unlink cut")
    expected = []
    for number, lba in enumerate(UNLINK_OPERATIONS[:ordinal], 1):
        operation = "flush" if lba is None else "write"
        expected.append(("request", number, operation, None, None))
        if number < ordinal or boundary == "after":
            expected.append(("applied", number, operation, lba is None, None))
        if number < ordinal:
            expected.append(("reply", number, operation, None, None))
        else:
            expected.append(("cut", number, operation, None, boundary))
    seen = [(item["event"], item.get("ordinal"), item.get("operation"),
             item.get("durable"), item.get("boundary")) for item in events
            if item["event"] in ("request", "applied", "reply", "cut", "error_reply", "write_refused")]
    require(seen == expected, "unexpected unlink mutation order, durability or acknowledgment")


def check_flush_completion(serial, failure, flushes, *, cut_on_flush=True):
    """Require EIO on the cut FLUSH and only success on previous barriers."""
    lines = serial.splitlines()
    records = [(i, line) for i, line in enumerate(lines) if line.startswith("BNIX_VIRTIO_FLUSH_TIMING")]
    require(not any(line.startswith("BNIX_VIRTIO_POST_TIMEOUT") for line in lines),
            "unexpected post-timeout sample")
    require(not cut_on_flush or records, "missing FLUSH completion")
    # Successful requests may be silent. A root cut has no previous barrier.
    require(len(records) <= flushes, "extra FLUSH receipt before the cut")
    previous_end = 0
    for index, (position, row) in enumerate(records):
        require(position < lines.index(failure), "FLUSH receipt follows the error")
        expected = ("status=Some(1) result=RequestError" if cut_on_flush and index == len(records) - 1
                    else "status=Some(0) result=Complete")
        match = re.fullmatch(
            r"BNIX_VIRTIO_FLUSH_TIMING begin_tsc=(\d+) end_tsc=Some\((\d+)\) polls=(\d+) "
            r"used_start=(\d+) used_last=Some\((\d+)\) " + re.escape(expected) +
            r" deadline_tsc=Some\((\d+)\) timeout=None deadline_resampled=[01]", row)
        require(match is not None, "FLUSH lacks the expected completion status")
        start, end, polls, used, last, deadline = map(int, match.groups())
        require(previous_end <= start <= end < 1 << 64 and start < deadline < 1 << 64
                and 0 < polls <= 1 << 24 and used < 65536 and last == (used + 1) % 65536,
                "invalid FLUSH clock or completion cursor")
        previous_end = end


def check_cut(result, boundary, ordinal, profile="replacement"):
    qemu_exit, nbd_exit, events, serial, durable = result
    require(qemu_exit == 35 and nbd_exit == 0, f"unexpected cut result QEMU={qemu_exit} NBD={nbd_exit}")
    prefix = PREFIX if profile == "replacement" else NAMESPACE_PREFIX
    failure = exact_failure(ordinal, profile)
    require(prefix not in serial and failure in serial.splitlines(),
            f"missing exact failure: {failure}")
    family = "File replacement " if profile == "replacement" else "Namespace edit:"
    errors = [line for line in serial.splitlines() if line.startswith(family)]
    require(errors == [failure], "expected exactly one file operation error")
    sequence = operations(profile)[:ordinal]
    check_flush_completion(serial, failure, sequence.count(None), cut_on_flush=sequence[-1] is None)
    if profile == "unlink":
        check_unlink_order(events, boundary, ordinal)
    requests = [(item["operation"], item["offset"], item["length"])
                for item in events if item["event"] == "request"]
    expected = [("flush", 0, 0) if lba is None else ("write", lba * SECTOR, SECTOR)
                for lba in operations(profile)[:ordinal]]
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


def reopen_marker(serial, changed, profile="replacement"):
    if profile == "unlink":
        states = ((), (78, 79, 80), (CHECKPOINT_LBA, 78, 79, 80))
        if tuple(sorted(changed)) not in states or "BNIX_PANIC " in serial or "Namespace edit:" in serial:
            return False
    if profile in ("create", "unlink"):
        lines = [line for line in serial.splitlines() if line.startswith(NAMESPACE_PREFIX)]
        common = f"{NAMESPACE_PREFIX}bdf=01:00.0 phase={profile}-reopen "
        if profile == "unlink" and CHECKPOINT_LBA in changed:
            detail = ("slot=0 generation=13 root_lba=16 previous_generation=12 previous_root=8 "
                      "outcome=unlinked ")
        elif profile == "unlink":
            detail = ("slot=1 generation=12 root_lba=8 previous_generation=7 previous_root=2 "
                      f"outcome=prior report_present=1 original_payload=600 staged={int(bool(changed))} ")
        elif CHECKPOINT_LBA in changed:
            detail = ("slot=0 generation=13 root_lba=17 previous_generation=12 previous_root=8 "
                      "outcome=created empty_bytes=0 original_payload=600 ")
        else:
            detail = ("slot=1 generation=12 root_lba=8 previous_generation=7 previous_root=2 "
                      f"outcome=prior empty_absent=1 original_payload=600 staged={int(bool(changed))} ")
        return lines == [common + detail + "old_trees_match=1 writes=0 flushes=0 " + TEARDOWN]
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
            profile = os.environ["BNIX_FILE_CRASH_PROFILE"]
            if iso.parent.name == "virtio-unlink" and os.environ.get("BNIX_FILE_CRASH_UNLINK"):
                directory = Path(os.environ["BNIX_FILE_CRASH_UNLINK"])
            elif profile in ("create", "unlink") and iso.parent.name != f"virtio-{profile}":
                continue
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


def prepare(directory, profile, also_unlink=None):
    qemu = shutil.which("qemu-system-x86_64")
    require(qemu is not None, "qemu-system-x86_64 is required")
    directory.mkdir(mode=0o700)
    if also_unlink is not None:
        also_unlink.mkdir(mode=0o700)
    binary = directory / "qemu-system-x86_64"
    with binary.open("x", encoding="utf-8") as script:
        script.write(f"#!/bin/sh\nexec {shlex.quote(sys.executable)} {shlex.quote(str(Path(__file__).resolve()))} --capture-qemu \"$@\"\n")
    binary.chmod(0o700)
    env = {
        **os.environ,
        "BNIX_FILE_CRASH_CAPTURE": str(directory),
        "BNIX_FILE_CRASH_PROFILE": profile,
        "BNIX_FILE_CRASH_UNLINK": str(also_unlink) if also_unlink is not None else "",
        "BNIX_FILE_CRASH_QEMU": qemu,
        "PATH": f"{directory}{os.pathsep}{os.environ['PATH']}",
    }
    suite = "virtio-replacement" if profile == "replacement" else "virtio-namespace-edit"
    with (directory / "prepare.log").open("xb") as log:
        completed = subprocess.run(["cargo", "xtask", "test", "--suite", suite],
                                   env=env, stdout=log, stderr=subprocess.STDOUT, timeout=300)
    require(completed.returncode == 0, "healthy file suite failed")
    verify_capture(directory, profile)
    if also_unlink is not None:
        verify_capture(also_unlink, "unlink")


def verify_capture(directory, profile):
    for name in ("commit.iso", "reopen.iso", "initial.raw", "published.raw"):
        require((directory / name).is_file(), f"healthy suite did not capture {profile}/{name}")
    require(image(directory / "published.raw") == publication(profile, image(directory / "initial.raw")),
            "healthy file publication differs from independent version-one byte oracle")
    print(f"captured and verified healthy {profile} fixture: {directory}")


def replay(args):
    media = (args.commit_iso, args.reopen_iso, args.ovmf / "OVMF_CODE_4M.fd",
             args.ovmf / "OVMF_VARS_4M.fd")
    require(all(stat.S_ISREG(path.lstat().st_mode) for path in media),
            "ISOs and firmware must be regular files")
    original = image(args.initial)
    published = publication(args.profile, original)
    require(image(args.published) == published, "healthy publication differs from independent oracle")
    require(len(os.fsencode(args.run_dir / "before-1-commit/nbd/export.sock")) < 108,
            "run directory path too long for Unix socket")
    args.run_dir.mkdir(mode=0o700)
    for boundary in ("before", "after"):
        for ordinal in range(1, len(operations(args.profile)) + 1):
            label = f"{boundary}-{ordinal}"
            cut = launch(args, args.run_dir / f"{label}-commit", args.initial, args.commit_iso,
                         (boundary, ordinal))
            durable = check_cut(cut, boundary, ordinal, args.profile)
            changed = flushed_lbas(boundary, ordinal, args.profile)
            expected = expected_bytes(original, published, changed)
            require(image(durable) == expected, f"durable bytes differ: {label}")
            qemu, nbd, events, serial, readonly = launch(args, args.run_dir / f"{label}-reopen", durable, args.reopen_iso)
            require(qemu == 33 and nbd == 0, f"unexpected reopen exits QEMU={qemu} NBD={nbd}")
            require(reopen_marker(serial, changed, args.profile), f"missing exact native recovery marker: {label}")
            require(not any(item["event"] in ("request", "write_refused") for item in events),
                    f"readonly reopen issued mutation: {label}")
            require(image(readonly) == image(durable) == expected, f"reopen changed bytes: {label}")
            generation = 13 if CHECKPOINT_LBA in changed else 12
            print(f"{label}: commit=35 reopen=33 generation={generation} changed_lbas={changed}", flush=True)
    require(image(args.initial) == original and image(args.published) == published,
            "test changed input fixtures")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--profile", choices=("replacement", "create", "unlink"), default="replacement")
    parser.add_argument("--prepare-dir", type=Path)
    parser.add_argument("--also-unlink-dir", type=Path,
                        help="also capture unlink media during the same healthy create preparation")
    parser.add_argument("--commit-iso", type=Path)
    parser.add_argument("--reopen-iso", type=Path)
    parser.add_argument("--initial", type=Path)
    parser.add_argument("--published", type=Path)
    parser.add_argument("--run-dir", type=Path)
    parser.add_argument("--timing", action="store_true",
                        help="record per-boot QEMU events and monotonic NBD cut timing during replay")
    parser.add_argument("--ovmf", type=Path, default=Path("/usr/share/OVMF"))
    args = parser.parse_args()
    replay_paths = ("commit_iso", "reopen_iso", "initial", "published", "run_dir")
    try:
        if args.also_unlink_dir is not None:
            require(args.profile == "create" and args.prepare_dir is not None,
                    "--also-unlink-dir requires --profile create --prepare-dir")
            args.also_unlink_dir = args.also_unlink_dir.absolute()
            require(args.also_unlink_dir != args.prepare_dir.absolute(), "capture directories must differ")
        if args.prepare_dir is not None:
            require(not args.timing, "--timing requires replay mode")
            require(not any(getattr(args, field) for field in replay_paths), "prepare and replay are exclusive")
            prepare(args.prepare_dir.absolute(), args.profile, args.also_unlink_dir)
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
