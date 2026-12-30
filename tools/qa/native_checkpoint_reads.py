#!/usr/bin/env python3
"""Inspect both retained native-multi writers, without launching or grading guests.

The status-only requests bracket checkpoint submission in this fixture.
They cannot prove durable persistence or the guest's used-index observation.
"""

import argparse
from collections import deque
import json
from pathlib import Path
import re
import sys

import stream_trace as trace


def observe(lines, publications, uart, schedule):
    """Tap only sector positions. The existing serial queue parser owns completions."""
    tail = deque(maxlen=4)
    # Only taps between writes can contribute. Keep line positions so a
    # successful earlier inventory cannot substitute for the new interval.
    slot_reads = deque(maxlen=3)
    root_line = 0
    previous_write = None
    for line_no, raw in enumerate(lines, 1):
        if raw.startswith(b"serial_write ") and uart is not None:
            uart.write(raw.decode("ascii").strip(), line_no)
        elif raw.startswith(b"virtio_blk_handle_read "):
            sector = re.search(rb" sector ([0-9]+) nsectors ([0-9]+)$", raw.strip())
            if not sector:
                raise ValueError(f"unrecognized read at line {line_no}")
            lba, blocks = map(int, sector.groups())
            if lba in (64, 65):
                slot_reads.append(line_no)
            if not root_line and lba == previous_write and blocks == 1:
                root_line = line_no
            tail.append((line_no, lba, blocks))
        elif raw.startswith(b"virtio_blk_handle_write "):
            if len(publications) >= len(schedule):
                raise ValueError("extra native-multi write")
            publications.append((line_no, tuple(tail), tuple(slot_reads), root_line))
            previous_write = schedule[len(publications) - 1]
            tail.clear()
            slot_reads.clear()
            root_line = 0
        yield raw


def precommit(lines, uart=None):
    """Identify the four last single-block reads after each root barrier."""
    writes, plan = trace.native_plan("native-multi", None)
    positions = []
    report = trace.trace_requests(observe(lines, positions, uart, writes), "commit", fixture="native-multi")
    if (report["shape"] != "sixteen-status-only-publications"
            or report["writes"] != report["ring_published_writes"]
            or len(positions) != len(writes) or report["writes"] != len(writes)):
        raise ValueError(f"incomplete native-multi request history: {report['shape']}")
    # Physical sectors from the two initial roots (relative 2 and 8).
    # The last staged sector of each step is the new root, visible to the
    # next step only after publication in the opposite checkpoint slot.
    roots = {64: 66, 65: 72}
    samples = []
    for barrier in report["untyped_status_only"]:
        count = barrier["after_writes"]
        phase = plan[count]
        if phase["phase"] != "root":
            continue
        checkpoint = writes[count]
        write_line, tail, slots, root_line = positions[count]
        sectors = [lba for _, lba, _ in tail]
        exact = (len(tail) == 4 and barrier["line"] < root_line < tail[0][0]
                 and [line for line in slots if line > barrier["line"]] == [tail[0][0], tail[2][0]]
                 and all(blocks == 1 for _, _, blocks in tail)
                 and sectors == [64, roots[64], 65, roots[65]])
        samples.append(dict(operation=phase["operation"], generation=phase["attempted_generation"],
                            root_status_line=barrier["line"], candidate_read_line=root_line, write_lba=checkpoint,
                            write_line=write_line, read_lines=[n for n, _, _ in tail],
                            observed=sectors, expected=[64, roots[64], 65, roots[65]], matched=exact))
        roots[checkpoint] = writes[count - 1]
    return dict(trace_sha256=report["sha256"], writes=len(writes), usable_windows=len(samples),
                final_status_line=report["untyped_status_only"][-1]["line"],
                matching_windows=sum(row["matched"] for row in samples), evidence=samples)


def writer(directory, cpu):
    name = f"native-multi-{cpu}"
    serial = trace.read_log(directory / f"{name}.serial.log")
    result = trace.read_log(directory / f"{name}.result.txt")
    if (not result.startswith(f"PASS {name} ") or len(result.splitlines()) != 1
            or trace.guest(serial, result, "commit", "native-multi")["classification"]
            != "guest-marker-observed"):
        raise ValueError("expected the completed writer's own ordinary result and serial")
    markers = [row for row in serial.splitlines() if row.startswith("BNIX_STORAGE_NATIVE_SERVICE ")]
    required = ("initial_generation=12", "generation=20", "slot=1", "previous_generation=19",
                "root_lba=4", "commits=8", "writes=37", "flushes=16", "status=0")
    if (serial.splitlines().count("storage-rw-native-ok") != 1
            or serial.splitlines().count("BNIX_BOOT_OK") != 1
            or len(markers) != 1 or any(markers[0].split().count(item) != 1 for item in required)):
        raise ValueError("unexpected native-multi service history")
    # Correlate the serial file to this trace with the same 16550 decoder.
    uart = trace.DeadlineUART(None)
    uart.expected = markers[0].encode("ascii")
    with trace.regular(directory / f"{name}.qemu.trace.log", 512 * 1024 * 1024) as source:
        report = precommit(source, uart)
    if (uart.invalid or len(uart.matches) != 1
            or uart.matches[0] <= report["final_status_line"]):
        raise ValueError("missing unique matching service UART after the final status")
    return dict(report, service_line=uart.matches[0])


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path, help="completed storage-native-multi output directory")
    args = parser.parse_args(argv)
    both = True
    for cpu in ("qemu64", "max"):
        try:
            report = writer(args.directory, cpu)
            both &= report["matching_windows"] == report["usable_windows"] == len(trace.NATIVE_STEPS)
        except (OSError, ValueError) as error:
            report = {"unverified": str(error)}
            both = False
        print(json.dumps({"cpu": cpu, "diagnostic_only": True, **report}, sort_keys=True))
    return 0 if both else 1


if __name__ == "__main__":
    sys.exit(main())
