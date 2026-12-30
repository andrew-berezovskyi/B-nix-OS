"""Offline tag 0x43 resource checks. Read-only evidence cannot certify publication."""

import argparse
import hashlib
import re
import struct
from pathlib import Path

SECTOR = 512
PARTITION = 64
DISK_BYTES = 143360 * SECTOR
HEAP = 262144
# Whole disposable images, including GPT, guards, payload and both retained trees.
IMAGES = {
    8: "ce19f5bad0733387959eb475650d4158d476f40a51be8437e9130f7e1c9b4033",
    9: "d2441c22406b8e2521f377c4294c5a978b48b1f5a35d5bfda41729ea60f5b459",
    10: "1441b39a1c09f8a33dc6c76d6c93bd10544eeed555e6b085a1c1164d46636d27",
}
ROOTS = {7: 2, 8: 3, 9: 1109, 10: 1114}
TREES = {7: (1015, 35, 1021), 8: (1015, 35, 1021),
         9: (1015, 35, 1023), 10: (1016, 36, 1026)}


def require(condition, reason):
    if not condition:
        raise ValueError(reason)


def inventory(metadata, root):
    """Count encoded runs, including two distinct roots and one claim per inode."""
    def sector(lba):
        return metadata[lba * SECTOR:(lba + 1) * SECTOR]

    volume = sector(root)
    directories, indexes = volume[14:16]
    files = data_runs = pages = 0
    for i in range(directories, directories + indexes):
        start, end = struct.unpack_from("<QQ", volume, 48 + 16 * i)
        for block in range(start, end):
            pages += 1
            page = sector(block)
            entries, = struct.unpack_from("<H", page, 12)
            for row in range(entries):
                inode, = struct.unpack_from("<Q", page, 40 + 16 * row)
                count, = struct.unpack_from("<H", sector(inode), 34)
                data_runs += count
                files += 1
    return files, pages, 2 + directories + indexes + files + data_runs


def inspect_image(file):
    """Stream a retained regular file once. Decode only pinned metadata."""
    file.seek(0)
    header = file.read((PARTITION + 1115) * SECTOR)
    digest = hashlib.sha256(header)
    total = len(header)
    while chunk := file.read(1024 * 1024):
        digest.update(chunk)
        total += len(chunk)
        require(total <= DISK_BYTES, "oversized combined image")
    require(total == DISK_BYTES, "wrong combined image size")
    phase = next((g for g, sha in IMAGES.items() if digest.hexdigest() == sha), None)
    require(phase is not None, "unknown combined image")
    metadata = memoryview(header)[PARTITION * SECTOR:]
    for generation in (phase - 1, phase):
        slot = (generation + 1) % 2
        point = struct.unpack_from("<QQ", metadata, slot * SECTOR + 24)
        require(point == (generation, ROOTS[generation]), "unexpected retained checkpoint")
        require(inventory(metadata, point[1]) == TREES[generation], "combined inventory differs")
    return phase


def bank_bytes(current, previous, capacity):
    """Two separate buddy allocations. Free entries in the peer cannot be pooled."""
    require(min(current, previous) > 0 and capacity >= max(current, previous), "insufficient claim bank")
    return 2 * max(32, 1 << (capacity * 16 - 1).bit_length())


def counters(line, prefix, middle):
    keys = [f"{kind}_{when}" for kind in ("live", "allocations")
            for when in ("before", middle, "after")]
    pattern = prefix + "".join(f" {key}=([1-9][0-9]{{0,5}})" for key in keys)
    match = re.fullmatch(pattern, line)
    require(match, "invalid resource receipt")
    before, held, after, first, peak, last = map(int, match.groups())
    require(held <= HEAP and 32 * peak <= held, "impossible heap usage")
    return (before, first), (held, peak), (after, last)


def verify(serial, phase, *, require_mount=False):
    """Audit a successful *initial* read guard, never a writer or a restart."""
    require(phase == 8, "read-only guard requires the original image")
    lines = serial.splitlines()

    def one(prefix):
        rows = [(i, line) for i, line in enumerate(lines) if prefix in line]
        require(len(rows) == 1, f"missing or repeated {prefix}")
        return rows[0]

    heap, arena = one("BNIX_HEAP_READY ")
    require(arena.endswith(f" bytes={HEAP}"), "unexpected kernel arena")
    claim, admission = one("BNIX_STORAGE_DEVICE_CLAIM ")
    require(admission.startswith("BNIX_STORAGE_DEVICE_CLAIM generation=1 bdf=01:00.0 ")
            and admission.endswith(" active=1"), "wrong device owner")
    require(not any("BNIX_STORAGE_NATIVE_WRITE" in row or "BNIX_STORAGE_NATIVE_SERVICE" in row
                    or "BNIX_PANIC" in row or "storage-probe-failed" in row for row in lines),
            "contradictory storage transcript")
    preview, preflight = one("BNIX_STORAGE_COMBINED_PREFLIGHT")
    guard, summary = one("BNIX_STORAGE_COMBINED_GUARD")
    init, _ = one("init: native userspace started")
    done, success = one("storage-combined-ro-ok")
    release, owner = one("BNIX_STORAGE_VOLUME_RELEASE ")
    files, descriptors = one("BNIX_STORAGE_NATIVE_FILES ")
    device, teardown = one("BNIX_STORAGE_DEVICE_RELEASE ")
    service, outcome = one("BNIX_STORAGE_SERVICE ")
    boot, terminal = one("BNIX_BOOT_OK")
    require(heap < claim < preview < guard < init < done < release < files < device < service < boot,
            "unexpected admission or cleanup order")
    progress = [line for line in lines if "storage-large-read-progress" in line]
    require(progress == [f"storage-large-read-progress bytes={i * 4194304}" for i in range(1, 9)]
            and not any("storage-large-read-progress" in line for line in lines[:init] + lines[done:]),
            "incomplete combined read progress")
    require(success == "storage-combined-ro-ok bytes=33554432 calls=131072 eof=1"
            and owner == "BNIX_STORAGE_VOLUME_RELEASE generation=8 root_lba=3 root_crc=b32450f3 "
            "recovery_required=0 owners=0 descriptors=0"
            and outcome == "BNIX_STORAGE_SERVICE outcome=combined-mounted bdf=01:00.0 generation=8 "
            "slot=1 previous_generation=7 root_lba=3 directories=1 files=1015 file_bytes=33554432 "
            "owned_blocks=66641 readonly=1 status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 "
            "mmio_unmapped=1 frames_restored=1"
            and descriptors == "BNIX_STORAGE_NATIVE_FILES owners=1 retired=1 archive_opens=1 "
            "persistent_opens=3 persistent_read_bytes=33554432 retired_open=0 descriptors=0"
            and teardown == "BNIX_STORAGE_DEVICE_RELEASE generation=1 bdf=01:00.0 selector_restored=1 active=0"
            and terminal == "BNIX_BOOT_OK" and boot == len(lines) - 1, "missing complete read or read-only retirement")
    require(preflight == "BNIX_STORAGE_COMBINED_PREFLIGHT_RO generation=8 peer=7 report=2 "
            "offset=16777214 length=5 data_start=1105 data_end=1107 inode=1107 index=1108 "
            "root=1109 lookup=1015 budget=86 scratch_bytes=20480 scratch_allocations=2 "
            "restored=1 read_only=1 data_checked=2", "unexpected read-only preview")
    before, held, after = counters(
        summary, "BNIX_STORAGE_COMBINED_GUARD_RO generation=8 peer=7 capacity=1023 current=1021 "
        "previous=1021 maps=4 lookup=1015 writes=0 flushes=0 commits=0", "held")
    maps = 4 * (131072 // 8)
    scratch = 16384 + 4096  # 1015 index entries rounded up + eight sectors
    # Two independent scan banks, nodes, one job, transport bookkeeping.
    minimum = bank_bytes(1023, 1021, 1023) + 16384 + 32 + 2048
    require(before == after and held == (before[0] + maps, before[1] + 4)
            and before[0] >= minimum
            and before[1] >= 5 and held[0] + scratch <= HEAP, "unbalanced or incomplete guard")
    # Two independent samples alone never imply a simultaneous reservation.
    if not any("BNIX_STORAGE_COMBINED_MOUNT" in line for line in lines):
        require(not require_mount, "missing simultaneous reservation evidence")
        return "preview-only"
    position, receipt = one("BNIX_STORAGE_COMBINED_MOUNT")
    require(guard < position < init, "reservation outside the pre-init interval")
    start, active, retained = counters(
        receipt, "BNIX_STORAGE_COMBINED_MOUNT_RO generation=8 claims=1023 next_claims=1026 "
        "next_refused=1", "mounted")
    require(start[0] >= minimum and start[1] >= 5
            and retained == before == (start[0] + 8192, start[1] + 1)
            and active == (retained[0] + maps + scratch, retained[1] + 6),
            "not all temporary allocations coexist or retire")
    return "read-only-mount"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("raw", type=Path)
    parser.add_argument("serial", type=Path)
    parser.add_argument("--require-mount", action="store_true")
    args = parser.parse_args()
    try:
        require(args.raw.is_file() and not args.raw.is_symlink(), "expected a regular image")
        with args.raw.open("rb") as file:
            phase = inspect_image(file)
        level = verify(args.serial.read_text(encoding="utf-8"), phase, require_mount=args.require_mount)
    except (OSError, ValueError) as error:
        parser.error(str(error))
    print(f"tag=0x43 generation={phase} evidence={level} native_publication=unverified")


if __name__ == "__main__":
    main()
