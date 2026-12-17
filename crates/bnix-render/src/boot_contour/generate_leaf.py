"""Regenerate the bounded boot contour from the owner-approved SVG."""
import argparse
from decimal import Decimal
from hashlib import sha256
from math import isqrt
from pathlib import Path
import re
from struct import pack
from xml.etree import ElementTree

HERE = Path(__file__).resolve().parent
MASTER = HERE.parents[3] / "branding" / "logos" / "birch-leaf.svg"
OUTPUT = HERE / "leaf_path.bin"
MASTER_SHA256 = "4290e133635a8fea54df313f3d9f1f64a362c3f0f5298ea2cf35499f34663753"
UNIT = 1_000_000
TOLERANCE = 20_000
MAX_DEPTH = 12
MAX_NODES = 1024
TOKEN = re.compile(r"[A-Za-z]|-?[0-9]+(?:\.[0-9]+)?")


def midpoint(a, b):
    return ((a[0] + b[0]) // 2, (a[1] + b[1]) // 2)


def near_chord(p, start, end):
    dx, dy = end[0] - start[0], end[1] - start[1]
    px, py = p[0] - start[0], p[1] - start[1]
    length_squared = dx * dx + dy * dy
    projection = px * dx + py * dy
    if projection <= 0:
        return px * px + py * py <= TOLERANCE**2
    if projection >= length_squared:
        return (px - dx)**2 + (py - dy)**2 <= TOLERANCE**2
    return (dx * py - dy * px)**2 <= TOLERANCE**2 * length_squared


def flatten(start, first, second, end, depth=0):
    # Subdivide the original cubic. Its control hull stays within the
    # chord capsule when both controls pass the finite-segment check.
    if near_chord(first, start, end) and near_chord(second, start, end):
        yield end
        return
    if depth == MAX_DEPTH:
        raise ValueError("cubic exceeded the subdivision budget")
    a, b, c = midpoint(start, first), midpoint(first, second), midpoint(second, end)
    d, e = midpoint(a, b), midpoint(b, c)
    middle = midpoint(d, e)
    yield from flatten(start, a, d, middle, depth + 1)
    yield from flatten(middle, e, c, end, depth + 1)


def vertices(path):
    if re.sub(r"[\s,]", "", TOKEN.sub("", path)):
        raise ValueError("unexpected SVG path characters")
    tokens = TOKEN.findall(path)
    if not tokens or tokens[0] != "M":
        raise ValueError("expected a single initial move")
    index = 0
    command = None
    first = None
    current = None
    while index < len(tokens):
        if tokens[index].isalpha():
            command = tokens[index]
            index += 1
        if command == "Z":
            if index != len(tokens):
                raise ValueError("unexpected geometry after the closed contour")
            yield first
            return
        count = {"M": 2, "L": 2, "C": 6}.get(command)
        if count is None or index + count > len(tokens) or (command == "M" and first is not None):
            raise ValueError("expected the approved single-contour grammar")
        values = [int(Decimal(value) * UNIT) for value in tokens[index:index + count]]
        points = list(zip(values[::2], values[1::2]))
        index += count
        if command == "M":
            first = points[0]
            command = "L"
            yield first
        elif command == "L":
            yield points[0]
        else:
            yield from flatten(current, *points)
        current = points[-1]
    raise ValueError("expected a closed contour")


def generate():
    raw = MASTER.read_bytes().replace(b"\r\n", b"\n")
    if sha256(raw).hexdigest() != MASTER_SHA256:
        raise ValueError("master SVG differs from the approved source hash")
    root = ElementTree.fromstring(raw)
    if root.get("viewBox") != "30 11 88 128":
        raise ValueError("unexpected master viewBox")
    (path,) = root.findall("{http://www.w3.org/2000/svg}path")
    if path.get("fill-rule") != "evenodd":
        raise ValueError("unexpected master fill rule")

    data = bytearray()
    length = 0
    last = None
    for absolute_x, absolute_y in vertices(path.attrib["d"]):
        x, y = absolute_x - 30 * UNIT, absolute_y - 11 * UNIT
        if not (0 <= x <= 88 * UNIT and 0 <= y <= 128 * UNIT):
            raise ValueError("sample outside approved viewBox")
        if last == (x, y):
            continue
        if last is not None:
            length += isqrt((x - last[0])**2 + (y - last[1])**2)
        data += pack("<III", length, x, y)
        last = (x, y)
        if len(data) > MAX_NODES * 12:
            raise ValueError("logo exceeded the contour node budget")
    return data


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true", help="verify the checked-in data")
    args = parser.parse_args()
    data = generate()
    if args.check:
        if OUTPUT.read_bytes() != data:
            raise SystemExit("contour data differs from the approved source")
    else:
        OUTPUT.write_bytes(data)
    print(f"{len(data) // 12} nodes, SHA-256 {sha256(data).hexdigest()}")


if __name__ == "__main__":
    main()
