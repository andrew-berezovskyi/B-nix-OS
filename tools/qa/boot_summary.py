#!/usr/bin/env python3
"""Summarize verified QEMU boot measurements from one homogeneous profile."""

import argparse
import csv
import io
import json
import re
import statistics
from pathlib import Path

MAX_INPUT_BYTES = 1024 * 1024
MAX_SAMPLES = 10_000
MAX_DURATION_MS = 86_400_000
COLUMNS = ["sample", "elapsed_ms", "outcome"]


def summarize(source, profile, revision):
    if len(source) > MAX_INPUT_BYTES:
        raise ValueError("input exceeds 1 MiB")
    if not re.fullmatch(r"[a-f0-9]{40}", revision):
        raise ValueError("revision must be the full Git SHA")
    if not profile or len(profile) > 128 or not profile.isprintable():
        raise ValueError("profile must be 1–128 printable characters")

    rows = csv.reader(io.StringIO(source.decode("utf-8"), newline=""), strict=True)
    if next(rows, None) != COLUMNS:
        raise ValueError("expected CSV header: sample,elapsed_ms,outcome")

    seen = set()
    passed = []
    failed = []
    for number, row in enumerate(rows, 2):
        if len(seen) >= MAX_SAMPLES:
            raise ValueError("input exceeds 10,000 samples")
        if len(row) != len(COLUMNS):
            raise ValueError(f"invalid field count at row {number}")
        sample, elapsed, outcome = row
        if not re.fullmatch(r"[A-Za-z0-9_.-]{1,64}", sample) or sample in seen:
            raise ValueError(f"invalid or duplicate sample at row {number}")
        if not re.fullmatch(r"[0-9]{1,8}", elapsed):
            raise ValueError(f"invalid elapsed time at row {number}")
        elapsed_ms = int(elapsed)
        if elapsed_ms > MAX_DURATION_MS or outcome not in ("pass", "fail", "timeout"):
            raise ValueError(f"invalid elapsed time or outcome at row {number}")
        seen.add(sample)
        if outcome == "pass":
            passed.append(elapsed_ms)
        else:
            failed.append(
                {"sample": sample, "elapsed_ms": elapsed_ms, "outcome": outcome}
            )

    timing = None
    if passed:
        passed.sort()
        p95_index = (95 * len(passed) + 99) // 100 - 1
        timing = {
            "median_ms": statistics.median(passed),
            "p95_ms": passed[p95_index],
            "max_ms": passed[-1],
        }
    return {
        "revision": revision,
        "profile": profile,
        "sample_count": len(seen),
        "passed_count": len(passed),
        "failed_count": len(failed),
        "timing": timing,
        "failed_samples": failed,
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("input", type=Path, help="CSV from one verified QEMU boot profile")
    parser.add_argument("--revision", required=True, help="full Git commit SHA")
    parser.add_argument("--profile", required=True, help="hardware, VM and timing profile label")
    args = parser.parse_args()
    try:
        with args.input.open("rb") as source:
            result = summarize(source.read(MAX_INPUT_BYTES + 1), args.profile, args.revision)
    except (OSError, ValueError, csv.Error) as error:
        parser.exit(2, f"boot-summary: {error}\n")
    print(json.dumps(result, indent=2))
    return 0 if result["passed_count"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
