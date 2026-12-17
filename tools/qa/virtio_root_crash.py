#!/usr/bin/env python3
"""Replay native root checkpoint guests against eight disposable NBD cuts."""

import argparse
import json
import os
import shutil
import stat
import struct
import subprocess
import sys
import time
import zlib
from pathlib import Path

TOOLS = Path(__file__).resolve().parent
SECTOR = 512
SIZE = 4096 * SECTOR
ROOT_LBA = 91
CHECKPOINT_LBA = 64
ROOT_OPERATIONS = (ROOT_LBA, None, CHECKPOINT_LBA, None)
REPLACEMENT_OPERATIONS = (78, 79, 80, 81, 82, None, CHECKPOINT_LBA, None)
PROFILES = {"root": ROOT_OPERATIONS, "replacement": REPLACEMENT_OPERATIONS}
TEARDOWN = "status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1"


def require(condition, reason):
    if not condition:
        raise ValueError(reason)


def image(path):
    fd = os.open(path, os.O_PATH | os.O_NOFOLLOW)
    try:
        info = os.fstat(fd)
        require(stat.S_ISREG(info.st_mode) and info.st_size == SIZE, "invalid raw image")
        with open(f"/proc/self/fd/{fd}", "rb") as source:
            data = source.read(SIZE + 1)
        require(len(data) == SIZE, "raw image changed during read")
        return data
    finally:
        os.close(fd)


def crc32c(data):
    crc = 0xffffffff
    for value in data:
        crc ^= value
        for _ in range(8):
            crc = (crc >> 1) ^ (0x82f63b78 if crc & 1 else 0)
    return crc ^ 0xffffffff


def expected_image(original, root_durable, checkpoint_durable):
    expected = bytearray(original)
    if not root_durable:
        return expected
    root = bytes((index * 73 + 0xc1) % 256 for index in range(SECTOR))
    expected[ROOT_LBA * SECTOR:(ROOT_LBA + 1) * SECTOR] = root
    if checkpoint_durable:
        start = CHECKPOINT_LBA * SECTOR
        checkpoint = bytearray(original[start:start + SECTOR])
        struct.pack_into("<QQ", checkpoint, 24, 13, 27)
        struct.pack_into("<I", checkpoint, 56, crc32c(root))
        struct.pack_into("<I", checkpoint, 60, zlib.crc32(checkpoint[:60]))
        expected[start:start + SECTOR] = checkpoint
    return expected


def checkpoint_copy(data, lba):
    return data[lba * SECTOR:(lba + 1) * SECTOR]


def replacement_bytes(original, published, changed):
    expected = bytearray(original)
    for lba in changed:
        expected[lba * SECTOR:(lba + 1) * SECTOR] = checkpoint_copy(published, lba)
    return expected


def validate_published_replacement(original, published):
    eligible = [lba for lba in REPLACEMENT_OPERATIONS if lba is not None]
    differences = [lba for lba in range(SIZE // SECTOR)
                   if checkpoint_copy(original, lba) != checkpoint_copy(published, lba)]
    require(differences == sorted(eligible), "positive replacement changed unexpected sectors")
    content = bytes((index * 41 + 0xa9) % 256 for index in range(700))
    require(published[78 * SECTOR:80 * SECTOR] == content + bytes(2 * SECTOR - len(content)),
            "positive replacement contains wrong data or padding")
    checkpoint = checkpoint_copy(published, CHECKPOINT_LBA)
    require(checkpoint[:10] == b"BNIXROOT\x01\x00" and struct.unpack_from("<QQ", checkpoint, 24) == (13, 18),
            "positive replacement checkpoint identity differs")
    require(struct.unpack_from("<II", checkpoint, 56) ==
            (crc32c(checkpoint_copy(published, 82)), zlib.crc32(checkpoint[:60])),
            "positive replacement checkpoint CRC differs")


def flushed_lbas(operations, boundary, ordinal):
    applied = operations[:ordinal if boundary == "after" else ordinal - 1]
    last_flush = 0
    for position, operation in enumerate(applied, 1):
        if operation is None:
            last_flush = position
    return sorted(lba for lba in applied[:last_flush] if lba is not None)


def wait_socket(path, process):
    deadline = time.monotonic() + 5
    while not path.is_socket():
        require(process.poll() is None, f"NBD stopped before {path} was ready")
        require(time.monotonic() < deadline, f"NBD socket deadline expired: {path}")
        time.sleep(0.01)


def stop(process):
    if process.poll() is None:
        process.kill()
        process.wait(timeout=5)


def launch(args, working, source, iso, cut=None):
    working.mkdir()
    export = working / "nbd"
    serial = working / "guest.serial.log"
    qmp = working / "qmp.sock"
    variables = working / "vars.fd"
    shutil.copyfile(args.ovmf / "OVMF_VARS_4M.fd", variables)
    server_call = [sys.executable, str(TOOLS / "durability_nbd.py"),
                   "--initial", str(source), "--run-dir", str(export)]
    if cut is None:
        server_call.append("--readonly")
    else:
        server_call.extend((f"--cut-{cut[0]}", str(cut[1])))
    with (
        (working / "nbd.log").open("wb") as nbd_log,
        (working / "qemu.log").open("wb") as qemu_log,
        (working / "qmp.log").open("wb") as qmp_log,
    ):
        server = subprocess.Popen(server_call, stdout=nbd_log, stderr=nbd_log)
        try:
            wait_socket(export / "export.sock", server)
            readonly = ",readonly=on" if cut is None else ""
            drive = ("if=none,id=pci-probe,format=raw,cache=writeback,werror=report,rerror=report"
                     f"{readonly},file=nbd:unix:{export / 'export.sock'}")
            commands = [
                "qemu-system-x86_64", "-machine", "q35", "-accel", "tcg", "-cpu", "qemu64",
                "-m", "256", "-smp", "1", "-nic", "none", "-display", "none", "-monitor", "none",
                "-no-reboot", "-vga", "std",
                "-drive", f"if=pflash,format=raw,unit=0,readonly=on,file={args.ovmf / 'OVMF_CODE_4M.fd'}",
                "-drive", f"if=pflash,format=raw,unit=1,file={variables}", "-cdrom", str(iso),
                "-device", "pcie-root-port,id=p416rp,bus=pcie.0,addr=0x6,slot=6,"
                           "chassis=6,bus-reserve=1,mem-reserve=1M,pref64-reserve=1M",
                "-drive", drive, "-qmp", f"unix:{qmp},server=on,wait=off",
                "-serial", f"file:{serial}", "-device", "isa-debug-exit,iobase=0xf4,iosize=4",
            ]
            qemu = subprocess.Popen(commands, stdout=qemu_log, stderr=qemu_log)
            try:
                helper = subprocess.run(
                    [sys.executable, str(TOOLS / "pci-hotplug.py"), "--socket", str(qmp),
                     "--serial", str(serial), "--attach", "true", "--queue-size", "8", "--timeout", "20"],
                    stdout=qmp_log, stderr=qmp_log, timeout=22,
                )
                require(helper.returncode in (0, 3), f"hotplug exit={helper.returncode}: {working}")
                qemu_exit = qemu.wait(timeout=25)
            finally:
                stop(qemu)
            nbd_exit = server.wait(timeout=5)
        finally:
            stop(server)
    events = [json.loads(line) for line in (export / "trace.jsonl").read_text().splitlines()]
    with (working / "result.txt").open("x", encoding="utf-8") as log:
        print(f"QMP={helper.returncode} QEMU={qemu_exit} NBD={nbd_exit}", file=log)
    return qemu_exit, nbd_exit, events, serial.read_text(), export / "durable.raw"


def check_cut(result, profile, operations, boundary, ordinal):
    qemu_exit, nbd_exit, events, serial, durable = result
    require(qemu_exit == 35 and nbd_exit == 0, f"unexpected cut exits: QEMU={qemu_exit} NBD={nbd_exit}")
    if profile == "root":
        phase = ("RootWrite", "RootFlush", "CheckpointWrite", "CheckpointFlush")[ordinal - 1]
        error = f"Root publication: Device {{ phase: {phase}, error: Request(Io) }}"
        marker = "BNIX_VIRTIO_ROOT_COMMIT "
    else:
        if ordinal <= 3:
            part = "Inode" if ordinal == 3 else "Data"
            error = f"File replacement staging: Device {{ part: {part}, lba: {13 + ordinal}, error: Request(Io) }}"
        elif ordinal == 4:
            error = "File replacement index write: Request(Io)"
        else:
            phase = ("RootWrite", "RootFlush", "CheckpointWrite", "CheckpointFlush")[ordinal - 5]
            error = f"File replacement publication: Device {{ phase: {phase}, error: Request(Io) }}"
        marker = "BNIX_VIRTIO_REPLACEMENT "
    require(marker not in serial and error in serial.splitlines(),
            f"cut guest did not report exact expected I/O failure: {error}")
    mutations = [(item["operation"], item["offset"], item["length"])
                 for item in events if item["event"] == "request"]
    expected_ops = [("flush", 0, 0) if lba is None else ("write", lba * SECTOR, SECTOR)
                    for lba in operations[:ordinal]]
    require(mutations == expected_ops, f"unexpected NBD operation prefix: {mutations}")
    cuts = [item for item in events if item["event"] == "cut"]
    replies = [item["ordinal"] for item in events if item["event"] == "reply"]
    require(len(cuts) == 1 and cuts[0]["ordinal"] == ordinal and cuts[0]["boundary"] == boundary,
            "missing exact NBD cut")
    require(replies == list(range(1, ordinal)), f"unexpected NBD reply ordinals: {replies}")
    applied = [item["ordinal"] for item in events if item["event"] == "applied"]
    applied_count = ordinal if boundary == "after" else ordinal - 1
    require(applied == list(range(1, applied_count + 1)), f"unexpected applied ordinals: {applied}")
    return durable


def reopen_marker(serial, generation, root_durable):
    prefix = "BNIX_VIRTIO_ROOT_COMMIT "
    lines = [line for line in serial.splitlines() if line.startswith(prefix)]
    common = f"{prefix}bdf=01:00.0 phase=reopen partition=1 first=64 last=255 "
    if generation == 13:
        snapshot = "slot=0 generation=13 root_lba=27 previous_generation=12 previous_root=19 "
        staged = ""
    else:
        snapshot = "slot=1 generation=12 root_lba=19 previous_generation=7 previous_root=8 "
        staged = f"staged_root={int(root_durable)} "
    marker = common + snapshot + "previous_roots_match=1 root_match=1 " + staged + TEARDOWN
    return lines == [marker]


def reopen_replacement_marker(serial, generation, staged):
    prefix = "BNIX_VIRTIO_REPLACEMENT "
    lines = [line for line in serial.splitlines() if line.startswith(prefix)]
    common = f"{prefix}bdf=01:00.0 phase=reopen partition=1 first=64 last=255 "
    if generation == 13:
        detail = ("slot=0 generation=13 root_lba=18 previous_generation=12 previous_root=8 "
                  "bytes=700 old_trees_match=1 file_match=1 ")
    else:
        detail = ("slot=1 generation=12 root_lba=8 previous_generation=7 previous_root=2 "
                  f"bytes=600 old_trees_match=1 file_match=1 staged={int(staged)} ")
    return lines == [common + detail + TEARDOWN]


def capture_qemu(arguments):
    directory = Path(os.environ["BNIX_CRASH_CAPTURE"])
    for argument in arguments:
        if argument.startswith("if=none,id=pci-probe,format=raw,") and argument.endswith("write-probe.raw"):
            disk = Path(argument.split(",file=", 1)[1])
            iso = Path(arguments[arguments.index("-cdrom") + 1])
            phase = "reopen" if ",readonly=on," in argument else "commit"
            if (directory / f"{phase}.iso").exists():
                break
            with iso.open("rb") as source, (directory / f"{phase}.iso").open("xb") as saved:
                shutil.copyfileobj(source, saved)
            if phase == "commit":
                with (directory / "initial.raw").open("xb") as saved:
                    saved.write(image(disk))
            elif os.environ["BNIX_CRASH_PROFILE"] == "replacement":
                with (directory / "published.raw").open("xb") as saved:
                    saved.write(image(disk))
            break
    os.execv(os.environ["BNIX_CRASH_QEMU"], [sys.argv[0], *arguments])


def prepare(directory, profile):
    qemu = shutil.which("qemu-system-x86_64")
    require(qemu is not None, "qemu-system-x86_64 is required")
    directory.mkdir(mode=0o700)
    binary = directory / "qemu-system-x86_64"
    shutil.copyfile(__file__, binary)
    binary.chmod(0o700)
    env = {
        **os.environ,
        "BNIX_CRASH_CAPTURE": str(directory),
        "BNIX_CRASH_PROFILE": profile,
        "BNIX_CRASH_QEMU": qemu,
        "PATH": f"{directory}{os.pathsep}{os.environ['PATH']}",
    }
    suite = "virtio-replacement" if profile == "replacement" else "virtio-root-commit"
    with (directory / "prepare.log").open("xb") as log:
        build = subprocess.run(["cargo", "xtask", "test", "--suite", suite],
                               env=env, stdout=log, stderr=subprocess.STDOUT, timeout=300)
    require(build.returncode == 0, f"positive suite failed ({build.returncode}): {directory / 'prepare.log'}")
    for name in ("commit.iso", "reopen.iso", "initial.raw"):
        require((directory / name).is_file(), f"positive suite did not capture {name}")
    if profile == "replacement":
        validate_published_replacement(image(directory / "initial.raw"), image(directory / "published.raw"))
    print(f"captured positive guest images and fresh input in {directory}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--profile", choices=PROFILES, default="root")
    parser.add_argument("--prepare-dir", type=Path)
    parser.add_argument("--published", type=Path)
    parser.add_argument("--commit-iso", type=Path)
    parser.add_argument("--reopen-iso", type=Path)
    parser.add_argument("--initial", type=Path)
    parser.add_argument("--run-dir", type=Path)
    parser.add_argument("--ovmf", type=Path, default=Path("/usr/share/OVMF"))
    args = parser.parse_args()
    if args.prepare_dir is not None:
        if any((args.commit_iso, args.reopen_iso, args.initial, args.run_dir, args.published)):
            parser.error("--prepare-dir cannot be combined with replay paths")
        try:
            prepare(args.prepare_dir.absolute(), args.profile)
        except (OSError, ValueError, subprocess.SubprocessError) as error:
            print(f"virtio-root-crash: {error}", file=sys.stderr)
            return 1
        return 0
    if not all((args.commit_iso, args.reopen_iso, args.initial, args.run_dir)):
        parser.error("replay requires --commit-iso, --reopen-iso, --initial and --run-dir")
    if bool(args.published) != (args.profile == "replacement"):
        parser.error("--published is required only for replacement replay")
    for field in ("commit_iso", "reopen_iso", "initial", "run_dir", "ovmf"):
        path = getattr(args, field).absolute()
        if any(char in str(path) for char in ",\n\r"):
            parser.error(f"unsupported path characters in {field}")
        setattr(args, field, path)
    try:
        media = (args.commit_iso, args.reopen_iso, args.ovmf / "OVMF_CODE_4M.fd",
                 args.ovmf / "OVMF_VARS_4M.fd")
        require(all(stat.S_ISREG(path.lstat().st_mode) for path in media),
                "ISOs and firmware must be regular files")
        require(crc32c(b"123456789") == 0xe3069283, "CRC-32C standard vector differs")
        original = image(args.initial)
        require(all(checkpoint_copy(original, lba)[:10] == b"BNIXROOT\x01\x00" for lba in (64, 65)),
                "crash fixture requires checkpoint version one")
        published = image(args.published) if args.published else None
        if published is not None:
            validate_published_replacement(original, published)
        operations = PROFILES[args.profile]
        require(len(os.fsencode(args.run_dir / "before-1-commit/nbd/export.sock")) < 108,
                "run directory path is too long for the UNIX socket")
        args.run_dir.mkdir(mode=0o700)
        for boundary in ("before", "after"):
            for ordinal in range(1, len(operations) + 1):
                label = f"{boundary}-{ordinal}"
                cut = launch(args, args.run_dir / f"{label}-commit", args.initial,
                             args.commit_iso, (boundary, ordinal))
                durable = check_cut(cut, args.profile, operations, boundary, ordinal)
                changed = flushed_lbas(operations, boundary, ordinal)
                checkpoint_durable = CHECKPOINT_LBA in changed
                if published is None:
                    expected = expected_image(original, bool(changed), checkpoint_durable)
                else:
                    expected = replacement_bytes(original, published, changed)
                require(image(durable) == expected, f"durable bytes differ: {label}")
                reopened = launch(args, args.run_dir / f"{label}-reopen", durable, args.reopen_iso)
                qemu_exit, nbd_exit, events, serial, read_only = reopened
                require(qemu_exit == 33 and nbd_exit == 0,
                        f"unexpected reopen exits: QEMU={qemu_exit} NBD={nbd_exit}")
                generation = 13 if checkpoint_durable else 12
                marker = reopen_marker if published is None else reopen_replacement_marker
                require(marker(serial, generation, bool(changed)),
                        f"missing exact native recovery marker: {label}")
                require(not any(item["event"] in ("request", "write_refused") for item in events),
                        f"reopen issued a mutation: {label}")
                require(image(read_only) == image(durable) == expected, f"reopen changed bytes: {label}")
                print(f"{label}: commit=35 reopen=33 generation={generation} changed_lbas={changed}", flush=True)
        require(image(args.initial) == original, "test changed input image")
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        print(f"virtio-root-crash: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    if Path(sys.argv[0]).name == "qemu-system-x86_64":
        capture_qemu(sys.argv[1:])
    raise SystemExit(main())
