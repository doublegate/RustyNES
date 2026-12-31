# SPDX-FileCopyrightText: 2026 DoubleGate
# SPDX-License-Identifier: GPL-3.0-or-later
"""The web version's service worker (crates/rustynes-frontend/web/sw.js) in a real browser.

The scenarios of #795 and the ones its reviews left (T-WEB-SW-FOLLOWUPS), against versions of one
build that differ as two deploys do. See `harness.py` for how to choose the build and the browser:

    python3 -B tests/web/test_service_worker.py
"""

from __future__ import annotations

import shutil
import tempfile
import time
import unittest
from pathlib import Path

import harness
from playwright.sync_api import Error, sync_playwright

OLD_WORKER = Path(__file__).parent / "fixtures" / "sw-v2.js"
CACHE = "rustynes-shell-v3"
B, C = "b" * 16, "c" * 16

# Cache name -> [the script hash its page names, the names of its other files].
CACHES = """async (prefix) => {
  const out = {};
  for (const name of await caches.keys()) {
    const cache = await caches.open(name);
    const page = await cache.match(location.origin + prefix, { ignoreVary: true });
    const m = page && (await page.text()).match(/rustynes-frontend-([0-9a-f]+)\\.js/);
    out[name] = [m ? m[1] : null, (await cache.keys()).map((r) => r.url.split("/").pop()).sort()];
  }
  return out;
}"""


class ServiceWorker(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        tmp = tempfile.TemporaryDirectory(prefix="rustynes-web-")
        cls.addClassCleanup(tmp.cleanup)
        root = Path(tmp.name)
        built = harness.read_build(harness.DIST)
        # A and B: two deploys. C: one after A that changed the script alone. OLD: A as it was
        # deployed with the worker from before v3.8.0.
        cls.a = harness.version(built, root / "a")
        cls.b = harness.version(built, root / "b", both=B)
        cls.c = harness.version(built, root / "c", script=C)
        cls.old = harness.version(built, root / "old")
        shutil.copyfile(OLD_WORKER, cls.old.path / "sw.js")
        playwright = sync_playwright().start()
        cls.addClassCleanup(playwright.stop)
        cls.browser = harness.launch(playwright)
        cls.addClassCleanup(cls.browser.close)

    def setUp(self) -> None:
        self.visitor()

    def visitor(self) -> None:
        """A browser that was never here and a server without faults. Again in each `subTest`,
        so that one that fails leaves nothing to the next; all are closed after the test."""
        self.site = harness.Site(self.a, {"moved.html": "<p>moved here</p>"})
        self.addCleanup(self.site.close)
        self.context = self.browser.new_context()
        self.addCleanup(self.context.close)
        self.page = self.context.new_page()

    # --- what a scenario is made of ---------------------------------------------------------------

    def runs(self, page=None, timeout: int = 180000) -> bool:
        """Whether the program in the page starts (the script and the wasm both arrived).

        The browser compiles all of it: 65 s were measured on a machine at load 62."""
        try:
            (page or self.page).wait_for_function(
                "() => window.rustynesStarted === true && !!window.wasmBindings", timeout=timeout
            )
        except Error:
            return False
        return True

    def shown(self, page=None) -> str | None:
        """The version of the page on screen, once the browser has read that far into it."""
        for _ in range(60):
            try:
                html = (page or self.page).content()
            except Error:  # between two pages
                html = ""
            for v in (self.a, self.b, self.c):
                if f"rustynes-frontend-{v.script}.js" in html:
                    return v.script
            self.page.wait_for_timeout(250)
        return None

    def visit(self, query: str = "", page=None) -> None:
        (page or self.page).goto(self.site.url + query, wait_until="commit")

    def sees(self, build: harness.Build, query: str = "") -> None:
        """A visit now shows `build`, and it runs."""
        self.visit(query)
        self.assertEqual(self.shown(), build.script)
        self.assertTrue(self.runs(), "the page's program did not start")

    def caches(self) -> dict:
        return self.page.evaluate(CACHES, self.site.build.prefix)

    def ready(self, build: harness.Build) -> dict:
        """Wait until `build` is the version kept for offline use."""
        for _ in range(240):  # a minute: nothing here is about speed, and a CI runner is slow
            have = self.caches()
            if have.get(CACHE, [None])[0] == build.script:
                return have
            self.page.wait_for_timeout(250)
        self.fail(f"{build.script} never became the offline version: {self.caches()}")

    def first_visit(self) -> None:
        self.sees(self.a)
        self.ready(self.a)

    def update_worker(self) -> None:
        self.page.evaluate("async () => (await navigator.serviceWorker.getRegistration()).update()")
        self.page.wait_for_function(
            "async (name) => (await caches.keys()).includes(name)", arg=CACHE, timeout=60000
        )

    def visit_with_the_old_worker(self, query: str = "") -> None:
        self.site.build = self.old
        for _ in range(2):  # the second one is answered by the worker, which fills its cache
            self.visit(query)
            self.assertTrue(self.runs())
            self.page.wait_for_timeout(1500)
        self.assertEqual(list(self.caches()), ["rustynes-shell-v2"])

    # --- a deploy ---------------------------------------------------------------------------------

    def test_the_first_visit_after_a_deploy_runs_it(self) -> None:
        self.first_visit()
        self.site.build = self.b
        self.sees(self.b)
        self.ready(self.b)
        self.site.faults.down = True
        self.sees(self.b)

    def test_an_open_page_is_left_alone_by_a_deploy(self) -> None:
        self.first_visit()
        self.site.build = self.b
        other = self.context.new_page()
        self.visit(page=other)
        self.assertEqual(self.shown(other), B)
        self.assertTrue(self.runs(other))
        self.assertEqual(self.shown(), self.a.script)
        self.assertEqual(
            self.page.evaluate("() => typeof window.wasmBindings.rustynes_share_link"), "function"
        )
        self.page.reload()
        self.assertEqual(self.shown(), B)

    def test_old_files_go_and_the_wasm_is_loaded_at_most_once(self) -> None:
        self.first_visit()
        for build in (self.b, self.c, self.a, self.b):
            self.site.build = build
            before = len(self.site.requests)
            self.sees(build)
            have = self.ready(build)
            loads = [r for r in self.site.requests[before:] if r.endswith(".wasm")]
            self.assertLessEqual(len(loads), 1, build.script)
        self.assertLessEqual(len(have[CACHE][1]), 5, have)  # two versions at the most

    def test_only_hashed_files_and_the_page_are_kept(self) -> None:
        self.first_visit()
        self.page.evaluate(
            "() => Promise.all(['manifest.webmanifest', 'favicon.ico'].map((f) => fetch(f)))"
        )
        self.page.wait_for_timeout(500)
        self.assertEqual(
            self.caches()[CACHE][1],
            sorted(["", *(f.name for f in self.a.path.glob("rustynes-frontend-*"))]),
        )

    def test_the_page_leaves_the_program_alone_until_it_has_started(self) -> None:
        # trunk 0.22.3 sets `window.wasmBindings` before the wasm has arrived. A call through it
        # then throws.
        errors: list[str] = []
        self.page.on("pageerror", lambda e: errors.append(str(e)))
        self.site.faults.wasm_delay = 3.0
        self.visit()
        self.assertTrue(self.runs())
        self.page.wait_for_timeout(500)
        self.assertEqual(errors, [])

    # --- offline, slow, broken off ----------------------------------------------------------------

    def test_offline_after_one_visit(self) -> None:
        self.first_visit()
        self.site.faults.down = True
        self.sees(self.a)
        self.sees(self.a, "index.html")

    def test_a_share_link_works_after_a_deploy_and_offline(self) -> None:
        self.first_visit()
        link = self.page.evaluate("() => window.wasmBindings.rustynes_share_link()")
        query = link[link.index("?") :]
        self.site.build = self.b
        for down in (False, True):
            self.site.faults.down = down
            self.sees(self.b, query)
            self.assertEqual(self.page.evaluate("() => location.search"), query)
            self.ready(self.b)

    def test_a_slow_server_gets_the_kept_version_and_the_new_one_is_prepared(self) -> None:
        self.first_visit()
        self.site.build = self.b
        self.site.faults.shell_delay = 8
        self.sees(self.a)
        self.ready(self.b)
        self.site.faults.down = True
        self.sees(self.b)

    def test_a_late_answer_does_not_bring_an_older_version_back(self) -> None:
        """v3.8.4. The first visit's page is on its way for so long that the next visit has made
        the version deployed meanwhile ready. A browser holds a second request for an address
        back while the first is open, Chromium for 20 seconds, so it takes longer than that."""
        if harness.BROWSER == "firefox":
            self.skipTest("Firefox holds it back until the first has ended: they come in order")
        self.first_visit()
        self.site.faults.shell_held, self.site.faults.shell_delay = True, 40
        asked = time.monotonic()
        self.sees(self.a)
        self.site.faults.shell_held, self.site.faults.shell_delay = False, 0
        self.site.build = self.b
        self.visit()
        self.ready(self.b)
        before = time.monotonic() - asked
        self.assertLess(before, 38, "the later answer has to come first")
        self.page.wait_for_timeout((45 - before) * 1000)
        self.site.faults.down = True
        self.sees(self.b)

    def test_a_visit_broken_off_keeps_the_complete_version(self) -> None:
        self.first_visit()
        self.site.build = self.b
        self.site.faults.no_wasm = True
        self.visit()
        self.assertEqual(self.shown(), B)
        self.page.wait_for_timeout(1500)
        self.site.faults.down = True
        self.sees(self.a)
        self.site.faults.down = self.site.faults.no_wasm = False
        self.sees(self.b)

    def test_a_server_error_gets_the_kept_version(self) -> None:
        self.first_visit()
        self.site.faults.shell_status = 503
        self.sees(self.a)

    # --- answers that are not what was asked for ----------------------------------------------------

    def after_a_wrong_wasm(self, times: int, **answer) -> None:
        """B is deployed, and its wasm is answered wrongly; the next visits must be whole."""
        self.first_visit()
        self.site.build = self.b
        self.site.faults.odd_wasm = {"times": times, **answer}
        self.visit()
        self.page.wait_for_timeout(2500)
        self.site.faults.odd_wasm = {}
        self.sees(self.b)
        self.ready(self.b)
        self.site.faults.down = True
        self.sees(self.b)

    def test_a_sign_in_page_in_place_of_the_wasm(self) -> None:
        page = {"status": 200, "type": "text/html", "body": b"<html>sign in</html>"}
        for times in (1, 99):
            with self.subTest(times=times):
                self.visitor()
                self.after_a_wrong_wasm(times, **page)

    def test_an_empty_answer_in_place_of_the_wasm(self) -> None:
        # 204 is an `ok` status: kept under a name that never changes, it would stay for good.
        self.after_a_wrong_wasm(99, status=204, type="application/wasm")

    def test_an_unusual_status_is_not_kept_as_the_page(self) -> None:
        self.first_visit()
        self.site.build = self.b
        self.site.faults.shell_status = 203  # a proxy's "not what the server sent"
        self.sees(self.a)
        self.assertEqual(self.caches()[CACHE][0], self.a.script)

    def test_a_bad_entry_in_the_cache_is_replaced(self) -> None:
        self.first_visit()
        self.page.evaluate(
            """async (name) => { const c = await caches.open(name);
              for (const r of await c.keys()) if (r.url.endsWith(".wasm")) await c.put(r.url,
                new Response("<html>", { headers: { "content-type": "text/html" } })); }""",
            CACHE,
        )
        self.sees(self.a)
        self.page.wait_for_timeout(1500)
        self.site.faults.down = True
        self.sees(self.a)

    # --- redirects ----------------------------------------------------------------------------------

    def test_a_redirect_elsewhere_is_followed(self) -> None:
        self.first_visit()
        self.site.faults.redirect_to = "moved.html"
        self.page.goto(self.site.url)
        self.assertTrue(self.page.url.endswith("moved.html"), self.page.url)
        self.assertIn("moved here", self.page.content())

    def test_a_host_that_sends_the_bare_address_to_index_html(self) -> None:
        self.site.faults.redirect_to = "index.html"
        for query in ("index.html", ""):
            self.sees(self.a, query)
            self.assertTrue(self.page.url.endswith("/index.html"), self.page.url)
        self.ready(self.a)
        for build, query in ((self.b, "index.html"), (self.c, ""), (self.a, "index.html?x=1")):
            self.site.build = build
            self.sees(build, query)  # though the browser may keep the old page for ten minutes
            self.ready(build)
        self.assertTrue(self.page.url.endswith("/index.html?x=1"), self.page.url)
        self.site.faults.down = True
        self.sees(self.a)

    def test_a_connection_lost_after_the_redirect_gets_the_kept_version(self) -> None:
        self.site.faults.redirect_to = "index.html"
        self.first_visit()
        self.site.faults.no_index = True
        self.sees(self.a)

    def test_a_server_error_after_the_redirect_gets_the_kept_version(self) -> None:
        self.site.faults.redirect_to = "index.html"
        self.first_visit()
        for status in (503, 404):
            self.site.faults.index_status = status
            for query in ("", "index.html"):
                with self.subTest(status=status, query=query):
                    self.sees(self.a, query)

    def test_a_stalled_page_after_the_redirect_gets_the_kept_version(self) -> None:
        for fault in ("index_delay", "index_stall"):  # before the headers, and after them
            for query in ("", "index.html"):
                with self.subTest(fault=fault, query=query):
                    self.visitor()  # a request still open would hold up the next one
                    self.site.faults.redirect_to = "index.html"
                    self.first_visit()
                    setattr(self.site.faults, fault, 40)
                    began = time.monotonic()
                    self.visit(query)
                    self.assertEqual(self.shown(), self.a.script)
                    # Of the page alone: a busy machine takes long to start the program.
                    self.assertLess(time.monotonic() - began, 30, "it waited for the server")
                    self.assertTrue(self.runs(), "the page's program did not start")

    def test_a_redirected_page_is_kept_with_its_headers(self) -> None:
        # Compressed, as most hosts send it: what is kept is not.
        self.site.gzip = True
        self.site.faults.redirect_to = "index.html"
        self.site.headers["Referrer-Policy"] = "same-origin"
        self.first_visit()
        kept = self.page.evaluate(
            """async ([name, prefix]) => {
              const page = await (await caches.open(name)).match(location.origin + prefix);
              return ["referrer-policy", "content-type", "content-encoding", "content-length"]
                .map((h) => page.headers.get(h)); }""",
            [CACHE, self.site.build.prefix],
        )
        self.site.faults.down = True
        for query in ("", "index.html"):
            self.sees(self.a, query)
        self.assertEqual(kept, ["same-origin", "text/html", None, None])

    # --- the harness itself -------------------------------------------------------------------------

    def test_no_other_host_is_reached(self) -> None:
        # 192.0.2.1 is an address for documentation: if this broke, nobody would get the request.
        want = {"chromium": "ERR_NAME_NOT_RESOLVED", "firefox": "PROXY_CONNECTION_REFUSED"}
        for host in ("192.0.2.1", "rustynes.invalid"):
            # A page for each: Firefox still loads the error page of the first when goto returns,
            # and says of the second only that the one interrupted the other.
            page = self.context.new_page()
            with self.assertRaisesRegex(Error, want[harness.BROWSER]):
                page.goto(f"http://{host}/", timeout=60000)
            page.close()

    # --- from the worker before v3.8.0 ----------------------------------------------------------------

    def test_the_old_worker_is_replaced(self) -> None:
        self.visit_with_the_old_worker()
        self.page.evaluate(
            "async () => (await caches.open('other-project-v1')).put('/x', new Response('x'))"
        )
        self.site.build = self.b
        self.visit()  # still the old worker's
        self.update_worker()
        self.ready(self.b)
        self.sees(self.b)
        self.page.wait_for_timeout(1500)
        self.assertEqual(sorted(self.caches()), ["other-project-v1", CACHE])
        self.site.faults.down = True
        self.sees(self.b)

    def test_the_old_cache_serves_until_the_new_one_is_complete(self) -> None:
        for query in ("", "index.html"):
            with self.subTest(query=query):
                self.visitor()
                self.visit_with_the_old_worker(query)
                self.site.build = self.b
                self.site.faults.no_wasm = self.site.faults.no_script = True
                self.update_worker()
                self.page.wait_for_timeout(1500)
                self.site.faults.down = True
                self.sees(self.a, query)

    def test_a_worker_whose_first_download_failed_catches_up(self) -> None:
        self.visit_with_the_old_worker()
        self.site.build = self.c  # its wasm is the one the old cache holds
        self.site.faults.no_script = True
        self.update_worker()
        self.page.wait_for_timeout(1500)
        self.site.faults.no_script = False
        self.sees(self.c)
        self.ready(self.c)
        self.sees(self.c)
        self.page.wait_for_timeout(1500)
        self.assertEqual(list(self.caches()), [CACHE])
        self.site.faults.down = True
        self.sees(self.c)


if __name__ == "__main__":
    unittest.main(verbosity=2)
