#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 DoubleGate
# SPDX-License-Identifier: GPL-3.0-or-later
"""Tests of the arithmetic in web_demo_bench.py and web_profile_breakdown.py.

No browser and no Playwright needed: run ``python3 -B scripts/perf/test_web_perf_tools.py``.
"""

from __future__ import annotations

import importlib.util
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent


def _load(name: str):
    spec = importlib.util.spec_from_file_location(name, HERE / f"{name}.py")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


bench = _load("web_demo_bench")
prof = _load("web_profile_breakdown")


class BenchMath(unittest.TestCase):
    def test_percentile_interpolates(self):
        self.assertEqual(bench.percentile([10, 20, 30, 40], 50), 25)
        self.assertEqual(bench.percentile([5], 99), 5)
        self.assertEqual(bench.percentile([1, 2, 3], 100), 3)

    def test_window_and_intervals(self):
        ts = [0.0, 10.0, 25.0, 50.0, 90.0]
        self.assertEqual(bench.window(ts, 10, 50), [10.0, 25.0, 50.0])
        self.assertEqual(bench.intervals([10.0, 25.0, 50.0]), [15.0, 25.0])

    def test_rate_counts_events_not_intervals(self):
        s = bench.summarize("x", [0.0, 16.0, 33.0, 50.0], 2.0)
        self.assertEqual(s["x_n"], 4)
        self.assertEqual(s["x_hz"], 2.0)
        self.assertEqual(s["x_gt20"], 0)

    def test_one_event_is_not_zero_events(self):
        s = bench.summarize("x", [5.0], 1.0)
        self.assertEqual(s["x_n"], 1)
        self.assertEqual(s["x_hz"], 1.0)
        self.assertIsNone(s["x_p50"])

    def test_no_events_and_zero_span(self):
        s = bench.summarize("x", [], 0.0)
        self.assertEqual(s["x_n"], 0)
        self.assertIsNone(s["x_hz"])

    def test_long_interval_counts(self):
        s = bench.summarize("x", [0.0, 16.0, 40.0, 80.0], 1.0)
        self.assertEqual(s["x_gt20"], 2)
        self.assertEqual(s["x_gt33"], 1)

    def test_error_filter(self):
        self.assertTrue(bench.is_error_message("error", "anything"))
        self.assertTrue(bench.is_error_message("log", "panicked at src/x.rs:1:2"))
        self.assertFalse(bench.is_error_message("log", "mirror mode set"))

    def test_variant_names_are_checked(self):
        with self.assertRaises(SystemExit):
            bench.parse_variants(["noequals"])
        with self.assertRaises(SystemExit):
            bench.parse_variants(["../x=" + str(HERE)])
        with self.assertRaises(SystemExit):
            bench.parse_variants([".=" + str(HERE)])

    def test_variant_dir_must_serve_the_page(self):
        # HERE holds no RustyNES/index.html.
        with self.assertRaises(SystemExit):
            bench.parse_variants(["a=" + str(HERE)])

    def test_duplicate_variant_names(self):
        import tempfile

        with tempfile.TemporaryDirectory() as d:
            (Path(d) / "RustyNES").mkdir()
            (Path(d) / "RustyNES" / "index.html").write_text("")
            self.assertEqual(bench.parse_variants([f"a={d}"]), [("a", d)])
            with self.assertRaises(SystemExit):
                bench.parse_variants([f"a={d}", f"a={d}"])

    def test_speed_note_only_for_playwright_firefox(self):
        note = bench.speed_note("firefox")
        self.assertIsNotNone(note)
        self.assertIn("T-WEB-FIREFOX-SLOW", note)
        self.assertIsNone(bench.speed_note("chrome"))
        self.assertIsNone(bench.speed_note("chromium"))

    def test_cpu_deltas_per_process(self):
        before = {("renderer", 1): 10.0, ("renderer", 2): 5.0, ("gpu", 3): 1.0}
        # Renderer 2 exited inside the window; renderer 4 started in it.
        after = {("renderer", 1): 12.5, ("renderer", 4): 0.7, ("gpu", 3): 1.5}
        self.assertEqual(bench.cpu_deltas(before, after), {"cpu_renderer_s": 2.5, "cpu_gpu_s": 0.5})


def _profile(samples, deltas=None):
    # root(1) -> run_frame(2) -> ppu(3); root -> (idle)(4)
    nodes = [
        {"id": 1, "callFrame": {"functionName": "(root)", "url": ""}, "children": [2, 4]},
        {
            "id": 2,
            "callFrame": {"functionName": "<rustynes_core::nes::Nes>::run_frame", "url": ""},
            "children": [3],
        },
        {"id": 3, "callFrame": {"functionName": "<rustynes_ppu::Ppu>::tick", "url": ""}},
        {"id": 4, "callFrame": {"functionName": "(idle)", "url": ""}},
    ]
    p = {"nodes": nodes, "samples": samples}
    if deltas is not None:
        p["timeDeltas"] = deltas
    return p


class ProfileMath(unittest.TestCase):
    def test_idle_is_excluded_from_busy_and_tables(self):
        b = prof.breakdown(_profile([3, 3, 4, 4, 4, 4]))
        self.assertEqual(b["total"], 6)
        self.assertEqual(b["busy"], 2)
        self.assertNotIn("(idle)", b["self"])
        self.assertEqual(b["inclusive"]["<rustynes_core::nes::Nes>::run_frame"], 2)
        self.assertEqual(b["categories"]["core.ppu"], 2)

    def test_time_deltas_weight_samples(self):
        # Sample i stands for the gap to sample i+1: ppu 10 + 30, idle 5.
        b = prof.breakdown(_profile([3, 3, 4, 4], deltas=[0, 10, 30, 5]))
        self.assertEqual(b["busy"], 40)
        self.assertEqual(b["total"], 45)

    def test_empty_profile(self):
        b = prof.breakdown({"nodes": []})
        self.assertEqual((b["total"], b["busy"]), (0, 0))
        self.assertEqual(prof.share(1, 0).strip(), "n/a")

    def test_frontend_snapshot_is_not_filed_under_core(self):
        name = "<rustynes_frontend::runahead::RunAhead>::finish<rustynes_core::Nes>"
        self.assertEqual(prof.category(name), "frontend.runahead/snapshot")
        self.assertEqual(prof.category("<rustynes_ppu::Ppu>::emit_pixel"), "core.ppu")

    def test_frontend_generic_over_core_types_is_frontend(self):
        name = "<rustynes_frontend::app::App as Trait<rustynes_core::Nes, rustynes_ppu::Ppu>>::f"
        self.assertEqual(prof.category(name), "frontend")
        self.assertEqual(
            prof.category("<rustynes_core::bus::SystemBus as rustynes_cpu::Bus>::x"), "core.other"
        )

    def test_malformed_time_deltas_raise(self):
        with self.assertRaises(ValueError):
            prof.breakdown(_profile([3, 3, 4], deltas=[0, 10]))

    def test_anonymous_frames_are_named_by_url(self):
        p = {
            "nodes": [{"id": 1, "callFrame": {"functionName": "", "url": "http://x/glue.js"}}],
            "samples": [1, 1],
        }
        b = prof.breakdown(p)
        self.assertEqual(b["busy"], 2)
        self.assertIn("(anon http://x/glue.js)", b["self"])

    def test_usage_without_arguments(self):
        self.assertEqual(prof.main(["web_profile_breakdown.py"]), 2)
        self.assertEqual(prof.main(["web_profile_breakdown.py", "--help"]), 0)
        self.assertEqual(prof.main(["web_profile_breakdown.py", "f.cpuprofile", "zero"]), 2)


if __name__ == "__main__":
    unittest.main()
