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


class NativeMulti(unittest.TestCase):
    def test_deadline_counters_must_fit_the_guest_wire_types(self):
        valid = CLOCK.replace("144", "65535").replace("polls=100", "polls=16777216")
        self.assertEqual(evidence.guest(valid + ERROR, "", "commit")["classification"],
                         "guest-barrier-deadline")
        for malformed in (CLOCK.replace("144", "65536"),
                          CLOCK.replace("polls=100", "polls=16777217"),
                          CLOCK.replace("polls=100", "polls=4294967296"),
                          CLOCK.replace("Some(65)", f"Some({1 << 64})"),
                          CLOCK.replace("polls=100", "polls=" + "9" * 5000)):
            with self.subTest(length=len(malformed)):
                report = evidence.guest(malformed + ERROR, "exit 35", "commit")
                self.assertEqual(report["classification"], "guest-publication-error")
                self.assertEqual(report["runner"], "exit 35")
                self.assertEqual(report["flush_timing"], [malformed.strip()])

    # The sector sequence is fixed independently of the code under test.
    WRITES = (80, 78, 79, 81, 64, 66, 67, 68, 69, 65, 72, 70, 71, 73, 64,
              79, 80, 81, 82, 83, 65, 68, 69, 64, 86, 84, 85, 87, 65,
              88, 89, 90, 64, 66, 67, 68, 65)
    CUTS = (4, 5, 9, 10, 14, 15, 20, 21, 23, 24, 28, 29, 32, 33, 36, 37)
    FAILURE = ("BNIX_STORAGE_NATIVE_FLUSH_FAILURE phase=checkpoint completed_writes=33 "
               "completed_flushes=13 completed_commits=6 error=Timeout\n")
    CLOCK = CLOCK.replace("144", "46")

    def test_post_timeout_sample_never_converts_a_failure_into_success(self):
        row = "BNIX_VIRTIO_POST_TIMEOUT before_tsc=Some(66) used=Some(46) after_tsc=Some(67)\n"
        for clock, sample, state in [
            (self.CLOCK, "", "absent"),
            (self.CLOCK, row, "unchanged"),
            (self.CLOCK, row.replace("(46)", "(47)"), "advanced-once"),
            (self.CLOCK.replace("46", "65535"), row.replace("(46)", "(0)"), "advanced-once"),
            (self.CLOCK, row.replace("(46)", "(48)"), "inconsistent"),
            (self.CLOCK, row.replace("(66)", "(64)"), "inconsistent"),
            (self.CLOCK, row.replace("(67)", "(65)"), "inconsistent"),
            (self.CLOCK, row.replace("(67)", f"({1 << 64})"), "inconsistent"),
            (self.CLOCK, row.replace("Some(66)", "None"), "inconsistent"),
            (self.CLOCK, row.replace("(67)", "()"), "inconsistent"),
            (self.CLOCK, row.replace("Some(46)", "None"), "inconsistent"),
            (self.CLOCK, row * 2, "inconsistent"),
            (self.CLOCK, "unrelated\n" + row, "inconsistent"),
        ]:
            item = evidence.guest(clock + sample + self.FAILURE, "", "commit", "native-multi")
            self.assertEqual(item["classification"], "guest-barrier-deadline")
            self.assertEqual(item["post_timeout"]["state"], state)
        self.assertEqual(evidence.guest(row, "", "commit")["post_timeout"]["state"], "inconsistent")
        self.assertEqual(evidence.post_timeout([row.strip()], self.CLOCK)["state"], "inconsistent")

    def prefix(self, count):
        return "".join(request(lba) + (request() if i in self.CUTS else "")
                       for i, lba in enumerate(self.WRITES[:count], 1))

    def analyze(self, text, serial=None):
        guest = evidence.guest(self.CLOCK + self.FAILURE if serial is None else serial,
                               "FAIL native-multi-max host stopped the guest 2.70s",
                               "commit", "native-multi")
        return evidence.trace_requests(io.BytesIO(text.encode()), "commit", guest, "native-multi")

    def test_full_shape_and_all_sixteen_distinct_failures(self):
        complete = self.analyze(self.prefix(37), "")
        self.assertEqual(complete["shape"], "sixteen-status-only-publications")
        self.assertEqual(complete["ring_published_writes"], 37)
        for i, writes in enumerate(self.CUTS):
            phase = "checkpoint" if i % 2 else "root"
            message = (f"BNIX_STORAGE_NATIVE_FLUSH_FAILURE phase={phase} completed_writes={writes} "
                       f"completed_flushes={i} completed_commits={i // 2} error=Timeout\n")
            clock = self.CLOCK.replace("46", str(writes + i))
            guest = evidence.guest(clock + message, "", "commit", "native-multi")
            with self.subTest(barrier=i + 1):
                self.assertEqual(guest["native_barrier"]["attempted_generation"], 13 + i // 2)
                self.assertEqual(guest["native_barrier"]["ordinal"], i + 1)
                result = self.analyze(self.prefix(writes), clock + message)
                self.assertEqual(result["native_candidate"]["after_writes"], writes)
                self.assertEqual(result["uart_deadline"]["ordering"], "indeterminate")

    def test_unlink_checkpoint_requires_matching_uart_order_and_used_cursor(self):
        prefix = self.prefix(33).removesuffix(request())
        candidate = request().split(COMPLETE)[1]
        log = prefix + NOTIFY + SUBMIT + uart(self.CLOCK) + COMPLETE + candidate
        result = self.analyze(log)
        self.assertEqual(result["native_candidate"]["used_before"], 46)
        self.assertEqual(result["uart_deadline"]["ordering"], "event-logged-after-report-start")
        self.assertIn("virtqueue_flush", result["uart_deadline"]["later_events"])
        for text in (prefix, log + uart(self.CLOCK), log + "x",
                     self.prefix(33) + uart(self.CLOCK), log.replace("sector 89 ", "sector 88 "),
                     log + request(66), log + request(74, "read"), log.replace("status 0", "status 1")):
            with self.subTest(length=len(text)):
                self.assertEqual(self.analyze(text)["uart_deadline"]["ordering"], "indeterminate")
        wrong = self.analyze(log, self.CLOCK.replace("46", "47") + self.FAILURE)
        self.assertIsNone(wrong["native_candidate"])
        self.assertIn("guest_cursor_mismatch", wrong["issues"])
        self.assertEqual(wrong["uart_deadline"]["ordering"], "indeterminate")

    def test_checkpoint_uart_matches_deadline_not_the_subsequent_cursor_sample(self):
        # Native-multi completed six operations before step seven's second barrier.
        # Only the timing is archived. The sample and the QEMU order are synthetic.
        timing = ("BNIX_VIRTIO_FLUSH_TIMING begin_tsc=6154326022 end_tsc=Some(6803798872) polls=629868 "
                  "used_start=481 used_last=Some(481) status=None result=Timeout "
                  "deadline_tsc=Some(6803539600) timeout=Some(Deadline) deadline_resampled=1\n")
        sample = ("BNIX_VIRTIO_POST_TIMEOUT before_tsc=Some(6803799000) used=Some(482) "
                  "after_tsc=Some(6803799010)\n")
        serial = timing + sample + self.FAILURE
        guest = evidence.guest(serial, "", "commit", "native-multi")
        self.assertEqual(guest["classification"], "guest-barrier-deadline")
        self.assertEqual(guest["native_barrier"]["ordinal"], 14)
        self.assertEqual(guest["post_timeout"]["state"], "advanced-once")

        # Local schedule positions alone do not predict the used index. Include
        # the earlier reads so the request really starts at used=481.
        prefix = request(64, "read") * (481 - 33 - 13) + self.prefix(33).removesuffix(request())
        head = prefix + NOTIFY + SUBMIT
        tail = request().split(SUBMIT)[1]
        for log, delayed in [
            (head + uart(timing) + tail + uart(sample), True),
            (head + tail + uart(timing + sample), False),
            (head + uart(sample) + tail, False),
        ]:
            result = self.analyze(log, serial)
            self.assertEqual(result["native_candidate"]["used_before"], 481)
            order = result["uart_deadline"]
            if delayed:
                self.assertEqual(order["ordering"], "event-logged-after-report-start")
                self.assertIn("thread_pool_complete", order["later_events"])
            else:
                self.assertEqual(order["ordering"], "indeterminate")
                self.assertEqual(order["later_events"], {})

    def test_missing_prior_barrier_and_wrong_phase_are_not_reassigned(self):
        self.assertEqual(self.analyze(self.prefix(37), self.CLOCK + self.FAILURE)["shape"],
                         "inconsistent")
        missing = self.prefix(33).replace(request(), "", 1)
        self.assertIn("missing_prior_barrier", self.analyze(missing)["issues"])
        for error in (self.FAILURE.replace("checkpoint", "root"),
                      self.FAILURE.replace("commits=6", "commits=7"),
                      self.FAILURE.replace("flushes=13", "flushes=12"),
                      self.FAILURE.replace("writes=33", "writes=34"),
                      self.FAILURE * 2, self.FAILURE + "BNIX_BOOT_OK\n"):
            result = evidence.guest(self.CLOCK + error, "", "commit", "native-multi")
            self.assertEqual(result["classification"], "inconsistent-guest-evidence")
            self.assertNotIn("native_barrier", result)
        reopen = evidence.guest(self.CLOCK + self.FAILURE, "", "reopen", "native-multi")
        self.assertEqual(reopen["classification"], "inconsistent-guest-evidence")

    def test_native_reopen_is_read_only_and_has_its_own_marker(self):
        marker = "BNIX_STORAGE_SERVICE outcome=native-reopened bdf=01:00.0"
        self.assertEqual(evidence.guest(marker, "", "reopen", "native-multi")["classification"],
                         "guest-marker-observed")
        self.assertEqual(evidence.guest(marker, "", "commit", "native-multi")["classification"],
                         "unclassified")
        for trace, verdict in [(request(64, "read"), "read-only-observed"),
                               (request(), "inconsistent"), (request(80), "inconsistent")]:
            result = evidence.trace_requests(io.BytesIO(trace.encode()), "reopen", None, "native-multi")
            self.assertEqual(result["shape"], verdict)

    def test_missing_trace_or_raw_is_unknown_without_overriding_the_runner(self):
        with tempfile.TemporaryDirectory() as tmp:
            serial = Path(tmp) / "serial.log"
            serial.write_text(self.CLOCK + self.FAILURE)
            output = io.StringIO()
            with contextlib.redirect_stdout(output):
                code = evidence.main(["--fixture", "native-multi", "--serial", str(serial)])
            self.assertEqual(code, 0)
            item = json.loads(output.getvalue())
            self.assertTrue(item["diagnostic_only"])
            self.assertIsNone(item["trace"])
            self.assertIsNone(item["media"])
            self.assertEqual(item["guest"]["native_barrier"]["operation"], "unlink-trash")
        fixture = "".join(request(i) for i in (78, 79, 80)) + request() + request(64)
        self.assertIsNotNone(self.analyze(fixture, "")["first_write_mismatch"])
        self.assertIsNotNone(evidence.trace_requests(io.BytesIO((fixture + request(64)).encode()),
                                                    "commit", None, "unlink")["first_write_mismatch"])

    def test_raw_fields_qualify_only_with_exact_digest(self):
        image = bytearray(evidence.UNLINK_SIZE)
        for slot in (64, 65):
            base = slot * 512
            image[base:base + 8] = b"BNIXROOT"
            image[base + 40:base + 56] = bytes.fromhex("03003ab4696e00408000000000000001")
        self.assertIsNone(evidence.media(io.BytesIO(image), "native-multi")["whole_fixture_generation"])
        with patch.object(evidence, "NATIVE_DIGESTS", (hashlib.sha256(image).hexdigest(),)):
            self.assertEqual(evidence.media(io.BytesIO(image), "native-multi")["whole_fixture_generation"], 12)
            image[-1] ^= 1
            self.assertIsNone(evidence.media(io.BytesIO(image), "native-multi")["whole_fixture_generation"])
        with self.assertRaises(ValueError):
            evidence.media(io.BytesIO(image), "unlink")
        with self.assertRaises(ValueError):
            evidence.media(io.BytesIO(image[:-1]), "native-multi")


class NativeRestart(unittest.TestCase):
    ERROR = ("BNIX_STORAGE_NATIVE_FLUSH_FAILURE phase=root completed_writes=3 "
             "completed_flushes=0 completed_commits=0 error=Timeout\n")
    TIMING = CLOCK.replace("144", "3")
    PREFIX = request(88) + request(89) + request(90) + request()

    # Run 52787653973, step 2 max. Include the reads so the first barrier
    # starts at the actual guest cursor. The pool reuses its request address.
    def second_trace(self, text):
        timing = CLOCK.replace("144", "137")
        obs = evidence.guest(timing + self.ERROR.replace("writes=3", "writes=4"),
                             "FAIL native-restart-2-commit-max", "commit", "native-restart", 2)
        self.assertEqual(obs["classification"], "guest-barrier-deadline")
        return evidence.trace_requests(io.BytesIO(text.encode()), "commit", obs, "native-restart", 2)

    SECOND_PREFIX = request(64, "read") * 133 + "".join(request(i) for i in range(66, 70))
    SECOND_UART = uart(CLOCK.replace("144", "137"))
    RING = request().split(COMPLETE)[1]

    def test_second_restart_clock_keeps_raw_digest_and_event_line_numbers(self):
        text = self.SECOND_PREFIX + NOTIFY + SUBMIT + self.SECOND_UART + COMPLETE + self.RING
        stamped = "".join(f"{442 + i % 2}@1798649187.{i:06d}:{line}"
                          for i, line in enumerate(text.splitlines(keepends=True)))
        plain, timed = self.second_trace(text), self.second_trace(stamped)
        self.assertFalse(plain["timestamped"])
        self.assertTrue(timed["timestamped"])
        self.assertEqual(timed["sha256"], hashlib.sha256(stamped.encode()).hexdigest())
        self.assertNotEqual(plain["sha256"], timed["sha256"])
        for name in ("native_candidate", "untyped_status_only", "uart_deadline", "events", "shape"):
            self.assertEqual(plain[name], timed[name])
        candidate = timed["native_candidate"]
        self.assertEqual(candidate["used_before"], 137)
        self.assertEqual(candidate, timed["untyped_status_only"][0])
        start = candidate["notification"]
        end = timed["uart_deadline"]["first_byte_line"] + self.SECOND_UART.count("\n")
        self.assertEqual(candidate["pool_window"], {"state": "single-pair", "pool": "P", "req": "A",
                                                     "submit_line": start + 1, "complete_line": end})
        self.assertEqual(timed["uart_deadline"]["later_events"], {
            "thread_pool_complete": end, "virtio_blk_req_complete": end + 1,
            "virtqueue_fill": end + 2, "virtqueue_flush": end + 3})

    def test_partial_or_malformed_clock_never_establishes_order(self):
        clock = "442@1798649187.775989:"
        text = self.SECOND_PREFIX + NOTIFY + SUBMIT + self.SECOND_UART + COMPLETE + self.RING
        stamped = "".join(clock + line for line in text.splitlines(keepends=True))
        for event, prefix in ((NOTIFY, ""), ("serial_write", ""), (COMPLETE, ""),
                              (SUBMIT, "442@1798649187.77598:"), (SUBMIT, "442@1798649187.7759899:"),
                              (NOTIFY, "x@1798649187.775989:"), ("serial_write", "442@1:"),
                              (COMPLETE, "442@1798649187.775989 "), (NOTIFY, clock + clock)):
            with self.subTest(event=event, prefix=prefix):
                trace = self.second_trace(stamped.replace(clock + event, prefix + event, 1))
                self.assertEqual(trace["shape"], "inconsistent")
                self.assertIsNone(trace["native_candidate"])
                self.assertEqual(trace["uart_deadline"]["ordering"], "indeterminate")

    def test_second_restart_does_not_select_a_convenient_pool_completion(self):
        task = SUBMIT.replace("req A", "req Z")
        done = COMPLETE.replace("req A", "req Z")
        pair = SUBMIT + COMPLETE
        for before, middle, tail, state in (
                ("", "", self.RING, "unobserved"),
                ("", SUBMIT, self.RING + COMPLETE, "missing-completion"),
                ("", pair + pair, self.RING, "ambiguous"),
                (NOTIFY + pair, pair, self.RING, "ambiguous"),
                ("", SUBMIT + task + COMPLETE + done, self.RING, "ambiguous"),
                (task, done + pair, self.RING, "ambiguous"),
                ("", pair, self.RING.replace("virtqueue_fill", task + done + "virtqueue_fill"), "ambiguous")):
            with self.subTest(before=before, middle=middle, tail=tail):
                text = self.SECOND_PREFIX + before + NOTIFY + self.SECOND_UART + middle + tail
                trace = self.second_trace(text)
                target = trace["native_candidate"]
                self.assertEqual(target["pool_window"], {"state": state})
                self.assertSetEqual(set(target["events"]),
                                    {"virtio_blk_req_complete", "virtqueue_fill", "virtqueue_flush"})
                self.assertEqual(trace["uart_deadline"]["later_events"], target["events"])

    def test_second_restart_needs_the_same_device_and_published_ring(self):
        head = self.SECOND_PREFIX + NOTIFY + SUBMIT + self.SECOND_UART
        for tail in (COMPLETE.replace("pool P", "pool X") + self.RING,
                     COMPLETE.replace("ret 0", "ret -5") + self.RING,
                     COMPLETE + self.RING.replace("vdev V", "vdev X"),
                     COMPLETE + self.RING.replace("elem R", "elem Z"),
                     COMPLETE + self.RING.replace("vq Q", "vq X")):
            self.assertIsNone(self.second_trace(head + tail)["native_candidate"])
        # The pair alone cannot stand in for request status, fill or publication.
        open_trace = self.second_trace(head + COMPLETE)
        self.assertIsNone(open_trace["native_candidate"])
        self.assertEqual(open_trace["unfinished"]["pool_window"]["state"], "open-request")
        self.assertEqual(open_trace["ring_published_writes"], 4)
        partial = self.second_trace(head + COMPLETE + self.RING.split("virtqueue_flush")[0])
        self.assertIsNone(partial["native_candidate"])
        self.assertEqual(partial["unfinished"]["pool_window"]["state"], "open-request")
        stale = self.second_trace(request(64, "read") + head + COMPLETE)
        self.assertEqual(stale["uart_deadline"]["ordering"], "indeterminate")

    def test_two_local_barriers_in_every_fresh_boot(self):
        start = 0
        for step, end in enumerate(NativeMulti.CUTS[1::2], 1):
            row = NativeMulti.WRITES[start:end]
            start = end
            prefix = "".join(request(lba) for lba in row[:-1]) + request()
            for ordinal, phase in enumerate(("root", "checkpoint"), 1):
                writes = len(row) - 2 + ordinal
                serial = (f"BNIX_STORAGE_NATIVE_FLUSH_FAILURE phase={phase} completed_writes={writes} "
                          f"completed_flushes={ordinal - 1} completed_commits=0 error=Timeout\n")
                boot = evidence.guest(serial, "", "commit", "native-restart", step)
                with self.subTest(step=step, phase=phase):
                    self.assertEqual(boot["native_barrier"]["attempted_generation"], 12 + step)
                    self.assertEqual(boot["native_barrier"]["ordinal"], ordinal)
                    trace = evidence.trace_requests(io.BytesIO(prefix.encode()), "commit", boot,
                                                    "native-restart", step)
                    self.assertEqual(trace["native_candidate"]["after_writes"], writes)
                    self.assertEqual(trace["native_candidate"]["used_before"], writes + ordinal - 1)
                    if ordinal == 2:
                        self.assertEqual(trace["shape"], "two-status-only-publications")
                prefix += request(row[-1]) + request()

    def test_seventh_requires_local_counters_and_sector_order(self):
        for error in (self.ERROR.replace("commits=0", "commits=6"),
                      self.ERROR.replace("flushes=0", "flushes=12"),
                      self.ERROR.replace("writes=3", "writes=32"), self.ERROR.replace("root", "checkpoint")):
            boot = evidence.guest(error, "", "commit", "native-restart", 7)
            self.assertEqual(boot["classification"], "inconsistent-guest-evidence")
            self.assertNotIn("native_barrier", boot)
        boot = evidence.guest(self.TIMING + self.ERROR, "", "commit", "native-restart", 7)
        self.assertEqual(boot["classification"], "guest-barrier-deadline")
        self.assertEqual(boot["native_barrier"]["operation"], "unlink-trash")
        for text in (self.PREFIX.replace("sector 88 ", "sector 89 "),
                     self.PREFIX + request(64), NativeMulti().prefix(32)):
            report = evidence.trace_requests(io.BytesIO(text.encode()), "commit", boot, "native-restart", 7)
            self.assertIsNone(report["native_candidate"])
            self.assertEqual(report["shape"], "inconsistent")

    def test_seventh_sample_cannot_supply_missing_qemu_completion(self):
        # Retained root deadline and local failure, with a hypothetical later
        # cursor observation. The guest's last terminal observation is still 126.
        timing = ("BNIX_VIRTIO_FLUSH_TIMING begin_tsc=7197613462 end_tsc=Some(7845750198) polls=599793 "
                  "used_start=126 used_last=Some(126) status=None result=Timeout "
                  "deadline_tsc=Some(7845468904) timeout=Some(Deadline) deadline_resampled=1\n")
        sample = ("BNIX_VIRTIO_POST_TIMEOUT before_tsc=Some(7845750200) used=Some(127) "
                  "after_tsc=Some(7845750230)\n")
        prefix = request(64, "read") * 123 + self.PREFIX.removesuffix(request()) + NOTIFY + SUBMIT
        with tempfile.TemporaryDirectory() as folder:
            serial = Path(folder) / "serial"
            trace = Path(folder) / "trace"
            serial.write_bytes((timing + sample + self.ERROR).replace("\n", "\r\n").encode())
            for tail, shape in [(None, None), ("", "no-ring-evidence"),
                                (prefix + uart(timing + sample), "open-request-at-cutoff"),
                                (prefix + uart(timing) + COMPLETE[:-1], "truncated-line")]:
                args = ["--fixture", "native-restart", "--step", "7", "--serial", str(serial)]
                if tail is not None:
                    trace.write_text(tail)
                    args += ["--trace", str(trace)]
                out = io.StringIO()
                with contextlib.redirect_stdout(out):
                    self.assertEqual(evidence.main(args), 0)
                report = json.loads(out.getvalue())
                guest = report["guest"]
                self.assertTrue(report["diagnostic_only"])
                self.assertEqual(guest["classification"], "guest-barrier-deadline")
                self.assertEqual(guest["native_barrier"]["ordinal"], 1)
                self.assertEqual(guest["native_barrier"]["used_start"], 126)
                self.assertEqual(guest["post_timeout"]["state"], "advanced-once")
                if shape is None:
                    self.assertIsNone(report["trace"])
                    continue
                observed = report["trace"]
                self.assertEqual(observed["shape"], shape)
                self.assertIsNone(observed["native_candidate"])
                self.assertEqual(observed["uart_deadline"]["ordering"], "indeterminate")
                self.assertEqual(observed["uart_deadline"]["later_events"], {})

    def test_step_phase_and_fixture_are_not_inferred_from_timeouts(self):
        for args in (["--fixture", "native-restart"], ["--step", "7"],
                     ["--fixture", "native-multi", "--step", "7"],
                     ["--fixture", "native-restart", "--step", "0"],
                     ["--fixture", "native-restart", "--step", "9"]):
            with contextlib.redirect_stderr(io.StringIO()), self.assertRaises(SystemExit):
                evidence.main(["--serial", "unused", *args])
        with tempfile.TemporaryDirectory() as folder:
            serial = Path(folder) / "serial"
            serial.write_text(self.TIMING + self.ERROR)
            out = io.StringIO()
            with contextlib.redirect_stdout(out):
                self.assertEqual(evidence.main(["--fixture", "native-restart", "--step", "7",
                                                "--serial", str(serial)]), 0)
            item = json.loads(out.getvalue())
            self.assertEqual(item["step"], 7)
            self.assertIsNone(item["media"])
            self.assertIsNone(item["trace"])
            self.assertTrue(item["diagnostic_only"])
        for job in ("native-restart-7-reopen-max", "native-restart-8-commit-qemu64", "native-multi-max"):
            with self.assertRaises(ValueError):
                evidence.guest(self.ERROR, "FAIL " + job, "commit", "native-restart", 7)
        commit = ("BNIX_STORAGE_NATIVE_SERVICE outcome=ready initial_generation=18 generation=19 "
                  "commits=1 writes=4 flushes=2")
        with self.assertRaises(ValueError):
            evidence.guest(commit.replace("commits=1", "commits=7"), "", "commit", "native-restart", 7)
        marker = "BNIX_STORAGE_SERVICE outcome=native-reopened bdf=01:00.0 generation=19 slot=0"
        with self.assertRaises(ValueError):
            evidence.guest(marker, "", "reopen", "native-restart", 6)
        boot = evidence.guest(marker, "", "reopen", "native-restart", 7)
        self.assertEqual(boot["classification"], "guest-marker-observed")
        for text in (request(88), request()):
            trace = evidence.trace_requests(io.BytesIO(text.encode()), "reopen", boot, "native-restart", 7)
            self.assertEqual(trace["shape"], "inconsistent")

    def test_staged_second_is_step_specific_and_keeps_the_guest_deadline(self):
        image = bytearray(evidence.UNLINK_SIZE)
        for slot, generation, root in ((64, 13, 17), (65, 12, 8)):
            base = slot * 512
            image[base:base + 8] = b"BNIXROOT"
            image[base + 24:base + 32] = generation.to_bytes(8, "little")
            image[base + 32:base + 40] = root.to_bytes(8, "little")
            image[base + 40:base + 56] = bytes.fromhex("03003ab4696e00408000000000000001")
        image[66 * 512:66 * 512 + 5] = b"HELLO"
        with patch.object(evidence, "STAGED_SECOND", hashlib.sha256(image).hexdigest()):
            for step in (1, 3, 4, 5, 6, 7, 8):
                with self.subTest(step=step), self.assertRaisesRegex(ValueError, "disagrees"):
                    evidence.media(io.BytesIO(image), "native-restart", step)
            with tempfile.TemporaryDirectory() as folder:
                serial = Path(folder) / "serial"
                raw = Path(folder) / "disk"
                serial.write_text(CLOCK.replace("144", "137") + self.ERROR.replace("writes=3", "writes=4"))
                raw.write_bytes(image)
                out = io.StringIO()
                with contextlib.redirect_stdout(out):
                    self.assertEqual(evidence.main(["--fixture", "native-restart", "--step", "2",
                                                    "--serial", str(serial), "--raw", str(raw)]), 0)
                report = json.loads(out.getvalue())
                self.assertTrue(report["diagnostic_only"])
                self.assertEqual(report["guest"]["classification"], "guest-barrier-deadline")
                self.assertEqual(report["media"]["slot_generation_root_fields"], [[13, 17], [12, 8]])
                self.assertIsNone(report["media"]["whole_fixture_generation"])
                self.assertEqual(report["media"]["restart_bytes"], "step-2-staged-with-generation-13-slots")
            image[-1] ^= 1
            self.assertEqual(evidence.media(io.BytesIO(image), "native-restart", 2)["restart_bytes"], "unknown")

    def test_stage_is_not_a_whole_published_generation(self):
        image = bytearray(evidence.UNLINK_SIZE)
        for slot in (64, 65):
            base = slot * 512
            image[base:base + 8] = b"BNIXROOT"
            image[base + 40:base + 56] = bytes.fromhex("03003ab4696e00408000000000000001")

        def inspect(step):
            return evidence.media(io.BytesIO(image), "native-restart", step)

        sha = hashlib.sha256(image).hexdigest()
        with patch.object(evidence, "STAGED_SEVENTH", sha):
            self.assertIsNone(inspect(7)["whole_fixture_generation"])
            self.assertEqual(inspect(7)["restart_bytes"], "step-7-staged-with-generation-18-slots")
            with self.assertRaises(ValueError):
                inspect(6)
            image[-1] ^= 1
            self.assertEqual(inspect(7)["restart_bytes"], "unknown")
        with patch.object(evidence, "NATIVE_DIGESTS", (".",) * 7 + (hashlib.sha256(image).hexdigest(),)):
            self.assertEqual(inspect(7)["restart_bytes"], "exact-published")
            self.assertEqual(inspect(8)["restart_bytes"], "exact-prior")
            with self.assertRaises(ValueError):
                inspect(5)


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
