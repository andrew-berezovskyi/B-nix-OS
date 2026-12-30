"""Offline diagnostics for the retained after-7 replacement RootFlush failure.

The scheduled cut never happened. A report cannot qualify a matrix case.
"""

import argparse
import hashlib
import json
import re
import tarfile
import zipfile

import virtio_file_crash as oracle


CASE = "matrix/after-7-commit/"
LIMITS = {
    "media/initial.raw": oracle.SIZE,
    "media/published.raw": oracle.SIZE,
    CASE + "nbd/durable.raw": oracle.SIZE,
    CASE + "nbd/trace.jsonl": 65536,
    CASE + "nbd/timing.jsonl": 65536,
    CASE + "guest.serial.log": 65536,
    CASE + "qemu.trace": 1024 * 1024,
}


def evidence(path):
    """Stream only the named members of one CI ZIP. Never extract to disk."""
    with zipfile.ZipFile(path) as archive:
        tar, = [i for i in archive.infolist() if i.filename == "mutable-crash-evidence.tar"]
        if tar.file_size > 128 * 1024 * 1024:
            raise ValueError("unexpected evidence archive size")
        records = {}
        with archive.open(tar) as stream, tarfile.open(fileobj=stream, mode="r|") as items:
            for item in items:
                key = item.name.removeprefix("./")
                if key not in LIMITS:
                    continue
                if not item.isfile() or key in records or not 0 <= item.size <= LIMITS[key]:
                    raise ValueError(f"invalid or duplicate member: {key}")
                records[key] = items.extractfile(item).read()
        if records.keys() != LIMITS.keys():
            raise ValueError("incomplete archived evidence")
        return records


def compare(initial, published, durable):
    if any(len(b) != oracle.SIZE for b in (initial, published, durable)):
        raise ValueError("wrong replacement size")
    if oracle.expected_publication(initial) != published:
        raise ValueError("healthy publication differs from the wire oracle")
    changed = oracle.flushed_lbas("before", 7)
    if oracle.expected_bytes(initial, published, changed) != durable:
        raise ValueError("unexpected durable bytes before checkpoint submission")
    return {"durable_sha256": hashlib.sha256(durable).hexdigest(),
            "updated_lbas": changed, "unpublished_slot": oracle.CHECKPOINT_LBA}


def backend(events, clock):
    # Retain the actual prefix, not the history expected for a successful cut.
    history = [row for row in events if row["event"] not in ("read", "ready")]
    expected = []
    for ordinal, lba in enumerate(oracle.OPERATIONS[:6], 1):
        fields = dict(ordinal=ordinal, operation="flush" if lba is None else "write")
        expected.extend((
            dict(fields, event="request", offset=(lba or 0) * oracle.SECTOR,
                 length=oracle.SECTOR if lba is not None else 0),
            dict(fields, event="applied", durable=lba is None),
            dict(fields, event="reply"),
        ))
    expected.append(dict(event="end", result="peer_closed", mutations=6))
    if history != expected:
        raise ValueError("expected five writes and one replied flush before EOF")
    rows = [item for item in clock if item.get("ordinal") == 6]
    if ([r["event"] for r in rows] != ["request", "fsync_start", "fsync_end",
                                       "reply_start", "reply_end"]
            or any(r["operation"] != "flush" for r in rows)
            or len({r["handle"] for r in rows}) != 1
            or any(r.get("ordinal", 0) > 6 for r in clock)):
        raise ValueError("inconsistent flush timing identity")
    times = [r["mono_ns"] for r in rows]
    if times != sorted(times):
        raise ValueError("backend timestamps out of order")
    return {"fsync_ns": times[2] - times[1], "request_to_reply_end_ns": times[4] - times[0]}


def check(records):
    def rows(name):
        return [json.loads(line) for line in records[CASE + "nbd/" + name].splitlines()]

    serial = records[CASE + "guest.serial.log"].splitlines()
    timeout = b"File replacement publication: Device { phase: RootFlush, error: Timeout }"
    if serial.count(timeout) != 1:
        raise ValueError("expected one guest RootFlush timeout")
    trace = records[CASE + "qemu.trace"].splitlines()
    sends = [i for i, line in enumerate(trace) if line.startswith(b"nbd_send_request ")]
    if not sends or not trace[sends[-1]].endswith(b" (flush) }"):
        raise ValueError("last submission is not a flush")
    # UART and QEMU delivery use the same trace order. No host time
    # interpolation from the guest TSC or storage-worker attribution.
    tail = trace[sends[-1] + 1:]
    events = [line for line in tail if not line.startswith(b"serial_write ")]
    if (len(events) != 4 or not events[0].startswith(b"nbd_receive_simple_reply ")
            or b"error = 0 (success)" not in events[0]
            or not events[1].startswith(b"virtio_blk_req_complete ")
            or not events[1].endswith(b"status 0")
            or not events[2].startswith(b"virtqueue_fill ")
            or not events[2].endswith(b"len 1 idx 0")
            or not events[3].startswith(b"virtqueue_flush ")
            or not events[3].endswith(b"count 1")):
        raise ValueError("unexpected final publication sequence")
    uart = bytes(int(m[1], 16) for line in tail[:tail.index(events[0])]
                 if (m := re.fullmatch(rb"serial_write write addr 0x00 val 0x([0-9a-fA-F]{2})", line)))
    if uart.splitlines().count(timeout) != 1:
        raise ValueError("missing timeout before the logged backend reply")
    return {"diagnostic_only": True, "requested_cut_observed": False,
            **compare(records["media/initial.raw"], records["media/published.raw"],
                      records[CASE + "nbd/durable.raw"]),
            **backend(rows("trace.jsonl"), rows("timing.jsonl"))}


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("archive")
    args = parser.parse_args()
    try:
        print(json.dumps(check(evidence(args.archive)), sort_keys=True))
    except (OSError, TypeError, KeyError, ValueError, tarfile.TarError, zipfile.BadZipFile) as error:
        parser.error(str(error))
