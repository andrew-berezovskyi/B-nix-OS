"""Offline marker, truncation and media checks for the streaming profile."""

import contextlib
import hashlib
import io
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

import stream_trace as evidence

CLOCK = (
    "BNIX_VIRTIO_FLUSH_TIMING begin_tsc=20 end_tsc=Some(65) polls=100 "
    "used_start=144 used_last=Some(144) status=None result=Timeout "
    "deadline_tsc=Some(64) timeout=Some(Deadline) deadline_resampled=1\n"
)
ERROR = (
    "Streaming write: AfterStage { error: Publish(Device { phase: RootFlush, "
    "error: Timeout }), completed_data_blocks: 65536 }\n"
)
NOTIFY = "virtio_queue_notify vdev V n 0 vq Q\n"
SUBMIT = "thread_pool_submit pool P req A opaque B\n"
COMPLETE = "thread_pool_complete pool P req A opaque C ret 0\n"


def request(lba=None, op="write"):
    handle = "" if lba is None else f"virtio_blk_handle_{op} vdev V req R sector {lba} nsectors 1\n"
    length = 513 if op == "read" else 1
    return (NOTIFY + handle + SUBMIT + COMPLETE + "virtio_blk_req_complete vdev V req R status 0\n"
            + f"virtqueue_fill vq Q elem R len {length} idx 0\nvirtqueue_flush vq Q count 1\n")


def parse(trace, phase="commit"):
    return evidence.trace_requests(io.BytesIO(trace.encode()), phase)


def uart(message):
    return "".join(f"serial_write write addr 0x00 val 0x{b:02x}\n" for b in message.encode())


def order(trace, serial=CLOCK + ERROR):
    with patch.object(evidence, "ROOT_WRITES", 1):
        observation = evidence.guest(serial, "", "commit")
        requests = evidence.trace_requests(io.BytesIO(trace.encode()), "commit", observation)
        return requests["uart_deadline"]


class UnlinkDirectory(unittest.TestCase):
    def setUp(self):
        work = tempfile.TemporaryDirectory()
        self.addCleanup(work.cleanup)
        self.directory = Path(work.name)
        self.prefix = self.directory / "virtio-unlink-commit"

    def report(self):
        output = io.StringIO()
        with contextlib.redirect_stdout(output):
            self.assertEqual(evidence.main(["--unlink-dir", str(self.directory)]), 0)
        report = json.loads(output.getvalue())
        self.assertTrue(report["diagnostic_only"])
        self.assertEqual(report["fixture"], "unlink")
        return report

    def disk(self, name):
        folder = self.directory / name
        folder.mkdir()
        raw = bytearray(evidence.UNLINK_SIZE)
        for slot in (64, 65):
            start = slot * 512
            raw[start:start + 8] = b"BNIXROOT"
            raw[start + 40:start + 56] = bytes.fromhex("030038b4696e00408000000000000001")
        path = folder / "write-probe.raw"
        path.write_bytes(raw)
        return path

    def test_deadline_without_trace_or_disk_keeps_original_verdict(self):
        serial = CLOCK + "Namespace edit: Publish(Device { phase: RootFlush, error: Timeout })\n"
        self.prefix.with_suffix(".serial.log").write_text(serial)
        status = "FAIL virtio-unlink-commit exit status: 35 2.84s"
        self.prefix.with_suffix(".result.txt").write_text(status)
        report = self.report()
        commit = report["phases"]["commit"]
        self.assertEqual(commit["guest"]["classification"], "guest-barrier-deadline")
        self.assertEqual(commit["guest"]["runner"], status)
        self.assertIsNone(commit["trace"])
        self.assertEqual(commit["unavailable"], {"qemu.trace.log": "missing"})
        self.assertEqual(report["media_status"], "missing")
        self.assertIsNone(report["media"])
        self.assertEqual(report["phases"]["reopen"]["guest"]["classification"], "unclassified")

    def test_single_image_belongs_only_to_last_attempt(self):
        raw = self.disk("disk-1")
        hashed = hashlib.sha256(raw.read_bytes()).hexdigest()
        self.prefix.with_suffix(".serial.log").write_text("BNIX_VIRTIO_NAMESPACE_EDIT phase=unlink ")
        trace = "".join(request(i) for i in (78, 79, 80)) + request() + request(64) + request()
        self.prefix.with_suffix(".qemu.trace.log").write_text(trace)
        report = self.report()
        self.assertEqual(report["media"]["sha256"], hashed)
        self.assertEqual(report["media_phase"], "commit")
        self.assertEqual(report["phases"]["commit"]["trace"]["shape"], "two-status-only-publications")
        peer = self.directory / "virtio-unlink-reopen"
        peer.with_suffix(".qemu.log").touch()
        self.assertEqual(self.report()["media_phase"], "reopen")
        peer.with_suffix(".serial.log").write_text("BNIX_VIRTIO_NAMESPACE_EDIT phase=unlink-reopen ")
        peer.with_suffix(".qemu.trace.log").write_text(request(64, "read"))
        report = self.report()
        self.assertEqual(report["phases"]["reopen"]["trace"]["shape"], "read-only-observed")
        self.assertEqual(report["phases"]["reopen"]["guest"]["classification"], "guest-marker-observed")
        self.assertEqual(report["media"]["sha256"], hashed)
        self.assertEqual(report["media_phase"], "reopen")

    def test_directory_mode_disallows_manual_phase_or_image(self):
        for option, value in [("--phase", "commit"), ("--raw", "disk.raw"), ("--fixture", "streaming")]:
            with self.subTest(option=option), contextlib.redirect_stderr(io.StringIO()):
                with self.assertRaises(SystemExit) as failed:
                    evidence.main(["--unlink-dir", str(self.directory), option, value])
                self.assertEqual(failed.exception.code, 2)

    def test_unknown_and_ambiguous_images_never_choose_one(self):
        raw = self.disk("disk-9")
        self.assertIsNone(self.report()["media_phase"])
        self.prefix.with_suffix(".result.txt").write_text("timeout after 12s")
        self.disk("disk-1")
        report = self.report()
        self.assertEqual(report["disk_directories"], ["disk-1", "disk-9"])
        self.assertEqual(report["media_status"], "ambiguous")
        self.assertIsNone(report["media"])
        self.assertIsNone(report["media_phase"])
        self.assertEqual(report["phases"]["commit"]["guest"]["classification"], "host-cutoff")
        raw.unlink()
        self.assertEqual(self.report()["media_status"], "ambiguous")

    def test_unavailable_optional_inputs_do_not_discard_other_observations(self):
        self.prefix.with_suffix(".serial.log").write_text("unrecognized\n")
        self.prefix.with_suffix(".qemu.trace.log").mkdir()
        raw = self.disk("disk-1")
        raw.write_bytes(b"partial")
        report = self.report()
        self.assertEqual(report["media_status"], "unavailable")
        self.assertIsNone(report["media"])
        self.assertIn("unexpected unlink fixture size", report["media_error"])
        self.assertIn("qemu.trace.log", report["phases"]["commit"]["unavailable"])
        self.assertEqual(report["phases"]["commit"]["guest"]["classification"], "unclassified")


class StreamTrace(unittest.TestCase):
    def test_unlink_requires_its_own_phase_and_write_order(self):
        error = "Namespace edit: Publish(Device { phase: RootFlush, error: Timeout })\n"
        serial = CLOCK + error
        guest = evidence.guest(serial, "", "commit", "unlink")
        self.assertEqual(guest["classification"], "guest-barrier-deadline")
        self.assertEqual(evidence.guest(serial, "", "commit")["classification"], "unclassified")
        self.assertEqual(evidence.guest(serial, "", "reopen", "unlink")["classification"],
                         "inconsistent-guest-evidence")
        trace = "".join(request(i) for i in (78, 79, 80)) + NOTIFY + SUBMIT + uart(CLOCK)
        trace += COMPLETE + request().split(COMPLETE)[1] + request(64) + request()

        def inspect(text):
            return evidence.trace_requests(io.BytesIO(text.encode()), "commit", guest, "unlink")

        result = inspect(trace)
        self.assertEqual(result["shape"], "two-status-only-publications")
        self.assertEqual(result["uart_deadline"]["ordering"], "event-logged-after-report-start")
        wrong = inspect(trace.replace("sector 79 ", "sector 80 "))
        self.assertEqual(wrong["shape"], "inconsistent")
        self.assertEqual(wrong["uart_deadline"]["ordering"], "indeterminate")

    def test_unlink_media_rejects_wrong_geometry_and_foreign_peer(self):
        raw = bytearray(evidence.UNLINK_SIZE)
        for slot in (64, 65):
            base = slot * 512
            raw[base:base + 8] = b"BNIXROOT"
            raw[base + 40:base + 56] = bytes.fromhex("030038b4696e00408000000000000001")
        report = evidence.media(io.BytesIO(raw), "unlink")
        self.assertEqual(report["sha256"], hashlib.sha256(raw).hexdigest())
        self.assertEqual(set(report["staged_sector_sha256"]), {78, 79, 80})
        with self.assertRaises(ValueError):
            evidence.media(io.BytesIO(raw[:-1]), "unlink")
        raw[65 * 512 + 42] = 0x39
        with self.assertRaises(ValueError):
            evidence.media(io.BytesIO(raw), "unlink")

    def test_qemu_log_order_is_relative_to_first_report_byte(self):
        prefix = request(evidence.DATA) + NOTIFY + SUBMIT
        # DLAB writes are divisor configuration. Pool completion interrupts the report.
        prefix += ("serial_write write addr 0x03 val 0x83\n" + uart("X")
                   + "serial_write write addr 0x03 val 0x03\n")
        tail = request().split(COMPLETE)[1]
        trace = prefix + uart("B") + COMPLETE + uart(CLOCK[1:].replace("\n", "\r\n")) + tail
        result = order(trace)
        self.assertEqual(result["ordering"], "event-logged-after-report-start")
        self.assertEqual(result["first_byte_line"], prefix.count("\n") + 1)
        self.assertEqual(result["later_events"]["thread_pool_complete"], prefix.count("\n") + 2)
        self.assertNotIn("thread_pool_submit", result["later_events"])
        self.assertIn("virtqueue_flush", result["later_events"])

    def test_earlier_missing_or_wrong_uart_text_gives_no_timing_verdict(self):
        log = request(evidence.DATA) + request()
        report = uart(CLOCK)
        for trace, serial in [
            (log + report, CLOCK + ERROR), (log, CLOCK + ERROR),
            (report + log, ERROR), (report + log, ERROR + CLOCK),
            (report + log, CLOCK.replace("65", "66") + ERROR),
            (report + log, CLOCK + ERROR.replace("Root", "Checkpoint")),
            (report * 2 + log, CLOCK + ERROR), (uart("X" + CLOCK) + log, CLOCK + ERROR),
            (uart(CLOCK.strip()) + log, CLOCK + ERROR),
            (report + log[:-2], CLOCK + ERROR), (report + log + COMPLETE, CLOCK + ERROR),
            (report + request(evidence.DATA), CLOCK + ERROR),
        ]:
            with self.subTest(trace=trace[-60:], serial=serial[:40]):
                self.assertEqual(order(trace, serial)["ordering"], "indeterminate")

    def test_checkpoint_requires_its_own_status_only_request(self):
        log = request(evidence.DATA) + request() + request(evidence.FIRST)
        serial = CLOCK + ERROR.replace("Root", "Checkpoint")
        result = order(log + NOTIFY + uart(CLOCK) + SUBMIT + COMPLETE, serial)
        self.assertEqual(result["barrier"], "CheckpointFlush")
        self.assertEqual(set(result["later_events"]), {"thread_pool_submit", "thread_pool_complete"})

    def test_host_cutoff_before_flush_is_distinct_from_guest_deadline(self):
        host = evidence.guest("BNIX_BOOT_OK\n", "timeout after 120s", "commit")
        self.assertEqual(host["classification"], "host-cutoff")
        self.assertEqual(host["guest_barriers"], [])
        guest = evidence.guest(CLOCK + ERROR, "FAIL", "commit")
        self.assertEqual(guest["classification"], "guest-barrier-deadline")
        self.assertEqual(guest["guest_barriers"], ["RootFlush"])
        self.assertFalse(guest["host_cutoff"])
        checkpoint = evidence.guest(CLOCK + ERROR.replace("Root", "Checkpoint"), "", "commit")
        self.assertEqual(checkpoint["guest_barriers"], ["CheckpointFlush"])

    def test_ambiguous_timing_and_wrong_block_count(self):
        for timing in ("", CLOCK * 2, CLOCK.replace("(65)", "(63)"),
                       CLOCK.replace("resampled=1", "resampled=0"),
                       CLOCK.replace("last=Some(144)", "last=Some(145)")):
            with self.subTest(timing=timing):
                verdict = evidence.guest(timing + ERROR, "", "commit")
                self.assertEqual(verdict["classification"], "guest-publication-error")
        for error, phase in [(ERROR, "reopen"), (ERROR * 2, "commit"),
                             (ERROR.replace("65536", "65"), "commit")]:
            verdict = evidence.guest(CLOCK + error, "", phase)
            self.assertEqual(verdict["classification"], "inconsistent-guest-evidence")

    def test_complete_line_but_missing_response(self):
        log = NOTIFY + request(1, "read") + request(evidence.DATA) + request(
            evidence.DATA + 1).split(COMPLETE)[0]
        summary = parse(log)
        self.assertEqual(summary["shape"], "open-request-at-cutoff")
        self.assertEqual(summary["empty_notifications"], 1)
        self.assertEqual(summary["pending_pool"], 1)
        self.assertEqual(summary["unfinished"]["lba"], evidence.DATA + 1)
        self.assertEqual((summary["writes"], summary["ring_published_writes"]), (2, 1))
        self.assertEqual(summary["untyped_status_only"], [])
        self.assertEqual(summary["sha256"], hashlib.sha256(log.encode()).hexdigest())

    def test_truncated_ring_and_untyped_request_do_not_prove_a_barrier(self):
        log = request(evidence.DATA)
        self.assertEqual(parse(log[:-1])["shape"], "truncated-line")
        self.assertEqual(parse(log.split("virtqueue_flush")[0])["ring_published_writes"], 0)
        with patch.object(evidence, "ROOT_WRITES", 1):
            self.assertEqual(parse(log)["untyped_status_only"], [])
            first = parse(log + request())
            self.assertEqual(first["shape"], "partial-publication")
            self.assertEqual(first["untyped_status_only"][0]["after_writes"], 1)
            second = parse(log + request() + request(evidence.FIRST) + request())
            self.assertEqual(second["shape"], "two-status-only-publications")
            self.assertEqual(parse(log + request(evidence.FIRST))["shape"],
                             "missing-root-publication")

    def test_misordered_status_device_error_wrong_queue_or_lba(self):
        log = request(evidence.DATA)
        for broken in (request(), request(evidence.DATA + 1), log.replace("status 0", "status 1"),
                       log.replace("ret 0", "ret -5"), log.replace("elem R", "elem X"),
                       log.replace("len 1", "len 513"), log.replace("vq Q count", "vq X count"),
                       log.replace("req R status", "req F status"), log + log):
            with self.subTest(broken=broken):
                self.assertEqual(parse(broken)["shape"], "inconsistent")

    def test_extra_uart_and_truncated_pool_results(self):
        log = request(evidence.DATA)
        annotated = log.replace(SUBMIT, SUBMIT + "serial_write port 0x3f8 value 0x20\n")
        self.assertEqual(parse(log)["events"], parse(annotated)["events"])
        self.assertEqual(parse(log)["shape"], parse(annotated)["shape"])
        self.assertEqual(parse(log.replace(COMPLETE, ""))["shape"], "open-backend-at-cutoff")
        self.assertEqual(parse(log + COMPLETE)["shape"], "inconsistent")

    def test_reopen_has_no_writes(self):
        self.assertEqual(parse(request(1, "read"), "reopen")["shape"], "read-only-observed")
        self.assertEqual(parse(request(evidence.DATA), "reopen")["shape"], "inconsistent")
        self.assertEqual(parse("", "reopen")["shape"], "no-ring-evidence")

    def test_sample_all_bytes_beyond_gap(self):
        # A small regular-file stand-in with two checkpoint headers and three data blocks.
        with tempfile.TemporaryDirectory() as tmp, patch.multiple(
                evidence, DISK_SIZE=9 * 512, FIRST=0, DATA=3, SECTORS=3):
            path = Path(tmp) / "fixture.raw"
            raw = bytearray(9 * 512)
            for i in (0, 512):
                raw[i:i + 8] = b"BNIXROOT"
                raw[i + 40:i + 56] = bytes.fromhex("030039b4696e00408000000000000001")
            for i in (0, 2):
                for j in range(i * 512, i * 512 + 512):
                    raw[3 * 512 + j] = (23 * j + 11 * (j // 257) + 145) % 256
            path.write_bytes(raw)
            with evidence.regular(path, len(raw)) as file:
                report = evidence.media(file)
            self.assertEqual((report["pattern_prefix_blocks"], report["pattern_blocks"]), (1, 2))
            self.assertEqual(path.read_bytes(), raw)
            for broken in (raw[:512], bytes(len(raw))):
                with self.assertRaises(ValueError):
                    evidence.media(io.BytesIO(broken))

    def test_serial_only_diagnostic_has_no_success_verdict(self):
        with tempfile.TemporaryDirectory() as tmp:
            serial = Path(tmp) / "serial"
            serial.write_text("BNIX_BOOT_OK\nBNIX_VIRTIO_STREAMING phase=commit \n")
            output = io.StringIO()
            with contextlib.redirect_stdout(output):
                self.assertEqual(evidence.main(["--serial", str(serial)]), 0)
            parsed = json.loads(output.getvalue())
            self.assertTrue(parsed["diagnostic_only"])
            self.assertIsNone(parsed["media"])
            self.assertIsNone(parsed["trace"])
            self.assertNotIn("PASS", output.getvalue())
            with self.assertRaises(ValueError), evidence.regular(Path(tmp), 1024):
                self.fail("directory admitted")


if __name__ == "__main__":
    unittest.main()
