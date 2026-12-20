#!/usr/bin/env python3
"""Check read-only PCI discovery using a normal B-nix OS ISO and QEMU/OVMF.

Run after `cargo xtask image` or the unchanged production suite:
    python3 tools/qa/pci-inventory.py target/bnix/normal/bnix.iso NEW_EVIDENCE_DIR

The four guests use private copies of firmware variables. The sole optional
endpoint is a modern VirtIO SCSI controller with no attached disks.
"""

import argparse
import hashlib
import re
import shutil
import subprocess
import time
from pathlib import Path

CODE = Path("/usr/share/OVMF/OVMF_CODE_4M.fd")
VARS = Path("/usr/share/OVMF/OVMF_VARS_4M.fd")
TIMEOUT = 25
COMMANDS = (
    ("BNIX_BOOT_SESSION_READY console=blocked", b"echo tty-ok\r\n"),
    ("tty-ok", b"help\r\n"),
    ("commands: help, echo TEXT, cat PATH, exit [STATUS]", b"cat /etc/motd\r"),
    ("B-nix OS archive file ready", b"cat /missing\r"),
    ("cat: open failed", b"exit 23\r"),
)
AHCI = "bdf=00:1f.2 vendor=8086 device=2922 class=01 subclass=06 interface=01 revision=02"
SCSI = "bdf=01:00.0 vendor=1af4 device=1048 class=01 subclass=00 interface=00 revision=01"
SKIP_CPU = "BNIX_PCI_INVENTORY outcome=skipped reason=unsupported-cpu config_writes=0"
SKIP_HOST = "BNIX_PCI_INVENTORY outcome=skipped reason=unsupported-host config_writes=0 selector_restored=1"


def regular(path):
    if path.is_symlink() or not path.is_file():
        raise ValueError(f"expected a regular file: {path}")
    return path.resolve(strict=True)


def digest(path):
    with path.open("rb") as source:
        return hashlib.file_digest(source, "sha256").hexdigest()


def pflash(path, unit, readonly):
    return (
        f"if=pflash,format=raw,unit={unit},readonly={readonly},"
        f"file={str(path).replace(',', ',,')}"
    )


def verify(log, case):
    lines = log.splitlines()
    if "BNIX_BOOT_OK" not in lines or "init: native child reaped status=23" not in lines:
        raise ValueError("normal userspace lifecycle did not complete")
    metadata = next(i for i, line in enumerate(lines) if line.startswith("BNIX_METADATA "))
    positions = [(i, line) for i, line in enumerate(lines) if line.startswith("BNIX_PCI_")]
    if not positions or any(i >= metadata for i, _ in positions):
        raise ValueError("missing early-only inventory report")
    evidence = [line for _, line in positions]
    if case in ("no-hypervisor", "unsupported-host"):
        expected = SKIP_CPU if case == "no-hypervisor" else SKIP_HOST
        if evidence != [expected]:
            raise ValueError(f"unexpected refusal report: {evidence}")
        return evidence

    identities = [AHCI, SCSI] if case == "bridge" else [AHCI]
    expected_tail = (
        f"BNIX_PCI_INVENTORY outcome=ready buses={len(identities)} "
        f"storage={len(identities)} config_writes=0 selector_restored=1"
    )
    if len(evidence) != len(identities) + 1 or evidence[-1] != expected_tail:
        raise ValueError(f"unexpected inventory shape: {evidence}")
    for identity, report in zip(identities, evidence[:-1]):
        if not re.fullmatch(
            rf"BNIX_PCI_STORAGE {re.escape(identity)} command=[0-9a-f]{{4}} kernel_owned=0",
            report,
        ):
            raise ValueError(f"unexpected observed device identity: {report}")
    return evidence


def boot(iso, code, template, output, name, machine, cpu):
    vars_path = output / f"{name}.ovmf-vars.fd"
    with template.open("rb") as source, vars_path.open("xb") as destination:
        shutil.copyfileobj(source, destination)
    command = [
        "qemu-system-x86_64", "-machine", machine, "-accel", "tcg", "-cpu", cpu,
        "-m", "256", "-smp", "1", "-nic", "none", "-display", "none",
        "-monitor", "none", "-no-reboot", "-vga", "std",
        "-drive", pflash(code, 0, "on"), "-drive", pflash(vars_path, 1, "off"),
        "-cdrom", str(iso), "-serial", "stdio",
    ]
    if name == "bridge":
        command += [
            "-device", "pcie-root-port,id=storage-port,bus=pcie.0,addr=0x6,slot=6,chassis=6",
            "-device", "virtio-scsi-pci,bus=storage-port,id=storage-probe,addr=0x0,disable-legacy=on",
        ]
    serial = output / f"{name}.serial.log"
    start = time.monotonic()
    with serial.open("xb") as stdout, (output / f"{name}.qemu.log").open("xb") as stderr:
        guest = subprocess.Popen(command, stdin=subprocess.PIPE, stdout=stdout, stderr=stderr)
        try:
            sent = 0
            while time.monotonic() - start < TIMEOUT:
                log = serial.read_text(encoding="utf-8", errors="replace")
                lines = log.splitlines()
                if "BNIX_PANIC" in log or "BNIX_EXCEPTION " in log or guest.poll() is not None:
                    raise ValueError(f"fatal boot failure in {name}; see {serial}")
                if sent < len(COMMANDS) and COMMANDS[sent][0] in lines:
                    guest.stdin.write(COMMANDS[sent][1])
                    guest.stdin.flush()
                    sent += 1
                if "BNIX_BOOT_OK" in lines:
                    if sent != len(COMMANDS):
                        raise ValueError("guest completed before all shell input")
                    evidence = verify(log, name)
                    elapsed = time.monotonic() - start
                    return f"PASS {name} host stopped the guest {elapsed:.2f}s\n" + "\n".join(evidence)
                time.sleep(0.05)
            raise ValueError(f"normal boot timed out in {name}; see {serial}")
        finally:
            if guest.poll() is None:
                guest.kill()
            guest.wait()
            guest.stdin.close()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("iso", type=Path)
    parser.add_argument("output", type=Path, help="new evidence directory")
    args = parser.parse_args()
    iso = regular(args.iso)
    code = regular(CODE)
    template = regular(VARS)
    args.output.mkdir()
    output = args.output.resolve(strict=True)
    before = digest(iso)
    for name, machine, cpu in (
        ("bridge", "q35", "qemu64"),
        ("default", "q35", "max"),
        ("no-hypervisor", "q35", "qemu64,hypervisor=off"),
        ("unsupported-host", "pc", "qemu64"),
    ):
        result = boot(iso, code, template, output, name, machine, cpu)
        (output / f"{name}.result.txt").write_text(result + "\n", encoding="utf-8")
        print(result, flush=True)
    if digest(iso) != before:
        raise ValueError("read-only ISO changed")
    (output / "iso.sha256").write_text(f"{before}  {iso}\n", encoding="utf-8")


if __name__ == "__main__":
    main()