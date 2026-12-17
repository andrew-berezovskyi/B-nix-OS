#!/usr/bin/env python3
"""Replay the local Rust Desktop session and optionally retain its frame captures."""

import argparse
from contextlib import contextmanager
import hashlib
from http.client import HTTPConnection
from pathlib import Path
from queue import Empty, Queue
import re
import struct
import subprocess
from threading import Thread
from time import sleep
import zlib

WIDTH, HEIGHT = 1280, 720
PITCH = WIDTH * 3 + 1
MAX_RESPONSE = 7 * 1024 * 1024


def require(condition, message):
    if not condition:
        raise ValueError(message)


@contextmanager
def launch(binary, *options):
    with subprocess.Popen([binary, "desktop-live", *options], stdout=subprocess.PIPE) as child:
        startup = Queue(maxsize=1)

        def read_startup():
            startup.put(child.stdout.readline(256))

        reader = Thread(target=read_startup, daemon=True)
        reader.start()
        try:
            try:
                line = startup.get(timeout=5)
            except Empty as error:
                raise ValueError("Desktop startup did not advertise a port") from error
            announcement = re.fullmatch(
                rb"B-nix Desktop host session at http://127\.0\.0\.1:(\d{1,5})\r?\n", line
            )
            require(announcement is not None, f"Unexpected Desktop startup: {line!r}")
            port = int(announcement[1])
            require(0 < port < 65536, "Desktop advertised an invalid port")
            yield port
        finally:
            child.terminate()
            try:
                child.wait(timeout=3)
            except subprocess.TimeoutExpired:
                child.kill()
                child.wait(timeout=3)
            reader.join(timeout=1)


class Session:
    def __init__(self, port, evidence):
        self.port = port
        self.origin = f"http://127.0.0.1:{port}"
        self.evidence = evidence
        self.hashes = {}

    def request(self, method, path, status, body=None, **headers):
        connection = HTTPConnection("127.0.0.1", self.port, timeout=4)
        try:
            connection.request(method, path, body=body, headers=headers)
            response = connection.getresponse()
            data = response.read(MAX_RESPONSE + 1)
            require(len(data) <= MAX_RESPONSE, f"{path}: oversized response")
            require(response.status == status, f"{method} {path} expected {status}, got {response.status}: {data[:160]!r}")
            return data, response.getheader("Content-Type")
        finally:
            connection.close()

    def event(self, body):
        data, _ = self.request("POST", "/event", 204, body, Origin=self.origin)
        require(not data, "Accepted input returned a body")

    def click(self, x, y):
        self.event(f"down {x} {y}")
        self.event("up")

    def frame(self, name, *, locked=False):
        png, media = self.request("GET", "/frame.png", 200)
        require(media == "image/png", f"{name}: invalid frame media type")
        rgb = decode(png)
        if self.evidence is not None:
            (self.evidence / f"{name}.png").write_bytes(png)
        self.hashes[name] = normalized_hash(rgb, locked=locked)
        return rgb


def decode(png, width=WIDTH, height=HEIGHT):
    require(png.startswith(b"\x89PNG\r\n\x1a\n"), "Invalid frame PNG signature")
    offset = 8
    chunks = []
    for tag in (b"IHDR", b"IDAT", b"IEND"):
        require(offset + 12 <= len(png), "Truncated PNG chunk")
        length, actual = struct.unpack_from(">I4s", png, offset)
        end = offset + 8 + length
        require(actual == tag and end + 4 <= len(png), "Unexpected PNG chunk")
        require(zlib.crc32(png[offset + 4:end]) == struct.unpack_from(">I", png, end)[0], "PNG CRC mismatch")
        chunks.append(png[offset + 8:end])
        offset = end + 4
    expected = struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0)
    require(chunks[0] == expected and not chunks[2] and offset == len(png), "Unexpected PNG profile")
    decoder = zlib.decompressobj()
    pitch = width * 3 + 1
    rows = decoder.decompress(chunks[1], pitch * height + 1)
    require(len(rows) == pitch * height and decoder.eof and not decoder.unused_data and not decoder.unconsumed_tail,
            "Unexpected PNG decoded size")
    require(not any(rows[::pitch]), "Unexpected PNG row filter")
    return rows


def normalized_hash(rows, *, locked=False):
    # Preserve the original frames as evidence. Mask the UTC label in the
    # top bar and, on lock frames only, the UTC clock inside the lock panel.
    clock_rects = [(945, 8, 90, 21)]
    if locked:
        clock_rects.append((416 + 139, 119 + 151, 230, 69))
    stable = bytearray(rows)
    for left, top, width, height in clock_rects:
        blank = bytes(width * 3)
        for y in range(top, top + height):
            start = y * PITCH + 1 + left * 3
            stable[start:start + len(blank)] = blank
    return hashlib.sha256(stable).digest()


def pixel(rows, x, y):
    start = y * PITCH + 1 + x * 3
    return sum(rows[start:start + 3])


def replay(binary, evidence):
    if evidence is not None:
        evidence.mkdir(parents=True, exist_ok=True)
    with launch(binary) as port:
        session = Session(port, evidence)
        page, media = session.request("GET", "/", 200)
        require(media.startswith("text/html") and b"viewer.js" in page, "Desktop viewer HTML is missing")
        initial = session.frame("01-initial")
        session.request("POST", "/event", 403, "launcher", Origin="http://localhost")
        session.request("GET", "/", 403, Host="localhost")
        session.request("POST", "/event", 400, "down 1280 720", Origin=session.origin)
        session.frame("02-after-rejections")
        require(session.hashes["01-initial"] == session.hashes["02-after-rejections"], "Rejected input changed the frame")

        session.event("down 300 98")
        session.event("move 550 250")
        session.event("up")
        moved = session.frame("03-dragged-terminal")
        require(session.hashes["01-initial"] != session.hashes["03-dragged-terminal"],
                "Terminal drag did not change the frame")
        require(pixel(moved, 183, 140) > pixel(initial, 183, 140) + 100,
                "Terminal border remained at its original position")
        require(pixel(initial, 433, 300) > pixel(moved, 433, 300) + 100,
                "Terminal did not reach its expected destination")

        for event, name in (("launcher", "04-launcher"), ("text Files", "05-filtered"),
                            ("enter", "06-files")):
            session.event(event)
            sleep(0.15)
            session.frame(name)
        require(len({session.hashes[name] for name in ("03-dragged-terminal", "04-launcher", "05-filtered", "06-files")}) == 4,
                "Launcher sequence did not produce distinct frames")
        session.click(1200, 20)
        sleep(0.15)
        session.frame("07-controls")
        require(session.hashes["06-files"] != session.hashes["07-controls"], "Control Center did not open")
        session.click(900, 170)
        dark = session.frame("08-dark")
        session.click(900, 130)
        light = session.frame("09-light")
        require(session.hashes["08-dark"] != session.hashes["09-light"], "Theme buttons did not change the frame")
        light_level, dark_level = pixel(light, 5, 100), pixel(dark, 5, 100)
        require(light_level > dark_level + 150, f"Unexpected light/dark levels: {light_level}/{dark_level}")
        require(light_level == pixel(initial, 5, 100), "Light theme did not restore the desktop")
        session.event("escape")
        before_lock = session.frame("10-before-lock")
        session.click(1200, 20)
        session.click(940, 380)
        sleep(0.15)
        session.frame("11-locked", locked=True)
        require(normalized_hash(before_lock, locked=True) != session.hashes["11-locked"],
                "Lock did not replace the visible session")
        session.event("text blocked input")
        session.frame("12-locked-after-input", locked=True)
        require(session.hashes["11-locked"] == session.hashes["12-locked-after-input"],
                "Application input changed the locked frame")
        session.click(600, 510)
        resumed = session.frame("13-resumed")
        require(session.hashes["10-before-lock"] == session.hashes["13-resumed"],
                "Resume did not restore the same session")
        verify_arrangement(session, resumed)
        return session.hashes


def app_body(rows):
    # Avoid the top bar, launcher title, workspace tabs and desktop Dock.
    first, size = 1 + 450 * 3, 430 * 3
    return b"".join(rows[y * PITCH + first:y * PITCH + first + size] for y in range(160, 450))


def verify_arrangement(session, resumed):
    # Restore the Files window after snapping against both desktop edges.
    baseline = session.hashes["13-resumed"]
    session.event("snap-left")
    left = session.frame("14-snap-left")
    session.event("snap-right")
    right = session.frame("15-snap-right")
    require(len({baseline, session.hashes["14-snap-left"], session.hashes["15-snap-right"]}) == 3,
            "Snap left and right must render different placements")
    require(pixel(left, 48, 536) > pixel(right, 48, 536) + 30 and
            pixel(right, 1232, 536) > pixel(left, 1232, 536) + 30,
            "Snapped windows did not occupy the expected sides")
    session.event("restore-window")
    session.frame("16-restore-window")
    require(session.hashes["16-restore-window"] == baseline, "Restore did not recover the floating window")

    session.click(490, 18)
    blank = session.frame("17-second-workspace")
    previous = session.hashes["17-second-workspace"]
    previous_body = app_body(blank)
    require(previous != baseline, "Workspace selection did not hide the first workspace")
    for title, name in (("Calculator", "18-calculator"), ("Text Editor", "19-text-editor"),
                        ("Task Monitor", "20-task-monitor")):
        session.event("launcher")
        session.event(f"text {title}")
        session.event("enter")
        opened = session.frame(name)
        opened_body = app_body(opened)
        require(session.hashes[name] != previous and opened_body != previous_body,
                f"Launcher did not show a new {title} app frame")
        previous = session.hashes[name]
        previous_body = opened_body
    session.click(375, 18)
    first_workspace = session.frame("21-first-workspace")
    # The shared Dock legitimately shows new running apps from workspace 2.
    dock_top = PITCH * 660
    require(normalized_hash(first_workspace[:dock_top]) == normalized_hash(resumed[:dock_top]),
            "First workspace did not regain its exact foreground and placement")
    session.click(490, 18)
    session.frame("22-second-workspace-restored")
    require(session.hashes["22-second-workspace-restored"] == previous,
            "Second workspace did not regain its Task Monitor focus")


def verify_1080p(binary, evidence):
    with launch(binary, "0", "1080p", "uk") as port:
        data, media = Session(port, None).request("GET", "/frame.png", 200)
        require(media == "image/png", "1080p session did not serve PNG")
        decode(data, 1920, 1080)
        if evidence is not None:
            (evidence / "1080p-uk.png").write_bytes(data)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("xtask", type=Path)
    parser.add_argument("--evidence", type=Path, help="retain 22 captures per replay and one 1080p capture")
    args = parser.parse_args()
    binary = args.xtask.resolve(strict=True)
    first = replay(binary, args.evidence / "first" if args.evidence else None)
    second = replay(binary, args.evidence / "replay" if args.evidence else None)
    require(first == second, "Desktop session frames differ on replay")
    verify_1080p(binary, args.evidence)
    print("Desktop live verified (22 captures per replay plus 1080p Ukrainian, identical replay outside the UTC clock regions, 3 input rejections, drag, lock, Snap, workspaces and apps verified).")


if __name__ == "__main__":
    main()
