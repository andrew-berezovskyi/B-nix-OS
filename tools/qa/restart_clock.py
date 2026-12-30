"""Wall-clock observations from QEMU's text log, never a guest verdict.

Only the restart writer has a single known operation with two boundaries.
Measure log events, not the syscall duration, storage durability or guest TSC.
"""

import hashlib
import re


STAMP = re.compile(rb"[1-9][0-9]*@([0-9]{1,16})[.]([0-9]{6}):([a-z0-9_]+) ")


def observe(file, trace):
    """Re-read selected lines from the same open trace with bounded state."""
    if trace["shape"] not in ("native-publication-prefix", "two-status-only-publications"):
        return {"state": "inconclusive-trace"}
    if not trace.get("timestamped"):
        return {"state": "no-host-clock"}

    selected = {}
    windows = []
    for request in trace["untyped_status_only"]:
        pair = request.get("pool_window", {})
        if pair.get("state") != "single-pair":
            windows.append(None)
            continue
        events = request["events"]
        lines = {
            "virtio_queue_notify": request["notification"],
            "thread_pool_submit": pair["submit_line"],
            "thread_pool_complete": pair["complete_line"],
            "virtio_blk_req_complete": events["virtio_blk_req_complete"],
            "virtqueue_fill": events["virtqueue_fill"],
            "virtqueue_flush": request["line"],
        }
        if list(lines.values()) != sorted(set(lines.values())):
            return {"state": "inconclusive-order"}
        if request == trace.get("native_candidate"):
            first = trace["uart_deadline"].get("first_byte_line")
            if first:
                lines["serial_write"] = first
        for event, number in lines.items():
            selected[number] = event
        windows.append(lines)

    file.seek(0)
    digest = hashlib.sha256()
    times = {}
    for n, data in enumerate(file, 1):
        digest.update(data)
        if n in selected:
            match = STAMP.match(data)
            if match and match[3].decode("ascii") == selected[n]:
                times[n] = int(match[1]) * 1_000_000 + int(match[2])
    if digest.hexdigest() != trace["sha256"]:
        raise ValueError("trace changed during clock analysis")
    if len(times) != len(selected):
        return {"state": "incomplete-clock"}
    if list(times.values()) != sorted(times.values()):
        return {"state": "clock-order-reversed"}

    results = {}
    for phase, lines in zip(("root", "checkpoint"), windows):
        if lines is None:
            results[phase] = {"state": "unattributed-pool"}
            continue
        stamp = {name: times[number] for name, number in lines.items()}
        submit = stamp["thread_pool_submit"]
        complete = stamp["thread_pool_complete"]
        report = {
            "state": "observed",
            "notify_to_submit_us": submit - stamp["virtio_queue_notify"],
            "submit_to_callback_us": complete - submit,
            "callback_to_device_us": stamp["virtio_blk_req_complete"] - complete,
            "device_to_ring_trace_us": stamp["virtqueue_flush"] - stamp["virtio_blk_req_complete"],
        }
        if "serial_write" in stamp:
            report["callback_minus_first_timeout_uart_us"] = complete - stamp["serial_write"]
        results[phase] = report
    return {"state": "host-wall-clock", "barriers": results}
