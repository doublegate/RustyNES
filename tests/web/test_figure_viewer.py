# SPDX-FileCopyrightText: 2026 DoubleGate
# SPDX-License-Identifier: GPL-3.0-or-later
"""The handbook's figure viewer (docs/javascripts/figure-zoom.js) in a real browser.

On a page of its own with the viewer's script and stylesheet, so no site build is needed:

    python3 -B tests/web/test_figure_viewer.py
"""

from __future__ import annotations

import tempfile
import unittest
from pathlib import Path

import harness
from playwright.sync_api import sync_playwright

DOCS = harness.ROOT / "docs"
FIGURE = '<svg xmlns="http://www.w3.org/2000/svg" width="{0}" height="{1}"><rect width="{0}" height="{1}" fill="#48c"/></svg>'
PAGE = """<!doctype html><html><head><base href="{base}"><link rel="stylesheet" href="zoom.css">
<script>window.__subs = []; window.document$ = {{ subscribe: (f) => {{ window.__subs.push(f); f(); }} }};</script>
</head><body><img id="logo" src="images/wide.svg" alt="outside the article">
<div class="md-content"><article>
<p><img id="wide" src="images/wide.svg" alt="A wide figure"></p>
<p><img id="tall" src="images/tall.svg" alt=""></p>
<a href="#x"><img id="linked" src="images/wide.svg" alt=""></a>
<button type="button"><img id="in-button" src="images/wide.svg" alt=""></button>
<details><summary><img id="in-summary" src="images/wide.svg" alt=""></summary>x</details>
<img id="opted-out" class="no-zoom" src="images/wide.svg" alt="">
<img id="elsewhere" src="other/wide.svg" alt="">
</article></div><script src="figure-zoom.js"></script></body></html>"""

# The open picture: [left, top, width, height] against the view it is in, [width, height].
PLACE = """() => { const i = document.querySelector(".rn-zoom__img").getBoundingClientRect(),
  v = document.querySelector(".rn-zoom__view").getBoundingClientRect();
  return { left: i.left - v.left, top: i.top - v.top, width: i.width, height: i.height,
    vw: v.width, vh: v.height, shown: getComputedStyle(document.querySelector(".rn-zoom__img")).visibility,
    file: document.querySelector(".rn-zoom__img").src.split("/").pop() }; }"""


class FigureViewer(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        tmp = tempfile.TemporaryDirectory(prefix="rustynes-web-")
        cls.addClassCleanup(tmp.cleanup)
        root = Path(tmp.name)
        for name, size in (("images/wide", (400, 100)), ("images/tall", (100, 400))):
            (root / name).parent.mkdir(exist_ok=True)
            (root / f"{name}.svg").write_text(FIGURE.format(*size), encoding="utf-8")
        (root / "other").mkdir()
        (root / "other" / "wide.svg").write_text(FIGURE.format(400, 100), encoding="utf-8")
        (root / "index.html").write_text(PAGE.format(base="/"), encoding="utf-8")
        script = DOCS / "javascripts" / "figure-zoom.js"
        (root / "figure-zoom.js").write_bytes(script.read_bytes())
        sheets = sorted((DOCS / "stylesheets").glob("*.css"))
        texts = [s.read_text(encoding="utf-8") for s in sheets]
        css = "\n".join(text for text in texts if "rn-zoom" in text)
        (root / "zoom.css").write_text(css, encoding="utf-8")
        cls.site = harness.Site(harness.Build(root, "/", ""))
        cls.addClassCleanup(cls.site.close)
        playwright = sync_playwright().start()
        cls.addClassCleanup(playwright.stop)
        cls.browser = harness.launch(playwright)
        cls.addClassCleanup(cls.browser.close)

    def setUp(self) -> None:
        self.context = self.browser.new_context(viewport={"width": 1000, "height": 700})
        self.page = self.context.new_page()
        self.errors: list[str] = []
        self.page.on("pageerror", lambda e: self.errors.append(str(e)))
        self.page.goto(self.site.url)

    def tearDown(self) -> None:
        self.context.close()
        self.assertEqual(self.errors, [])

    def open(self, figure: str = "wide") -> dict:
        self.page.click(f"#{figure}")
        self.page.wait_for_function(f"() => ({PLACE})().shown === 'visible'")
        return self.place()

    def place(self) -> dict:
        return self.page.evaluate(PLACE)

    def is_open(self) -> bool:
        return self.page.evaluate("() => !!document.querySelector('dialog.rn-zoom[open]')")

    def test_which_images_open(self) -> None:
        bound = "() => [...document.querySelectorAll('[data-rn-zoom]')].map((i) => i.id)"
        self.assertEqual(self.page.evaluate(bound), ["wide", "tall"])

    def test_a_figure_opens_whole_and_centred(self) -> None:
        for figure in ("wide", "tall"):
            p = self.open(figure)
            self.assertEqual(p["file"], f"{figure}.svg")
            self.assertAlmostEqual(min(p["vw"] - p["width"], p["vh"] - p["height"]), 0, delta=1)
            self.assertAlmostEqual(p["left"] * 2 + p["width"], p["vw"], delta=1)
            self.assertAlmostEqual(p["top"] * 2 + p["height"], p["vh"], delta=1)
            self.page.keyboard.press("Escape")
            self.assertFalse(self.is_open())
            self.assertEqual(self.page.evaluate("() => document.activeElement.id"), figure)

    def test_the_wheel_zooms_about_the_pointer(self) -> None:
        before = self.open()
        box = self.page.locator(".rn-zoom__view").bounding_box()
        x, y = box["width"] * 0.25, box["height"] / 2
        self.page.mouse.move(box["x"] + x, box["y"] + y)
        self.page.mouse.wheel(0, -500)
        self.page.wait_for_function(f"(w) => ({PLACE})().width > w * 1.5", arg=before["width"])
        after = self.place()
        for p in (before, after):
            p["under"] = (x - p["left"]) / p["width"]  # which part of the figure is there
        self.assertAlmostEqual(before["under"], after["under"], delta=0.01)

    def test_zoom_has_an_end_and_the_figure_stays_in_view(self) -> None:
        fit = self.open()
        for _ in range(40):
            self.page.keyboard.press("+")
        big = self.place()
        self.assertAlmostEqual(big["width"] / fit["width"], 12, delta=0.1)
        for _ in range(100):
            self.page.keyboard.press("ArrowRight")
        p = self.place()
        self.assertAlmostEqual(p["left"] + p["width"], p["vw"], delta=1)  # no gap at the edge
        for _ in range(60):
            self.page.keyboard.press("-")
        self.assertAlmostEqual(self.place()["width"], fit["width"], delta=1)

    def test_a_drag_moves_and_does_not_close_and_the_backdrop_closes(self) -> None:
        self.open()
        for _ in range(8):
            self.page.keyboard.press("+")
        before = self.place()
        self.page.mouse.move(500, 400)
        self.page.mouse.down()
        self.page.mouse.move(440, 400, steps=4)
        self.page.mouse.up()
        self.assertAlmostEqual(self.place()["left"], before["left"] - 60, delta=1)
        self.assertTrue(self.is_open())
        self.page.keyboard.press("0")
        view = self.page.locator(".rn-zoom__view").bounding_box()
        middle = view["x"] + view["width"] / 2
        self.page.mouse.click(middle, view["y"] + view["height"] / 2)  # on the figure
        self.assertTrue(self.is_open())
        self.page.wait_for_timeout(600)  # or the next click would make a double click
        self.page.mouse.click(middle, view["y"] + 5)  # above the figure
        self.assertFalse(self.is_open())

    def test_two_fingers_zoom(self) -> None:
        fit = self.open()
        # Pointer events made by hand: a pinch from 100 px to 200 px apart.
        self.page.evaluate("""() => {
          const v = document.querySelector(".rn-zoom__view"), r = v.getBoundingClientRect();
          v.setPointerCapture = () => {};
          const at = (type, id, x) => v.dispatchEvent(new PointerEvent(type, { pointerId: id,
            pointerType: "touch", button: 0, bubbles: true, clientX: r.left + x, clientY: r.top + 200 }));
          at("pointerdown", 1, 400); at("pointerdown", 2, 500);
          at("pointermove", 1, 350); at("pointermove", 2, 550);
          at("pointerup", 1, 350); at("pointerup", 2, 550); }""")
        self.assertAlmostEqual(self.place()["width"] / fit["width"], 2, delta=0.02)
        self.assertTrue(self.is_open())

    def test_a_new_page_is_bound_and_an_open_viewer_closes(self) -> None:
        # Instant navigation swaps the article and announces the page on `document$`.
        self.open()
        self.page.evaluate("""() => { document.querySelector("article").innerHTML =
          '<img id="next" src="images/tall.svg" alt="">'; window.__subs.forEach((f) => f()); }""")
        self.assertFalse(self.is_open())
        self.assertEqual(self.open("next")["file"], "tall.svg")
        self.page.keyboard.press("Escape")
        # The swap can take the viewer's own dialog with it, open.
        self.open("next")
        self.page.evaluate("""() => { document.querySelector("dialog").remove();
          window.__subs.forEach((f) => f()); }""")
        self.assertEqual(self.open("next")["file"], "tall.svg")


if __name__ == "__main__":
    unittest.main(verbosity=2)
