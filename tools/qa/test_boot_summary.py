import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

from boot_summary import MAX_INPUT_BYTES, summarize

SHA = "a" * 40
PROFILE = "q35/TCG max 256 MiB"
HEADER = b"sample,elapsed_ms,outcome\n"


class BootSummaryTest(unittest.TestCase):
    def test_failed_and_timed_out_attempts_are_retained_outside_timing(self):
        runs = b"".join(f"sample-{i},{i},pass\n".encode() for i in range(1, 21))
        runs += b"failed,1,fail\ntimeout,45000,timeout\n"
        report = summarize(HEADER + runs, PROFILE, SHA)
        self.assertEqual(report["sample_count"], 22)
        self.assertEqual(report["passed_count"], 20)
        self.assertEqual(report["failed_count"], 2)
        self.assertEqual(report["timing"], {"median_ms": 10.5, "p95_ms": 19, "max_ms": 20})
        self.assertEqual(
            report["failed_samples"],
            [
                {"sample": "failed", "elapsed_ms": 1, "outcome": "fail"},
                {"sample": "timeout", "elapsed_ms": 45000, "outcome": "timeout"},
            ],
        )

    def test_failed_only_and_empty_sets_have_no_timing(self):
        for data in (HEADER, HEADER + b"boot,100,fail\n"):
            with self.subTest(data=data):
                self.assertIsNone(summarize(data, PROFILE, SHA)["timing"])

    def test_malformed_or_unbounded_input_is_rejected(self):
        for data in (
            b"sample,outcome,elapsed_ms\n",
            HEADER + b"duplicate,1,pass\nduplicate,2,fail\n",
            HEADER + b"negative,-1,pass\n",
            HEADER + b"overflow,86400001,pass\n",
            HEADER + b"unknown,100,ready\n",
            HEADER + b"broken,100,pass,fourth-field\n",
            HEADER + b"invalid-utf8,\xff,pass\n",
            HEADER + b"\n",
            b"a" * (MAX_INPUT_BYTES + 1),
            HEADER + b"".join(f"s{i},1,pass\n".encode() for i in range(10_001)),
        ):
            with self.subTest(size=len(data)):
                with self.assertRaises(ValueError):
                    summarize(data, PROFILE, SHA)

    def test_cli_exit_codes(self):
        script = Path(__file__).with_name("boot_summary.py")
        with tempfile.TemporaryDirectory() as root:
            sample = Path(root) / "boot samples.csv"
            for data, status in (
                (HEADER + b"ok,10,pass\n", 0),
                (HEADER + b"bad,15,timeout\n", 1),
                (HEADER + b"invalid,15,unknown\n", 2),
            ):
                sample.write_bytes(data)
                result = subprocess.run(
                    [
                        sys.executable,
                        str(script),
                        str(sample),
                        "--revision",
                        SHA,
                        "--profile",
                        PROFILE,
                    ],
                    capture_output=True,
                    check=False,
                )
                self.assertEqual(result.returncode, status)
                self.assertEqual(bool(result.stdout), status != 2)


if __name__ == "__main__":
    unittest.main()
