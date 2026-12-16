#!/usr/bin/env python3
"""Attach the dedicated QEMU PCI probe after its guest reports readiness."""

import argparse
import json
import os
import re
import socket
import stat
import sys
import time
from pathlib import Path

READY = re.compile(
    rb"BNIX_PCI_HOTPLUG_READY bridge=00:06\.0 bus=([0-9a-f]{2}) target=\1:00\.0"
)
MAX_SERIAL_BYTES = 256 * 1024
MAX_QMP_LINE = 64 * 1024
MAX_QMP_MESSAGES = 64
DEVICE_ADD_REPLY_LOST = 3
DEVICE = {
    "driver": "virtio-blk-pci",
    "bus": "p416rp",
    "addr": "0x0",
    "drive": "pci-probe",
    "disable-legacy": "on",
    "id": "p416virtio",
}


def remaining(deadline):
    delay = deadline - time.monotonic()
    if delay <= 0:
        raise TimeoutError("deadline expired")
    return delay


def pause(deadline):
    time.sleep(min(0.05, remaining(deadline)))


def wait_ready(path, deadline):
    while True:
        remaining(deadline)
        try:
            fd = os.open(path, os.O_RDONLY | os.O_NONBLOCK)
            break
        except FileNotFoundError:
            pause(deadline)
    with os.fdopen(fd, "rb", buffering=0) as serial:
        if not stat.S_ISREG(os.fstat(serial.fileno()).st_mode):
            raise ValueError("guest serial path must be a regular file")
        pending = b""
        total = 0
        while True:
            remaining(deadline)
            chunk = serial.read(min(4096, MAX_SERIAL_BYTES + 1 - total))
            if not chunk:
                pause(deadline)
                continue
            total += len(chunk)
            if total > MAX_SERIAL_BYTES:
                raise ValueError("guest serial readiness scan exceeds 256 KiB")
            lines = (pending + chunk).split(b"\n")
            pending = lines.pop()
            for line in lines:
                if READY.fullmatch(line.removesuffix(b"\r")):
                    return


class QmpDisconnected(ValueError):
    """The monitor disconnected before sending any bytes of the next reply."""


class DeviceAddReplyLost(ValueError):
    """The request was sent but the monitor disconnected before its reply."""


class Qmp:
    def __init__(self, channel, deadline):
        self.channel = channel
        self.deadline = deadline
        self.pending = b""

    def read(self):
        while True:
            line, delimiter, remainder = self.pending.partition(b"\n")
            if delimiter:
                self.pending = remainder
                value = json.loads(line)
                if not isinstance(value, dict):
                    raise ValueError("expected a QMP object")
                return value
            if len(self.pending) >= MAX_QMP_LINE:
                raise ValueError("QMP message exceeds 64 KiB")
            self.channel.settimeout(remaining(self.deadline))
            try:
                chunk = self.channel.recv(min(4096, MAX_QMP_LINE - len(self.pending)))
            except ConnectionResetError as error:
                if self.pending:
                    raise ValueError("QMP reset during an incomplete message") from error
                raise QmpDisconnected(f"QMP reset before replying: {error}") from error
            if not chunk:
                if self.pending:
                    raise ValueError("QMP closed during an incomplete message")
                raise QmpDisconnected("QMP closed before replying")
            self.pending += chunk

    def command(self, name, args=None):
        request = {"execute": name, "id": name}
        if args is not None:
            request["arguments"] = args
        self.channel.settimeout(remaining(self.deadline))
        self.channel.sendall(json.dumps(request).encode("utf-8") + b"\n")
        for _ in range(MAX_QMP_MESSAGES):
            remaining(self.deadline)
            try:
                reply = self.read()
            except QmpDisconnected as error:
                if name == "device_add":
                    raise DeviceAddReplyLost(str(error)) from error
                raise
            if (
                isinstance(reply.get("event"), str)
                and not {"id", "error", "return", "QMP"} & reply.keys()
            ):
                continue
            if reply.get("id") != name or "error" in reply or reply.get("return") != {}:
                raise ValueError(f"unexpected QMP reply to {name}: {reply!r}")
            return
        raise ValueError(f"too many QMP events before reply to {name}")


def attach(socket_path, serial_path, timeout, queue_size):
    deadline = time.monotonic() + timeout
    wait_ready(serial_path, deadline)
    with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as channel:
        while True:
            channel.settimeout(remaining(deadline))
            try:
                channel.connect(str(socket_path))
                break
            except (FileNotFoundError, ConnectionRefusedError):
                pause(deadline)
        qmp = Qmp(channel, deadline)
        if not isinstance(qmp.read().get("QMP"), dict):
            raise ValueError("missing QMP greeting")
        qmp.command("qmp_capabilities")
        device = {**DEVICE}
        if queue_size is not None:
            device["queue-size"] = queue_size
        qmp.command("device_add", device)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--socket", required=True, type=Path)
    parser.add_argument("--serial", required=True, type=Path)
    parser.add_argument("--attach", required=True, choices=("true", "false"))
    parser.add_argument("--timeout", type=float, default=20)
    parser.add_argument("--queue-size", type=int, choices=(8,))
    args = parser.parse_args()
    if not 0 < args.timeout <= 60:
        parser.error("--timeout must be greater than zero and at most 60 seconds")
    if args.attach == "false":
        return 0
    try:
        attach(args.socket, args.serial, args.timeout, args.queue_size)
    except DeviceAddReplyLost as error:
        print(f"pci-hotplug: device_add sent, reply lost: {error}", file=sys.stderr)
        return DEVICE_ADD_REPLY_LOST
    except (OSError, ValueError, RecursionError) as error:
        print(f"pci-hotplug: {error}", file=sys.stderr)
        return 1
    print("PCI test device attached through QMP")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
