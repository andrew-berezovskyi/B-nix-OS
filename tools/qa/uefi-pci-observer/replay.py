import hashlib
import json
from pathlib import Path
import re
import shutil
import socket
import subprocess
import sys
import tempfile
import time

artifacts = Path(sys.argv[1]).resolve()
iso = artifacts / "p442-observer.iso"
firmware = Path("/usr/share/OVMF")
temporary = tempfile.TemporaryDirectory(prefix="bnix-uefi-replay-")
workspace = Path(temporary.name)
events = workspace / "events.txt"
events.write_text("pci_cfg_read\npci_cfg_write\n")
target_event = re.compile(r"^pci_cfg_(read|write) virtio-blk-pci 01:00\.0 @0x([0-9a-f]+)\b")
summary = "BNIX_UEFI_PCI_OBSERVER outcome="

def pci_devices(items):
    for bus in items:
        yield from downstream(bus.get("devices", []))

def downstream(devices):
    for device in devices:
        yield device
        yield from downstream(device.get("pci_bridge", {}).get("devices", []))

def qmp_snapshot_and_quit(path):
    with socket.socket(socket.AF_UNIX) as connection:
        connection.settimeout(5)
        connection.connect(str(path))
        with connection.makefile("rwb") as stream:
            assert "QMP" in json.loads(stream.readline())
            device_list = None
            for request in ("qmp_capabilities", "query-pci", "quit"):
                stream.write(json.dumps({"execute": request}).encode() + b"\n")
                stream.flush()
                while True:
                    response = json.loads(stream.readline())
                    if "event" not in response:
                        break
                assert "return" in response, response
                if request == "query-pci":
                    device_list = response["return"]
            return device_list

for profile in ("present", "absent"):
    job = workspace / profile
    job.mkdir()
    vars = job / "vars.fd"
    sock = job / "qmp.sock"
    trace = artifacts / f"p442-{profile}.pci.trace"
    serial = artifacts / f"p442-{profile}.serial.log"
    disk = job / "synthetic.raw"
    serial.write_bytes(b"")
    trace.write_bytes(b"")
    shutil.copyfile(firmware / "OVMF_VARS_4M.fd", vars)
    command = [
        "qemu-system-x86_64", "-machine", "q35", "-accel", "tcg", "-cpu", "qemu64",
        "-smp", "1", "-m", "256", "-nic", "none", "-display", "none", "-monitor", "none",
        "-no-reboot", "-vga", "std",
        "-drive", f"if=pflash,unit=0,format=raw,readonly=on,file={firmware / 'OVMF_CODE_4M.fd'}",
        "-drive", f"if=pflash,unit=1,format=raw,file={vars}", "-cdrom", str(iso),
        "-device", "pcie-root-port,id=p442rp,bus=pcie.0,addr=0x6,slot=6,chassis=6,mem-reserve=1M,pref64-reserve=1M",
        "-serial", f"file:{serial}", "-qmp", f"unix:{sock},server=on,wait=off",
        "-trace", f"events={events},file={trace}",
    ]
    original = bytearray(2 * 1024 * 1024)
    original[7*512:8*512] = bytes((31*i + 0x5a) & 255 for i in range(512))
    if profile == "present":
        disk.write_bytes(original)
        command += [
            "-drive", f"if=none,id=p442disk,format=raw,readonly=on,file={disk}",
            "-device", "virtio-blk-pci,id=p442blk,bus=p442rp,addr=0,drive=p442disk,disable-legacy=on",
        ]
    started = time.monotonic()
    with (artifacts / f"p442-{profile}.qemu.log").open("wb") as stderr:
        process = subprocess.Popen(command, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=stderr)
        try:
            raw = ""
            while time.monotonic() - started < 35 and process.poll() is None:
                raw = serial.read_text(errors="replace")
                if re.search(re.escape(summary) + r"[^\r\n]+[\r\n]", raw):
                    break
                time.sleep(0.05)
            assert re.search(re.escape(summary) + r"[^\r\n]+[\r\n]", raw), (profile, raw[-2400:])
            qmp = qmp_snapshot_and_quit(sock)
            assert process.wait(timeout=5) == 0
        finally:
            if process.poll() is None:
                process.terminate()
                process.wait(timeout=5)

    (artifacts / f"p442-{profile}.qmp.json").write_text(json.dumps(qmp, indent=2) + "\n")
    final = serial.read_text(errors="replace").replace("\r", "")
    outputs = re.findall(r"BNIX_UEFI_PCI_[A-Z]+[^\n]+", final)
    devices = [d for d in pci_devices(qmp) if d.get("bus") == 1 and d.get("slot") == 0
               and d.get("function") == 0]
    if profile == "absent":
        assert outputs == [summary + "absent bdf=0000:01:00.0 queries=0"], outputs
        assert not devices, devices
        assert not any(target_event.match(line) for line in trace.read_text().splitlines())
    else:
        assert len(devices) == 1, devices
        identity = devices[0]["id"]
        assert (identity["device"], identity["vendor"]) == (0x1042, 0x1af4), identity
        seen = re.fullmatch(r"BNIX_UEFI_PCI_ID bdf=0000:01:00\.0 vendor=1af4 device=1042 command=([a-f0-9]{4})", outputs[0])
        assert seen and int(seen[1], 16) & 4, outputs
        assert outputs[-1] == summary + "observed bdf=0000:01:00.0 bars=2 header_unchanged=1 owners_unchanged=1 bind=refused reason=bus-master-enabled", outputs
        expected = {1: (32, 4096), 4: (64, 16384)}
        actual = {}
        ownership = [line for line in outputs if line.startswith("BNIX_UEFI_PCI_OWNER ")]
        assert ownership == [
            f"BNIX_UEFI_PCI_OWNER protocol={protocol} present=1 by_driver=1 by_child=0 "
            "exclusive=0 same_controller=1"
            for protocol in ("pci-io", "virtio", "block-io")
        ], ownership
        for line in outputs:
            if not line.startswith("BNIX_UEFI_PCI_BAR "):
                continue
            bar = re.fullmatch(
                r"BNIX_UEFI_PCI_BAR slot=(\d+) width=(\d+) base=([a-f0-9]{16}) bytes=(\d+) "
                r"max_field=([a-f0-9]{16}) translation=0{16} prefetch=([01])", line,
            )
            assert bar, line
            slot, width, address, size = int(bar[1]), int(bar[2]), int(bar[3], 16), int(bar[4])
            qmp_bar, = [entry for entry in devices[0]["regions"] if entry["bar"] == slot]
            assert qmp_bar["address"] == address and qmp_bar["size"] == size, (qmp_bar, line)
            actual[slot] = (width, size)
        assert actual == expected, actual
        trace_lines = trace.read_text().splitlines()
        selected = [(number, match.groups()) for number, line in enumerate(trace_lines)
                    if (match := target_event.match(line))]
        events_only = [event for _, event in selected]
        wanted = [("read", f"{4 * i:x}") for i in range(13)]
        endpoints = [i for i in range(len(events_only) - 12) if events_only[i:i+13] == wanted]
        assert len(endpoints) >= 2 and endpoints[-1] == endpoints[-2] + 13, events_only[-50:]
        first_read = selected[endpoints[-2]][0]
        last_read = selected[endpoints[-1] + 12][0]
        assert all(not line.startswith("pci_cfg_write ") for line in trace_lines[first_read:last_read+1])
        assert all(event[0] == "read" for event in events_only[endpoints[-2]:])
        assert disk.read_bytes() == original
        print(f"{len(events_only[endpoints[-2]:])} observer-window endpoint reads and zero writes")
        print(f"Unchanged raw SHA-256 {hashlib.sha256(original).hexdigest()}")
    print(*outputs, f"PASS {profile} OVMF replay ({time.monotonic() - started:.2f}s)", sep="\n", flush=True)
