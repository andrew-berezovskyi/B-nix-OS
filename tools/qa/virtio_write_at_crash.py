#!/usr/bin/env python3
"""Exercise native partial/gap writes at explicit ordered NBD interruption boundaries.

The existing root launcher supplies isolated QEMU, OVMF and volatile/stable
regular-file NBD. This script owns independent v1 image construction, exact
failure counters, old/new read-only recovery, and whole-image comparisons.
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

from virtio_file_crash import (check_flush_completion, check_initial, checked_record,
                               checksum, expected_bytes, sector)
from virtio_root_crash import CHECKPOINT_LBA, SECTOR, SIZE, TEARDOWN, crc32c, image, launch, require

PROFILES = ("partial", "gap")
PREFIX = "BNIX_VIRTIO_WRITE_AT "
FAILURE = "BNIX_VIRTIO_WRITE_AT_FAILURE "


def shape(profile):
    if profile == "partial":
        return 600, 509, b"BNIX-RANGE", 0, 18
    return 1029, 1025, b"GAP!", 425, 19


def operations(profile):
    root = shape(profile)[4]
    return (*range(78, 64 + root + 1), None, CHECKPOINT_LBA, None)


def publication(profile, original):
    """Encode the expected full durable image without the Rust writer."""
    check_initial(original)
    length, offset, patch, _, root_lba = shape(profile)
    inode_lba, index_lba = root_lba - 2, root_lba - 1
    updated = bytearray(original)
    require(original[78 * SECTOR:(65 + root_lba) * SECTOR] ==
            bytes((root_lba - 13) * SECTOR), "write-at allocation initially occupied")
    previous = bytes((i * 17 + 0x42) % 256 for i in range(600))
    require(original[76 * SECTOR:78 * SECTOR] == previous + bytes(2 * SECTOR - 600),
            "original file payload differs")
    content = bytearray(previous)
    content.extend(bytes(length - len(content)))
    content[offset:offset + len(patch)] = patch
    data_blocks = inode_lba - 14
    updated[78 * SECTOR:(64 + inode_lba) * SECTOR] = content + bytes(data_blocks * SECTOR - length)

    inode = checked_record(sector(original, 75), 72)
    require(inode[:8] == b"BNIXFIL0" and struct.unpack_from("<QQIIHHIQQ", inode, 8) ==
            (9, 600, 1001, 2002, 0o640, 1, 512, 192, 11), "original inode identity differs")
    require(struct.unpack_from("<QQ", inode, 56) == (12, 14), "original inode extents differ")
    struct.pack_into("<Q", inode, 16, length)
    struct.pack_into("<Q", inode, 48, inode_lba)
    struct.pack_into("<QQ", inode, 56, 14, inode_lba)
    updated[(64 + inode_lba) * SECTOR:(65 + inode_lba) * SECTOR] = checksum(inode, 72)

    index = checked_record(sector(original, 74), 48)
    require(index[:8] == b"BNIXIDX0" and struct.unpack_from("<QQQ", index, 24) == (10, 9, 11),
            "original index identity differs")
    struct.pack_into("<Q", index, 24, index_lba)
    struct.pack_into("<Q", index, 40, inode_lba)
    updated[(64 + index_lba) * SECTOR:(65 + index_lba) * SECTOR] = checksum(index, 48)

    root = checked_record(sector(original, 72), 80)
    require(root[:8] == b"BNIXVOL0" and struct.unpack_from("<Q", root, 24)[0] == 8
            and struct.unpack_from("<QQQQ", root, 48) == (9, 10, 10, 11),
            "original root identity differs")
    struct.pack_into("<Q", root, 24, root_lba)
    struct.pack_into("<QQ", root, 64, index_lba, index_lba + 1)
    root = checksum(root, 80)
    updated[(64 + root_lba) * SECTOR:(65 + root_lba) * SECTOR] = root

    checkpoint = bytearray(sector(original, CHECKPOINT_LBA))
    struct.pack_into("<QQ", checkpoint, 24, 13, root_lba)
    struct.pack_into("<I", checkpoint, 56, crc32c(root))
    struct.pack_into("<I", checkpoint, 60, zlib.crc32(checkpoint[:60]))
    updated[CHECKPOINT_LBA * SECTOR:(CHECKPOINT_LBA + 1) * SECTOR] = checkpoint
    differences = [lba for lba in range(SIZE // SECTOR) if sector(original, lba) != sector(updated, lba)]
    require(differences == sorted(lba for lba in operations(profile) if lba is not None),
            "independent write-at oracle changed unexpected sectors")
    return updated


def exact_failure(profile, ordinal):
    sequence = operations(profile)
    attempted = sequence[:ordinal]
    completed = sequence[:ordinal - 1]
    counters = (f"attempted_writes={sum(lba is not None for lba in attempted)} "
                f"completed_writes={sum(lba is not None for lba in completed)} "
                f"attempted_flushes={attempted.count(None)} completed_flushes={completed.count(None)}")
    root = shape(profile)[4]
    lba = sequence[ordinal - 1]
    inode = root - 2
    if ordinal <= inode - 13:
        part = "Inode" if lba == 64 + inode else "Data"
        error = f"Stage(Device {{ part: {part}, lba: {lba - 64}, error: Request(Io) }})"
    elif ordinal == inode - 12:
        error = f"UncertainIndexWrite {{ lba: {lba - 64}, error: Request(Io) }}"
    else:
        phase = ("RootWrite", "RootFlush", "CheckpointWrite", "CheckpointFlush")[ordinal - (inode - 11)]
        error = f"Publish(Device {{ phase: {phase}, error: Request(Io) }})"
    return f"{FAILURE}phase={profile} {counters} error={error}"


def flushed_lbas(profile, boundary, ordinal):
    applied = operations(profile)[:ordinal if boundary == "after" else ordinal - 1]
    last_flush = max((position for position, lba in enumerate(applied, 1) if lba is None), default=0)
    return sorted(lba for lba in applied[:last_flush] if lba is not None)


def check_cut(profile, result, boundary, ordinal):
    qemu_exit, nbd_exit, events, serial, durable = result
    require(qemu_exit == 35 and nbd_exit == 0, f"unexpected cut result QEMU={qemu_exit} NBD={nbd_exit}")
    lines = serial.splitlines()
    failure = exact_failure(profile, ordinal)
    require([line for line in lines if line.startswith(FAILURE)] == [failure]
            and not any(line.startswith(PREFIX) for line in lines), f"missing exact failure: {failure}")
    sequence = operations(profile)[:ordinal]
    check_flush_completion(serial, failure, sequence.count(None), cut_on_flush=sequence[-1] is None)
    panics = [index for index, line in enumerate(lines) if line.startswith("BNIX_PANIC ")]
    require(len(panics) == 1 and panics[0] + 1 < len(lines)
            and lines[panics[0]].startswith("BNIX_PANIC panicked at kernel/src/drivers/pci_read.rs:")
            and lines[panics[0] + 1] == "VirtIO fixture failed: write-at publication refused",
            "guest did not reach post-cleanup fixture failure")
    requests = [(item["operation"], item["offset"], item["length"])
                for item in events if item["event"] == "request"]
    expected = [("flush", 0, 0) if lba is None else ("write", lba * SECTOR, SECTOR)
                for lba in sequence]
    require(requests == expected, f"unexpected NBD operation prefix: {requests}")
    cuts = [item for item in events if item["event"] == "cut"]
    require(len(cuts) == 1 and cuts[0]["ordinal"] == ordinal and cuts[0]["boundary"] == boundary,
            "missing exact NBD interruption")
    replies = [item["ordinal"] for item in events if item["event"] == "reply"]
    require(replies == list(range(1, ordinal)), f"unexpected reply ordinals: {replies}")
    applied = [item["ordinal"] for item in events if item["event"] == "applied"]
    applied_count = ordinal if boundary == "after" else ordinal - 1
    require(applied == list(range(1, applied_count + 1)), f"unexpected applied ordinals: {applied}")
    return durable


def reopen_marker(profile, serial, changed):
    lines = [line for line in serial.splitlines() if line.startswith(PREFIX)]
    common = f"{PREFIX}bdf=01:00.0 phase={profile}-reopen "
    if CHECKPOINT_LBA in changed:
        length, _, patch, gap, root = shape(profile)
        detail = (f"slot=0 generation=13 root_lba={root} previous_generation=12 previous_root=8 "
                  f"file_bytes={length} range_bytes={len(patch)} gap_bytes={gap} old_trees_match=1 file_match=1 ")
    else:
        detail = ("slot=1 generation=12 root_lba=8 previous_generation=7 previous_root=2 "
                  "file_bytes=600 range_bytes=0 gap_bytes=0 old_trees_match=1 file_match=1 "
                  f"staged={int(bool(changed))} ")
    return lines == [common + detail + "writes=0 flushes=0 " + TEARDOWN]


def capture_qemu(arguments):
    directory = Path(os.environ["BNIX_WRITE_AT_CRASH_CAPTURE"])
    for argument in arguments:
        if argument.startswith("if=none,id=pci-probe,format=raw,") and argument.endswith("write-probe.raw"):
            disk = Path(argument.split(",file=", 1)[1])
            iso = Path(arguments[arguments.index("-cdrom") + 1])
            selected = next((name for name in PROFILES if iso.parent.name == f"virtio-write-at-{name}"), None)
            if selected is None:
                continue
            destination = directory / selected
            phase = "reopen" if ",readonly=on," in argument else "commit"
            with iso.open("rb") as source, (destination / f"{phase}.iso").open("xb") as saved:
                shutil.copyfileobj(source, saved)
            fixture = "published.raw" if phase == "reopen" else "initial.raw"
            with (destination / fixture).open("xb") as saved:
                saved.write(image(disk))
            break
    qemu = os.environ["BNIX_WRITE_AT_CRASH_QEMU"]
    os.execv(qemu, [qemu, *arguments])


def prepare(directory):
    qemu = shutil.which("qemu-system-x86_64")
    require(qemu is not None, "qemu-system-x86_64 is required")
    directory.mkdir(mode=0o700)
    for profile in PROFILES:
        (directory / profile).mkdir(mode=0o700)
    binary = directory / "qemu-system-x86_64"
    with binary.open("x", encoding="utf-8") as script:
        script.write(f"#!/bin/sh\nexec {shlex.quote(sys.executable)} {shlex.quote(str(Path(__file__).resolve()))} --capture-qemu \"$@\"\n")
    binary.chmod(0o700)
    env = {**os.environ, "BNIX_WRITE_AT_CRASH_CAPTURE": str(directory),
           "BNIX_WRITE_AT_CRASH_QEMU": qemu, "PATH": f"{directory}{os.pathsep}{os.environ['PATH']}"}
    with (directory / "prepare.log").open("xb") as log:
        result = subprocess.run(["cargo", "xtask", "test", "--suite", "virtio-write-at"], env=env,
                                stdout=log, stderr=subprocess.STDOUT, timeout=300)
    require(result.returncode == 0, "healthy native write-at suite failed")
    for profile in PROFILES:
        fixture = directory / profile
        for name in ("commit.iso", "reopen.iso", "initial.raw", "published.raw"):
            require(stat.S_ISREG((fixture / name).lstat().st_mode), f"missing regular fixture: {name}")
        require(image(fixture / "published.raw") == publication(profile, image(fixture / "initial.raw")),
                f"healthy {profile} publication differs from independent oracle")
    print(f"captured and independently verified both healthy write-at fixtures: {directory}")


def replay(args, profile, cuts):
    fixture = args.fixture_dir / profile
    initial, published_path = fixture / "initial.raw", fixture / "published.raw"
    commit_iso, reopen_iso = fixture / "commit.iso", fixture / "reopen.iso"
    media = (commit_iso, reopen_iso, args.ovmf / "OVMF_CODE_4M.fd", args.ovmf / "OVMF_VARS_4M.fd")
    require(all(stat.S_ISREG(path.lstat().st_mode) for path in media), "ISOs and firmware must be regular files")
    original = image(initial)
    published = publication(profile, original)
    require(image(published_path) == published, "healthy publication differs from independent oracle")
    output = args.run_dir / profile
    require(len(os.fsencode(output / "before-1-commit/nbd/export.sock")) < 108,
            "run directory path too long for Unix socket")
    output.mkdir(mode=0o700)
    for boundary, ordinal in cuts:
        label = f"{boundary}-{ordinal}"
        cut = launch(args, output / f"{label}-commit", initial, commit_iso, (boundary, ordinal))
        durable = check_cut(profile, cut, boundary, ordinal)
        changed = flushed_lbas(profile, boundary, ordinal)
        expected = expected_bytes(original, published, changed)
        require(image(durable) == expected, f"durable bytes differ: {profile} {label}")
        qemu, nbd, events, serial, readonly = launch(args, output / f"{label}-reopen", durable, reopen_iso)
        require(qemu == 33 and nbd == 0, f"unexpected reopen exits QEMU={qemu} NBD={nbd}")
        require(reopen_marker(profile, serial, changed), f"missing exact native recovery marker: {profile} {label}")
        require(not any(item["event"] in ("request", "write_refused") for item in events),
                f"read-only reopen issued a mutation: {profile} {label}")
        require(image(readonly) == image(durable) == expected, f"reopen changed bytes: {profile} {label}")
        generation = 13 if CHECKPOINT_LBA in changed else 12
        print(f"{profile} {label}: commit=35 reopen=33 generation={generation} changed_lbas={changed}", flush=True)
    require(image(initial) == original and image(published_path) == published, "test changed input fixtures")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--prepare-dir", type=Path)
    parser.add_argument("--fixture-dir", type=Path)
    parser.add_argument("--run-dir", type=Path)
    parser.add_argument("--profile", choices=("all", *PROFILES), default="all")
    parser.add_argument("--cut", action="append", default=[], metavar="BEFORE_OR_AFTER:ORDINAL")
    parser.add_argument("--ovmf", type=Path, default=Path("/usr/share/OVMF"))
    parser.add_argument("--timing", action="store_true",
                        help="retain separate monotonic NBD and QEMU delivery observations")
    args = parser.parse_args()
    try:
        if args.prepare_dir is not None:
            require(args.fixture_dir is None and args.run_dir is None and not args.cut,
                    "prepare and replay are exclusive")
            prepare(args.prepare_dir.absolute())
            return 0
        require(args.fixture_dir is not None and args.run_dir is not None, "fixture and run directories required")
        for field in ("fixture_dir", "run_dir", "ovmf"):
            path = getattr(args, field).absolute()
            require(not any(character in str(path) for character in ",\n\r"), "invalid QEMU fixture path")
            setattr(args, field, path)
        profiles = PROFILES if args.profile == "all" else (args.profile,)
        require(not args.cut or len(profiles) == 1, "selected cuts require one explicit profile")
        selected = []
        for cut in args.cut:
            boundary, separator, index = cut.partition(":")
            require(separator and boundary in ("before", "after") and index.isascii() and index.isdecimal(),
                    f"invalid interruption: {cut}")
            ordinal = int(index)
            require(1 <= ordinal <= len(operations(profiles[0])), f"interruption out of range: {cut}")
            selected.append((boundary, ordinal))
        require(len(set(selected)) == len(selected), "duplicate interruption")
        args.run_dir.mkdir(mode=0o700)
        for profile in profiles:
            cuts = selected or [(boundary, ordinal) for boundary in ("before", "after")
                                for ordinal in range(1, len(operations(profile)) + 1)]
            replay(args, profile, cuts)
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        print(f"virtio-write-at-crash: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    if sys.argv[1:2] == ["--capture-qemu"]:
        capture_qemu(sys.argv[2:])
    raise SystemExit(main())
