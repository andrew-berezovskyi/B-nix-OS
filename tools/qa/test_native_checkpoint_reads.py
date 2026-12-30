"""Focused controls for the passive native-multi checkpoint read diagnostic."""

import io
from pathlib import Path
import tempfile
import unittest

import native_checkpoint_reads as evidence
from test_stream_trace import request, uart

# Independently specified from the fixture history, including the two seeds.
PREDECESSORS = [
    (64, 66, 65, 72), (64, 81, 65, 72), (64, 81, 65, 69), (64, 73, 65, 69),
    (64, 73, 65, 83), (64, 69, 65, 83), (64, 69, 65, 87), (64, 90, 65, 87),
]


def history(change=None, *, include_inventory=True, early=False):
    for number, (_, row) in enumerate(evidence.trace.NATIVE_STEPS):
        for sector in row[:-1]:
            yield request(64 + sector)
        prefix = PREDECESSORS[number]
        if early:
            for block in prefix:
                yield request(block, "read")
        yield request()
        if include_inventory:
            yield request(64 + row[-2], "read")
        if not early:
            for block in change(number, prefix) if change else prefix:
                yield request(block, "read")
        yield request(64 + row[-1])
        yield request()


def readout(log):
    return evidence.precommit(io.BytesIO(log.encode()))


class CheckpointReads(unittest.TestCase):
    def test_both_physical_sectors_and_retained_roots_across_all_generations(self):
        result = readout("".join(history()))
        self.assertEqual((result["writes"], result["matching_windows"]), (37, 8))
        for index, case in enumerate(result["evidence"]):
            self.assertEqual(case["generation"], 13 + index)
            self.assertEqual(case["write_lba"], 64 + index % 2)
            self.assertEqual(tuple(case["observed"]), PREDECESSORS[index])
            self.assertLess(case["root_status_line"], case["read_lines"][0])
            self.assertLess(case["read_lines"][-1], case["write_line"])

    def test_an_earlier_scan_does_not_substitute_for_precommit(self):
        log = "".join(history(lambda _, blocks: ()))
        self.assertEqual(readout(log)["matching_windows"], 0)
        # Moving the exact four reads before each barrier is still insufficient.
        for log in (history(early=True), history(include_inventory=False),
                    history(lambda i, blocks: blocks + blocks)):
            self.assertEqual(readout("".join(log))["matching_windows"], 0)

    def test_wrong_retained_root_reordered_and_missing_reads(self):
        for wrong in [(64, 69, 65, 87), (64, 90, 65, 68), (64, 65, 90, 87),
                      (64, 90, 65), (64, 90, 65, 87, 90)]:
            result = readout("".join(history(lambda i, prefix: wrong if i == 7 else prefix)))
            self.assertEqual(result["matching_windows"], 7)
            self.assertFalse(result["evidence"][-1]["matched"])

    def test_two_sector_read_is_not_a_single_sector_even_with_the_right_start(self):
        single = request(66, "read")
        pair = single.replace("nsectors 1", "nsectors 2").replace("len 513", "len 1025")
        item = readout("".join(history()).replace(single, pair, 1))
        self.assertEqual(item["matching_windows"], 7)
        self.assertFalse(item["evidence"][0]["matched"])

    def test_trace_is_bound_to_the_matching_writer_receipt(self):
        marker = ("BNIX_STORAGE_NATIVE_SERVICE outcome=ready initial_generation=12 generation=20 "
                  "slot=1 previous_generation=19 root_lba=4 commits=8 writes=37 flushes=16 status=0")
        receipt = uart(marker + chr(10))
        log = "".join(history())
        with tempfile.TemporaryDirectory() as directory:
            directory = Path(directory)
            prefix = "native-multi-max"
            (directory / f"{prefix}.result.txt").write_text(f"PASS {prefix} host stopped the guest 3.00s")
            (directory / f"{prefix}.serial.log").write_text(chr(10).join((
                "storage-rw-native-ok", marker, "BNIX_BOOT_OK")))
            trace = directory / f"{prefix}.qemu.trace.log"
            trace.write_text(log + receipt)
            self.assertEqual(evidence.writer(directory, "max")["matching_windows"], 8)
            for invalid in (log, receipt + log, log + receipt * 2, log + uart(marker.replace("20", "21") + chr(10))):
                trace.write_text(invalid)
                with self.assertRaises(ValueError):
                    evidence.writer(directory, "max")

    def test_prefix_does_not_override_transport_errors_or_an_incomplete_history(self):
        log = "".join(history())
        missing = log.removesuffix(request())
        for bad in (missing, log[:-1], log + request(), log + request(64),
                    log.replace("status 0", "status 1", 1),
                    log.replace("len 513", "len 512", 1),
                    log.replace("sector 80 ", "sector 79 ", 1)):
            with self.assertRaises(ValueError):
                readout(bad)


if __name__ == "__main__":
    unittest.main()
