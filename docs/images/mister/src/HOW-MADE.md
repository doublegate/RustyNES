# How `mister-blueprint.svg` was made

- **Tool:** agy (Antigravity CLI) in print mode, 2026-12-20, run in an empty scratch
  directory holding only `FACTS.md` (this folder) and a copy of
  `images/src/RustyNES_Arch-Blueprint_1-v2.svg` as the style reference.
- **Command:** `agy -p "<prompt>" --add-dir . --mode accept-edits`. The prompt asked for a
  1600 x 1000 dark-blue engineering blueprint in the reference's style, with every label taken
  from `FACTS.md` and nothing else; three panels (the two builds, the co-simulation loop, the
  verification ladder) and a title block; real SVG `<text>` at 11 px or more; no text crossed or
  touched by any line; no logos, images or game art; `<title>` and `<desc>`.
- **Hand edits:** none.
- **Review:** rendered with `rsvg-convert` at 1600 px and 900 px, the full-size render
  inspected in quarters; every label read against `FACTS.md`; no text crossed, touched or
  covered. Logged in the v3.8.0 figures-review checklist.
- **Sources of the facts:** the sibling's `README.md`, `CHANGELOG.md` `[Unreleased]` and
  `RustyNES.qsf` seed table (Quartus report figures, outside the HDL firewall by ADR 0040),
  and this repository's `docs/mister.md`.
