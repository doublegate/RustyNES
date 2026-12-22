#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 DoubleGate
# SPDX-License-Identifier: GPL-3.0-or-later
"""Tests of the arithmetic in web_demo_bench.py, web_demo_selfbench.py and
web_profile_breakdown.py.

No browser and no Playwright needed: run ``python3 -B scripts/perf/test_web_perf_tools.py``.
"""

from __future__ import annotations

import http.client
import importlib.util
import os
import subprocess
import sys
import tempfile
import threading
import time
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
self_bench = _load("web_demo_selfbench")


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


class SelfBenchHelpers(unittest.TestCase):
    def test_prefs_parse_as_json(self):
        got = self_bench.parse_kv(
            ["dom.webgpu.enabled=true", "a.b=0", 'c="x=y"'], "--pref", as_pref=True
        )
        self.assertEqual(got, {"dom.webgpu.enabled": True, "a.b": 0, "c": "x=y"})

    def test_bad_pref_and_env_are_refused(self):
        for item in ["no-equals", "=1", "k=not json", "k=null", "k=1.5", "k=[1]", 'k={"a":1}']:
            with self.assertRaises(SystemExit, msg=item):
                self_bench.parse_kv([item], "--pref", as_pref=True)
        self.assertEqual(
            self_bench.parse_kv(["MOZ_X=a=b"], "--env", as_pref=False), {"MOZ_X": "a=b"}
        )

    def test_user_js_lines(self):
        text = self_bench.user_js({"a.b": False, "c": "about:blank", "n": 0})
        self.assertEqual(
            text,
            'user_pref("a.b", false);\nuser_pref("c", "about:blank");\nuser_pref("n", 0);\n',
        )

    def test_base_prefs_change_nothing_the_page_runs_on(self):
        # The defaults only allow sound and silence prompts: no JIT, WebGPU or
        # profiler switch may sneak in, or every row would measure a changed browser.
        for key in self_bench.BASE_PREFS:
            self.assertFalse(key.startswith(("javascript.", "dom.webgpu", "gfx.")), key)

    def test_probes_go_first_in_head(self):
        html = "<html><head><script>app()</script></head></html>"
        out = self_bench.inject_probes(html)
        self.assertTrue(out.startswith('<html><head><script src="/RustyNES/selfbench.js">'))
        self.assertIn("<script>app()</script>", out)
        out = self_bench.inject_probes('<HEAD lang="en"><script>x</script>')
        self.assertTrue(out.startswith('<HEAD lang="en"><script src="/RustyNES/selfbench.js">'))
        for bad in ["<html></html>", "<head></head><head></head>", "<header></header>"]:
            with self.assertRaises(SystemExit, msg=bad):
                self_bench.inject_probes(bad)

    def test_page_url(self):
        self.assertEqual(
            self_bench.page_url(18900, 5, 10.0, 15, "a b", False),
            "http://127.0.0.1:18900/RustyNES/?warm=5&secs=10.0&ready=15&tag=a+b",
        )
        self.assertTrue(self_bench.page_url(1, 0, 1, 1, "", True).endswith("&close=1"))

    def test_token_is_in_the_script_not_the_url(self):
        js = self_bench.probe_script("ab12", "DRIVER()")
        self.assertTrue(js.startswith('window.__selfbenchToken = "ab12";\n'))
        self.assertIn(bench.INIT_JS + ";\n", js)
        self.assertTrue(js.endswith("DRIVER()"))
        self.assertNotIn("token", self_bench.page_url(1, 0, 1, 1, "t", True))

    def test_overlaps_both_ways(self):
        self.assertTrue(self_bench.overlaps("/a/b", "/a/b/c"))
        self.assertTrue(self_bench.overlaps("/a/b/c", "/a/b"))
        self.assertTrue(self_bench.overlaps("/a/b", "/a/b"))
        self.assertFalse(self_bench.overlaps("/a/b", "/a/bc"))

    def test_finish_computes_rates_from_counts(self):
        raw = {"span_s": 10.0, "present_n": 0, "raf_n": 388, "produced_n": 594, "tag": "page"}
        row = self_bench.finish(raw, True, "13.0", "14.5", {"tag": "t"})
        self.assertEqual(row["produced_hz"], 59.4)
        self.assertEqual(row["raf_hz"], 38.8)
        self.assertEqual(row["present_hz"], 0)
        self.assertFalse(row["timed_out"])
        self.assertEqual(
            (row["loadavg_start"], row["loadavg_end"], row["tag"]), ("13.0", "14.5", "t")
        )

    def test_finish_never_turns_a_missing_run_into_zero(self):
        row = self_bench.finish({}, False, "1", "1", {"tag": "kept"})
        self.assertTrue(row["timed_out"])
        self.assertEqual(row["tag"], "kept")
        self.assertNotIn("produced_hz", row)
        row = self_bench.finish({"fatal": "boom"}, True, "1", "1", {})
        self.assertNotIn("produced_hz", row)
        full = {"span_s": 10.0, "present_n": 0, "raf_n": 1, "produced_n": 5}
        for broken in [
            {k: v for k, v in full.items() if k != "produced_n"},  # a count missing
            {**full, "span_s": 0},
            {**full, "span_s": -1.0},
            {**full, "span_s": 1e-320, "produced_n": 1e308},  # a rate that overflows
        ]:
            row = self_bench.finish(broken, True, "1", "1", {})
            self.assertTrue(row.get("fatal"), broken)
            self.assertNotIn("produced_hz", row)
            self.assertTrue(self_bench.run_failed(row))

    def test_resolve_browser_uses_path_like_popen(self):
        self.assertTrue(os.path.isabs(self_bench.resolve_browser("sh")))
        self.assertEqual(self_bench.resolve_browser(sys.executable), sys.executable)
        with tempfile.TemporaryDirectory() as d:
            for bad in [os.path.join(d, "missing"), d]:
                with self.assertRaises(SystemExit, msg=bad):
                    self_bench.resolve_browser(bad)

    def test_failure_reasons(self):
        self.assertEqual(self_bench.failure_reasons({"clean_exit": True}), [])
        self.assertEqual(
            self_bench.failure_reasons({"fatal": "x", "clean_exit": False}),
            ["fatal", "clean_exit false"],
        )

    def test_finish_refuses_non_numeric_counts(self):
        for bad in ["10", True, None, [1], -1]:
            row = self_bench.finish({"span_s": bad, "produced_n": 5}, True, "1", "1", {})
            self.assertIn("span_s", row["fatal"], bad)
            self.assertNotIn("produced_hz", row)
        row = self_bench.finish({}, False, "1", "1", {}, exited_early=True)
        self.assertEqual((row["timed_out"], row["browser_exited_early"]), (False, True))

    def test_check_paths(self):
        with tempfile.TemporaryDirectory() as d:
            work, dist = os.path.join(d, "work"), os.path.join(d, "dist")
            rom, out = os.path.join(d, "r.nes"), os.path.join(d, "o.jsonl")
            self_bench.check_paths(work, dist, rom, out)
            for args in [
                (work, os.path.join(work, "profile"), rom, out),
                (os.path.join(dist, "w"), dist, rom, out),
                (work, dist, os.path.join(work, "site", "r.nes"), out),
                (work, dist, rom, os.path.join(work, "o.jsonl")),
            ]:
                with self.assertRaises(SystemExit, msg=args):
                    self_bench.check_paths(*args)

    def test_run_failed(self):
        self.assertFalse(self_bench.run_failed({"timed_out": False, "clean_exit": None}))
        self.assertFalse(self_bench.run_failed({"timed_out": False, "clean_exit": True}))
        self.assertFalse(self_bench.run_failed({"profile_written": None}))
        for bad in [
            {"timed_out": True},
            {"fatal": "x"},
            {"browser_exited_early": True},
            {"clean_exit": False},
            {"profile_written": False},
        ]:
            self.assertTrue(self_bench.run_failed(bad), bad)

    def test_work_lock_is_exclusive_and_released(self):
        with tempfile.TemporaryDirectory() as d:
            lock = os.path.join(d, ".selfbench.lock")
            with self_bench.work_lock(d):
                self.assertTrue(os.path.exists(lock))
                with self.assertRaises(SystemExit):
                    with self_bench.work_lock(d):
                        pass
                self.assertTrue(os.path.exists(lock))  # the refused run left it alone
            self.assertFalse(os.path.exists(lock))

    def test_profile_outcome(self):
        self.assertIsNone(self_bench.profile_outcome({}, None))
        with tempfile.TemporaryDirectory() as d:
            path = os.path.join(d, "p.json")
            env = {"MOZ_PROFILER_SHUTDOWN": path}
            self.assertFalse(self_bench.profile_outcome(env, None))  # never written
            with open(path, "w") as f:
                f.write("{}")
            self.assertTrue(self_bench.profile_outcome(env, None))  # new since the start
            before = self_bench.file_state(path)
            # The previous run's file, untouched, however recent: not this run's.
            self.assertFalse(self_bench.profile_outcome(env, before))
            with open(path, "w") as f:
                f.write("")
            self.assertFalse(self_bench.profile_outcome(env, before))  # empty

    def test_init_js_is_the_benchs_own(self):
        self.assertEqual(self_bench.load_init_js(), bench.INIT_JS)

    def test_prepare_site_injects_and_refuses_work_inside_dist(self):
        with tempfile.TemporaryDirectory() as d:
            dist = os.path.join(d, "dist")
            os.makedirs(os.path.join(dist, "RustyNES"))
            with open(os.path.join(dist, "RustyNES", "index.html"), "w") as f:
                f.write("<html><head><script>app()</script></head></html>")
            site = os.path.join(d, "work", "site")
            self_bench.prepare_site(dist, site, "tok")
            with open(os.path.join(site, "RustyNES", "index.html")) as f:
                self.assertIn('<head><script src="/RustyNES/selfbench.js">', f.read())
            with open(os.path.join(site, "RustyNES", "selfbench.js")) as f:
                js = f.read()
            self.assertTrue(js.startswith('window.__selfbenchToken = "tok";'))
            self.assertIn("/__result?token=", js)
            mode = os.stat(os.path.join(site, "RustyNES", "selfbench.js")).st_mode & 0o777
            self.assertEqual(mode, 0o600)
            with self.assertRaises(SystemExit):
                self_bench.prepare_site(dist, os.path.join(dist, "site"), "tok")
            # --dist inside the site would be deleted by the copy: refused, kept.
            with self.assertRaises(SystemExit):
                self_bench.prepare_site(site, os.path.dirname(site), "tok")
            self.assertTrue(os.path.isfile(os.path.join(site, "RustyNES", "index.html")))
            with self.assertRaises(SystemExit):
                self_bench.prepare_site(os.path.join(d, "missing"), site, "tok")

    def test_result_box_takes_one_and_nothing_after_close(self):
        box = self_bench.ResultBox()
        self.assertTrue(box.offer({"a": 1}))
        self.assertFalse(box.offer({"a": 2}))
        self.assertEqual(box.close(), {"a": 1})
        late = self_bench.ResultBox()
        self.assertIsNone(late.close())
        self.assertFalse(late.offer({"a": 3}))  # a POST after the run gave up
        self.assertIsNone(late.close())
        self.assertFalse(late.done.is_set())

    def test_make_writable(self):
        with tempfile.TemporaryDirectory() as d:
            sub = os.path.join(d, "s")
            os.makedirs(sub)
            f = os.path.join(sub, "f")
            with open(f, "w") as fh:
                fh.write("x")
            os.chmod(f, 0o444)
            # Firefox leaves a dangling symlink named lock in its profile.
            os.symlink("127.0.0.1:+1234", os.path.join(sub, "lock"))
            os.chmod(sub, 0o555)
            self_bench.make_writable(d)
            self.assertTrue(os.stat(f).st_mode & 0o200)
            self.assertTrue(os.stat(sub).st_mode & 0o200)

    def test_wait_for_waits_out_a_launcher_whose_child_runs_on(self):
        done = threading.Event()
        proc = subprocess.Popen(["sh", "-c", "sleep 0.6 & exit 0"], start_new_session=True)
        t = time.monotonic()
        self.assertEqual(self_bench.wait_for(done, proc, 30), (False, True))
        self.assertGreater(time.monotonic() - t, 0.4)  # not at the launcher's exit

    def test_wait_group_waits_for_the_whole_group(self):
        proc = subprocess.Popen(["sh", "-c", "sleep 0.6 & exit 0"], start_new_session=True)
        t = time.monotonic()
        self.assertTrue(self_bench.wait_group(proc, 30))
        self.assertGreater(time.monotonic() - t, 0.4)  # past the launcher's exit
        proc = subprocess.Popen(["sh", "-c", "sleep 3 & exit 0"], start_new_session=True)
        self.assertFalse(self_bench.wait_group(proc, 0.5))
        self_bench.stop(proc, grace=1)

    def test_huge_integers_and_posted_rates_are_not_counts(self):
        self.assertFalse(self_bench.is_number(10**400))
        row = self_bench.finish(
            {"span_s": 10, "present_n": 0, "raf_n": 0, "produced_n": 10**400}, True, "1", "1", {}
        )
        self.assertTrue(row["fatal"])
        row = self_bench.finish({"produced_hz": 999}, False, "1", "1", {})
        self.assertNotIn("produced_hz", row)

    def test_wait_for_ends_when_the_browser_exits_early(self):
        done = threading.Event()
        proc = subprocess.Popen([sys.executable, "-c", "pass"], start_new_session=True)
        t = time.monotonic()
        self.assertEqual(self_bench.wait_for(done, proc, 30), (False, True))
        self.assertLess(time.monotonic() - t, 10)
        done.set()
        self.assertEqual(self_bench.wait_for(done, proc, 30), (True, False))


class SelfBenchEndpoint(unittest.TestCase):
    """The result endpoint on a real local server (port 0: any free port)."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.box = self_bench.ResultBox()
        self.httpd = self_bench.serve(self.tmp.name, 0, b"ROM", "tok", self.box)
        self.port = self.httpd.server_address[1]

    def tearDown(self):
        self.httpd.shutdown()
        self.httpd.server_close()
        self.tmp.cleanup()

    def post(self, path, body, headers=None):
        conn = http.client.HTTPConnection("127.0.0.1", self.port, timeout=10)
        try:
            conn.request(
                "POST",
                path,
                body=body,
                headers={"Content-Type": "application/json", **(headers or {})},
            )
            return conn.getresponse().status
        finally:
            conn.close()

    def test_rom_is_served(self):
        conn = http.client.HTTPConnection("127.0.0.1", self.port, timeout=10)
        try:
            conn.request("GET", "/__rom")
            r = conn.getresponse()
            self.assertEqual((r.status, r.read()), (200, b"ROM"))
        finally:
            conn.close()

    def test_one_object_with_the_token_is_taken_once(self):
        self.assertEqual(self.post("/__result?token=tok", b'{"produced_n": 5}'), 204)
        self.assertTrue(self.box.done.is_set())
        self.assertEqual(self.post("/__result?token=tok", b'{"produced_n": 9}'), 204)
        self.assertEqual(self.box.close(), {"produced_n": 5})

    def test_refusals_leave_the_run_waiting(self):
        cases = [
            ("/elsewhere?token=tok", b"{}", 404),
            ("/__result", b"{}", 403),
            ("/__result?token=wrong", b"{}", 403),
            ("/__result?token=tok", b"null", 400),
            ("/__result?token=tok", b"[1, 2]", 400),
            ("/__result?token=tok", b"123", 400),
            ("/__result?token=tok", b"not json", 400),
            ("/__result?token=tok", b"\xff\xfe", 400),
            ("/__result?token=%C3%A9", b"{}", 403),
            ("/__result?token=tok", b'{"span_s": NaN}', 400),
            ("/__result?token=tok", b'{"span_s": Infinity}', 400),
        ]
        for path, body, want in cases:
            self.assertEqual(self.post(path, body), want, (path, body))
        self.assertEqual(self.post("/__result?token=tok", b"", {"Content-Length": "0"}), 400)
        too_big = str(self_bench.MAX_RESULT_BYTES + 1)
        self.assertEqual(self.post("/__result?token=tok", b"{}", {"Content-Length": too_big}), 413)
        # A text/plain or form post (what another site can send without a
        # preflight) and a cross-site fetch are refused before the token.
        self.assertEqual(
            self.post("/__result?token=tok", b"{}", {"Content-Type": "text/plain"}), 415
        )
        self.assertEqual(
            self.post("/__result?token=tok", b"{}", {"Sec-Fetch-Site": "cross-site"}), 403
        )
        self.assertFalse(self.box.done.is_set())
        self.assertIsNone(self.box.close())

    def test_served_files_refuse_other_origins(self):
        with open(os.path.join(self.tmp.name, "x.js"), "w") as f:
            f.write("1")
        conn = http.client.HTTPConnection("127.0.0.1", self.port, timeout=10)
        try:
            conn.request("GET", "/x.js")
            r = conn.getresponse()
            r.read()
            self.assertEqual(r.getheader("Cross-Origin-Resource-Policy"), "same-origin")
            self.assertEqual(r.getheader("X-Content-Type-Options"), "nosniff")
        finally:
            conn.close()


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
