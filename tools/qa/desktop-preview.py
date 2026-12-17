#!/usr/bin/env python3
"""Verify the deterministic host desktop preview and its independent replay."""

import argparse
import hashlib
from pathlib import Path
import struct
import sys
import zlib


PNG_SIGNATURE = b"\x89PNG\r\n\x1a\n"
MAX_FILE_BYTES = 8 * 1024 * 1024
# Dimensions, background RGB, elevated RGB for the xtask preview profiles.
PROFILES = {
    "contrast-en-720p.png": (1280, 720, "0e1013", "0e1013"),
    "dark-en-1080p.png": (1920, 1080, "0e1013", "2b2f36"),
    "dark-uk-720p.png": (1280, 720, "0e1013", "2b2f36"),
    "light-en-720p.png": (1280, 720, "f6f7f9", "ffffff"),
    "light-uk-1080p.png": (1920, 1080, "f6f7f9", "ffffff"),
}


def inventory(directory):
    names = {path.name for path in directory.iterdir() if path.suffix.lower() == ".png"}
    missing = sorted(PROFILES.keys() - names)
    extra = sorted(names - PROFILES.keys())
    if missing or extra:
        raise ValueError(f"{directory}: preview inventory differs; missing={missing}, extra={extra}")


def read_image(path):
    if path.is_symlink() or not path.is_file():
        raise ValueError(f"{path}: expected a regular PNG file")
    with path.open("rb") as stream:
        encoded = stream.read(MAX_FILE_BYTES + 1)
    if len(encoded) > MAX_FILE_BYTES:
        raise ValueError(f"{path}: PNG exceeds {MAX_FILE_BYTES} bytes")
    return encoded


def read_chunks(encoded):
    if not encoded.startswith(PNG_SIGNATURE):
        raise ValueError("wrong PNG signature")
    view = memoryview(encoded)
    offset = len(PNG_SIGNATURE)
    # The repository encoder emits one chunk of each kind in this order.
    for expected in (b"IHDR", b"IDAT", b"IEND"):
        if len(view) - offset < 12:
            raise ValueError(f"missing or truncated {expected.decode()} chunk")
        length, tag = struct.unpack_from(">I4s", view, offset)
        end = offset + 8 + length
        if end + 4 > len(view):
            raise ValueError(f"truncated {tag!r} chunk payload")
        if tag != expected:
            raise ValueError(f"expected {expected!r}, got {tag!r}")
        checksum, = struct.unpack_from(">I", view, end)
        if zlib.crc32(view[offset + 4:end]) != checksum:
            raise ValueError(f"wrong {tag.decode()} CRC")
        yield view[offset + 8:end]
        offset = end + 4
    if offset != len(view):
        raise ValueError("trailing PNG data")


def verify_png(encoded, profile):
    width, height, background, elevated = profile
    header, compressed, end = read_chunks(encoded)
    if header != struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0) or end:
        raise ValueError(f"expected {width}x{height} RGB8 PNG with an empty IEND")
    stride = width * 3 + 1
    size = stride * height
    decoder = zlib.decompressobj()
    rows = decoder.decompress(compressed, size + 1)
    if len(rows) != size or not decoder.eof or decoder.unused_data or decoder.unconsumed_tail:
        raise ValueError("incorrect PNG scanline length or zlib framing")
    if any(rows[::stride]):
        raise ValueError("expected unfiltered RGB rows")
    # Top-left is on the elevated bar. Bottom-right is in the workspace.
    if rows[1:4] != bytes.fromhex(elevated) or rows[-3:] != bytes.fromhex(background):
        raise ValueError("theme background or elevated color differs")


def verify_replay(first, replay):
    if first.samefile(replay):
        raise ValueError("preview and replay must be different directories")
    inventory(first)
    inventory(replay)
    report = []
    for name, profile in PROFILES.items():
        original = read_image(first / name)
        if original != read_image(replay / name):
            raise ValueError(f"{name}: preview and replay bytes differ")
        try:
            verify_png(original, profile)
        except (ValueError, zlib.error) as error:
            raise ValueError(f"{name}: {error}") from error
        width, height, _, _ = profile
        digest = hashlib.sha256(original).hexdigest()
        report.append(f"{name}: {width}x{height}, SHA-256 {digest}, byte-identical")
    return report


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("preview", type=Path)
    parser.add_argument("replay", type=Path)
    args = parser.parse_args()
    try:
        report = verify_replay(args.preview, args.replay)
    except (OSError, ValueError) as error:
        print(f"desktop-preview: {error}", file=sys.stderr)
        return 1
    print("\n".join(report))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
