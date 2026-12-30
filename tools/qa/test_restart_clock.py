"""Correlate a complete single-operation restart with QEMU host log samples."""

import io
import unittest

import restart_clock
import stream_trace
from test_stream_trace import CLOCK, COMPLETE, SUBMIT, request, uart


WRITES = "".join(request(lba) for lba in range(66, 70))
NORMAL = WRITES + request() + request(65) + request()


def stamp(text, reverse=None):
    rows = []
    for n, line in enumerate(text.splitlines(keepends=True)):
        micros = 999_900 + n * 10 if n != reverse else 0
        seconds, fraction = divmod(micros, 1_000_000)
        rows.append(f"103@{1700000000 + seconds}.{fraction:06}:{line}")
    return "".join(rows).encode()


def read(raw, serial=""):
    guest = stream_trace.guest(serial, "", "commit", "native-restart", 2)
    return stream_trace.trace_requests(io.BytesIO(raw), "commit", guest, "native-restart", 2)


class RestartClock(unittest.TestCase):
    def test_both_boundaries_are_distinct(self):
        data = stamp(NORMAL)
        report = restart_clock.observe(io.BytesIO(data), read(data))
        self.assertEqual(set(report["barriers"]), {"root", "checkpoint"})
        for row in report["barriers"].values():
            self.assertEqual(row, {
                "state": "observed", "notify_to_submit_us": 10, "submit_to_callback_us": 10,
                "callback_to_device_us": 10, "device_to_ring_trace_us": 20,
            })

    def test_matching_guest_report_has_its_own_host_uart_sample(self):
        clock = CLOCK.replace("144", "4")
        serial = clock + ("BNIX_STORAGE_NATIVE_FLUSH_FAILURE phase=root completed_writes=4 "
                          "completed_flushes=0 completed_commits=0 error=Timeout\n")
        data = stamp(WRITES + request().replace(COMPLETE, uart(clock) + COMPLETE))
        trace = read(data, serial)
        report = restart_clock.observe(io.BytesIO(data), trace)
        self.assertEqual(report["barriers"]["root"]["callback_minus_first_timeout_uart_us"],
                         10 * len(clock))
        self.assertNotIn("checkpoint", report["barriers"])

    def test_never_infer_elapsed_time_from_line_numbers(self):
        data = NORMAL.encode()
        self.assertEqual(restart_clock.observe(io.BytesIO(data), read(data))["state"],
                         "no-host-clock")
        data = stamp(NORMAL, len(WRITES.splitlines()) + 2)
        self.assertEqual(restart_clock.observe(io.BytesIO(data), read(data))["state"],
                         "clock-order-reversed")

    def test_foreign_pool_activity_is_not_a_latency_measurement(self):
        data = stamp(WRITES + request().replace(COMPLETE, COMPLETE + SUBMIT + COMPLETE))
        report = restart_clock.observe(io.BytesIO(data), read(data))
        self.assertNotIn("submit_to_callback_us", str(report))

    def test_require_same_bytes_and_complete_lines(self):
        data = stamp(NORMAL)
        with self.assertRaisesRegex(ValueError, "trace changed"):
            restart_clock.observe(io.BytesIO(data + b"\n"), read(data))
        self.assertEqual(restart_clock.observe(io.BytesIO(data[:-1]), read(data[:-1]))["state"],
                         "inconclusive-trace")
