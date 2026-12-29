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
OPERATIONS = [("write", ROOT_LBA * SECTOR, SECTOR), ("flush", 0, 0),
              ("write", CHECKPOINT_LBA * SECTOR, SECTOR), ("flush", 0, 0)]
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
    timing = getattr(args, "timing", False)
    if timing:
        server_call.append("--timing")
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
            if timing:
                events_path = working / "qemu-trace-events.txt"
                events_path.write_text(
                    "virtio_queue_notify\nvirtio_blk_req_complete\n"
                    "nbd_send_request\nnbd_receive_simple_reply\nnbd_co_request_fail\n"
                    "virtqueue_fill\nvirtqueue_flush\nserial_write\n",
                    encoding="utf-8",
                )
                commands.extend(["-trace", f"events={events_path},file={working / 'qemu.trace'}"])
            launch_ns = time.monotonic_ns() if timing else None
            qemu = subprocess.Popen(commands, stdout=qemu_log, stderr=qemu_log)
            wait_return_ns = None
            try:
                helper = subprocess.run(
                    [sys.executable, str(TOOLS / "pci-hotplug.py"), "--socket", str(qmp),
                     "--serial", str(serial), "--attach", "true", "--queue-size", "8", "--timeout", "20"],
                    stdout=qmp_log, stderr=qmp_log, timeout=22,
                )
                require(helper.returncode in (0, 3), f"hotplug exit={helper.returncode}: {working}")
                qemu_exit = qemu.wait(timeout=25)
                if timing:
                    wait_return_ns = time.monotonic_ns()
            finally:
                if timing:
                    alive_before_cleanup = qemu.poll() is None
                    cleanup_ns = time.monotonic_ns()
                stop(qemu)
                if timing:
                    reaped_ns = time.monotonic_ns()
                    with (working / "launcher-timing.jsonl").open("x", encoding="utf-8") as log:
                        print(json.dumps({"event": "qemu_launch", "mono_ns": launch_ns}), file=log)
                        if wait_return_ns is not None:
                            print(json.dumps({"event": "qemu_wait_return", "mono_ns": wait_return_ns,
                                              "exit": qemu_exit}), file=log)
                        print(json.dumps({"event": "qemu_cleanup_start", "mono_ns": cleanup_ns,
                                          "alive": alive_before_cleanup}), file=log)
                        print(json.dumps({"event": "qemu_reaped", "mono_ns": reaped_ns,
                                          "exit": qemu.returncode}), file=log)
            nbd_exit = server.wait(timeout=5)
        finally:
            stop(server)
    events = [json.loads(line) for line in (export / "trace.jsonl").read_text().splitlines()]
    with (working / "result.txt").open("x", encoding="utf-8") as log:
        print(f"QMP={helper.returncode} QEMU={qemu_exit} NBD={nbd_exit}", file=log)
    return qemu_exit, nbd_exit, events, serial.read_text(), export / "durable.raw"


def check_cut(result, boundary, ordinal):
    qemu_exit, nbd_exit, events, serial, durable = result
    require(qemu_exit == 35 and nbd_exit == 0, f"unexpected cut exits: QEMU={qemu_exit} NBD={nbd_exit}")
    phase = ("RootWrite", "RootFlush", "CheckpointWrite", "CheckpointFlush")[ordinal - 1]
    error = f"Root publication: Device {{ phase: {phase}, error: Request(Io) }}"
    require("BNIX_VIRTIO_ROOT_COMMIT " not in serial and error in serial.splitlines(),
            f"cut guest did not report exact {phase} I/O failure")
    mutations = [(item["operation"], item["offset"], item["length"])
                 for item in events if item["event"] == "request"]
    require(mutations == OPERATIONS[:ordinal], f"unexpected NBD operation prefix: {mutations}")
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


def capture_qemu(arguments):
    directory = Path(os.environ["BNIX_CRASH_CAPTURE"])
    for argument in arguments:
        if argument.startswith("if=none,id=pci-probe,format=raw,") and argument.endswith("write-probe.raw"):
            disk = Path(argument.split(",file=", 1)[1])
            iso = Path(arguments[arguments.index("-cdrom") + 1])
            phase = "reopen" if ",readonly=on," in argument else "commit"
            with iso.open("rb") as source, (directory / f"{phase}.iso").open("xb") as saved:
                shutil.copyfileobj(source, saved)
            if phase == "commit":
                with (directory / "initial.raw").open("xb") as saved:
                    saved.write(image(disk))
            break
    os.execv(os.environ["BNIX_CRASH_QEMU"], [sys.argv[0], *arguments])


def prepare(directory):
    qemu = shutil.which("qemu-system-x86_64")
    require(qemu is not None, "qemu-system-x86_64 is required")
    directory.mkdir(mode=0o700)
    binary = directory / "qemu-system-x86_64"
    shutil.copyfile(__file__, binary)
    binary.chmod(0o700)
    env = {
        **os.environ,
        "BNIX_CRASH_CAPTURE": str(directory),
        "BNIX_CRASH_QEMU": qemu,
        "PATH": f"{directory}{os.pathsep}{os.environ['PATH']}",
    }
    with (directory / "prepare.log").open("xb") as log:
        build = subprocess.run(["cargo", "xtask", "test", "--suite", "virtio-root-commit"],
                               env=env, stdout=log, stderr=subprocess.STDOUT, timeout=300)
    require(build.returncode == 0, f"positive suite failed ({build.returncode}): {directory / 'prepare.log'}")
    for name in ("commit.iso", "reopen.iso", "initial.raw"):
        require((directory / name).is_file(), f"positive suite did not capture {name}")
    print(f"captured positive guest images and fresh input in {directory}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--prepare-dir", type=Path)
    parser.add_argument("--commit-iso", type=Path)
    parser.add_argument("--reopen-iso", type=Path)
    parser.add_argument("--initial", type=Path)
    parser.add_argument("--run-dir", type=Path)
    parser.add_argument("--ovmf", type=Path, default=Path("/usr/share/OVMF"))
    parser.add_argument("--timing", action="store_true",
                        help="retain optional NBD monotonic timing and QEMU trace evidence")
    args = parser.parse_args()
    if args.prepare_dir is not None:
        if any((args.commit_iso, args.reopen_iso, args.initial, args.run_dir, args.timing)):
            parser.error("--prepare-dir cannot be combined with replay paths")
        try:
            prepare(args.prepare_dir.absolute())
        except (OSError, ValueError, subprocess.SubprocessError) as error:
            print(f"virtio-root-crash: {error}", file=sys.stderr)
            return 1
        return 0
    if not all((args.commit_iso, args.reopen_iso, args.initial, args.run_dir)):
        parser.error("replay requires --commit-iso, --reopen-iso, --initial and --run-dir")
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
        require(all(original[lba * SECTOR:lba * SECTOR + 10] == b"BNIXROOT\x01\x00"
                    for lba in (64, 65)),
                "crash fixture requires checkpoint version one")
        require(len(os.fsencode(args.run_dir / "before-1-commit/nbd/export.sock")) < 108,
                "run directory path is too long for the UNIX socket")
        args.run_dir.mkdir(mode=0o700)
        for boundary in ("before", "after"):
            for ordinal in range(1, 5):
                label = f"{boundary}-{ordinal}"
                cut = launch(args, args.run_dir / f"{label}-commit", args.initial,
                             args.commit_iso, (boundary, ordinal))
                durable = check_cut(cut, boundary, ordinal)
                root_durable = ordinal > 2 or (ordinal == 2 and boundary == "after")
                checkpoint_durable = ordinal == 4 and boundary == "after"
                expected = expected_image(original, root_durable, checkpoint_durable)
                require(image(durable) == expected, f"durable bytes differ: {label}")
                reopened = launch(args, args.run_dir / f"{label}-reopen", durable, args.reopen_iso)
                qemu_exit, nbd_exit, events, serial, read_only = reopened
                require(qemu_exit == 33 and nbd_exit == 0,
                        f"unexpected reopen exits: QEMU={qemu_exit} NBD={nbd_exit}")
                generation = 13 if checkpoint_durable else 12
                require(reopen_marker(serial, generation, root_durable),
                        f"missing exact native recovery marker: {label}")
                require(not any(item["event"] in ("request", "write_refused") for item in events),
                        f"reopen issued a mutation: {label}")
                require(image(read_only) == image(durable) == expected, f"reopen changed bytes: {label}")
                changed = ([64, 91] if checkpoint_durable else [91] if root_durable else [])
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
