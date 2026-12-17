#!/usr/bin/env python3
"""Render the original B-nix OS Liquid Silver wallpapers offline."""

import argparse
import hashlib
import json
from pathlib import Path
import struct
import zlib

SIZES = {"4k": (3840, 2160), "1080p": (1920, 1080), "preview": (960, 540)}
UNIT = 4096
RAMP = 1024
PNG_MAGIC = b"\x89PNG\r\n\x1a\n"

# Cubic profiles for the layered metal surfaces, from top to bottom.
# The control values share a fixed vertical coordinate system with the canvas.
SEAMS = (
    (-1000, -1000, -1000, -1000),
    (-300, 1730, 1580, -730),
    (2320, 3290, 1690, 550),
    (2850, 3820, 2010, 730),
    (3300, 4530, 2510, 1260),
    (4120, 5100, 3270, 1720),
    (5220, 5850, 4400, 2760),
    (6550, 6550, 6550, 6550),
)

# Stop positions across each panel, followed by opaque sRGB anchors.
# Narrow stops create soft beveled lips, while wide stops describe reflections
# across the brushed surfaces. Palette families are independent.
PALETTES = {
    "light": (
        ((0, "bdc5c7"), (500, "edf0f2"), (1024, "dbe1e1")),
        ((0, "c4ccce"), (31, "eef1f2"), (195, "e8ebed"), (720, "d9dedf"), (1024, "899598")),
        ((0, "68757a"), (13, "a9b4b8"), (55, "e3e8e9"), (285, "d3dadb"), (650, "a9b4b5"), (1024, "879393")),
        ((0, "667272"), (19, "abb7b3"), (81, "c9d3cd"), (556, "9ea9a2"), (1024, "708077")),
        ((0, "586669"), (21, "c9d0ce"), (95, "e9eeeb"), (462, "c7cecc"), (1024, "7c898a")),
        ((0, "636f72"), (12, "a5afad"), (70, "d7dedd"), (526, "edf0f1"), (1024, "adbbbe")),
        ((0, "9da9ad"), (36, "d5dddf"), (310, "e8edef"), (1024, "bec9cc")),
    ),
    "dark": (
        ((0, "06080c"), (500, "161b23"), (1024, "151922")),
        ((0, "080c12"), (25, "202831"), (170, "202833"), (700, "151b22"), (1024, "0b1016")),
        ((0, "0b0f15"), (12, "18212a"), (56, "4d6068"), (318, "33424e"), (700, "252f37"), (1024, "11191e")),
        ((0, "080e10"), (21, "40514e"), (86, "566657"), (490, "39463e"), (1024, "19231f")),
        ((0, "111816"), (22, "4b5a56"), (86, "657376"), (430, "465058"), (1024, "222a31")),
        ((0, "172028"), (17, "45545c"), (92, "4d5e68"), (528, "27343e"), (1024, "131b23")),
        ((0, "131d23"), (32, "394851"), (435, "253039"), (1024, "101820")),
    ),
}


def profile(u, a, b, c, d):
    v = UNIT - u
    return (a * v**3 + 3 * b * u * v**2 + 3 * c * u**2 * v + d * u**3) // UNIT**3


def gradient(stops, bias):
    shades = bytearray((RAMP + 1) * 3)
    for (left, a), (right, b) in zip(stops, stops[1:]):
        first, second = bytes.fromhex(a), bytes.fromhex(b)
        distance = right - left
        for index in range(left, right + 1):
            weight = index - left
            for channel in range(3):
                value = (first[channel] * (distance - weight) + second[channel] * weight + distance // 2) // distance
                shades[3 * index + channel] = max(0, min(255, value + bias))
    return bytes(shades)


def chunk(kind, payload):
    return struct.pack(">I", len(payload)) + kind + payload + struct.pack(">I", zlib.crc32(kind + payload))


def render(variant, width, height, write_row=None):
    palette = PALETTES[variant]
    # Slow, separate reflections along the uninterrupted folds. Clamp each
    # channel through the same integer ramp so rendering is platform stable.
    bias_range = range(-9, 10)
    ramps = {bias: tuple(gradient(band, bias) for band in palette) for bias in bias_range}
    columns = []
    for x in range(width):
        u = (2 * x + 1) * UNIT // (2 * width)
        cuts = tuple(profile(u, *curve) for curve in SEAMS)
        reflection = max(0, 9 - (u - 2260)**2 // 300_000)
        shadow = max(0, 8 - (u - 640)**2 // 325_000)
        columns.append((cuts, ramps[reflection - shadow]))
    bands = [0] * width
    digest = hashlib.sha256()
    compressed = bytearray()
    encoder = zlib.compressobj(level=9)
    for y in range(height):
        v = (2 * y + 1) * UNIT // (2 * height)
        row = bytearray(3 * width)
        phase = (y & 1) * 2
        for x, (cuts, colors) in enumerate(columns):
            section = bands[x]
            while v >= cuts[section + 1]:
                section += 1
            bands[x] = section
            top = cuts[section]
            span = cuts[section + 1] - top
            dither = (0, 2, 3, 1)[phase + (x & 1)]
            shade = max(0, min(RAMP, ((v - top) * RAMP * 4 + dither * span) // (4 * span)))
            start = 3 * shade
            row[3 * x:3 * x + 3] = colors[section][start:start + 3]
        digest.update(row)
        if write_row:
            write_row(row)
        # PNG Sub filter predicts each color from the pixel to its left.
        filtered = bytes([1]) + row[:3] + bytes((b - a) & 255 for a, b in zip(row, row[3:]))
        compressed.extend(encoder.compress(filtered))
    compressed.extend(encoder.flush())
    header = struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0)
    png = PNG_MAGIC + chunk(b"IHDR", header) + chunk(b"IDAT", compressed) + chunk(b"IEND", b"")
    return png, digest.hexdigest()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, required=True, help="destination directory")
    parser.add_argument("--size", choices=SIZES, default="4k")
    args = parser.parse_args()
    width, height = SIZES[args.size]
    args.output.mkdir(parents=True, exist_ok=True)
    metadata = {}
    for variant in PALETTES:
        png, pixel_hash = render(variant, width, height)
        name = f"liquid-silver-{variant}-{width}x{height}.png"
        (args.output / name).write_bytes(png)
        metadata[name] = {
            "width": width,
            "height": height,
            "bytes": len(png),
            "rgb_sha256": pixel_hash,
            "png_sha256": hashlib.sha256(png).hexdigest(),
        }
        print(f"{name}: {width}x{height}, {len(png)} bytes", flush=True)
    (args.output / f"export-{args.size}.json").write_text(
        json.dumps(metadata, indent=2, sort_keys=True) + "\n", encoding="utf-8"
    )


if __name__ == "__main__":
    main()
