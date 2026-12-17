#!/usr/bin/env python3
"""Check the pinned Fluent subset without network access or an SVG renderer."""

import hashlib
import json
import re
import sys
import xml.etree.ElementTree as ET
from pathlib import Path

ROOT = Path(__file__).resolve().parent
NS = "{http://www.w3.org/2000/svg}"
SIZES = (16, 20, 24)
NAME = re.compile(r"ic_fluent_[a-z0-9_]+_(16|20|24)_regular[.]svg")
PATH_DATA = re.compile(r"[MmZzLlHhVvCcSsQqTtAaEe0-9.,+\-\s]+")
COLOR = re.compile(r"#[0-9a-fA-F]{6}")


def check_svg(data, size):
    if len(data) > 8192 or b"<!" in data or b"<?" in data:
        raise ValueError("oversized SVG or XML declaration")
    root = ET.fromstring(data)
    expect = {"width": str(size), "height": str(size), "viewBox": f"0 0 {size} {size}", "fill": "none"}
    if root.tag != NS + "svg" or root.attrib != expect or not len(root):
        raise ValueError("unexpected SVG root, view box or size")
    for child in root:
        if (
            child.tag != NS + "path"
            or len(child)
            or set(child.attrib) != {"d", "fill"}
            or not PATH_DATA.fullmatch(child.attrib["d"])
            or not COLOR.fullmatch(child.attrib["fill"])
            or (child.text or "").strip()
            or (child.tail or "").strip()
        ):
            raise ValueError("non-path content, external reference, or unexpected attributes")
    if (root.text or "").strip():
        raise ValueError("unexpected text")


def check_manifest():
    manifest = json.loads((ROOT / "manifest.json").read_text(encoding="utf-8"))
    if manifest["upstream"] != "https://github.com/microsoft/fluentui-system-icons":
        raise ValueError("unexpected upstream")
    if not re.fullmatch(r"[0-9a-f]{40}", manifest["commit"]):
        raise ValueError("upstream revision is not pinned")
    names = set()
    groups = {}
    for item in manifest["files"]:
        name = item["file"]
        if name in names:
            raise ValueError(f"duplicate manifest name: {name}")
        names.add(name)
        if name in {"LICENSE", "NOTICE"}:
            if item["source"] != name:
                raise ValueError(f"wrong source for {name}")
        else:
            match = NAME.fullmatch(name)
            if not match or int(match[1]) != item["size"] or item["style"] != "regular":
                raise ValueError(f"invalid icon metadata: {name}")
            if item["source"] != f"assets/{item['group']}/SVG/{name}":
                raise ValueError(f"wrong source for {name}")
            groups.setdefault(item["group"], set()).add(item["size"])
        data = (ROOT / name).read_bytes()
        if hashlib.sha256(data).hexdigest() != item["sha256"]:
            raise ValueError(f"checksum mismatch: {name}")
        if name.endswith(".svg"):
            check_svg(data, item["size"])
    if not {"LICENSE", "NOTICE"}.issubset(names) or not groups:
        raise ValueError("missing license, notice, or icons")
    if any(sizes != set(SIZES) for sizes in groups.values()):
        raise ValueError("expected the upstream 16/20/24 px Regular set for each group")
    if {path.name for path in ROOT.glob("*.svg")} != {name for name in names if name.endswith(".svg")}:
        raise ValueError("SVG files differ from the manifest")
    print(f"Verified {sum(name.endswith('.svg') for name in names)} icons and both notices.")


if __name__ == "__main__":
    try:
        check_manifest()
    except (ET.ParseError, KeyError, OSError, ValueError) as error:
        sys.exit(f"Fluent asset verification failed: {error}")
