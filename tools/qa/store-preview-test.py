#!/usr/bin/env python3
"""Exercise the Store host command with disposable metadata and optional PNG evidence."""

import argparse
from pathlib import Path
import struct
import subprocess
import tempfile


def write_manifest(path, app, title, translated):
    lines = [
        "BNIX-PACKAGE\t1",
        f"id\torg.bnix.test.{app}",
        "version\t1.2.3",
        "arch\tx86_64",
        "kind\tapp",
        "scope\tuser",
        "min-os\t2.0.0",
        f"title\t{title}",
        "description\tTest fixture metadata",
        "publisher\tFixture",
        "category\tutilities",
        "license\tTest label",
        f"entry\tbin/{app}",
        "icon\t-",
        f"locale\tuk\t{translated}\tTest fixture metadata",
        f"file\tbin/{app}\texec\t1\t" + "0" * 64,
    ]
    path.write_bytes(("\n".join(lines) + "\n").encode("utf-8"))


def render(xtask, output, mode, locale, query, manifests, expected):
    result = subprocess.run(
        [xtask, "store-preview", output, mode, locale, query, *manifests],
        capture_output=True,
        text=True,
        timeout=10,
        check=False,
    )
    if isinstance(expected, str):
        if result.returncode == 0 or expected not in result.stderr:
            raise AssertionError(f"unexpected rejection status: {result}")
        return None
    if result.returncode != 0 or f"{expected} matching packages" not in result.stdout:
        raise AssertionError(f"unexpected Store matches: {result}")
    png = output.read_bytes()
    header = b"\x89PNG\r\n\x1a\n" + struct.pack(">I4sII", 13, b"IHDR", 1280, 720)
    if not png.startswith(header):
        raise AssertionError("Store preview does not have the expected PNG dimensions")
    return png


def verify(xtask, directory, evidence):
    editor = directory / "editor.manifest"
    terminal = directory / "terminal.manifest"
    invalid = directory / "invalid.manifest"
    write_manifest(
        editor, "editor", "Example Editor",
        "\u0422\u0435\u0441\u0442\u043e\u0432\u0438\u0439 \u0440\u0435\u0434\u0430\u043a\u0442\u043e\u0440",
    )
    write_manifest(
        terminal, "terminal", "Example Terminal",
        "\u0422\u0435\u0441\u0442\u043e\u0432\u0438\u0439 \u0442\u0435\u0440\u043c\u0456\u043d\u0430\u043b",
    )
    invalid.write_bytes(b"BNIX-PACKAGE\t2\n")
    manifests = [editor, terminal]
    uk = render(xtask, directory / "uk.png", "dark", "uk", "", manifests, 2)
    replay = render(xtask, directory / "replay.png", "dark", "uk", "", manifests[::-1], 2)
    if uk != replay:
        raise AssertionError("Store PNG differs when the fixture inputs are reordered")
    en = render(xtask, directory / "en.png", "light", "en", "editor", manifests, 1)
    empty = render(xtask, directory / "empty.png", "contrast", "en", "missing", manifests, 0)
    bad = directory / "bad.png"
    render(xtask, bad, "dark", "en", "", [invalid], "Header")
    render(xtask, bad, "dark", "en", "", [editor, editor], "DuplicatePackage")
    original = editor.read_bytes()
    render(xtask, editor, "dark", "en", "", [editor], "create new Store preview")
    if bad.exists() or editor.read_bytes() != original:
        raise AssertionError("Store preview left output after a rejected input")
    if evidence:
        evidence.mkdir(parents=True, exist_ok=True)
        for name, png in (("uk", uk), ("en", en), ("empty", empty)):
            (evidence / f"{name}.png").write_bytes(png)
    print("Store preview verified (4 renders and 3 rejection cases).")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("xtask", type=Path)
    parser.add_argument("--evidence", type=Path)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="bnix-store-preview-") as folder:
        verify(args.xtask.resolve(strict=True), Path(folder), args.evidence)


if __name__ == "__main__":
    main()
