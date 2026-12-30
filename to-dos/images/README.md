# Figures for the to-dos pages

Every figure here is generated from files in this repository; no number in
them is typed by hand.

| File | Shown in | Made by | Data |
|---|---|---|---|
| `release-timeline-light.svg`, `-dark.svg` | [`../ROADMAP.md`](../ROADMAP.md) | `make_roadmap_figures.py` (matplotlib) | Every `## [X.Y.Z] - date` heading in `CHANGELOG.md` from v1.0.0 on: `release-timeline.csv` |
| `ticket-slots-light.svg`, `-dark.svg` | [`../ROADMAP.md`](../ROADMAP.md) | `make_roadmap_figures.py` (matplotlib) | Every ticket row of `../ROADMAP.md`'s tables, by slot and done-or-not: `ticket-slots.csv` |
| `release-lines-blueprint.png` (source `src/release-lines-blueprint.svg`) | [`../ROADMAP.md`](../ROADMAP.md) | agy (print mode) from `src/FACTS.md` only, prompt `src/prompt.txt`; then two edits by hand: the background from charcoal to the original blueprint navy `#0F2F57` (maintainer preference, 2026-12-20), and the v3.x header and key swatch to the Super Famicom red `#D7263D` with white text, so v3.x and the maroon MiSTer panel differ; at v3.8.1, v3.8.2 and v3.8.3 the version, date, count and current-release texts were moved by hand, at v3.8.3 the first planned step too. The PNG is `rsvg-convert -w 1600` of the SVG, so its type does not depend on the reader's fonts | `src/FACTS.md`, written from `CHANGELOG.md` headings, `docs/STATUS.md`, the sibling README's rung table and the plans |

Regenerate the plots from the repository root after a release or a ROADMAP
change:

```sh
python3 to-dos/images/make_roadmap_figures.py
```

The colors and type follow the project figure style (`docs/images/STYLE.md`,
`docs/images/palette.py`, which the script loads). The Mermaid diagrams in
`../ROADMAP.md` and `../mister/` are rendered from `docs/images/**/*.mmd` by
`docs/images/render_mermaid.py`, with the same palette's class definitions.
