#!/usr/bin/env python3
"""Verify or reproduce the pinned desktop font assets."""

import argparse
import hashlib
import io
import json
from pathlib import Path
import subprocess
from urllib.request import urlopen
from zipfile import ZipFile

ROOT = Path(__file__).resolve().parent
REQUIRED = (
    set(range(0x20, 0x7F))
    | set(range(0x410, 0x450))
    - {0x42A, 0x42B, 0x42D, 0x44A, 0x44B, 0x44D}
) | {0x404, 0x406, 0x407, 0x454, 0x456, 0x457, 0x490, 0x491,
     0x2BC, 0x301, 0x306, 0x308, 0x2014, 0x2019, 0x2026, 0x20B4}


def verify_bytes(data, record):
    if len(data) != record["size"] or hashlib.sha256(data).hexdigest() != record["sha256"]:
        raise ValueError(f"size or SHA-256 mismatch for {record.get('path', record.get('url'))}")


def verify_fonts(directory, fonts):
    for entry in fonts:
        for key in ("font", "license"):
            record = entry[key]
            verify_bytes((directory / record["path"]).read_bytes(), record)

        font = directory / entry["font"]["path"]
        reported = subprocess.run(
            ["fc-query", "--format", "%{family}\n%{style}\n%{fontformat}\n%{charset}\n", str(font)],
            check=True, capture_output=True, text=True, timeout=15,
        ).stdout.splitlines()
        if reported[:3] != [entry["family"], entry["style"], "TrueType"] or len(reported) != 4:
            raise ValueError(f"unexpected font identity for {font.name}")
        intervals = []
        for part in reported[3].split():
            start, _, end = part.partition("-")
            intervals.append((int(start, 16), int(end or start, 16)))
        missing = [point for point in sorted(REQUIRED)
                   if not any(start <= point <= end for start, end in intervals)]
        if missing:
            raise ValueError(f"{font.name} is missing " + ", ".join(f"U+{cp:04X}" for cp in missing))
        print(f"{font.name}: exact font and OFL text, {len(REQUIRED)} required code points")


def fetch(directory, fonts):
    children = {}
    for entry in fonts:
        source = entry["source"]
        with urlopen(source["url"], timeout=45) as response:
            archive = response.read(source["size"] + 1)
        verify_bytes(archive, source)
        with ZipFile(io.BytesIO(archive)) as packaged:
            for key in ("font", "license"):
                record = entry[key]
                member = packaged.getinfo(record["archive_member"])
                if member.file_size != record["size"]:
                    raise ValueError(f"unexpected member length for {record['path']}")
                data = packaged.read(member)
                verify_bytes(data, record)
                children[record["path"]] = data

    directory.mkdir()
    for name, data in children.items():
        (directory / name).write_bytes(data)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--fetch-to", type=Path, help="re-create artifacts in a new directory")
    args = parser.parse_args()
    manifest = json.loads((ROOT / "manifest.json").read_text(encoding="utf-8"))
    if manifest["schema_version"] != 1:
        parser.error("unsupported manifest version")
    if args.fetch_to:
        fetch(args.fetch_to, manifest["fonts"])
    verify_fonts(args.fetch_to or ROOT, manifest["fonts"])


if __name__ == "__main__":
    main()
