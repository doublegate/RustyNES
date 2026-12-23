// SPDX-FileCopyrightText: 2026 DoubleGate
// SPDX-License-Identifier: GPL-3.0-or-later
//
// The characters each Mermaid SVG draws, per font face (docs/images/embed_font.py).
//
// Usage: node glyphs.mjs <file.svg>... > faces.json
//
// Loads every SVG in the pinned headless Chrome (the one mmdc renders with) and
// walks its text nodes, reading each one's COMPUTED style, so a label made bold
// by a <b>, a classDef or one of Mermaid's own CSS rules (a state diagram's
// state titles are `font-weight: bolder`) counts as bold. Prints
// {"<file>": {"<face>": "<characters>", ...}, ...}, the faces named
// "regular", "bold", "oblique" and "bold-oblique", with "families" listing
// every computed font-family stack met (embed_font.py refuses a stack that
// does not start with DejaVu Sans). Text inside <style>, <title>, <desc>,
// <script> or <metadata> is not drawn and is skipped.
//
// The same Puppeteer configuration file the renders use is honoured
// (RUSTYNES_MMDC_PUPPETEER: CI turns Chrome's sandbox off there).

import { readFileSync } from "node:fs";
import { pathToFileURL } from "node:url";
import puppeteer from "puppeteer";

const files = process.argv.slice(2);
if (files.length === 0) {
  process.stdout.write("{}");
  process.exit(0);
}
const extra = process.env.RUSTYNES_MMDC_PUPPETEER
  ? JSON.parse(readFileSync(process.env.RUSTYNES_MMDC_PUPPETEER, "utf-8"))
  : {};
const browser = await puppeteer.launch({ headless: "shell", ...extra });
const out = {};
try {
  const page = await browser.newPage();
  for (const f of files) {
    await page.goto(pathToFileURL(f).href, { waitUntil: "load" });
    out[f] = await page.evaluate(() => {
      // A malformed SVG loads as Chrome's error page: refuse it here.
      if (
        document.documentElement.namespaceURI !== "http://www.w3.org/2000/svg" ||
        document.querySelector("parsererror")
      ) {
        return { error: "not a well-formed SVG" };
      }
      const faces = {};
      const families = new Set();
      const skip = "style, title, desc, script, metadata, defs";
      const walk = document.createTreeWalker(document.documentElement, NodeFilter.SHOW_TEXT);
      for (let n = walk.nextNode(); n; n = walk.nextNode()) {
        const el = n.parentElement;
        // A space between two styled words is a text node of its own: kept.
        if (!el || el.closest(skip) || !n.data) continue;
        // Hidden text is not drawn (display: none on it or an ancestor, or
        // visibility: hidden): it needs no glyph and names no family.
        if (!el.checkVisibility({ visibilityProperty: true })) continue;
        const cs = getComputedStyle(el);
        const bold = parseInt(cs.fontWeight, 10) >= 600;
        const oblique = cs.fontStyle !== "normal";
        const face = bold && oblique ? "bold-oblique" : bold ? "bold" : oblique ? "oblique" : "regular";
        faces[face] = (faces[face] || "") + n.data;
        // Formatting white space between containers draws nothing.
        if (n.data.trim()) families.add(cs.fontFamily);
      }
      return { ...faces, families: [...families].sort() };
    });
    if (out[f].error) throw new Error(`${f}: ${out[f].error}`);
  }
} finally {
  await browser.close();
}
process.stdout.write(JSON.stringify(out));
