<!-- SPDX-FileCopyrightText: 2026 DoubleGate -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later -->

# Figure color and type style

Every generated figure in the RustyNES documentation (the blueprints, the concept illustrations, the
wireframes, the matplotlib plots, the Graphviz graphs and the Mermaid diagrams) uses one palette, with
one fixed color per subject, and one set of type rules, so a reader who has learned that the CPU is red
in one figure finds it red in all of them. The single source of the values is
[`palette.py`](palette.py); this page states the rules, and the scripts beside it apply and check
them:

| Script | What it does |
|---|---|
| [`palette.py`](palette.py) | the palette, the ramps, the matplotlib style, and the contrast check (`python3 palette.py --markdown` prints the tables below) |
| [`recolor_blueprint.py`](recolor_blueprint.py) | moves an agy blueprint, illustration or wireframe onto the palette: subject colors, the color key, controller colors and box-title wording; text other than titles is never touched |
| [`chrome_fixes.py`](chrome_fixes.py) | runs after `recolor_blueprint.py`: the reference ground, grid and frame, no registration or crop marks, and exactly one title block per drawing (the full block at the bottom right, or the compact one in the title band); a few per-figure fixes (README blueprint 2 matched to blueprint 1, the release-lines legend) |
| [`wireframe_fixes.py`](wireframe_fixes.py) | runs after `chrome_fixes.py` on the six frontend wireframes: the NES pad, the Power Pad mat, the macOS window buttons, the game pictures as screens |
| [`align_text.py`](align_text.py) | runs last: places every text in its box by the box role's alignment rule ("Text alignment in boxes") |
| [`check_alignment.py`](check_alignment.py) | checks every text against its box role's alignment rule (1.5 px; centred lines 1 px) |
| [`check_ground_fills.py`](check_ground_fills.py) | flags any box filled in the ground color (within ΔE 6 of `#0F2F57`): a box must stand out from the grid |
| [`render_graphs.py`](render_graphs.py) | renders each Graphviz `.dot` to its light and dark SVG |
| [`dark_svg.py`](dark_svg.py) | writes the dark copy of a hand-drawn light SVG |
| [`check_markers.py`](check_markers.py) | checks that every arrowhead in an SVG has its line's color |
| [`apply_mermaid_style.py`](apply_mermaid_style.py) | gives every Mermaid source (`<document>/<name>.mmd`) its subject `class` and area `style` lines, and its node names title case |
| [`render_mermaid.py`](render_mermaid.py) | renders each Mermaid source to its light and dark SVG with the pinned renderer in [`mermaid-cli/`](mermaid-cli/package.json); `--check` is the CI drift check |
| [`check_subject_colors.py`](check_subject_colors.py) | lists, per SVG, each box that names a subject with its fill and stroke, and flags any drawn in another subject's colors |
| [`title_case.py`](title_case.py) | the title-case rule below, as code |
| [`check_title_case.py`](check_title_case.py) | lists every text of every figure (blueprints, plots, Graphviz, Mermaid) with its role and fails on any title-role text not in title case (`--csv` writes the inventory) |

The palette is meant to feel like Nintendo hardware: the Super Famicom controller's A, B, X and Y
buttons (red, yellow, blue, green), the North American SNES controller's dark purple A/B and lavender
X/Y buttons, the SNES console and Start/Select grays, and the Famicom's red/maroon trim and gold
lettering. **The hex values were picked by eye to evoke those colors. They are not official values**,
and the style borrows color only: no logos, no Nintendo fonts, nothing that imitates trade dress. (The
wireframes draw the on-screen pad the apps themselves draw; it takes the palette's grays and reds.)

One figure is deliberately outside the style: the ghost race concept illustration
(`modern-features/ghost-race-concept.svg`) keeps its own colors and type.

## Palette and ramps

Each color has a fixed ramp of six steps. Step 500 is the base color; 50, 200 and 300 mix it with white
(86 %, 58 % and 30 %); 700 darkens it toward black by at least 38 %, more where needed until white text
on it, it as text on paper and it as a title on its own 200 tint all clear 4.5:1; 900 mixes it 74 %
toward `#141419`. The tints and shades group related things inside one figure: a PPU chip in the blue
200 tint with its title in blue 700, its parts in the same tint, the chip's group in the 50 tint.

| Name | Evokes | Base (500) |
|---|---|---|
| red | Super Famicom A button | `#D7263D` |
| yellow | Super Famicom B button | `#F2B21C` |
| blue | Super Famicom X button | `#2D5FC4` |
| green | Super Famicom Y button | `#17874A` |
| purple | SNES (North America) A/B buttons | `#4F3C93` |
| lavender | SNES (North America) X/Y buttons | `#9C8FD6` |
| maroon | Famicom red/maroon trim | `#8E1F2F` |
| gold | Famicom gold lettering | `#E3B341` |
| vermilion | an alert color for refused and failed paths, not a console color | `#F26B2D` |
| gray | SNES Start/Select and console grays | `#8E8D98` |
| orange | the current release: a highlight, not a subject (maintainer, 2026-12-20) | `#F5891F` |

| Color | 50 | 200 | 300 | 500 | 700 | 900 | text on 500 |
|---|---|---|---|---|---|---|---|
| red | `#F9E1E4` | `#EEA4AE` | `#E36777` | `#D7263D` | `#851826` | `#471922` | white |
| yellow | `#FDF4DF` | `#FADFA0` | `#F6C960` | `#F2B21C` | `#7E5D0F` | `#4E3D1A` | INK |
| blue | `#E2E9F7` | `#A7BCE6` | `#6C8FD6` | `#2D5FC4` | `#1C3B7A` | `#1A2845` | white |
| green | `#DFEEE6` | `#9ECDB3` | `#5DAB80` | `#17874A` | `#0E542E` | `#153226` | white |
| purple | `#E6E4F0` | `#B5ADD2` | `#8476B3` | `#4F3C93` | `#31255B` | `#231E39` | white |
| lavender | `#F1EFF9` | `#D5D0EE` | `#BAB1E2` | `#9C8FD6` | `#5C547E` | `#37344A` | INK |
| maroon | `#EFE0E2` | `#D0A1A8` | `#B0626D` | `#8E1F2F` | `#58131D` | `#34171F` | white |
| gold | `#FBF4E4` | `#F3DFAF` | `#EBCA7A` | `#E3B341` | `#785F22` | `#4A3D23` | INK |
| vermilion | `#FDEAE2` | `#FAC1A7` | `#F6976C` | `#F26B2D` | `#8C3E1A` | `#4E2B1E` | INK |
| gray | `#EFEFF1` | `#D0CFD4` | `#B0AFB7` | `#8E8D98` | `#58575E` | `#34333A` | INK |
| orange | `#FEEEE0` | `#FBCDA1` | `#F8AC62` | `#F5891F` | not used (reads brown) | not used | INK |

**The subject box fill.** A box drawn as a subject takes one fill step deeper than the 200 tint,
chosen by eye on the blueprint blue so the hues look equally strong and none drifts toward brown
(palette `BOX`, maintainer 2026-12-20; the swatch sheet is in the v3.8.0 review notes). Its title is
in the hue's darkest shade (or INK, or WHITE on the wine maroon), its body text INK:

| Subject | Box fill | Border on the blue | Title | Body |
|---|---|---|---|---|
| CPU red | `#E98592` | red 500 `#D7263D` | red 900 `#471922` | INK |
| PPU blue | `#89A5DE` | blue 500 `#2D5FC4` | blue 900 `#1A2845` | INK |
| APU green | `#7DBC9A` | green 500 `#17874A` | green 900 `#153226` | INK |
| cartridge yellow | `#F6C960` | yellow 500 `#F2B21C` | INK | INK |
| bus lavender | `#BAB1E2` | lavender 500 `#9C8FD6` | lavender 900 `#37344A` | INK |
| frontend purple | `#A092D3` | purple 500 `#4F3C93` | purple 900 `#231E39` | INK |
| service gold | `#EFD495` | gold 500 `#E3B341` | INK | INK |
| MiSTer maroon | `#A3334A` (a deep Famicom wine) | maroon 200 `#D0A1A8` | WHITE | WHITE |
| release orange | `#F9BD82` | orange 500 `#F5891F` | INK | INK |

**Fills allowed on the blueprint blue: the 50 tint (subject panels and groups), the subject box fill
(below) and 500** (500 only for the pad's buttons and status badges).
700 and 900 are never a fill on the blue: a darkened yellow, red, gold or vermilion reads as brown,
olive or mud there. 700 is a text color (titles on a tint, labels on paper); 900 is unused on the blue.

### Neutrals

| Name | Hex | Use |
|---|---|---|
| BLUEPRINT | `#0F2F57` | the blueprint ground: the agy blueprints' own blue, kept |
| BLUEPRINT_PANEL | `#163D6E` | a navy panel fill as the agy drawings drew it (for contrast checks) |
| grid | `#E8EEF6` at 7 % and 14 % opacity | blueprint grid lines (kept as drawn) |
| WHITE | `#FFFFFF` | primary text and lines on a blueprint |
| LIGHT_SOFT | `#D3D8E0` | secondary text on a blueprint (a shade of white) |
| PAPER | `#F8F9FB` | background of plots and Graphviz graphs, Mermaid edge labels (a cool white) |
| INK | `#24242B` | text on light backgrounds and on tints |
| INK_SOFT | `#55545E` | secondary text and axes on light backgrounds |

### The blueprint blue ramp

A box that carries no subject color is not the same blue as the ground: it gets lighter with its
nesting depth, so ground, panel, box and leaf read at a glance. Subject-colored boxes keep their tints.

| Step | Hex | Used for | Text on it |
|---|---|---|---|
| 0 | `#0F2F57` | the ground (unchanged, with its grid) | WHITE, LIGHT_SOFT |
| 1 | `#1A4475` | a panel on the ground, a header bar on the ground | WHITE, LIGHT_SOFT |
| 2 | `#2B5D96` | a box inside a panel, a panel's header bar | WHITE, LIGHT_SOFT |
| 3 | `#BFE3F7` | a small leaf box or chip (up to 4.5 % of the drawing, at most 520 px wide): a sky baby blue | INK only |
| 4 | `#E8F5FC` | a leaf inside a leaf, an alternate table row | INK only |

Steps 3 and 4 lean cyan (they were `#A9C6EA` and `#D8E6F7` until 2026-12-20), so a neutral leaf never
reads as a PPU box: `#A9C6EA` was ΔE 5 from the PPU tint. **The same kind of element takes the same
step in every figure:** panels, title bands, title-block frames, legends, notes, big inset areas and
rows wider than 520 px take step 1 or 2; the pale steps 3 and 4 are only for small leaves and chips.
Where size alone cannot tell a role, `recolor_blueprint.py` records the decision per figure
(`BLUE_STEPS`).

Text color on a step is picked by contrast (`palette.blue_text`): white on 0 to 2, INK on 3 and 4.
INK_SOFT is not used on step 3 (4.2:1). A darkened subject fill an earlier drawing carried (a 700 or
900 step) becomes step 1 or 2.

## Subjects

One color per subject, in every figure: every box, chip drawing, pin, arrow from it and short label
that names it.

| Subject | Color | Notes |
|---|---|---|
| CPU (6502 core, 2A03 CPU side, CPU registers) | red | Super Famicom A |
| PPU (2C02, video, palettes, nametables, OAM, shaders, HD packs) | blue | Super Famicom X |
| APU (2A03 audio, channels, mixer, audio output) | green | Super Famicom Y |
| Cartridge and mapper (PRG/CHR, boards, mapper IRQs, expansion chips on the cart) | yellow | Super Famicom B |
| Bus, master clock, scheduler, timing, `rustynes-core` | lavender | SNES X/Y |
| Frontends, hosts and platforms (desktop, web, libretro, Android, iOS) | purple | SNES A/B |
| Hosted service and network (Cloudflare Worker, netplay, relays, RetroAchievements) | gold | Famicom gold |
| MiSTer, FPGA, RTL, co-simulation | maroon | Famicom maroon |
| Refused, failed, error paths | vermilion | dashed and never filled (the dash means "refused"), with a cross or warning mark where one fits |
| Structure, tools, secondary items | gray | SNES grays |

A crate keeps its subject in every figure: `rustynes-cpu` red, `rustynes-ppu`, `rustynes-gfx-shaders`
and `rustynes-hdpack` blue, `rustynes-apu` green, `rustynes-mappers` yellow, `rustynes-core` lavender,
`rustynes-netplay`, `rustynes-ra` and `rustynes-cheevos` gold, the hosts purple, `rustynes-cosim`
maroon, the other tools gray.

Only a real refusal takes the refused style: "a recording of another epoch is not refused: it is raced
and checked" and "the ghost stops at the first mismatch" are not refusals, and neither is a test that
reports pass or fail or a decision to reject a change.

**Status marks.** Where a figure marks a result rather than a subject, a small badge carries it: a check
mark in green for checked, byte-identical or adopted; a cross or warning mark in vermilion for refused,
failed or not yet verified. The drawings' generic amber highlight is not a subject and becomes white.

**Release codenames** are written one way in every figure, as README blueprint 1 writes them: the
version as drawn, then the codename **bold** in straight double quotes (v3.8.0 **"Slipstream"**), in
roadmaps, history lists, title strips, title blocks, timelines and plot labels. `chrome_fixes.py`
bolds every quoted codename it finds (`bold_codenames`, the names read from CHANGELOG.md's headings).

**Checklists.** A checked item in a blueprint checklist (a feature set) is an 11 px green 500 square
(`#17874A`, `rx 1.5`, a green 300 1 px border) with a bold WHITE check: a 2.2 px stroke with round caps
and joins. It reads on the blueprint blue and at README width, where the drawings' thin light checks on
light boxes did not (maintainer, 2026-12-20). An unchecked box stays as drawn. `chrome_fixes.py`
applies it (`bold_checks`).

**The current release** (v3.8.0 in a roadmap, a ladder, a release history or a release legend) is
drawn as README blueprint 1 draws it, in every figure of both repositories: a step-2 cell (`#2B5D96`)
with a 2 px WHITE border and light text, which stands out against the light step-3 cells around it,
and a CURRENT badge in the release orange (fill `#F9BD82`, border orange 500 `#F5891F`, INK text). A
row with no room for a badge (a history list) carries a 4 px orange 500 bar at its left edge instead.
In plots and Mermaid the current release is orange (`release` class; plots per "Plots"). Gold stays
the service subject only.

**Subject panels and neutral panels.** A panel is never drawn navy with a colored border and a
colored title (the "header-on-blue" pattern). Each panel is one of two kinds:

| Kind | Fill | Border | Header | Body text |
|---|---|---|---|---|
| Subject panel: the figure's own subject (at most one or two per figure) | subject 50 | subject 500, 1.5 px | a bar in the subject's box fill, title in its box-title color | INK; a neutral leaf inside is WHITE with a gray 500 1 px border |
| Subject group: a chip with its parts, or a group of one subject | subject 50 | subject 500, 1.5 px | title in the subject's 700 | INK |
| Neutral panel: a concept, or several subjects | step 1 | WHITE 1.2 px | a step-2 bar, WHITE title | WHITE |

All other large boxes stay neutral so the navy keeps its share of the drawing (the 60-30-10 rule).
`recolor_blueprint.py` names each figure's subject panels (`SUBJECT_PANELS`) and subject groups
(`SUBJECT_GROUPS`).

**Controllers.** An on-screen NES pad in a wireframe is drawn in the palette: the body light gray (gray
200, gray 500 edge), the d-pad and its keys the darkest gray (gray 900), Select, Start and the menu pill
the Start/Select gray (gray 700, white text), and **A and B both red** (red 500, white text), as on an
NES pad; labels printed on the body are INK.

Figures are designed for full color vision (maintainer decision, 2026-12-20): color alone may tell
series and subjects apart. A line style or hatching is used only where it means something itself
(a refused path is dashed; a range "by game" is hatched); text contrast for legibility still applies.

## Which step for what

| Element | Light figures (plots, Graphviz, Mermaid) | Blueprints (on the blueprint blue) |
|---|---|---|
| Background | PAPER (opaque) | BLUEPRINT with its grid (kept) |
| A box drawn as the subject (a chip, a tile, a crate, a leaf box up to 4.5 % of the drawing) | Mermaid: the box fill (`BOX`), its border and title color; Graphviz: fill 50, border `LIGHT_LINE`, INK | the box fill (`BOX`), border 500 at 1.5 px, **title in the box-title color**, body text INK |
| A small group of such boxes (a chip with its parts) | cluster or subgraph: fill 50, border 500 | fill 50, border 500, title 700, body INK |
| A large panel | cluster border `LIGHT_LINE` | a subject panel or a neutral panel (above) |
| Lines, pins and arrows from a subject's box | 500, or 700 where 500 is under 3:1 (`LIGHT_LINE`) | `DARK_LINE`: 500, else 300, else 200, the first that reaches 3:1 on both blues |
| Colored text on the ground | 700 | `BLUE_TEXT`: 500, else 300, else 200, the first that reaches 4.5:1 on both blues |
| Body text | INK | WHITE |
| Secondary text | INK_SOFT | LIGHT_SOFT |

`DARK_LINE` and `BLUE_TEXT` are computed in `palette.py`; on the blue, red lines are the 300 tint
`#E36777` and red text the 200 tint, because the saturated red reads at only 2.7:1 there.

## Typography

### Fonts

| Stack | Fonts, in order | Used for |
|---|---|---|
| `FONT_SANS` | DejaVu Sans, Verdana, Bitstream Vera Sans, sans-serif | all text by default |
| `FONT_SANS_CONDENSED` | DejaVu Sans Condensed, Arial Narrow, DejaVu Sans, sans-serif | only in a blueprint whose layout was drawn for it |
| `FONT_MONO` | DejaVu Sans Mono, Menlo, Consolas, Liberation Mono, monospace | addresses, hex values, register and bit names, code, file names |

DejaVu is free (the Bitstream Vera license plus public-domain changes, a permissive license like the
OFL), ships with most Linux systems and with matplotlib, and has a large x-height and open counters,
which keep small labels legible. Verdana, which Windows and macOS ship, has nearly the same proportions,
so an SVG that a browser draws with the fallback keeps its layout. Mermaid diagrams take `FONT_SANS`
too since v3.8.1: their renders are measured in it (an init directive refused the comma-separated
stack, so the inline blocks had Mermaid's own, "trebuchet ms", verdana, arial; the renderer's
configuration file takes it).

**Where the scripts find the files.** `chrome_fixes.py` and `check_alignment.py` measure text with the
DejaVu TrueType files, found by `palette.font_file()`: `$RUSTYNES_FONT_DIR` first, then fontconfig
(`fc-list`), then the folders Arch, Debian, Fedora, Alpine and macOS use. A missing file stops the run
with the places it looked, rather than measuring with another font (install `fonts-dejavu-core` and
`fonts-dejavu-extra` on Debian or Ubuntu).

**Not embedded, not outlined.** GitHub shows an SVG with whatever fonts the viewer has. Embedding
DejaVu Sans would add several hundred kilobytes to each figure (over the 300 KB budget), and outlining
text into paths would make it unsearchable and unreadable to screen readers. The blueprints and
wireframes are displayed as PNGs rendered here, so their type is fixed anyway; the SVG figures rely on
the stack.

**Regular width first.** Regular-width sans reads faster than condensed at small sizes (the Nielsen
Norman Group measured 11 % more reading time for condensed text), so new figures use `FONT_SANS`.
Existing blueprints drawn in DejaVu Sans Condensed keep it: switching to the wider face would push
labels into borders, and text size and layout stay as they are.

### Roles

Sizes are not part of this table: no figure's text gets larger or smaller in a restyle. Weight, style,
case, spacing and color are what the roles fix.

| Role | Font | Weight and style | Case and wording | Color (blueprint / light figure) |
|---|---|---|---|---|
| Figure title | sans | bold | UPPERCASE, letter-spacing 1-2 px | WHITE / INK |
| Figure subtitle (version, codename) | sans | regular | as written | LIGHT_SOFT / INK_SOFT |
| Section or panel header | sans | bold | **title case** | WHITE, or `BLUE_TEXT` of its subject / INK |
| Box title (a chip, a thread, a crate), table header, legend entry | sans | bold | **title case**; no leading "the" on a short name ("PPU", not "the PPU"); CPU and NES in capitals; RustyNES spelled so | the subject's 700 on its tint / INK |
| Plot title, axis title, legend label; Graphviz cluster and node names; Mermaid node names and subgraph titles | sans | as the tool draws them | **title case** | INK |
| Body label | sans | regular | as written | INK on a tint, WHITE on the blue / INK |
| Numbers in running text and on axes | sans, tabular figures | regular | as written | as body |
| Addresses, hex, register and bit names, code, crate names | mono where it fits | regular (bold only as a box title) | as written, never re-cased (`rustynes-cpu`, `Cpu::step`, `tb/regress.sh`) | as body or title |
| Notes, asides, "not to scale", sources | sans | italic | as written | LIGHT_SOFT / INK_SOFT |
| Color key | sans | regular, swatch then name | title case ("CPU", "Cartridge", "MiSTer") | LIGHT_SOFT, or INK on a light step / INK_SOFT |
| Title block (drawing number, revision, date) | sans names, mono identifiers | names bold, values regular | UPPERCASE names | LIGHT_SOFT names, WHITE values |
| Refused or failed label | sans | bold | as written | vermilion `BLUE_TEXT` / vermilion 700 |

**Title case** is Chicago style: every major word capitalized; articles, coordinating conjunctions and
prepositions (a, an, the, and, or, nor, but, of, to, in, on, at, by, for, per, vs, as, via, from, into,
onto, over, with) lowercase unless first, last or first after a colon; both parts of a hyphenated word
capitalized ("Open-Bus Latch", "Power-On") unless the second is an article, a conjunction or of, to,
by, per, vs. Untouched: acronyms and names as written (NES, PPU, CHR, OAM, DMC, IRQ, NMI, RAM, ROM,
MMC3, VRC7, FDS, EPSM, MiSTer, RustyNES, iOS, macOS, wgpu, egui, cpal, libretro), code and identifiers
(`Cpu::step`, `SystemBus::cycle`, `rustynes-core`, `$2000`, `.rnm`), numbers and units (2 KiB, 21.477272
MHz, ms), file names, quoted text and wireframe UI strings, which match the apps' real text. A slot
that holds a sentence (a verb, a comma, a full stop, or more than seven words) keeps sentence case, and
so does a parenthetical that reads as one. Examples: "Cycle Counter", "Open-Bus Latch", "DMA Engine",
"2 KiB Work RAM", "Frame Counter (NTSC CPU Cycles)". Body text in boxes, notes and captions keep
sentence case. The documents' own Markdown headings are not changed (their anchors depend on them).

`recolor_blueprint.py` applies the wording to box titles, bold texts, legend entries and the figure
title (an ALL CAPS title keeps its style), printing every change; `apply_mermaid_style.py` to node names
and subgraph titles (`--titles-only` for blocks styled by hand); the plot scripts and `.dot` files
carry the title-cased strings. `check_title_case.py` reports 0 failures over every figure. Plots
follow the same roles: the axes title is bold, axis and tick labels regular INK, the legend regular INK,
notes INK_SOFT.

### Sources

- Datawrapper, [Which fonts to use for your charts and tables](https://datawrapper.de/blog/fonts-for-data-visualization):
  sans-serif for chart text; lining, tabular figures for numbers.
- data.europa.eu data visualisation guide,
  [fonts for numbers](https://data.europa.eu/apps/data-visualisation-guide/fonts-for-numbers) and
  [small fonts](https://data.europa.eu/apps/data-visualisation-guide/small-fonts): tabular figures; a
  large x-height for small sizes.
- Nielsen Norman Group, [Glanceable fonts](https://www.nngroup.com/articles/glanceable-fonts/):
  regular width read faster than condensed.
- ONS service manual,
  [data visualisation typography](https://service-manual.ons.gov.uk/data-visualisation/build-specifications/typography):
  distinct, consistent styles for titles, axis labels, annotations and direct labels.
- ISO 3098 (technical product documentation, lettering) is the engineering-drawing lettering standard
  that the blueprints' uppercase titles and title blocks echo; this guide does not claim conformance.

## Blueprints, illustrations and wireframes

**Rebuilding them.** Each one's agy original (as drawn, before the palette pass) is kept as
`src/<name>-agy.svg` and listed with its built SVG in `docs/images/blueprints.txt`.
`docs/images/build_blueprints.sh` copies every original over its built SVG, runs
`recolor_blueprint.py`, `chrome_fixes.py`, `wireframe_fixes.py` and `align_text.py`, and re-renders
the PNG at its committed size; a clean `git status` afterwards means every figure was reproduced byte
for byte. Change a figure by changing its original or a script, never by editing the built SVG alone.

**The originals are inputs, not the record.** An agy original keeps the numbers, versions and dates
it was drawn with (v3.8.0 for most); the built SVG and its PNG, after the scripts, are what the
documents show and what is kept current. A number in an original is current only as far as the
built figure repeats it, so read figures from the built file, never from `src/*-agy.svg` (nor from
`netplay-session/src/rollback-spectate.agy-original.svg`, an earlier draft kept beside the original).

The agy blueprints, concept illustrations and wireframes **keep the blueprint blue** (`#0F2F57`, with
its lighter blue grid). One file then reads the same in GitHub's light and dark modes: an opaque blue
card, as the plots are opaque white cards, so no light/dark variants are needed. The palette sits on
top of the blue for subjects, accents and text. A blue subject (the PPU) is told from the ground by its
200 tint and 500 border, never by a dark blue fill.

**Color key.** A blueprint that uses two or more subject colors carries a small key: a row of 12 x 12
swatches in the subject box fill with a 1 px border in the subject's border color (refused: dashed,
unfilled), labelled in 11 px LIGHT_SOFT (INK where it sits on a light fill) with the subject names it
uses, only those, in the title band or another empty area, never over a label or a line. Wireframes
carry none.

### Blueprint chrome

The reference is `architecture/`'s four blueprints; `chrome_fixes.py` applies it.

| Element | Value |
|---|---|
| Ground | BLUEPRINT `#0F2F57`, opaque; nothing darker (`#0B2444` and `#0B2A4A` became `#0F2F57`) |
| Minor grid | 20 px pattern, `#E8EEF6` lines at 7 % opacity, 0.5 px |
| Major grid | 100 px pattern, `#E8EEF6` lines at 14 % opacity, 0.8 px; no third grid, no opaque grid colors |
| Outer frame | two WHITE rules (README blueprint 1: 2 px at 12, 0.8 px at 70 % at 18); no ruler ticks, crop or registration marks, colored frames or edge stripes |
| Title band | at the top, the full inner width, step 1 with a WHITE border; title, subtitle and the color key in it |
| Panel | step 1, WHITE 1.2 px border, header bar step 2 with a WHITE Title Case title (or a subject panel) |
| Box inside a panel | step 2, WHITE 1.1 px border, WHITE text |
| Leaf box or chip | step 3, WHITE 1 px border, INK text |

### Title block

Every blueprint, concept drawing and wireframe has exactly one title block, and the drawing number
appears only there. The reference is README blueprint 1's title strip and the block in
`mister/mister-blueprint.svg`:

| Part | Value |
|---|---|
| Position | bottom right, inside the frame; where the drawing has no room there, the compact block at the right end of the title band (the color key moves left of it) |
| Frame | step 1 `#1A4475`, WHITE 2 px border |
| Header bar | 24 px, step 2 `#2B5D96`, "TITLE BLOCK" 12.5 px bold, letter-spacing 1 px, WHITE |
| Cells | step 1, parted by WHITE 1.1 px rules |
| Labels | UPPERCASE, 11 px (9.5 px in the compact block), letter-spacing 1 px, LIGHT_SOFT, top left at an 11 px inset |
| Values | bold WHITE below the label: the drawing title 14 px (wrapped, Title Case; a wrapped line does not re-capitalize its first word), the drawing number in DejaVu Sans Mono |
| Fields | DRAWING (the title), PROJECT (RustyNES), DRAWING NO, VERSION (v3.8.0 "Slipstream"), DATE, LICENSE (GPL-3.0-only; the sibling's drawings GPL-3.0-or-later), STATUS and TYPE where the block has room |
| Compact block | one row of cells (PROJECT, DRAWING NO, VERSION, DATE, LICENSE), the same colors |
| Title strip | README blueprints 1 and 2 and the sibling's strips: one row of PROJECT, VERSION, STATUS, LICENSE, DATE, the drawing number on the line under it (v3.8.1: blueprint 1's APPROVED cell, which held the date, is DATE; one field set in both repositories) |

Where a block is too small for every row, `chrome_fixes.py` drops STATUS first, then puts the drawing
number beside the title, then uses 13 or 12 px values; never smaller.

**Drawing numbers** (`RNE-<AREA>-NNN`, unique across both repositories):

| Number | Drawing |
|---|---|
| RNE-ARCH-001 | README blueprint 1 (`images/src/RustyNES_Arch-Blueprint_1-v2.svg`; its title strip is its title block) |
| RNE-ARCH-002 | README blueprint 2 |
| RNE-ARCH-003 | `architecture/src/architecture-blueprint.svg` |
| RNE-ARCH-004 | `architecture/src/layers-blueprint.svg` |
| RNE-BUS-001 | `architecture/src/bus-blueprint.svg` |
| RNE-DATA-001 | `architecture/src/datapaths-blueprint.svg` |
| RNE-CPU-001 | `cpu-6502/src/cpu-blueprint.svg` |
| RNE-PPU-001 | `ppu-2c02/src/ppu-blueprint.svg` |
| RNE-APU-001 | `apu-2a03/src/apu-blueprint.svg` |
| RNE-MAP-001 | `mappers/src/mapper-blueprint.svg` |
| RNE-SCHED-001 | `scheduler/src/scheduler-blueprint.svg` (reserved: no room for a block yet) |
| RNE-PERF-001 | `performance/src/performance-blueprint.svg` |
| RNE-FE-001 | `frontend/src/frontend-blueprint.svg` |
| RNE-UI-001 to RNE-UI-006 | the wireframes: android, desktop, ios, libretro, mister, web (`frontend/src/*-layout.svg`) |
| RNE-COSIM-001 | `modern-features/src/cosim-blueprint.svg` |
| RNE-GHOST-001 | `modern-features/src/ghost-blueprint.svg` |
| RNE-HOST-001 | `modern-features/src/hosted-blueprint.svg` |
| RNE-MOB-001 | `android/shared-core.svg` |
| RNE-LENS-001 | `divergence-lens/divergence-lens-concept.svg` |
| RNE-HAZ-001 | `hazards/hazard-finder-concept.svg` |
| RNE-TOOLS-001 | `tool-paths/tool-paths-blueprint.svg` |
| RNE-NET-001 | `netplay-session/rollback-spectate.svg` |
| RNE-MISTER-001 | `mister/mister-blueprint.svg` (the oracle's MiSTer summary) |
| RNE-MISTER-002 to -005 | the sibling repository's drawings (its own list) |
| RNE-REL-001 | `to-dos/images/src/release-lines-blueprint.svg` |

**Exceptions to the band and the block (v3.8.1, `T-FIG-REDRAW-381`).** Adding a title band or a
title block to these would mean moving or shrinking the drawn content, which the recolor rule below
forbids ("its layout stays as it is"); each keeps what it has until it is redrawn from a new original:

| Figure | What it lacks | Why |
|---|---|---|
| cpu, apu, mapper, rollback-spectate, divergence-lens, hazard-finder | a title band (2.1) | content starts at the top edge; the title is in the title block |
| mister-blueprint | a band title at the band's size | its band title is 12.5 px in the band's fill and position (ART-DIRECTION 1240-1241) |
| scheduler | a title block (RNE-SCHED-001 reserved) | the band holds title, subtitle and key, the lower right is full, and "One Counter" has no room in the Clocks panel to give its place up |
| android, ios, libretro, mister and web layouts | a title block | the lower right is full and the band is under 56 px or already holds content |
| cpu, tool-paths, divergence-lens | 16 px between block and frame (2.3) | the drawings leave 8 px; the block is held 8 px inside a frame at 20 px |
| mapper | the arrow legend merged into the band key | no band; the legend sits above the title block on step 1, where its WHITE arrows read |
| divergence-lens | Desktop App as a leaf in the band | no band; it stays a purple box |
| mister-layout | a maroon "MiSTer" swatch | wireframes carry no color key (see "Color key") |

### Lines, corners, spacing

| Role | Weight |
|---|---|
| Outer frame | 2 and 0.8 px |
| Title-block frame | 2 px |
| Panel border | 1.2 px |
| Subject box border | 1.5 px |
| Neutral leaf border | 1 px |
| Connector | 1.2 px; an emphasized data path 2 px, never more |

**Arrowheads take their line's color**, in every figure: a blueprint carries one marker per
(arrowhead shape, line color), cloned from the drawn marker (`chrome_fixes.match_markers`; ids
`<marker>--RRGGBB`), never a shared white or gray head on a colored line; `check_markers.py`
verifies every `marker-start`/`marker-end` against its line's effective stroke. Matplotlib
annotations and Graphviz edges draw the head in the line's color by construction.

Blueprint boxes are square; in wireframes UI controls take `rx 4`, pills `rx = h/2`, phone and window
frames `rx 12`. The base spacing unit is 8 px. A `6 3` dash means refused only (vermilion, never
filled); a `5 4` dash in WHITE or LIGHT_SOFT means an optional boundary or one outside the workspace;
a dash never stands for "not refused" or for a note.

### Wireframes

- **The game picture** is a screen: an INK `#24242B` rectangle with its label in LIGHT_SOFT, at 16:15,
  8:7 where the app crops overscan, or 4:3 on the MiSTer; the rest of its area is step 1, the egui
  canvas.
- **The NES pad**: 2.32:1, body gray 200 with a gray 500 edge, a gray 900 faceplate, a black d-pad
  cross, three gray 500 stripes over a gray 300 Select/Start well with two gray 700 pills, and B and A
  as red 500 circles, level, on gray 200 wells, their labels below in WHITE. No logo or lettering
  style.
- **The Power Pad** (side B): a `#A9A9A7` mat with a gray 700 edge, a black stripe behind each row,
  twelve numbered circles, columns 1-2 `#2192C6` and 3-4 `#CF302C` (the mat's real colors, used only
  here), each with a 2 px black offset shadow.
- **Window controls** are macOS's: 12 px circles 8 px apart, `#FF5F57`, `#FEBC2E`, `#28C840` with
  0.5 px rims `#E0443E`, `#DEA123`, `#1AAB29`.
- The app's own accent states (a selected tab or field) take the purple box fill with a purple 500
  border; settings tabs are UI, not subjects, so they are WHITE. Disabled items are LIGHT_SOFT at full
  opacity, never lowered opacity.

When a figure is recolored, its layout stays as it is; fills, strokes, type colors and box-title
wording change (a label may move only to fix a crossing).

## Plots (matplotlib)

Every plotting script loads `palette.py` from `docs/images/`, calls `apply_matplotlib_style(<salt>)`
and saves a light and a dark version (`save_light_dark`; see "Light and dark versions").

- **Subject series** keep their subject 500: CPU red, PPU blue, APU green, mapper yellow, bus
  lavender; a measure of the whole emulator takes SNES purple. Where a reference or documented value
  sits beside ours, the reference takes gray 300 `#B0AFB7` with a gray 500 edge and ours the subject 500.
- **Release comparisons** (an old release against the current one), in every plot of both
  repositories: previous release orange 200 `#FBCDA1`, current release orange 500 `#F5891F`, both
  with a 0.6 px INK edge. Gold is the service subject only.
- **Pairs that may sit side by side:** any two subject 500s; a 500 with its own 200; orange with blue,
  purple or green; gray 300 with any 500 except maroon. **Not:** gray next to maroon or next to any
  700 (dull); two pale tints with no 500 between them; yellow next to gold or orange; any 700 or 900
  as a fill larger than a marker (it reads brown, olive or mud); vermilion for anything but a failure
  or refusal (reference lines are gray 700, dashed).
- **Release-progress series** (one count per release, ending in the current release's orange 500
  point): the series takes SNES purple, even when it counts one subject, because that subject's
  color may not sit next to the orange (yellow mapper families). `mapper-families` and
  `accuracycoin-catalog` both draw this way. (The v3.8.1 figures pass proposed an exception keeping
  the yellow line; the maintainer declined it on 2026-12-21, S5.12.)
- **Large areas** (a bar spanning most of the axis, a timeline band) use the 200 tint with INK text;
  the 500 is for accents: a marker, a short bar, an outline.
- **Annotations** are INK_SOFT at 9-10 pt; a label that names a distant point gets a gray 500 leader.
- **Titles** are bold INK in Title Case, centred over the axes, or over the figure with
  `fig.suptitle` when the y labels are long; never flush against an edge.
- Orange 500 is 2.35:1 on PAPER, so on a light plot it is only an area or marker fill, always with an
  INK edge, never text or a thin line.

## Graphviz

Graphs use `bgcolor="#F8F9FB"` (PAPER), `fontname="DejaVu Sans"`, node `fillcolor` step 50 of the
subject, `color` its `LIGHT_LINE`, `fontcolor` INK; clusters use the subject's line color for the border
and INK or that color for the label, solid (a dash marks only what is outside the workspace); edges
gray 500 (`#8E8D98`); a bold Title Case graph label. `render_graphs.py` writes the light and the dark
SVG from each `.dot`.

## Mermaid

Since v3.8.1 (`T-DOCS-MERMAID-IMAGES`) a diagram is never an inline ```` ```mermaid ```` block.
GitHub draws such a block in its own frame and ignores the diagram's background, so it could not
follow the page theme the way the plots do: a white box sat on GitHub's dark pages. Each diagram is
a source, `docs/images/<document>/<name>.mmd`, rendered by [`render_mermaid.py`](render_mermaid.py)
to `<name>-light.svg` and `<name>-dark.svg` beside it and embedded with the same one-line
`<picture>` as the plots ("Light and dark versions"), under an HTML comment that names the source.
`render_mermaid.py --check` (the `mermaid` job in CI) renders every source again and fails on any
SVG that differs from its commit, a source no `<picture>` embeds by a path that resolves from its
document, a rendered pair whose source is gone, a render wider than 830 px or missing from
`REUSE.toml`'s embedded-font annotation, or a living Markdown file that still holds an
inline block (the frozen trees, `docs/archive/`, `to-dos/archive/` and `to-dos/plans/`, are not
read).

- **The source carries no init directive, front matter or `classDef`** (the render refuses one).
  `render_mermaid.py` gives it the theme through the
  renderer's configuration file: theme `base`, the classic look (Mermaid 12 otherwise draws `neo`,
  with drop shadows), the `themeVariables` below, the flowchart spacing
  `{"nodeSpacing": 40, "rankSpacing": 48, "padding": 12, "wrappingWidth": 280, "curve": "basis"}`,
  and `FONT_SANS` (a configuration file takes the comma-separated stack an init directive refused).
  A diagram's own options go on a `%% config: {...}` comment line in its source (a wider
  `wrappingWidth`, say) and win. 280 is the 220 of the inline blocks scaled for DejaVu Sans, about a
  quarter wider than the `trebuchet ms` GitHub measured in: at 220 a line written to fit broke in two.
- **The eleven classes are added at render time**, so they are defined once, in
  `apply_mermaid_style.classdefs()`; a source holds only its `class` and `style` lines, which
  `apply_mermaid_style.py` writes (run it with no argument for every source, `--check` to change
  nothing).
- **The dark version is the same source with its colors mapped**, not a second drawing: every color
  in the theme and on a `style`, `classDef`, `linkStyle` or `rect rgb()` line goes through
  `palette.MERMAID_DARK_MAP`, except on a line whose fill is a pastel box (a subject box fill, a 200
  or 300 tint, a light 500, WHITE; `palette.MERMAID_KEEP_FILLS`), which keeps its fill and text, as
  the plots keep their tints, while its border maps, since it sits against the ground (the wine
  MiSTer box's maroon 700 would be 1.08:1 on the dark ground). A value that is not a 6-digit hex on
  such a line (a 3- or 8-digit hex, `rgb()`, a named color) stops the run. PAPER becomes the dark ground, INK `DARK_INK`, gray 50 `DARK_PANEL`,
  a 50 tint the dark ramp's 50 band, a 500, 700 or 900 the dark ramp's step. A color in neither table
  stops the run.
- **The dark ground is `#212830`** (`palette.MERMAID_DARK`), GitHub's darker gray, not the plots'
  `#262C36`: a deliberate exception for the Mermaid diagrams only (maintainer, 2026-12-21). Edge
  labels, group backgrounds and the canvas all take it, so no label box shows on the dark page. Its
  pairs are in the Contrast table (`mermaid dark:`).
- **The renderer is pinned** in [`mermaid-cli/package-lock.json`](mermaid-cli/package-lock.json):
  `@mermaid-js/mermaid-cli` 12.2.0 with Mermaid 12.3.0 (an `overrides` entry), and the headless
  Chrome its Puppeteer 25.19.0 pins (158.0.8127.88). Install with `npm ci --prefix
  docs/images/mermaid-cli --ignore-scripts` and `docs/images/mermaid-cli/node_modules/.bin/puppeteer
  browsers install chrome-headless-shell`; `render_mermaid.py` refuses another Mermaid version. The
  font is pinned as well: `python3 docs/images/embed_font.py --fetch` downloads the upstream DejaVu
  2.37 release into `mermaid-cli/fonts/` (checked by SHA-256), and
  [`mermaid-cli/fonts.conf`](mermaid-cli/fonts.conf) makes those four faces the only fonts the
  renderer sees, so the text is measured in the outlines each SVG then embeds, on any Linux
  machine. (Chrome reads fontconfig on Linux only; CI renders on Linux. The machine's own DejaVu is
  not used: Arch ships a later snapshot whose bytes differ from Ubuntu's.)
  `pip install --require-hashes -r docs/images/requirements.txt` installs the pinned fontTools and
  Brotli, each checked by SHA-256. The rendering settings that change a text's measured box also come from that file (unhinted,
  greyscale), not the machine: with Ubuntu's default hinting the CPU-cycle sequence diagram came
  out 14 px taller on the CI runner. A render that takes over 180 s is given up and named. Two renders on one machine are byte for
  byte the same: each SVG's id is fixed (`<document>-<name>-<theme>`), rough.js, which Mermaid 12 uses
  for some shapes (the stadium), is seeded (`handDrawnSeed`: unseeded, the netplay tick's two
  stadiums came out different on every render), and the script replaces only
  Mermaid's `width="100%"` with the drawing's pixel size (so GitHub shows it at its size instead of
  stretching it to the column) and strips trailing spaces.
- **The font is embedded** (v3.8.1, `T-DOCS-MERMAID-FONTS`), so a label has the metrics it was
  laid out with in any viewer. [`embed_font.py`](embed_font.py) adds to each SVG's `<style>` one
  `@font-face` per face the diagram draws: a WOFF2 subset of DejaVu Sans holding only its glyphs,
  base64 in a `data:` URL, about 7 KB a face. The bold face is added only where a label is bold (a
  `<b>`, or a state diagram's state titles), the oblique only where one is oblique;
  [`mermaid-cli/glyphs.mjs`](mermaid-cli/glyphs.mjs) reads which characters each face draws from
  the computed style of every text node in the pinned Chrome. The face is declared under the name
  every label asks for first, `DejaVu Sans`: a font defined by `@font-face` is matched before an
  installed font of the same name, so every rule naming the stack (Mermaid's CSS, its `style`
  attributes, a sequence diagram's `font-family` attributes) draws with the subset, and nothing
  else in the SVG is rewritten. A sequence diagram's autonumber digits, drawn in a bare
  `sans-serif`, are given the figure stack. The subset is deterministic: fontTools and Brotli are
  pinned, the `head` dates are the source font's (`recalc_timestamp` off), hinting and the
  FontForge timestamp table are dropped, and glyphs keep the source's order. Licence: DejaVu's
  Bitstream Vera licence (and its Arev twin) allows embedding a modified copy that keeps the
  notices and is not named with "Bitstream", "Vera" or "Arev", so the subset keeps the `name`
  table's copyright and licence records (IDs 0, 13, 14); `REUSE.toml` labels every render
  `GPL-3.0-or-later AND Bitstream-Vera AND LicenseRef-Arev-Fonts` (the texts are in `LICENSES/`),
  and `NOTICE` lists the font. The `foreignObject{overflow:visible}` rule stays, for a viewer that
  ignores `@font-face` in an SVG: a wider face then runs a few pixels past the text box instead of
  losing its last letters.
- **At most 830 px wide.** GitHub shows an image at its own size in its content column (about
  830-880 px beside a repository's sidebar) and scales a wider one down, text and all, so a render
  wider than 830 px fails `--check`. Narrow a diagram by breaking its labels with `<br/>` (a
  sequence diagram's participants, messages and notes set its lifeline spacing), lowering its
  `wrappingWidth`, turning a long `LR` row into `TB`, or stacking parallel branches with an
  invisible link (`A ~~~ B`). In a label written as a name (title case), keep a parenthesis
  on one line: the title-case check reads such a label line by line.
- **Labels are HTML** (`htmlLabels`, Mermaid's default, drawn in a `foreignObject`): browsers show
  them inside an `<img>`, `<br/>` and `<b>` work, and the text wraps at `wrappingWidth`. In a label,
  `#` is written `#35;` and a semicolon in a sequence diagram's message ends the statement.

The theme variables (light; `apply_mermaid_style.THEME_VARIABLES`):

```text
background #F8F9FB, primaryColor #EFEFF1, primaryBorderColor #58575E, primaryTextColor #24242B,
secondaryColor #F1EFF9, secondaryBorderColor #5C547E, tertiaryColor #FDF4DF,
tertiaryBorderColor #7E5D0F, lineColor #8E8D98, textColor #24242B, edgeLabelBackground #F8F9FB,
clusterBkg #F8F9FB, clusterBorder #58575E, titleColor #24242B, noteBkgColor #FDF4DF,
noteBorderColor #7E5D0F, noteTextColor #24242B, actorBkg #E6E4F0, actorBorder #4F3C93,
actorTextColor #24242B, actorLineColor #8E8D98, signalColor #8E8D98, signalTextColor #24242B,
labelBoxBkgColor #F1EFF9, labelBoxBorderColor #5C547E, labelTextColor #24242B,
loopTextColor #24242B, activationBkgColor #F1EFF9, activationBorderColor #5C547E,
labelBackgroundColor #F8F9FB, stateLabelColor #24242B, compositeBackground #F8F9FB,
compositeTitleBackground #EFEFF1, altBackground #EFEFF1, stateBkg #EFEFF1,
transitionColor #8E8D98, transitionLabelColor #24242B, sequenceNumberColor #25252C
```

Flowcharts and state diagrams get these eleven class definitions (the ten subjects and the
current release), added by `render_mermaid.py` to every diagram, and the source holds one `class`
line per subject naming its nodes or states. They are the blueprints' subject box fills (palette `BOX`), so a CPU node is the
same red in a diagram and in a blueprint:

```text
classDef cpu fill:#E98592,stroke:#D7263D,stroke-width:1.5px,color:#471922
classDef ppu fill:#89A5DE,stroke:#2D5FC4,stroke-width:1.5px,color:#1A2845
classDef apu fill:#7DBC9A,stroke:#17874A,stroke-width:1.5px,color:#153226
classDef cartridge fill:#F6C960,stroke:#55545E,stroke-width:1.5px,color:#24242B
classDef bus fill:#BAB1E2,stroke:#5C547E,stroke-width:1.5px,color:#37344A
classDef frontend fill:#A092D3,stroke:#4F3C93,stroke-width:1.5px,color:#231E39
classDef service fill:#EFD495,stroke:#55545E,stroke-width:1.5px,color:#24242B
classDef mister fill:#A3334A,stroke:#58131D,stroke-width:1.5px,color:#FFFFFF
classDef refused fill:#FDEAE2,stroke:#8C3E1A,stroke-width:1.5px,color:#24242B,stroke-dasharray:6 3
classDef neutral fill:#EFEFF1,stroke:#58575E,stroke-width:1.5px,color:#24242B
classDef release fill:#F9BD82,stroke:#55545E,stroke-width:1.5px,color:#24242B
```

The yellow, gold and orange borders are INK_SOFT: their 500 falls under 3:1 on PAPER and their 700
reads brown. The `refused` class's vermilion 700 is a thin line, not a fill.

The rules (ART-DIRECTION 2.8, applied 2026-12-20):

- **Every node with a subject takes a class.** The keywords pick most of them; `NODE_OVERRIDES` in
  `apply_mermaid_style.py` records the per-diagram decisions, keyed by the source's path under
  `docs/images/` (`"<document>/<name>.mmd"`). A node with no subject stays the default gray.
- **Subgraphs are areas, so they take the 50 tint, never the box fill.** A subject subgraph gets
  `style X fill:<50>,stroke:<500>,color:#24242B` (for example `fill:#F9E1E4,stroke:#D7263D` for the
  CPU); a neutral subgraph is PAPER with the gray 700 border `#58575E`.
- **Release and status.** The current release takes `release` (orange); refusals take `refused`, the
  only dashed class. An open hardware rung is `mister` with `stroke-width:2.5px`, never dashed. A
  goldens store is drawn maroon 50 (`fill:#EFE0E2,stroke:#8E1F2F`), not as a subject box
  (`NODE_STYLES`).
- **Ladder colors are the same everywhere,** in Mermaid and in the blueprints, in both repositories:
  rung 0 harness neutral, rungs 1-2 (6502) red, rung 3 (2C02) blue, rung 4 (2A03) green, rung 5
  (NROM + AccuracyCoin) yellow, rung 6 (MiSTer integration, open) maroon, rung 7 (mappers + SDRAM)
  yellow.
- **Aspect.** At GitHub's 784 px column a diagram's width-to-height ratio stays between 0.6 and 2.0,
  and its text is not scaled below about 13 px. A chain of more than five nodes is never LR: wrap it
  into TB rows, side-by-side subgraphs (`direction` inside a subgraph holds only while no edge links
  one of its nodes to the outside, so link the subgraph itself), or spread a wide fan over two ranks
  with invisible `~~~` links. Never shorten a label or shrink text to make a diagram fit.
- **Shapes by role,** one per role in every diagram: a process is a rectangle, a real yes/no
  decision a diamond, a data store a cylinder, start and end a stadium, a lock or mutex a hexagon.
- **A labelled edge stays off a tinted area.** An edge label has a box in the ground color, so on a
  subject subgraph's tint it shows as a patch: an area that holds labelled edges stays PAPER (an
  override to no subject), or the edges move outside it.
- **A layout-only wrapper** (a subgraph that only arranges a row of boxes) is drawn in the ground
  color, fill and border (`WRAPPER` in `NODE_STYLES`), so it does not read as a group.
- **Answers go on the edges.** A decision's yes and no are edge labels, not words inside the box it
  leads to; a sequence diagram's cases are full-width notes (an `alt` frame centers its label on a
  lifeline, which runs through the text).

The canvas is PAPER in the light version and `#212830` in the dark one, so edge labels, group titles
and sequence-diagram messages sit on the diagram's own ground, never on the page (the inline blocks
wrapped a sequence body in `rect rgb(248, 249, 251)` for that; the renders need no such wrapper).
Light node fills with dark text and mid-gray `#8E8D98` edges read on both grounds (edges 3.11:1 on
PAPER, 4.55:1 on `#212830`). The wine `mister` class carries WHITE text in both versions.

## Contrast

Every text/background pair the rules above allow is checked with the WCAG 2.x formula by
`python3 palette.py` (`--markdown` prints this table). Text needs 4.5:1, lines and borders 3:1.

| Pair | Ratio | Needs | Result |
|---|---|---|---|
| light: INK on red-50 fill (`#24242B` on `#F9E1E4`) | 12.42 | 4.5 | pass |
| light: red-900 text on red-50 fill (`#471922` on `#F9E1E4`) | 11.83 | 4.5 | pass |
| light: ON_500 text on red-500 header (`#FFFFFF` on `#D7263D`) | 4.96 | 4.5 | pass |
| light: red-700 text on PAPER (`#851826` on `#F8F9FB`) | 9.25 | 4.5 | pass |
| light: red line on PAPER (`#D7263D` on `#F8F9FB`) | 4.71 | 3 | pass |
| light: red border on red-50 fill (`#D7263D` on `#F9E1E4`) | 4.00 | 3 | pass |
| blue: red-200 text on BLUEPRINT (`#EEA4AE` on `#0F2F57`) | 6.75 | 4.5 | pass |
| blue: red BLUE_TEXT on BLUEPRINT (`#EEA4AE` on `#0F2F57`) | 6.75 | 4.5 | pass |
| blue: red line on BLUEPRINT (`#E36777` on `#0F2F57`) | 4.14 | 3 | pass |
| blue: red-200 text on BLUEPRINT_PANEL (`#EEA4AE` on `#163D6E`) | 5.48 | 4.5 | pass |
| blue: red BLUE_TEXT on BLUEPRINT_PANEL (`#EEA4AE` on `#163D6E`) | 5.48 | 4.5 | pass |
| blue: red line on BLUEPRINT_PANEL (`#E36777` on `#163D6E`) | 3.36 | 3 | pass |
| blue: ON_500 text on red-500 small fill (`#FFFFFF` on `#D7263D`) | 4.96 | 4.5 | pass |
| blue: INK on red-200 fill (`#24242B` on `#EEA4AE`) | 7.75 | 4.5 | pass |
| blue: red-700 title on red-200 fill (`#851826` on `#EEA4AE`) | 4.90 | 4.5 | pass |
| blue: red-700 title on red-50 group fill (`#851826` on `#F9E1E4`) | 7.85 | 4.5 | pass |
| light: INK on yellow-50 fill (`#24242B` on `#FDF4DF`) | 14.08 | 4.5 | pass |
| light: yellow-900 text on yellow-50 fill (`#4E3D1A` on `#FDF4DF`) | 9.56 | 4.5 | pass |
| light: ON_500 text on yellow-500 header (`#24242B` on `#F2B21C`) | 8.19 | 4.5 | pass |
| light: yellow-700 text on PAPER (`#7E5D0F` on `#F8F9FB`) | 5.76 | 4.5 | pass |
| light: yellow line on PAPER (`#7E5D0F` on `#F8F9FB`) | 5.76 | 3 | pass |
| light: yellow border on yellow-50 fill (`#7E5D0F` on `#FDF4DF`) | 5.54 | 3 | pass |
| blue: yellow-200 text on BLUEPRINT (`#FADFA0` on `#0F2F57`) | 10.31 | 4.5 | pass |
| blue: yellow BLUE_TEXT on BLUEPRINT (`#F2B21C` on `#0F2F57`) | 7.13 | 4.5 | pass |
| blue: yellow line on BLUEPRINT (`#F2B21C` on `#0F2F57`) | 7.13 | 3 | pass |
| blue: yellow-200 text on BLUEPRINT_PANEL (`#FADFA0` on `#163D6E`) | 8.37 | 4.5 | pass |
| blue: yellow BLUE_TEXT on BLUEPRINT_PANEL (`#F2B21C` on `#163D6E`) | 5.79 | 4.5 | pass |
| blue: yellow line on BLUEPRINT_PANEL (`#F2B21C` on `#163D6E`) | 5.79 | 3 | pass |
| blue: ON_500 text on yellow-500 small fill (`#24242B` on `#F2B21C`) | 8.19 | 4.5 | pass |
| blue: INK on yellow-200 fill (`#24242B` on `#FADFA0`) | 11.84 | 4.5 | pass |
| blue: yellow-700 title on yellow-200 fill (`#7E5D0F` on `#FADFA0`) | 4.66 | 4.5 | pass |
| blue: yellow-700 title on yellow-50 group fill (`#7E5D0F` on `#FDF4DF`) | 5.54 | 4.5 | pass |
| light: INK on blue-50 fill (`#24242B` on `#E2E9F7`) | 12.65 | 4.5 | pass |
| light: blue-900 text on blue-50 fill (`#1A2845` on `#E2E9F7`) | 12.02 | 4.5 | pass |
| light: ON_500 text on blue-500 header (`#FFFFFF` on `#2D5FC4`) | 5.92 | 4.5 | pass |
| light: blue-700 text on PAPER (`#1C3B7A` on `#F8F9FB`) | 10.19 | 4.5 | pass |
| light: blue line on PAPER (`#2D5FC4` on `#F8F9FB`) | 5.62 | 3 | pass |
| light: blue border on blue-50 fill (`#2D5FC4` on `#E2E9F7`) | 4.86 | 3 | pass |
| blue: blue-200 text on BLUEPRINT (`#A7BCE6` on `#0F2F57`) | 7.02 | 4.5 | pass |
| blue: blue BLUE_TEXT on BLUEPRINT (`#A7BCE6` on `#0F2F57`) | 7.02 | 4.5 | pass |
| blue: blue line on BLUEPRINT (`#6C8FD6` on `#0F2F57`) | 4.18 | 3 | pass |
| blue: blue-200 text on BLUEPRINT_PANEL (`#A7BCE6` on `#163D6E`) | 5.70 | 4.5 | pass |
| blue: blue BLUE_TEXT on BLUEPRINT_PANEL (`#A7BCE6` on `#163D6E`) | 5.70 | 4.5 | pass |
| blue: blue line on BLUEPRINT_PANEL (`#6C8FD6` on `#163D6E`) | 3.39 | 3 | pass |
| blue: ON_500 text on blue-500 small fill (`#FFFFFF` on `#2D5FC4`) | 5.92 | 4.5 | pass |
| blue: INK on blue-200 fill (`#24242B` on `#A7BCE6`) | 8.06 | 4.5 | pass |
| blue: blue-700 title on blue-200 fill (`#1C3B7A` on `#A7BCE6`) | 5.61 | 4.5 | pass |
| blue: blue-700 title on blue-50 group fill (`#1C3B7A` on `#E2E9F7`) | 8.81 | 4.5 | pass |
| light: INK on green-50 fill (`#24242B` on `#DFEEE6`) | 12.85 | 4.5 | pass |
| light: green-900 text on green-50 fill (`#153226` on `#DFEEE6`) | 11.55 | 4.5 | pass |
| light: ON_500 text on green-500 header (`#FFFFFF` on `#17874A`) | 4.56 | 4.5 | pass |
| light: green-700 text on PAPER (`#0E542E` on `#F8F9FB`) | 8.57 | 4.5 | pass |
| light: green line on PAPER (`#17874A` on `#F8F9FB`) | 4.33 | 3 | pass |
| light: green border on green-50 fill (`#17874A` on `#DFEEE6`) | 3.81 | 3 | pass |
| blue: green-200 text on BLUEPRINT (`#9ECDB3` on `#0F2F57`) | 7.57 | 4.5 | pass |
| blue: green BLUE_TEXT on BLUEPRINT (`#9ECDB3` on `#0F2F57`) | 7.57 | 4.5 | pass |
| blue: green line on BLUEPRINT (`#5DAB80` on `#0F2F57`) | 4.86 | 3 | pass |
| blue: green-200 text on BLUEPRINT_PANEL (`#9ECDB3` on `#163D6E`) | 6.14 | 4.5 | pass |
| blue: green BLUE_TEXT on BLUEPRINT_PANEL (`#9ECDB3` on `#163D6E`) | 6.14 | 4.5 | pass |
| blue: green line on BLUEPRINT_PANEL (`#5DAB80` on `#163D6E`) | 3.95 | 3 | pass |
| blue: ON_500 text on green-500 small fill (`#FFFFFF` on `#17874A`) | 4.56 | 4.5 | pass |
| blue: INK on green-200 fill (`#24242B` on `#9ECDB3`) | 8.69 | 4.5 | pass |
| blue: green-700 title on green-200 fill (`#0E542E` on `#9ECDB3`) | 5.09 | 4.5 | pass |
| blue: green-700 title on green-50 group fill (`#0E542E` on `#DFEEE6`) | 7.53 | 4.5 | pass |
| light: INK on purple-50 fill (`#24242B` on `#E6E4F0`) | 12.27 | 4.5 | pass |
| light: purple-900 text on purple-50 fill (`#231E39` on `#E6E4F0`) | 12.70 | 4.5 | pass |
| light: ON_500 text on purple-500 header (`#FFFFFF` on `#4F3C93`) | 8.75 | 4.5 | pass |
| light: purple-700 text on PAPER (`#31255B` on `#F8F9FB`) | 12.89 | 4.5 | pass |
| light: purple line on PAPER (`#4F3C93` on `#F8F9FB`) | 8.31 | 3 | pass |
| light: purple border on purple-50 fill (`#4F3C93` on `#E6E4F0`) | 6.97 | 3 | pass |
| blue: purple-200 text on BLUEPRINT (`#B5ADD2` on `#0F2F57`) | 6.31 | 4.5 | pass |
| blue: purple BLUE_TEXT on BLUEPRINT (`#B5ADD2` on `#0F2F57`) | 6.31 | 4.5 | pass |
| blue: purple line on BLUEPRINT (`#B5ADD2` on `#0F2F57`) | 6.31 | 3 | pass |
| blue: purple-200 text on BLUEPRINT_PANEL (`#B5ADD2` on `#163D6E`) | 5.12 | 4.5 | pass |
| blue: purple BLUE_TEXT on BLUEPRINT_PANEL (`#B5ADD2` on `#163D6E`) | 5.12 | 4.5 | pass |
| blue: purple line on BLUEPRINT_PANEL (`#B5ADD2` on `#163D6E`) | 5.12 | 3 | pass |
| blue: ON_500 text on purple-500 small fill (`#FFFFFF` on `#4F3C93`) | 8.75 | 4.5 | pass |
| blue: INK on purple-200 fill (`#24242B` on `#B5ADD2`) | 7.25 | 4.5 | pass |
| blue: purple-700 title on purple-200 fill (`#31255B` on `#B5ADD2`) | 6.38 | 4.5 | pass |
| blue: purple-700 title on purple-50 group fill (`#31255B` on `#E6E4F0`) | 10.81 | 4.5 | pass |
| light: INK on lavender-50 fill (`#24242B` on `#F1EFF9`) | 13.55 | 4.5 | pass |
| light: lavender-900 text on lavender-50 fill (`#37344A` on `#F1EFF9`) | 10.53 | 4.5 | pass |
| light: ON_500 text on lavender-500 header (`#24242B` on `#9C8FD6`) | 5.37 | 4.5 | pass |
| light: lavender-700 text on PAPER (`#5C547E` on `#F8F9FB`) | 6.59 | 4.5 | pass |
| light: lavender line on PAPER (`#5C547E` on `#F8F9FB`) | 6.59 | 3 | pass |
| light: lavender border on lavender-50 fill (`#5C547E` on `#F1EFF9`) | 6.10 | 3 | pass |
| blue: lavender-200 text on BLUEPRINT (`#D5D0EE` on `#0F2F57`) | 9.00 | 4.5 | pass |
| blue: lavender BLUE_TEXT on BLUEPRINT (`#BAB1E2` on `#0F2F57`) | 6.70 | 4.5 | pass |
| blue: lavender line on BLUEPRINT (`#9C8FD6` on `#0F2F57`) | 4.67 | 3 | pass |
| blue: lavender-200 text on BLUEPRINT_PANEL (`#D5D0EE` on `#163D6E`) | 7.31 | 4.5 | pass |
| blue: lavender BLUE_TEXT on BLUEPRINT_PANEL (`#BAB1E2` on `#163D6E`) | 5.44 | 4.5 | pass |
| blue: lavender line on BLUEPRINT_PANEL (`#9C8FD6` on `#163D6E`) | 3.80 | 3 | pass |
| blue: ON_500 text on lavender-500 small fill (`#24242B` on `#9C8FD6`) | 5.37 | 4.5 | pass |
| blue: INK on lavender-200 fill (`#24242B` on `#D5D0EE`) | 10.34 | 4.5 | pass |
| blue: lavender-700 title on lavender-200 fill (`#5C547E` on `#D5D0EE`) | 4.66 | 4.5 | pass |
| blue: lavender-700 title on lavender-50 group fill (`#5C547E` on `#F1EFF9`) | 6.10 | 4.5 | pass |
| light: INK on maroon-50 fill (`#24242B` on `#EFE0E2`) | 12.06 | 4.5 | pass |
| light: maroon-900 text on maroon-50 fill (`#34171F` on `#EFE0E2`) | 12.75 | 4.5 | pass |
| light: ON_500 text on maroon-500 header (`#FFFFFF` on `#8E1F2F`) | 8.80 | 4.5 | pass |
| light: maroon-700 text on PAPER (`#58131D` on `#F8F9FB`) | 13.06 | 4.5 | pass |
| light: maroon line on PAPER (`#8E1F2F` on `#F8F9FB`) | 8.35 | 3 | pass |
| light: maroon border on maroon-50 fill (`#8E1F2F` on `#EFE0E2`) | 6.88 | 3 | pass |
| blue: maroon-200 text on BLUEPRINT (`#D0A1A8` on `#0F2F57`) | 5.97 | 4.5 | pass |
| blue: maroon BLUE_TEXT on BLUEPRINT (`#D0A1A8` on `#0F2F57`) | 5.97 | 4.5 | pass |
| blue: maroon line on BLUEPRINT (`#D0A1A8` on `#0F2F57`) | 5.97 | 3 | pass |
| blue: maroon-200 text on BLUEPRINT_PANEL (`#D0A1A8` on `#163D6E`) | 4.85 | 4.5 | pass |
| blue: maroon BLUE_TEXT on BLUEPRINT_PANEL (`#D0A1A8` on `#163D6E`) | 4.85 | 4.5 | pass |
| blue: maroon line on BLUEPRINT_PANEL (`#D0A1A8` on `#163D6E`) | 4.85 | 3 | pass |
| blue: ON_500 text on maroon-500 small fill (`#FFFFFF` on `#8E1F2F`) | 8.80 | 4.5 | pass |
| blue: INK on maroon-200 fill (`#24242B` on `#D0A1A8`) | 6.86 | 4.5 | pass |
| blue: maroon-700 title on maroon-200 fill (`#58131D` on `#D0A1A8`) | 6.12 | 4.5 | pass |
| blue: maroon-700 title on maroon-50 group fill (`#58131D` on `#EFE0E2`) | 10.77 | 4.5 | pass |
| light: INK on gold-50 fill (`#24242B` on `#FBF4E4`) | 14.07 | 4.5 | pass |
| light: gold-900 text on gold-50 fill (`#4A3D23` on `#FBF4E4`) | 9.66 | 4.5 | pass |
| light: ON_500 text on gold-500 header (`#24242B` on `#E3B341`) | 7.92 | 4.5 | pass |
| light: gold-700 text on PAPER (`#785F22` on `#F8F9FB`) | 5.76 | 4.5 | pass |
| light: gold line on PAPER (`#785F22` on `#F8F9FB`) | 5.76 | 3 | pass |
| light: gold border on gold-50 fill (`#785F22` on `#FBF4E4`) | 5.54 | 3 | pass |
| blue: gold-200 text on BLUEPRINT (`#F3DFAF` on `#0F2F57`) | 10.22 | 4.5 | pass |
| blue: gold BLUE_TEXT on BLUEPRINT (`#E3B341` on `#0F2F57`) | 6.90 | 4.5 | pass |
| blue: gold line on BLUEPRINT (`#E3B341` on `#0F2F57`) | 6.90 | 3 | pass |
| blue: gold-200 text on BLUEPRINT_PANEL (`#F3DFAF` on `#163D6E`) | 8.30 | 4.5 | pass |
| blue: gold BLUE_TEXT on BLUEPRINT_PANEL (`#E3B341` on `#163D6E`) | 5.60 | 4.5 | pass |
| blue: gold line on BLUEPRINT_PANEL (`#E3B341` on `#163D6E`) | 5.60 | 3 | pass |
| blue: ON_500 text on gold-500 small fill (`#24242B` on `#E3B341`) | 7.92 | 4.5 | pass |
| blue: INK on gold-200 fill (`#24242B` on `#F3DFAF`) | 11.73 | 4.5 | pass |
| blue: gold-700 title on gold-200 fill (`#785F22` on `#F3DFAF`) | 4.62 | 4.5 | pass |
| blue: gold-700 title on gold-50 group fill (`#785F22` on `#FBF4E4`) | 5.54 | 4.5 | pass |
| light: INK on vermilion-50 fill (`#24242B` on `#FDEAE2`) | 13.25 | 4.5 | pass |
| light: vermilion-900 text on vermilion-50 fill (`#4E2B1E` on `#FDEAE2`) | 10.69 | 4.5 | pass |
| light: ON_500 text on vermilion-500 header (`#24242B` on `#F26B2D`) | 5.08 | 4.5 | pass |
| light: vermilion-700 text on PAPER (`#8C3E1A` on `#F8F9FB`) | 7.07 | 4.5 | pass |
| light: vermilion line on PAPER (`#8C3E1A` on `#F8F9FB`) | 7.07 | 3 | pass |
| light: vermilion border on vermilion-50 fill (`#8C3E1A` on `#FDEAE2`) | 6.40 | 3 | pass |
| blue: vermilion-200 text on BLUEPRINT (`#FAC1A7` on `#0F2F57`) | 8.47 | 4.5 | pass |
| blue: vermilion BLUE_TEXT on BLUEPRINT (`#F6976C` on `#0F2F57`) | 6.11 | 4.5 | pass |
| blue: vermilion line on BLUEPRINT (`#F26B2D` on `#0F2F57`) | 4.42 | 3 | pass |
| blue: vermilion-200 text on BLUEPRINT_PANEL (`#FAC1A7` on `#163D6E`) | 6.88 | 4.5 | pass |
| blue: vermilion BLUE_TEXT on BLUEPRINT_PANEL (`#F6976C` on `#163D6E`) | 4.96 | 4.5 | pass |
| blue: vermilion line on BLUEPRINT_PANEL (`#F26B2D` on `#163D6E`) | 3.59 | 3 | pass |
| blue: ON_500 text on vermilion-500 small fill (`#24242B` on `#F26B2D`) | 5.08 | 4.5 | pass |
| blue: INK on vermilion-200 fill (`#24242B` on `#FAC1A7`) | 9.73 | 4.5 | pass |
| blue: vermilion-700 title on vermilion-200 fill (`#8C3E1A` on `#FAC1A7`) | 4.70 | 4.5 | pass |
| blue: vermilion-700 title on vermilion-50 group fill (`#8C3E1A` on `#FDEAE2`) | 6.40 | 4.5 | pass |
| light: INK on gray-50 fill (`#24242B` on `#EFEFF1`) | 13.42 | 4.5 | pass |
| light: gray-900 text on gray-50 fill (`#34333A` on `#EFEFF1`) | 10.88 | 4.5 | pass |
| light: ON_500 text on gray-500 header (`#24242B` on `#8E8D98`) | 4.71 | 4.5 | pass |
| light: gray-700 text on PAPER (`#58575E` on `#F8F9FB`) | 6.78 | 4.5 | pass |
| light: gray line on PAPER (`#58575E` on `#F8F9FB`) | 6.78 | 3 | pass |
| light: gray border on gray-50 fill (`#58575E` on `#EFEFF1`) | 6.22 | 3 | pass |
| blue: gray-200 text on BLUEPRINT (`#D0CFD4` on `#0F2F57`) | 8.67 | 4.5 | pass |
| blue: gray BLUE_TEXT on BLUEPRINT (`#B0AFB7` on `#0F2F57`) | 6.18 | 4.5 | pass |
| blue: gray line on BLUEPRINT (`#8E8D98` on `#0F2F57`) | 4.10 | 3 | pass |
| blue: gray-200 text on BLUEPRINT_PANEL (`#D0CFD4` on `#163D6E`) | 7.04 | 4.5 | pass |
| blue: gray BLUE_TEXT on BLUEPRINT_PANEL (`#B0AFB7` on `#163D6E`) | 5.01 | 4.5 | pass |
| blue: gray line on BLUEPRINT_PANEL (`#8E8D98` on `#163D6E`) | 3.33 | 3 | pass |
| blue: ON_500 text on gray-500 small fill (`#24242B` on `#8E8D98`) | 4.71 | 4.5 | pass |
| blue: INK on gray-200 fill (`#24242B` on `#D0CFD4`) | 9.95 | 4.5 | pass |
| blue: gray-700 title on gray-200 fill (`#58575E` on `#D0CFD4`) | 4.61 | 4.5 | pass |
| blue: gray-700 title on gray-50 group fill (`#58575E` on `#EFEFF1`) | 6.22 | 4.5 | pass |
| light: INK on orange-50 fill (`#24242B` on `#FEEEE0`) | 13.60 | 4.5 | pass |
| light: orange-900 text on orange-50 fill (`#4E321B` on `#FEEEE0`) | 10.31 | 4.5 | pass |
| light: ON_500 text on orange-500 header (`#24242B` on `#F5891F`) | 6.23 | 4.5 | pass |
| light: orange-700 text on PAPER (`#874B11` on `#F8F9FB`) | 6.55 | 4.5 | pass |
| light: orange line on PAPER (`#874B11` on `#F8F9FB`) | 6.55 | 3 | pass |
| light: orange border on orange-50 fill (`#874B11` on `#FEEEE0`) | 6.08 | 3 | pass |
| blue: orange-200 text on BLUEPRINT (`#FBCDA1` on `#0F2F57`) | 9.17 | 4.5 | pass |
| blue: orange BLUE_TEXT on BLUEPRINT (`#F8AC62` on `#0F2F57`) | 7.07 | 4.5 | pass |
| blue: orange line on BLUEPRINT (`#F5891F` on `#0F2F57`) | 5.42 | 3 | pass |
| blue: orange-200 text on BLUEPRINT_PANEL (`#FBCDA1` on `#163D6E`) | 7.45 | 4.5 | pass |
| blue: orange BLUE_TEXT on BLUEPRINT_PANEL (`#F8AC62` on `#163D6E`) | 5.74 | 4.5 | pass |
| blue: orange line on BLUEPRINT_PANEL (`#F5891F` on `#163D6E`) | 4.40 | 3 | pass |
| blue: ON_500 text on orange-500 small fill (`#24242B` on `#F5891F`) | 6.23 | 4.5 | pass |
| blue: INK on orange-200 fill (`#24242B` on `#FBCDA1`) | 10.53 | 4.5 | pass |
| blue: orange-700 title on orange-200 fill (`#874B11` on `#FBCDA1`) | 4.71 | 4.5 | pass |
| blue: orange-700 title on orange-50 group fill (`#874B11` on `#FEEEE0`) | 6.08 | 4.5 | pass |
| box: red title on its box fill (`#471922` on `#E98592`) | 5.76 | 4.5 | pass |
| box: red body text on its box fill (`#24242B` on `#E98592`) | 6.05 | 4.5 | pass |
| box: blue title on its box fill (`#1A2845` on `#89A5DE`) | 5.93 | 4.5 | pass |
| box: blue body text on its box fill (`#24242B` on `#89A5DE`) | 6.24 | 4.5 | pass |
| box: green title on its box fill (`#153226` on `#7DBC9A`) | 6.29 | 4.5 | pass |
| box: green body text on its box fill (`#24242B` on `#7DBC9A`) | 7.00 | 4.5 | pass |
| box: yellow title on its box fill (`#24242B` on `#F6C960`) | 9.87 | 4.5 | pass |
| box: yellow body text on its box fill (`#24242B` on `#F6C960`) | 9.87 | 4.5 | pass |
| box: lavender title on its box fill (`#37344A` on `#BAB1E2`) | 5.98 | 4.5 | pass |
| box: lavender body text on its box fill (`#24242B` on `#BAB1E2`) | 7.69 | 4.5 | pass |
| box: purple title on its box fill (`#231E39` on `#A092D3`) | 5.73 | 4.5 | pass |
| box: purple body text on its box fill (`#24242B` on `#A092D3`) | 5.54 | 4.5 | pass |
| box: gold title on its box fill (`#24242B` on `#EFD495`) | 10.66 | 4.5 | pass |
| box: gold body text on its box fill (`#24242B` on `#EFD495`) | 10.66 | 4.5 | pass |
| box: maroon title on its box fill (`#FFFFFF` on `#A3334A`) | 6.71 | 4.5 | pass |
| box: maroon body text on its box fill (`#FFFFFF` on `#A3334A`) | 6.71 | 4.5 | pass |
| box: orange title on its box fill (`#24242B` on `#F9BD82`) | 9.27 | 4.5 | pass |
| box: orange body text on its box fill (`#24242B` on `#F9BD82`) | 9.27 | 4.5 | pass |
| box: vermilion title on its box fill (`#24242B` on `#FDEAE2`) | 13.25 | 4.5 | pass |
| box: vermilion body text on its box fill (`#24242B` on `#FDEAE2`) | 13.25 | 4.5 | pass |
| box: gray title on its box fill (`#24242B` on `#D0CFD4`) | 9.95 | 4.5 | pass |
| box: gray body text on its box fill (`#24242B` on `#D0CFD4`) | 9.95 | 4.5 | pass |
| blue ramp: WHITE on step 0 (`#FFFFFF` on `#0F2F57`) | 13.42 | 4.5 | pass |
| blue ramp: secondary text on step 0 (`#D3D8E0` on `#0F2F57`) | 9.38 | 4.5 | pass |
| blue ramp: WHITE on step 1 (`#FFFFFF` on `#1A4475`) | 9.87 | 4.5 | pass |
| blue ramp: secondary text on step 1 (`#D3D8E0` on `#1A4475`) | 6.89 | 4.5 | pass |
| blue ramp: WHITE on step 2 (`#FFFFFF` on `#2B5D96`) | 6.75 | 4.5 | pass |
| blue ramp: secondary text on step 2 (`#D3D8E0` on `#2B5D96`) | 4.72 | 4.5 | pass |
| blue ramp: INK on step 3 (`#24242B` on `#BFE3F7`) | 11.41 | 4.5 | pass |
| blue ramp: secondary text on step 3 (`#24242B` on `#BFE3F7`) | 11.41 | 4.5 | pass |
| blue ramp: INK on step 4 (`#24242B` on `#E8F5FC`) | 13.87 | 4.5 | pass |
| blue ramp: secondary text on step 4 (`#24242B` on `#E8F5FC`) | 13.87 | 4.5 | pass |
| light: INK on PAPER (`#24242B` on `#F8F9FB`) | 14.63 | 4.5 | pass |
| light: INK_SOFT on PAPER (`#55545E` on `#F8F9FB`) | 7.08 | 4.5 | pass |
| light: INK on GitHub light (`#24242B` on `#FFFFFF`) | 15.42 | 4.5 | pass |
| blue: WHITE on BLUEPRINT (`#FFFFFF` on `#0F2F57`) | 13.42 | 4.5 | pass |
| blue: WHITE on BLUEPRINT_PANEL (`#FFFFFF` on `#163D6E`) | 10.90 | 4.5 | pass |
| blue: LIGHT_SOFT on BLUEPRINT (`#D3D8E0` on `#0F2F57`) | 9.38 | 4.5 | pass |
| blue: LIGHT_SOFT on BLUEPRINT_PANEL (`#D3D8E0` on `#163D6E`) | 7.61 | 4.5 | pass |
| page: PAPER figure edge on GitHub dark (`#F8F9FB` on `#262C36`) | 13.33 | 3 | pass |
| page: BLUEPRINT figure edge on GitHub light (`#0F2F57` on `#FFFFFF`) | 13.42 | 3 | pass |
| mermaid: gray-500 edge on GitHub light (`#8E8D98` on `#FFFFFF`) | 3.27 | 3 | pass |
| mermaid: gray-500 edge on GitHub dark (`#8E8D98` on `#262C36`) | 4.29 | 3 | pass |
| dark: DARK_INK on DARK_PAPER (`#E6EDF3` on `#262C36`) | 11.88 | 4.5 | pass |
| dark: DARK_INK_SOFT on DARK_PAPER (`#9DA7B3` on `#262C36`) | 5.76 | 4.5 | pass |
| dark: DARK_INK on DARK_PANEL (`#E6EDF3` on `#2E333D`) | 10.73 | 4.5 | pass |
| dark: DARK_INK_SOFT on DARK_PANEL (`#9DA7B3` on `#2E333D`) | 5.20 | 4.5 | pass |
| dark: red-500 line on DARK_PAPER (`#DA374D` on `#262C36`) | 3.10 | 3 | pass |
| dark: red-700 text on DARK_PAPER (`#E5707F` on `#262C36`) | 4.65 | 4.5 | pass |
| dark: DARK_INK on red-50 band (`#E6EDF3` on `#3B2B37`) | 11.20 | 4.5 | pass |
| dark: INK_ON_TINT on red-200 area (`#25252C` on `#EEA4AE`) | 7.65 | 4.5 | pass |
| dark: WHITE on red-500 fill (`#FFFFFF` on `#DA374D`) | 4.53 | 4.5 | pass |
| dark: yellow-500 line on DARK_PAPER (`#F2B21C` on `#262C36`) | 7.46 | 3 | pass |
| dark: yellow-700 text on DARK_PAPER (`#F2B21C` on `#262C36`) | 7.46 | 4.5 | pass |
| dark: DARK_INK on yellow-50 band (`#E6EDF3` on `#3E3C33`) | 9.36 | 4.5 | pass |
| dark: INK_ON_TINT on yellow-200 area (`#25252C` on `#FADFA0`) | 11.69 | 4.5 | pass |
| dark: blue-500 line on DARK_PAPER (`#4874CC` on `#262C36`) | 3.11 | 3 | pass |
| dark: blue-700 text on DARK_PAPER (`#7294D7` on `#262C36`) | 4.63 | 4.5 | pass |
| dark: DARK_INK on blue-50 band (`#E6EDF3` on `#273247`) | 10.88 | 4.5 | pass |
| dark: INK_ON_TINT on blue-200 area (`#25252C` on `#A7BCE6`) | 7.96 | 4.5 | pass |
| dark: WHITE on blue-500 fill (`#FFFFFF` on `#4874CC`) | 4.52 | 4.5 | pass |
| dark: green-500 line on DARK_PAPER (`#17874A` on `#262C36`) | 3.08 | 3 | pass |
| dark: green-700 text on DARK_PAPER (`#4FA475` on `#262C36`) | 4.61 | 4.5 | pass |
| dark: DARK_INK on green-50 band (`#E6EDF3` on `#243738`) | 10.59 | 4.5 | pass |
| dark: INK_ON_TINT on green-200 area (`#25252C` on `#9ECDB3`) | 8.58 | 4.5 | pass |
| dark: WHITE on green-500 fill (`#FFFFFF` on `#17874A`) | 4.56 | 4.5 | pass |
| dark: purple-500 line on DARK_PAPER (`#7B6DAE` on `#262C36`) | 3.10 | 3 | pass |
| dark: purple-700 text on DARK_PAPER (`#998EC0` on `#262C36`) | 4.67 | 4.5 | pass |
| dark: DARK_INK on purple-50 band (`#E6EDF3` on `#2B2E41`) | 11.32 | 4.5 | pass |
| dark: INK_ON_TINT on purple-200 area (`#25252C` on `#B5ADD2`) | 7.16 | 4.5 | pass |
| dark: WHITE on purple-500 fill (`#FFFFFF` on `#7B6DAE`) | 4.53 | 4.5 | pass |
| dark: lavender-500 line on DARK_PAPER (`#9C8FD6` on `#262C36`) | 4.89 | 3 | pass |
| dark: lavender-700 text on DARK_PAPER (`#9C8FD6` on `#262C36`) | 4.89 | 4.5 | pass |
| dark: DARK_INK on lavender-50 band (`#E6EDF3` on `#343849`) | 9.83 | 4.5 | pass |
| dark: INK_ON_TINT on lavender-200 area (`#25252C` on `#D5D0EE`) | 10.21 | 4.5 | pass |
| dark: maroon-500 line on DARK_PAPER (`#AE5E69` on `#262C36`) | 3.08 | 3 | pass |
| dark: maroon-700 text on DARK_PAPER (`#C1848D` on `#262C36`) | 4.65 | 4.5 | pass |
| dark: DARK_INK on maroon-50 band (`#E6EDF3` on `#322A35`) | 11.71 | 4.5 | pass |
| dark: INK_ON_TINT on maroon-200 area (`#25252C` on `#D0A1A8`) | 6.77 | 4.5 | pass |
| dark: WHITE on maroon-500 fill (`#FFFFFF` on `#AE5E69`) | 4.56 | 4.5 | pass |
| dark: gold-500 line on DARK_PAPER (`#E3B341` on `#262C36`) | 7.21 | 3 | pass |
| dark: gold-700 text on DARK_PAPER (`#E3B341` on `#262C36`) | 7.21 | 4.5 | pass |
| dark: DARK_INK on gold-50 band (`#E6EDF3` on `#3D3C37`) | 9.35 | 4.5 | pass |
| dark: INK_ON_TINT on gold-200 area (`#25252C` on `#F3DFAF`) | 11.59 | 4.5 | pass |
| dark: vermilion-500 line on DARK_PAPER (`#F26B2D` on `#262C36`) | 4.62 | 3 | pass |
| dark: vermilion-700 text on DARK_PAPER (`#F26B2D` on `#262C36`) | 4.62 | 4.5 | pass |
| dark: DARK_INK on vermilion-50 band (`#E6EDF3` on `#3E3435`) | 10.17 | 4.5 | pass |
| dark: INK_ON_TINT on vermilion-200 area (`#25252C` on `#FAC1A7`) | 9.60 | 4.5 | pass |
| dark: gray-500 line on DARK_PAPER (`#8E8D98` on `#262C36`) | 4.29 | 3 | pass |
| dark: gray-700 text on DARK_PAPER (`#94939D` on `#262C36`) | 4.63 | 4.5 | pass |
| dark: DARK_INK on gray-50 band (`#E6EDF3` on `#323842`) | 9.98 | 4.5 | pass |
| dark: INK_ON_TINT on gray-200 area (`#25252C` on `#D0CFD4`) | 9.83 | 4.5 | pass |
| dark: orange-500 line on DARK_PAPER (`#F5891F` on `#262C36`) | 5.67 | 3 | pass |
| dark: orange-700 text on DARK_PAPER (`#F5891F` on `#262C36`) | 5.67 | 4.5 | pass |
| dark: DARK_INK on orange-50 band (`#E6EDF3` on `#3F3733`) | 9.84 | 4.5 | pass |
| dark: INK_ON_TINT on orange-200 area (`#25252C` on `#FBCDA1`) | 10.40 | 4.5 | pass |
| mermaid dark: DARK_INK on the ground (`#E6EDF3` on `#212830`) | 12.60 | 4.5 | pass |
| mermaid dark: DARK_INK_SOFT on the ground (`#9DA7B3` on `#212830`) | 6.10 | 4.5 | pass |
| mermaid dark: DARK_INK on DARK_PANEL (`#E6EDF3` on `#2E333D`) | 10.73 | 4.5 | pass |
| mermaid dark: gray-500 edge on the ground (`#8E8D98` on `#212830`) | 4.55 | 3 | pass |
| mermaid light: gray-500 edge on PAPER (`#8E8D98` on `#F8F9FB`) | 3.11 | 3 | pass |
| mermaid: INK_ON_TINT on the gray-500 badge (`#25252C` on `#8E8D98`) | 4.65 | 4.5 | pass |
| mermaid dark: INK_ON_TINT on the dark gray-500 badge (`#25252C` on `#8E8D98`) | 4.65 | 4.5 | pass |
| mermaid dark: red-500 border on the ground (`#DA374D` on `#212830`) | 3.29 | 3 | pass |
| mermaid dark: red-700 border on the ground (`#E5707F` on `#212830`) | 4.93 | 3 | pass |
| mermaid dark: DARK_INK on red-50 area (`#E6EDF3` on `#3B2B37`) | 11.20 | 4.5 | pass |
| mermaid dark: yellow-500 border on the ground (`#F2B21C` on `#212830`) | 7.91 | 3 | pass |
| mermaid dark: yellow-700 border on the ground (`#F2B21C` on `#212830`) | 7.91 | 3 | pass |
| mermaid dark: DARK_INK on yellow-50 area (`#E6EDF3` on `#3E3C33`) | 9.36 | 4.5 | pass |
| mermaid dark: blue-500 border on the ground (`#4874CC` on `#212830`) | 3.29 | 3 | pass |
| mermaid dark: blue-700 border on the ground (`#7294D7` on `#212830`) | 4.91 | 3 | pass |
| mermaid dark: DARK_INK on blue-50 area (`#E6EDF3` on `#273247`) | 10.88 | 4.5 | pass |
| mermaid dark: green-500 border on the ground (`#17874A` on `#212830`) | 3.26 | 3 | pass |
| mermaid dark: green-700 border on the ground (`#4FA475` on `#212830`) | 4.89 | 3 | pass |
| mermaid dark: DARK_INK on green-50 area (`#E6EDF3` on `#243738`) | 10.59 | 4.5 | pass |
| mermaid dark: purple-500 border on the ground (`#7B6DAE` on `#212830`) | 3.29 | 3 | pass |
| mermaid dark: purple-700 border on the ground (`#998EC0` on `#212830`) | 4.95 | 3 | pass |
| mermaid dark: DARK_INK on purple-50 area (`#E6EDF3` on `#2B2E41`) | 11.32 | 4.5 | pass |
| mermaid dark: lavender-500 border on the ground (`#9C8FD6` on `#212830`) | 5.18 | 3 | pass |
| mermaid dark: lavender-700 border on the ground (`#9C8FD6` on `#212830`) | 5.18 | 3 | pass |
| mermaid dark: DARK_INK on lavender-50 area (`#E6EDF3` on `#343849`) | 9.83 | 4.5 | pass |
| mermaid dark: maroon-500 border on the ground (`#AE5E69` on `#212830`) | 3.26 | 3 | pass |
| mermaid dark: maroon-700 border on the ground (`#C1848D` on `#212830`) | 4.93 | 3 | pass |
| mermaid dark: DARK_INK on maroon-50 area (`#E6EDF3` on `#322A35`) | 11.71 | 4.5 | pass |
| mermaid dark: gold-500 border on the ground (`#E3B341` on `#212830`) | 7.65 | 3 | pass |
| mermaid dark: gold-700 border on the ground (`#E3B341` on `#212830`) | 7.65 | 3 | pass |
| mermaid dark: DARK_INK on gold-50 area (`#E6EDF3` on `#3D3C37`) | 9.35 | 4.5 | pass |
| mermaid dark: vermilion-500 border on the ground (`#F26B2D` on `#212830`) | 4.90 | 3 | pass |
| mermaid dark: vermilion-700 border on the ground (`#F26B2D` on `#212830`) | 4.90 | 3 | pass |
| mermaid dark: DARK_INK on vermilion-50 area (`#E6EDF3` on `#3E3435`) | 10.17 | 4.5 | pass |
| mermaid dark: gray-500 border on the ground (`#8E8D98` on `#212830`) | 4.55 | 3 | pass |
| mermaid dark: gray-700 border on the ground (`#94939D` on `#212830`) | 4.90 | 3 | pass |
| mermaid dark: DARK_INK on gray-50 area (`#E6EDF3` on `#323842`) | 9.98 | 4.5 | pass |
| mermaid dark: orange-500 border on the ground (`#F5891F` on `#212830`) | 6.01 | 3 | pass |
| mermaid dark: orange-700 border on the ground (`#F5891F` on `#212830`) | 6.01 | 3 | pass |
| mermaid dark: DARK_INK on orange-50 area (`#E6EDF3` on `#3F3733`) | 9.84 | 4.5 | pass |

## Light and dark versions

Every figure that is not a blueprint ships twice: plots, charts, Graphviz graphs,
timing diagrams and the illustrations drawn on a light ground (maintainer decision,
2026-12-20). Blueprints and wireframes keep one version on their own blue ground,
which reads on both page themes. Mermaid diagrams ship two versions too since
v3.8.1, rendered from one source (see "Mermaid"), on a darker ground than the
plots.

- **Names.** `<name>-light.svg` and `<name>-dark.svg`, side by side.
- **One drawing, two themes.** The script draws the light figure in the palette;
  `palette.write_dark()` maps each palette color to its dark counterpart
  (`DARK_MAP`). matplotlib scripts call `palette.save_light_dark(fig, HERE / name)`,
  `HERE` being the script's own folder (a relative stem is refused, so a figure
  lands beside its script from any working directory, and the trailing spaces
  matplotlib writes are stripped there); `write_dark` refuses to overwrite the
  light file;
  the Graphviz graphs are rendered by `render_graphs.py`; a hand-drawn light
  illustration gets its twin from `dark_svg.py` (which also turns a white shape
  fill into `DARK_PANEL`, while white text on a badge stays white). A color
  outside the palette stops the run, since it would not change between the two.
- **Text on a tint.** In the dark version the 200 and 300 tints stay the same
  pastel (any darker mix of yellow, gold or orange turns tan or brown), so a label
  drawn on a tint or on a light 500 fill uses `INK_ON_TINT`, which stays dark.
  Plain `INK` (text on the paper) turns light.
- **Embed.** In Markdown:
  `<picture><source media="(prefers-color-scheme: dark)" srcset="x-dark.svg"><img src="x-light.svg" alt="..."></picture>`,
  on one line. GitHub picks by the reader's system theme. For the handbook,
  `scripts/site_theme_images.py` (run by `scripts/build_docs_site.py` on a staged
  copy of `docs/` before Zensical builds it) turns each such `<picture>` into the
  theme's `#only-light` / `#only-dark` image pair, so the figure follows the site's
  palette toggle.

| Dark theme | Hex | Use |
|---|---|---|
| `DARK_PAPER` | `#262C36` | the figure ground (maintainer, 2026-12-21: it blends into GitHub's dark page) |
| `DARK_PANEL` | `#2E333D` | a lifted panel or card, 1.11:1 on the ground (the v3.8.0 lift, 1.09:1, at least); light gray-50 maps here |
| `DARK_INK` | `#E6EDF3` | text on the dark paper (light INK maps here) |
| `DARK_INK_SOFT` | `#9DA7B3` | secondary text (light INK_SOFT maps here) |
| `DARK_GRID` | `#444A52` | grid lines, 1.57:1 on the ground (the v3.8.0 lift, 1.55:1, at least); light gray-200 maps here |
| `INK_ON_TINT` | `#25252C` | text on a tint: unchanged in both versions |

Each light step maps to the same step of the dark ramp below. 50 is a faint band
of the hue under light text; 200 and 300 are unchanged; 500 is the base, lightened
to 3.1:1 on `DARK_PAPER` but never past 4.5:1 for the WHITE text on a red, blue, green,
purple or maroon 500 fill (on `#262C36` green and maroon stop at that limit, 3.08:1, still
over the 3:1 floor; the 3.6:1 used on the darker v3.8.0 ground would have taken that text
under 4.5:1); 700 and 900 (text and dark accents on the
light paper) become light shades at 4.6:1 and 7:1. `python3 palette.py` checks
the dark pairs with the light ones (`--markdown` prints them for the Contrast table).

| Color | 50 | 200 | 300 | 500 | 700 | 900 |
|---|---|---|---|---|---|---|
| red | `#3B2B37` | `#EEA4AE` | `#E36777` | `#DA374D` | `#E5707F` | `#EEA4AE` |
| yellow | `#3E3C33` | `#FADFA0` | `#F6C960` | `#F2B21C` | `#F2B21C` | `#F2B21C` |
| blue | `#273247` | `#A7BCE6` | `#6C8FD6` | `#4874CC` | `#7294D7` | `#A3B9E5` |
| green | `#243738` | `#9ECDB3` | `#5DAB80` | `#17874A` | `#4FA475` | `#8DC4A6` |
| purple | `#2B2E41` | `#B5ADD2` | `#8476B3` | `#7B6DAE` | `#998EC0` | `#BAB3D5` |
| lavender | `#343849` | `#D5D0EE` | `#BAB1E2` | `#9C8FD6` | `#9C8FD6` | `#BAB1E2` |
| maroon | `#322A35` | `#D0A1A8` | `#B0626D` | `#AE5E69` | `#C1848D` | `#D6AEB4` |
| gold | `#3D3C37` | `#F3DFAF` | `#EBCA7A` | `#E3B341` | `#E3B341` | `#E3B341` |
| vermilion | `#3E3435` | `#FAC1A7` | `#F6976C` | `#F26B2D` | `#F26B2D` | `#F7A37D` |
| gray | `#323842` | `#D0CFD4` | `#B0AFB7` | `#8E8D98` | `#94939D` | `#B8B7BE` |
| orange | `#3F3733` | `#FBCDA1` | `#F8AC62` | `#F5891F` | `#F5891F` | `#F8A657` |

## Text alignment in boxes

Every box in a blueprint, concept drawing or wireframe takes exactly one
alignment, by its role, in both repositories, with no per-figure exceptions.
`align_text.py` (the last step after `recolor_blueprint.py`, `chrome_fixes.py`
and `wireframe_fixes.py`) moves the texts; `check_alignment.py` checks every
figure against this table (tolerance 1.5 px; a centred line 1 px) and exits
non-zero on any departure. Only positions and anchors change: never a size, a
weight or a word, and a text never leaves its box.

| Role | Which boxes | Horizontal | Vertical |
|---|---|---|---|
| Header | A panel's header band (at most 44 px tall, along the panel's top, at least 90 % of its width) | Left, inset 16 px; a note at the band's right keeps its right alignment | Centred on the band |
| Leaf | A name and at most one short sub-line, in a box at most 200 px wide, or whose longest line fills 60 % of its width, or whose author centred it | Every line centred: `text-anchor: middle` at the box's centre, one shared x | Centred |
| Cell | Every other box with text of its own (descriptions, lists, notes, code and address lines, long labels in wide boxes) | Left, inset 16 px (less only where the widest line would come closer to the right edge: then equal padding both sides) | Centred (equal padding above and below) |
| Block | A cell in a box taller than 100 px and three times its text | Left, inset 16 px | Top: the first line's cap top 12 px below the box's top edge |
| Row | A single line with two or more columns (a table row, a memory-map cell) | First column left at 16 px; the other columns keep their x | Centred |
| Table | Several lines with columns in one box | First column at 16 px; the other columns keep their x | Top, 12 px |
| Group | A box holding other boxes: only its own lines (a title above the parts, a note left of them) | Left, inset 16 px | Top, 12 px |
| Release | A roadmap or ladder cell naming a release, with the date on its own line | Every line centred, `text-anchor: middle` at the box's centre | Version (bold), "Codename" (bold, straight quotes) and the date (italics) at a 12 px pitch, one blank line (one more pitch), then the description at the same pitch; the version's cap top 7 px below the box's top. Where the box is too short for the blank line, it is left out and reported |
| Title block, title strip, colour key, pad art | Drawn by rule elsewhere (`chrome_fixes.py`, `wireframe_fixes.py`) | Not moved | Not moved |

Further rules, each checked:

- **One role for a stack or a strip.** Three or more boxes of one container
  with the same x and width (a column, such as a memory map), the same y and
  height (a strip, such as a roadmap), or wide boxes (250 px or more) of one
  height, take one role: the most left-leaning any of them needs (leaf, then
  cell, then block). A column never mixes centred and left text.
- **Optical centre.** A line's visual extent runs from its cap top (baseline
  minus 0.729 em, DejaVu) to its baseline; a block's from the first cap top to
  the last baseline. `dominant-baseline` is honoured.
- **Bullets and check boxes** (marks within 16 px left of a line, centred on
  its x-height) move with their lines and count as the block's left edge.
- **An accent stripe** inside a box's left edge (4 px, at least 40 % of the
  box's height) is the box's edge for the inset.
- **A rule under a title** (a horizontal line across half the box or more):
  the lines keep their heights, so the title stays above the rule; only the
  horizontal rule applies.
- **A pin-1 dot** in a chip's top-left corner keeps the first line below it.
- **Release dates are italic** wherever a date stands alone as a text
  (roadmaps, histories). A history row with the date right-aligned on the
  version line keeps it there (no room below the codename) and is listed as
  an exception in the report; a badge (CURRENT) on a release box's top edge
  reaches at most 4 px into the box, clear of the centred first line.
