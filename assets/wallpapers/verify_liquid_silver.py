#!/usr/bin/env python3
"""Decode the exact Liquid Silver PNG profile and verify reference pixels."""

import argparse
import hashlib
import json
from pathlib import Path
import struct
import zlib

ROOT = Path(__file__).resolve().parent
MAGIC = b"\x89PNG\r\n\x1a\n"
MAX_PNG_BYTES = 4 * 1024 * 1024


def decode(file, expected_width, expected_height):
    if file.stat().st_size > MAX_PNG_BYTES:
        raise ValueError(f"{file.name}: PNG exceeds the 4 MiB wallpaper budget")
    png = file.read_bytes()
    if not png.startswith(MAGIC):
        raise ValueError("invalid PNG signature")
    position = len(MAGIC)
    payloads = []
    for expected in (b"IHDR", b"IDAT", b"IEND"):
        if position + 12 > len(png):
            raise ValueError("truncated PNG chunk")
        size, kind = struct.unpack_from(">I4s", png, position)
        end = position + 8 + size
        if kind != expected or end + 4 > len(png):
            raise ValueError("unexpected PNG chunk or size")
        body = png[position + 8:end]
        checksum, = struct.unpack_from(">I", png, end)
        if zlib.crc32(kind + body) != checksum:
            raise ValueError("invalid PNG checksum")
        payloads.append(body)
        position = end + 4
    if position != len(png) or len(payloads[0]) != 13 or payloads[2]:
        raise ValueError("invalid PNG boundaries")
    width, height, depth, color, compression, filter_method, interlace = struct.unpack(">IIBBBBB", payloads[0])
    if (width, height, depth, color, compression, filter_method, interlace) != (
        expected_width, expected_height, 8, 2, 0, 0, 0
    ):
        raise ValueError("unexpected dimensions or pixel encoding")
    pitch = 1 + width * 3
    expected_bytes = height * pitch
    decoder = zlib.decompressobj()
    raw = decoder.decompress(payloads[1], expected_bytes + 1)
    if len(raw) != expected_bytes or not decoder.eof or decoder.unused_data or decoder.unconsumed_tail:
        raise ValueError("unexpected decoded length")
    digest = hashlib.sha256()
    minimum, maximum = 255, 0
    for y in range(height):
        byte = y * pitch
        if raw[byte] != 1:
            raise ValueError("unexpected PNG row filter")
        row = bytearray(raw[byte + 1:byte + pitch])
        for i in range(3, len(row)):
            row[i] = (row[i] + row[i - 3]) & 255
        digest.update(row)
        if y < height // 12:
            minimum = min(minimum, min(row))
            maximum = max(maximum, max(row))
    return png, digest.hexdigest(), (minimum, maximum)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--input", type=Path, required=True)
    parser.add_argument("--size", choices=("4k", "1080p", "preview"), default="4k")
    parser.add_argument("--exact-png", action="store_true", help="require the recorded compressed bytes")
    args = parser.parse_args()
    reference = json.loads((ROOT / "liquid-silver-reference.json").read_text(encoding="utf-8"))
    for name, expected in reference["profiles"][args.size].items():
        png, pixels, upper = decode(args.input / name, expected["width"], expected["height"])
        if pixels != expected["rgb_sha256"]:
            raise ValueError(f"{name}: decoded pixel hash mismatch")
        if args.exact_png and hashlib.sha256(png).hexdigest() != expected["png_sha256"]:
            raise ValueError(f"{name}: compressed PNG hash mismatch")
        if ("-light-" in name and upper[0] < 160) or ("-dark-" in name and upper[1] > 100):
            raise ValueError(f"{name}: unexpected intensity in the upper desktop area")
        print(f"Verified {name}: {len(png)} bytes, upper RGB channel range {upper[0]}–{upper[1]}.")


if __name__ == "__main__":
    main()
