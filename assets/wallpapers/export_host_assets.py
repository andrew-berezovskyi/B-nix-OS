#!/usr/bin/env python3
"""Export small, checked-in raster inputs for the Rust host session."""
from pathlib import Path
import struct
import zlib

from export_liquid_silver import render

ROOT = Path(__file__).resolve().parents[2]


def leaf_alpha(source):
    """Read the approved 64x64 RGBA branding export."""
    if source[:8] != b"\x89PNG\r\n\x1a\n":
        raise ValueError("invalid leaf PNG signature")
    if source[16:29] != struct.pack(">IIBBBBB", 64, 64, 8, 6, 0, 0, 0):
        raise ValueError("expected a 64x64 RGBA leaf export")
    compressed = bytearray()
    offset = 8
    while offset < len(source):
        length, kind = struct.unpack_from(">I4s", source, offset)
        content = source[offset + 8:offset + 8 + length]
        checksum, = struct.unpack_from(">I", source, offset + 8 + length)
        if zlib.crc32(kind + content) != checksum:
            raise ValueError("invalid leaf PNG CRC")
        if kind == b"IDAT":
            compressed.extend(content)
        offset += 12 + length
    pitch = 64 * 4
    expected = 64 * (pitch + 1)
    decoder = zlib.decompressobj()
    rows = decoder.decompress(compressed, expected + 1)
    if len(rows) != expected or not decoder.eof or decoder.unconsumed_tail or decoder.unused_data:
        raise ValueError("invalid leaf PNG pixel size")
    previous = bytes(pitch)
    alpha = bytearray()
    for offset in range(0, len(rows), pitch + 1):
        mode = rows[offset]
        if mode > 4:
            raise ValueError("invalid leaf PNG filter")
        row = bytearray(rows[offset + 1:offset + 1 + pitch])
        for x in range(pitch):
            left = row[x - 4] if x >= 4 else 0
            above = previous[x]
            corner = previous[x - 4] if x >= 4 else 0
            estimate = left + above - corner
            paeth = min((left, above, corner), key=lambda value: abs(value - estimate))
            row[x] = (row[x] + (0, left, above, (left + above) // 2, paeth)[mode]) & 255
        alpha.extend(row[3::4])
        previous = row
    return alpha


def main():
    output = ROOT / "assets/wallpapers/host"
    output.mkdir(exist_ok=True)
    for theme in ("light", "dark"):
        with (output / f"{theme}.rgb").open("wb") as image:
            render(theme, 640, 360, image.write)
    leaf = ROOT / "branding/exports/png/white/64.png"
    (output / "leaf.alpha").write_bytes(leaf_alpha(leaf.read_bytes()))


if __name__ == "__main__":
    main()
