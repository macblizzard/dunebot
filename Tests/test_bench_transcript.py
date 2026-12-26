import importlib.util
import unittest
from pathlib import Path

SPEC = importlib.util.spec_from_file_location(
    "bench_transcript", Path(__file__).resolve().parents[1] / "Tools/bench_transcript.py"
)
bench = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(bench)

BASE = ("[scroll] transcript build x240: regroup 12.0 ms over 360 rows "
        "(10 appended, 20 prepended, 1 replaced, 209 unchanged), visible 3.0 ms / 200 rows, "
        "markdown 9.5 ms (90 hit/10 miss), payload 0.4 ms / 3 calls / 2 KiB, "
        "worst slice 4.0 ms")
LATER = (", pages 2, historical projection 7 hit/3 miss (12 rows assembled), "
         "drafts 90 hit/10 measured, live reply 100 deltas/10 frames, "
         "thought 25/5 publications")


class TestBenchTranscript(unittest.TestCase):
    def test_current_format_and_notes(self):
        result = bench.summarise([BASE + " [private note]" + LATER, "other line"])
        self.assertEqual(result["windows"], 1)
        self.assertEqual(result["builds"], 240)
        self.assertEqual(result["worst_slice_ms_max"], 4)
        self.assertEqual(result["metrics"]["draft_measured"]["total"], 10)
        self.assertEqual(result["ratios"]["draft_hit_fraction"]["value"], 0.9)
        self.assertEqual(result["ratios"]["reply_frames_per_delta"]["value"], 0.1)
        self.assertEqual(result["ratios"]["thought_publications_per_delta"]["value"], 0.2)
        self.assertNotIn("private note", repr(result))

    def test_optional_fields_are_not_zero_filled(self):
        result = bench.summarise([BASE, BASE + LATER])
        self.assertEqual(result["builds"], 480)
        self.assertEqual(result["metrics"]["draft_hits"]["sampled_builds"], 240)
        self.assertEqual(result["metrics"]["draft_hits"]["total"], 90)
        self.assertNotIn("draft_hits", bench.summarise([BASE])["metrics"])
        self.assertNotIn("draft_hit_fraction", bench.summarise([BASE])["ratios"])

    def test_comparison_is_normalised_and_excludes_partial_coverage(self):
        baseline = bench.summarise([BASE + LATER])
        candidate = bench.summarise([BASE.replace("12.0 ms", "6.0 ms"), BASE.replace("12.0 ms", "6.0 ms") + LATER])
        delta = bench.compare(baseline, candidate)
        self.assertEqual(delta["grouping_ms"], -50.0)
        self.assertEqual(delta["rows_walked"], 0)
        self.assertNotIn("draft_measured", delta)

    def test_invalid_or_empty_logs_fail(self):
        with self.assertRaisesRegex(ValueError, "no transcript meter"):
            bench.summarise(["other log"])
        with self.assertRaisesRegex(ValueError, "line 2"):
            bench.summarise(["other log", "transcript build x240: incomplete"])
        with self.assertRaisesRegex(ValueError, "empty transcript"):
            bench.summarise([BASE.replace("x240", "x0")])
