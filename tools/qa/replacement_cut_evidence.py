"""Offline diagnostics for the retained replacement and create RootFlush failures.

The scheduled cut never happened. A report cannot qualify a matrix case.
"""

import argparse
import hashlib
import json
import re
import tarfile
import zipfile

import virtio_file_crash as oracle
from durability_nbd import timeout_marker


PROFILES = {
    "replacement": (7, b"File replacement publication: Device { phase: RootFlush, error: Timeout }"),
    "create": (6, b"Namespace edit: Publish(Device { phase: RootFlush, error: Timeout })"),
}


def case_name(profile):
    cut, _ = PROFILES[profile]
    return f"matrix/after-{cut}-commit/"


CASE = case_name("replacement")


def evidence(path, profile="replacement"):
    """Stream only the named members of one CI ZIP. Never extract to disk."""
    case = case_name(profile)
    limits = {
        "media/initial.raw": oracle.SIZE,
        "media/published.raw": oracle.SIZE,
        case + "nbd/durable.raw": oracle.SIZE,
        case + "nbd/trace.jsonl": 65536,
        case + "nbd/timing.jsonl": 65536,
        case + "guest.serial.log": 65536,
        case + "qemu.trace": 1024 * 1024,
    }
    with zipfile.ZipFile(path) as archive:
        tar, = [i for i in archive.infolist() if i.filename == "mutable-crash-evidence.tar"]
        if tar.file_size > 128 * 1024 * 1024:
            raise ValueError("unexpected evidence archive size")
        records = {}
        with archive.open(tar) as stream, tarfile.open(fileobj=stream, mode="r|") as items:
            for index, item in enumerate(items):
                if index >= 4096:
                    raise ValueError("too many archive entries")
                key = item.name.removeprefix("./")
                if key not in limits:
                    continue
                if not item.isfile() or key in records or not 0 <= item.size <= limits[key]:
                    raise ValueError(f"invalid or duplicate member: {key}")
                records[key] = items.extractfile(item).read(limits[key] + 1)
                if len(records[key]) != item.size:
                    raise ValueError(f"incomplete member: {key}")
        if records.keys() != limits.keys():
            raise ValueError("incomplete archived evidence")
        return records


def compare(initial, published, durable, profile="replacement"):
    if any(len(b) != oracle.SIZE for b in (initial, published, durable)):
        raise ValueError(f"wrong {profile} size")
    if oracle.publication(profile, initial) != published:
        raise ValueError("healthy publication differs from the wire oracle")
    changed = oracle.flushed_lbas("before", PROFILES[profile][0], profile)
    if oracle.expected_bytes(initial, published, changed) != durable:
        raise ValueError("unexpected durable bytes before checkpoint submission")
    return {"durable_sha256": hashlib.sha256(durable).hexdigest(),
            "updated_lbas": changed, "unpublished_slot": oracle.CHECKPOINT_LBA}


def backend(events, clock, profile="replacement"):
    # Retain the actual prefix, not the history expected for a successful cut.
    history = [row for row in events if row["event"] not in ("read", "ready")]
    expected = []
    barrier = PROFILES[profile][0] - 1
    for ordinal, lba in enumerate(oracle.operations(profile)[:barrier], 1):
        fields = dict(ordinal=ordinal, operation="flush" if lba is None else "write")
        expected.extend((
            dict(fields, event="request", offset=(lba or 0) * oracle.SECTOR,
                 length=oracle.SECTOR if lba is not None else 0),
            dict(fields, event="applied", durable=lba is None),
            dict(fields, event="reply"),
        ))
    expected.append(dict(event="end", result="peer_closed", mutations=barrier))
    if history != expected:
        raise ValueError("expected only the staged writes and one replied flush before EOF")
    rows = [item for item in clock if item.get("ordinal") == barrier]
    if ([r["event"] for r in rows] != ["request", "fsync_start", "fsync_end",
                                       "reply_start", "reply_end"]
            or any(r["operation"] != "flush" for r in rows)
            or len({r["handle"] for r in rows}) != 1
            or any(r.get("ordinal", 0) > barrier for r in clock)):
        raise ValueError("inconsistent flush timing identity")
    if profile == "create":
        # The provider records the four successful writes, the barrier, then
        # closure. The scheduled checkpoint request must not exist.
        expected = []
        for ordinal, operation in enumerate(oracle.CREATE_OPERATIONS[:barrier], 1):
            order = ["request", "reply_start", "reply_end"]
            if operation is None:
                order[1:1] = ["fsync_start", "fsync_end"]
            expected.extend((ordinal, "flush" if operation is None else "write", action)
                            for action in order)
        expected.extend([(None, None, "channel_close_start"), (None, None, "channel_close_end")])
        actual = [(row.get("ordinal"), row.get("operation"), row["event"]) for row in clock]
        timestamps = [row["mono_ns"] for row in clock]
        if (actual != expected or any(type(v) is not int or v < 0 for v in timestamps)
                or timestamps != sorted(timestamps)
                or any(row["handle"] != "0000000000000001" for row in clock[:-2])):
            raise ValueError("unexpected create timing prefix or identity")
    times = [r["mono_ns"] for r in rows]
    if any(type(t) is not int or t < 0 for t in times) or times != sorted(times):
        raise ValueError("backend timestamps out of order")
    return {"fsync_ns": times[2] - times[1], "request_to_reply_end_ns": times[4] - times[0]}


def create_observation(serial):
    receipt = timeout_marker(serial)
    post = [row for row in serial.splitlines() if row.startswith(b"BNIX_VIRTIO_POST_TIMEOUT")]
    if receipt is None or len(post) != 1:
        raise ValueError("missing terminal deadline or post-timeout observation")
    sample = re.fullmatch(
        rb"BNIX_VIRTIO_POST_TIMEOUT before_tsc=Some[(]([0-9]{1,20})[)] used=Some[(]([0-9]{1,5})[)] "
        rb"after_tsc=Some[(]([0-9]{1,20})[)]", post[0])
    if not sample:
        raise ValueError("invalid post-timeout sample")
    before, used, after = map(int, sample.groups())
    end = int(re.search(rb" end_tsc=Some[(]([0-9]+)", receipt)[1])
    initial = int(re.search(rb" used_start=([0-9]+)", receipt)[1])
    if not (end <= before <= after < 2**64 and initial == used):
        raise ValueError("expected unchanged guest cursor through the post-timeout sample")
    return [receipt, post[0]]


def check(records, profile="replacement"):
    case = case_name(profile)

    def rows(name):
        return [json.loads(line) for line in records[case + "nbd/" + name].splitlines()]

    serial = records[case + "guest.serial.log"].splitlines()
    _, timeout = PROFILES[profile]
    if serial.count(timeout) != 1:
        raise ValueError("expected one guest RootFlush timeout")
    trace = records[case + "qemu.trace"].splitlines()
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
    if profile == "create":
        if b".cookie = 1," not in trace[sends[-1]] or not events[0].endswith(b"cookie = 1 }"):
            raise ValueError("wrong final create FLUSH identity")
        # Only the terminal receipt sequence must precede the reply. The panic
        # callback may reach the UART after the host has published completion.
        expected = create_observation(records[case + "guest.serial.log"]) + [timeout]
        if (uart.splitlines()[:3] != expected or uart.splitlines().count(expected[0]) != 1
                or uart.splitlines().count(expected[1]) != 1
                or not any(serial[i:i + 3] == expected for i in range(len(serial)))):
            raise ValueError("create deadline, sample and RootFlush do not agree")
    return {"diagnostic_only": True, "requested_cut_observed": False,
            **compare(records["media/initial.raw"], records["media/published.raw"],
                      records[case + "nbd/durable.raw"], profile),
            **backend(rows("trace.jsonl"), rows("timing.jsonl"), profile)}


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("archive")
    parser.add_argument("--profile", choices=PROFILES, default="replacement")
    args = parser.parse_args()
    try:
        print(json.dumps(check(evidence(args.archive, args.profile), args.profile), sort_keys=True))
    except (OSError, EOFError, TypeError, KeyError, AttributeError, ValueError,
            tarfile.TarError, zipfile.BadZipFile) as error:
        parser.error(str(error))
