<!-- SPDX-FileCopyrightText: 2026 DoubleGate -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later -->

# Figure color and type style

Every generated figure in the RustyNES documentation (the blueprints, the concept illustrations, the
wireframes, the matplotlib plots, the Graphviz graphs and the Mermaid diagrams) uses one palette, with
one fixed color per subject, and one set of type rules, so a reader who has learned that the CPU is red
in one figure finds it red in all of them. The single source of the values is
[`palette.py`](palette.py); this page states the rules.

The palette is meant to feel like Nintendo hardware: the Super Famicom controller's A, B, X and Y
buttons (red, yellow, blue, green), the North American SNES controller's dark purple A/B and lavender
X/Y buttons, the SNES console and Start/Select grays, and the Famicom's red/maroon trim, cream body and
gold lettering. **The hex values were picked by eye to evoke those colors. They are not official
values**, and the style borrows color only: no logos, no Nintendo fonts, no controller or console
shapes, nothing that imitates trade dress.

One figure is deliberately outside the style: the ghost race concept illustration
(`modern-features/ghost-race-concept.svg`) keeps its own colors and type.

## Palette and ramps

Each color has a fixed ramp of five steps, from a light tint (50) to a dark shade (900). Step 500 is
the base color. The tints and shades group related things inside one figure: for example a PPU group
filled with blue 50 (or blue 900 in a blueprint), bordered and headed in blue 500 or 700, with darker or
lighter steps for its sub-parts.

| Name | Evokes | Base (500) |
|---|---|---|
| red | Super Famicom A button | `#D7263D` |
| yellow | Super Famicom B button | `#F2B21C` |
| blue | Super Famicom X button | `#2D5FC4` |
| green | Super Famicom Y button | `#17874A` |
| purple | SNES (North America) A/B buttons | `#4F3C93` |
| lavender | SNES (North America) X/Y buttons | `#9C8FD6` |
| maroon | Famicom red/maroon trim | `#8E1F2F` |
| gold | Famicom gold lettering | `#C59A2E` |
| vermilion | an alert color for refused and failed paths, not a console color | `#F26B2D` |
| gray | SNES Start/Select and console grays | `#8E8D98` |

Steps 50 and 200 mix the base with white (86 % and 52 %); step 700 darkens it toward black by at least
38 %, more where needed until cream text on it and it as text on paper both clear 4.5:1; step 900
mixes it 74 % toward `#141419`.

| Color | 50 | 200 | 500 | 700 | 900 | text on 500 |
|---|---|---|---|---|---|---|
| red | `#F9E1E4` | `#EC97A2` | `#D7263D` | `#851826` | `#471922` | white |
| yellow | `#FDF4DF` | `#F9DA92` | `#F2B21C` | `#805E0F` | `#4E3D1A` | INK |
| blue | `#E2E9F7` | `#9AB2E3` | `#2D5FC4` | `#1C3B7A` | `#1A2845` | white |
| green | `#DFEEE6` | `#90C5A8` | `#17874A` | `#0E542E` | `#153226` | white |
| purple | `#E6E4F0` | `#ABA1CB` | `#4F3C93` | `#31255B` | `#231E39` | white |
| lavender | `#F1EFF9` | `#CFC9EB` | `#9C8FD6` | `#615985` | `#37344A` | INK |
| maroon | `#EFE0E2` | `#C9939B` | `#8E1F2F` | `#58131D` | `#34171F` | white |
| gold | `#F7F1E2` | `#E3CF9B` | `#C59A2E` | `#7A5F1D` | `#42371E` | INK |
| vermilion | `#FDEAE2` | `#F9B89A` | `#F26B2D` | `#96421C` | `#4E2B1E` | INK |
| gray | `#EFEFF1` | `#C9C8CE` | `#8E8D98` | `#58575E` | `#34333A` | INK |

### Neutrals

| Name | Hex | Use |
|---|---|---|
| CHARCOAL | `#1B1C22` | blueprint background (deep SNES gray) |
| grid | `#E9E4D6` at 7 % and 14 % opacity | blueprint grid lines on CHARCOAL |
| PAPER | `#FBF8F1` | background of plots and Graphviz graphs, Mermaid group fills (very light Famicom cream) |
| CREAM | `#EFE6D2` | primary text on CHARCOAL and on dark fills (Famicom cream) |
| LIGHT_SOFT | `#B8B7C2` | secondary text on CHARCOAL |
| INK | `#24242B` | primary text on light backgrounds |
| INK_SOFT | `#55545E` | secondary text and axes on light backgrounds |

## Subjects

One color per subject, in every figure:

| Subject | Color | Notes |
|---|---|---|
| CPU (6502 core, 2A03 CPU side) | red | Super Famicom A |
| PPU (2C02, video, palettes, nametables) | blue | Super Famicom X |
| APU (2A03 audio, mixer, expansion audio output) | green | Super Famicom Y |
| Cartridge and mapper (PRG/CHR, boards, mapper IRQs, expansion chips on the cart) | yellow | Super Famicom B |
| Bus, master clock, scheduler, timing | lavender | SNES X/Y |
| Frontends, hosts and platforms (desktop, web, libretro, Android, iOS) | purple | SNES A/B |
| Hosted service and network (Cloudflare Worker, netplay peers, relays) | gold | Famicom gold |
| MiSTer, FPGA, RTL | maroon | Famicom maroon |
| Refused, failed, error paths, "unverified" warnings | vermilion | **always** with a dashed line or an icon too, never color alone |
| Structure, tools, secondary items | gray | SNES grays |

Red, maroon and vermilion differ in lightness as well as hue (500 steps `#D7263D`, `#8E1F2F`,
`#F26B2D`), and the refused color is never the only signal: a refused path is dashed or carries a
cross or warning mark. No figure relies on red against green alone.

**Status marks.** Where a figure marks a result rather than a subject, a small badge carries it: a
check mark in green for checked, byte-identical or adopted; a cross or warning mark in vermilion for
refused, failed or not yet verified (for example "no hardware has run it"). The mark, not the color,
carries the meaning; the badge never recolors the subject box it sits in. A "current version"
highlight uses the gold ramp with a bold label.

## Which step for what

| Element | Light figures (plots, Graphviz, Mermaid) | Dark blueprints (on CHARCOAL) |
|---|---|---|
| Background | PAPER | CHARCOAL with the grid |
| Group or box fill | 50 | 900 |
| Border, line, arrow | 500, or 700 where 500 is under 3:1 (`LIGHT_LINE`) | 500, or 200 where 500 is under 3:1 (`DARK_LINE`) |
| Header bar | 500 with its "text on 500" color | 700 with CREAM text |
| Body text | INK | CREAM |
| Colored label text | 700 on PAPER, 900 on a 50 fill | 200 on CHARCOAL or on a 900 fill |
| Secondary text | INK_SOFT | LIGHT_SOFT |
| Sub-parts inside a group | 200 fill with INK text, or a 50/200 alternation | 700 fill with CREAM text, or 900 with a 200 border |

`LIGHT_LINE` is 700 for yellow, lavender, gold, vermilion and gray and 500 for the rest; `DARK_LINE`
is 200 for red, blue, purple and maroon and 500 for the rest (`palette.py` computes both).

## Typography

### Fonts

| Stack | Fonts, in order | Used for |
|---|---|---|
| `FONT_SANS` | DejaVu Sans, Verdana, Bitstream Vera Sans, sans-serif | all text by default |
| `FONT_SANS_CONDENSED` | DejaVu Sans Condensed, Arial Narrow, DejaVu Sans, sans-serif | only in a blueprint whose layout was drawn for it |
| `FONT_MONO` | DejaVu Sans Mono, Menlo, Consolas, Liberation Mono, monospace | addresses, hex values, register and bit names, code, file names |

DejaVu is free (the Bitstream Vera license plus public-domain changes, a permissive license like the
OFL), ships with most Linux systems and with matplotlib, and has a large x-height and open counters,
which keep small labels legible. Verdana, which Windows and macOS ship, has nearly the same
proportions, so an SVG that a browser draws with the fallback keeps its layout.

**Not embedded, not outlined.** GitHub shows an SVG with whatever fonts the viewer has. Embedding
DejaVu Sans would add several hundred kilobytes to each figure (over the 300 KB budget), and outlining
text into paths would make it unsearchable and unreadable to screen readers. The blueprints and
wireframes are displayed as PNGs rendered here, so their type is fixed anyway; the SVG figures rely on
the stack.

**Regular width first.** Regular-width sans reads faster than condensed at small sizes (the Nielsen
Norman Group measured 11 % more reading time for condensed text), so new figures use `FONT_SANS`.
Existing blueprints drawn in DejaVu Sans Condensed keep it: switching to the wider face would push
labels into borders, and text size and layout stay as they are. For the same reason a restyle sets an
address or hex label in `FONT_MONO` only where the wider face still fits its box with margin (checked
in the visual review); elsewhere it keeps its face and takes the subject color only.

### Roles

Sizes are not part of this table: no figure's text gets larger or smaller in a restyle. Weight, style,
case, spacing and color are what the roles fix.

| Role | Font | Weight and style | Case and spacing | Color (dark blueprint / light figure) |
|---|---|---|---|---|
| Figure title | sans | bold | UPPERCASE, letter-spacing 1-2 px | CREAM / INK |
| Figure subtitle (version, codename) | sans | regular | as written | LIGHT_SOFT / INK_SOFT |
| Section or panel header | sans | bold | as written, letter-spacing 0.5-1 px | CREAM on the header bar / ON_500 or INK |
| Box header (a chip, a thread, a crate) | sans | bold | as written | CREAM / INK, or the subject's 200 / 700 step for a colored label |
| Body label | sans | regular | as written | CREAM / INK |
| Numbers in running text and on axes | sans, tabular figures | regular | as written | CREAM / INK |
| Addresses, hex, register and bit names, code | mono where it fits | regular (bold only as a box header) | as written, never re-cased | the subject's 200 step / 700 step, else CREAM / INK |
| Notes, asides, "not to scale", sources | sans | italic | as written | LIGHT_SOFT / INK_SOFT |
| Color key | sans | regular, swatch then name | lowercase subject names | LIGHT_SOFT / INK_SOFT |
| Title block (drawing number, revision, date) | sans names, mono identifiers | names bold, values regular | UPPERCASE names, letter-spacing 1 px | LIGHT_SOFT names, CREAM values |
| Refused or failed label | sans | bold | as written, with a cross or warning mark | vermilion 200 / vermilion 700 |

Plots follow the same roles: the axes title is bold, axis and tick labels regular INK, the legend
regular INK, notes italic INK_SOFT. Captions are the Markdown sentence and alt text around a figure
and take the page's own type. Tabular (same-width) figures are the data-visualization guides' advice
for numbers that are compared; DejaVu Sans's figures are tabular by default.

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

## Plots (matplotlib)

Every plotting script puts `docs/images/` on `sys.path`, imports `palette` and calls
`apply_matplotlib_style(<salt>)`. Series take subject colors where they have a subject and the
`CYCLE` order (blue, red, green, yellow, purple, gold, maroon, lavender) where they do not.

**Dark mode: plots have an opaque PAPER background.** A transparent plot cannot serve both GitHub
themes: text needs 4.5:1, and no single gray reaches that on both white and GitHub's dark page
`#0D1117` (the best compromise is about 4.3:1). A `<picture>` pair would double every plot and add
markup to every document. An opaque light card is readable in both modes, like the blueprints, which
are opaque dark cards.

## Graphviz

Graphs use `bgcolor="#FBF8F1"` (PAPER), `fontname="DejaVu Sans"`, node `fillcolor` step 50 of the
subject, `color` its `LIGHT_LINE`, `fontcolor` INK; clusters use a step 50 fill (or PAPER) with the
subject's line color for the border and bold INK labels; edges gray 500 (`#8E8D98`) unless the edge
itself belongs to a subject.

## Mermaid

Mermaid diagrams start with this init directive (mkdocs-material rejects YAML front matter in Mermaid
blocks, so the directive is the one form both GitHub and the site accept). Keep any existing
`flowchart` options by adding them beside `themeVariables` in the same directive.

```text
%%{init: {"theme": "base", "themeVariables": {"fontFamily": "DejaVu Sans, Verdana, Bitstream Vera Sans, sans-serif", "background": "#FBF8F1", "primaryColor": "#EFEFF1", "primaryBorderColor": "#58575E", "primaryTextColor": "#24242B", "secondaryColor": "#F1EFF9", "secondaryBorderColor": "#615985", "tertiaryColor": "#FDF4DF", "tertiaryBorderColor": "#805E0F", "lineColor": "#8E8D98", "textColor": "#24242B", "edgeLabelBackground": "#FBF8F1", "clusterBkg": "#FBF8F1", "clusterBorder": "#58575E", "titleColor": "#24242B", "noteBkgColor": "#FDF4DF", "noteBorderColor": "#805E0F", "noteTextColor": "#24242B", "actorBkg": "#E6E4F0", "actorBorder": "#4F3C93", "actorTextColor": "#24242B", "actorLineColor": "#8E8D98", "signalColor": "#8E8D98", "signalTextColor": "#24242B", "labelBoxBkgColor": "#F1EFF9", "labelBoxBorderColor": "#615985", "labelTextColor": "#24242B", "loopTextColor": "#24242B", "activationBkgColor": "#F1EFF9", "activationBorderColor": "#615985", "labelBackgroundColor": "#FBF8F1", "stateLabelColor": "#24242B", "compositeBackground": "#FBF8F1", "compositeTitleBackground": "#EFEFF1", "altBackground": "#EFEFF1", "stateBkg": "#EFEFF1", "transitionColor": "#8E8D98", "transitionLabelColor": "#24242B"}}}%%
```

and use these class definitions for subjects (`class nodeId cpu`, or `:::cpu`; a subgraph takes
`class subgraphId cpu` too):

```text
classDef cpu fill:#F9E1E4,stroke:#D7263D,stroke-width:1.5px,color:#24242B
classDef ppu fill:#E2E9F7,stroke:#2D5FC4,stroke-width:1.5px,color:#24242B
classDef apu fill:#DFEEE6,stroke:#17874A,stroke-width:1.5px,color:#24242B
classDef cartridge fill:#FDF4DF,stroke:#805E0F,stroke-width:1.5px,color:#24242B
classDef bus fill:#F1EFF9,stroke:#615985,stroke-width:1.5px,color:#24242B
classDef frontend fill:#E6E4F0,stroke:#4F3C93,stroke-width:1.5px,color:#24242B
classDef service fill:#F7F1E2,stroke:#7A5F1D,stroke-width:1.5px,color:#24242B
classDef mister fill:#EFE0E2,stroke:#8E1F2F,stroke-width:1.5px,color:#24242B
classDef refused fill:#FDEAE2,stroke:#96421C,stroke-width:1.5px,color:#24242B,stroke-dasharray:6 3
classDef neutral fill:#EFEFF1,stroke:#58575E,stroke-width:1.5px,color:#24242B
```

Light node fills with INK text and mid-gray `#8E8D98` edges read on both GitHub themes (edges are
3:1 or more on white and on `#0D1117`). Edge labels and group titles sit on PAPER boxes, never on the
page itself. In a sequence diagram the message text would sit on the page, so the body is wrapped in
`rect rgb(251, 248, 241)` ... `end` to give it a PAPER background.

## Blueprints, illustrations and wireframes

The agy blueprints, concept illustrations and wireframes keep their engineering-drawing look (grid,
panels, title block) on CHARCOAL instead of navy. Charcoal was chosen over navy because blue is a
subject color (the PPU): on a navy ground the PPU's blue groups and the background would blur
together, while a neutral SNES-gray ground lets every subject hue read at its own value. Panels without
a subject use the gray ramp (900 fill, 500 border, 700 header). Panels with a subject use that
subject's ramp.

**Color key.** A blueprint that uses subject colors carries a small key: a row of swatches labelled
with the subject names it uses, only those, placed in the title block or another empty area, never over
a label or a line. Figures that use only one subject or only the gray structure need no key.

When a figure is recolored, its text and layout stay exactly as they are; only fills, strokes and
type styles change (a label may move only to fix a crossing).

## Contrast

Every text/background pair the rules above allow is checked with the WCAG 2.x formula by
`python3 palette.py` (`--markdown` prints this table). Text needs 4.5:1, lines and borders 3:1.

| Pair | Ratio | Needs | Result |
|---|---|---|---|
| light: INK on red-50 fill (`#24242B` on `#F9E1E4`) | 12.42 | 4.5 | pass |
| light: red-900 text on red-50 fill (`#471922` on `#F9E1E4`) | 11.83 | 4.5 | pass |
| light: ON_500 text on red-500 header (`#FFFFFF` on `#D7263D`) | 4.96 | 4.5 | pass |
| light: red-700 text on PAPER (`#851826` on `#FBF8F1`) | 9.18 | 4.5 | pass |
| light: red line on PAPER (`#D7263D` on `#FBF8F1`) | 4.68 | 3 | pass |
| light: red border on red-50 fill (`#D7263D` on `#F9E1E4`) | 4.00 | 3 | pass |
| dark: CREAM on red-900 fill (`#EFE6D2` on `#471922`) | 11.83 | 4.5 | pass |
| dark: CREAM on red-700 header (`#EFE6D2` on `#851826`) | 7.85 | 4.5 | pass |
| dark: red-200 text on red-900 fill (`#EC97A2` on `#471922`) | 6.65 | 4.5 | pass |
| dark: red-200 text on CHARCOAL (`#EC97A2` on `#1B1C22`) | 7.70 | 4.5 | pass |
| dark: red border on CHARCOAL (`#EC97A2` on `#1B1C22`) | 7.70 | 3 | pass |
| dark: red border on red-900 fill (`#EC97A2` on `#471922`) | 6.65 | 3 | pass |
| dark: red-200 line on red-900 fill (`#EC97A2` on `#471922`) | 6.65 | 3 | pass |
| light: INK on yellow-50 fill (`#24242B` on `#FDF4DF`) | 14.08 | 4.5 | pass |
| light: yellow-900 text on yellow-50 fill (`#4E3D1A` on `#FDF4DF`) | 9.56 | 4.5 | pass |
| light: ON_500 text on yellow-500 header (`#24242B` on `#F2B21C`) | 8.19 | 4.5 | pass |
| light: yellow-700 text on PAPER (`#805E0F` on `#FBF8F1`) | 5.62 | 4.5 | pass |
| light: yellow line on PAPER (`#805E0F` on `#FBF8F1`) | 5.62 | 3 | pass |
| light: yellow border on yellow-50 fill (`#805E0F` on `#FDF4DF`) | 5.44 | 3 | pass |
| dark: CREAM on yellow-900 fill (`#EFE6D2` on `#4E3D1A`) | 8.43 | 4.5 | pass |
| dark: CREAM on yellow-700 header (`#EFE6D2` on `#805E0F`) | 4.80 | 4.5 | pass |
| dark: yellow-200 text on yellow-900 fill (`#F9DA92` on `#4E3D1A`) | 7.71 | 4.5 | pass |
| dark: yellow-200 text on CHARCOAL (`#F9DA92` on `#1B1C22`) | 12.52 | 4.5 | pass |
| dark: yellow border on CHARCOAL (`#F2B21C` on `#1B1C22`) | 9.03 | 3 | pass |
| dark: yellow border on yellow-900 fill (`#F2B21C` on `#4E3D1A`) | 5.56 | 3 | pass |
| dark: yellow-200 line on yellow-900 fill (`#F9DA92` on `#4E3D1A`) | 7.71 | 3 | pass |
| light: INK on blue-50 fill (`#24242B` on `#E2E9F7`) | 12.65 | 4.5 | pass |
| light: blue-900 text on blue-50 fill (`#1A2845` on `#E2E9F7`) | 12.02 | 4.5 | pass |
| light: ON_500 text on blue-500 header (`#FFFFFF` on `#2D5FC4`) | 5.92 | 4.5 | pass |
| light: blue-700 text on PAPER (`#1C3B7A` on `#FBF8F1`) | 10.12 | 4.5 | pass |
| light: blue line on PAPER (`#2D5FC4` on `#FBF8F1`) | 5.58 | 3 | pass |
| light: blue border on blue-50 fill (`#2D5FC4` on `#E2E9F7`) | 4.86 | 3 | pass |
| dark: CREAM on blue-900 fill (`#EFE6D2` on `#1A2845`) | 11.80 | 4.5 | pass |
| dark: CREAM on blue-700 header (`#EFE6D2` on `#1C3B7A`) | 8.65 | 4.5 | pass |
| dark: blue-200 text on blue-900 fill (`#9AB2E3` on `#1A2845`) | 6.87 | 4.5 | pass |
| dark: blue-200 text on CHARCOAL (`#9AB2E3` on `#1B1C22`) | 7.97 | 4.5 | pass |
| dark: blue border on CHARCOAL (`#9AB2E3` on `#1B1C22`) | 7.97 | 3 | pass |
| dark: blue border on blue-900 fill (`#9AB2E3` on `#1A2845`) | 6.87 | 3 | pass |
| dark: blue-200 line on blue-900 fill (`#9AB2E3` on `#1A2845`) | 6.87 | 3 | pass |
| light: INK on green-50 fill (`#24242B` on `#DFEEE6`) | 12.85 | 4.5 | pass |
| light: green-900 text on green-50 fill (`#153226` on `#DFEEE6`) | 11.55 | 4.5 | pass |
| light: ON_500 text on green-500 header (`#FFFFFF` on `#17874A`) | 4.56 | 4.5 | pass |
| light: green-700 text on PAPER (`#0E542E` on `#FBF8F1`) | 8.51 | 4.5 | pass |
| light: green line on PAPER (`#17874A` on `#FBF8F1`) | 4.30 | 3 | pass |
| light: green border on green-50 fill (`#17874A` on `#DFEEE6`) | 3.81 | 3 | pass |
| dark: CREAM on green-900 fill (`#EFE6D2` on `#153226`) | 11.16 | 4.5 | pass |
| dark: CREAM on green-700 header (`#EFE6D2` on `#0E542E`) | 7.27 | 4.5 | pass |
| dark: green-200 text on green-900 fill (`#90C5A8` on `#153226`) | 7.08 | 4.5 | pass |
| dark: green-200 text on CHARCOAL (`#90C5A8` on `#1B1C22`) | 8.69 | 4.5 | pass |
| dark: green border on CHARCOAL (`#17874A` on `#1B1C22`) | 3.72 | 3 | pass |
| dark: green border on green-900 fill (`#17874A` on `#153226`) | 3.03 | 3 | pass |
| dark: green-200 line on green-900 fill (`#90C5A8` on `#153226`) | 7.08 | 3 | pass |
| light: INK on purple-50 fill (`#24242B` on `#E6E4F0`) | 12.27 | 4.5 | pass |
| light: purple-900 text on purple-50 fill (`#231E39` on `#E6E4F0`) | 12.70 | 4.5 | pass |
| light: ON_500 text on purple-500 header (`#FFFFFF` on `#4F3C93`) | 8.75 | 4.5 | pass |
| light: purple-700 text on PAPER (`#31255B` on `#FBF8F1`) | 12.80 | 4.5 | pass |
| light: purple line on PAPER (`#4F3C93` on `#FBF8F1`) | 8.25 | 3 | pass |
| light: purple border on purple-50 fill (`#4F3C93` on `#E6E4F0`) | 6.97 | 3 | pass |
| dark: CREAM on purple-900 fill (`#EFE6D2` on `#231E39`) | 12.85 | 4.5 | pass |
| dark: CREAM on purple-700 header (`#EFE6D2` on `#31255B`) | 10.94 | 4.5 | pass |
| dark: purple-200 text on purple-900 fill (`#ABA1CB` on `#231E39`) | 6.60 | 4.5 | pass |
| dark: purple-200 text on CHARCOAL (`#ABA1CB` on `#1B1C22`) | 7.03 | 4.5 | pass |
| dark: purple border on CHARCOAL (`#ABA1CB` on `#1B1C22`) | 7.03 | 3 | pass |
| dark: purple border on purple-900 fill (`#ABA1CB` on `#231E39`) | 6.60 | 3 | pass |
| dark: purple-200 line on purple-900 fill (`#ABA1CB` on `#231E39`) | 6.60 | 3 | pass |
| light: INK on lavender-50 fill (`#24242B` on `#F1EFF9`) | 13.55 | 4.5 | pass |
| light: lavender-900 text on lavender-50 fill (`#37344A` on `#F1EFF9`) | 10.53 | 4.5 | pass |
| light: ON_500 text on lavender-500 header (`#24242B` on `#9C8FD6`) | 5.37 | 4.5 | pass |
| light: lavender-700 text on PAPER (`#615985` on `#FBF8F1`) | 6.04 | 4.5 | pass |
| light: lavender line on PAPER (`#615985` on `#FBF8F1`) | 6.04 | 3 | pass |
| light: lavender border on lavender-50 fill (`#615985` on `#F1EFF9`) | 5.63 | 3 | pass |
| dark: CREAM on lavender-900 fill (`#EFE6D2` on `#37344A`) | 9.65 | 4.5 | pass |
| dark: CREAM on lavender-700 header (`#EFE6D2` on `#615985`) | 5.16 | 4.5 | pass |
| dark: lavender-200 text on lavender-900 fill (`#CFC9EB` on `#37344A`) | 7.54 | 4.5 | pass |
| dark: lavender-200 text on CHARCOAL (`#CFC9EB` on `#1B1C22`) | 10.69 | 4.5 | pass |
| dark: lavender border on CHARCOAL (`#9C8FD6` on `#1B1C22`) | 5.92 | 3 | pass |
| dark: lavender border on lavender-900 fill (`#9C8FD6` on `#37344A`) | 4.17 | 3 | pass |
| dark: lavender-200 line on lavender-900 fill (`#CFC9EB` on `#37344A`) | 7.54 | 3 | pass |
| light: INK on maroon-50 fill (`#24242B` on `#EFE0E2`) | 12.06 | 4.5 | pass |
| light: maroon-900 text on maroon-50 fill (`#34171F` on `#EFE0E2`) | 12.75 | 4.5 | pass |
| light: ON_500 text on maroon-500 header (`#FFFFFF` on `#8E1F2F`) | 8.80 | 4.5 | pass |
| light: maroon-700 text on PAPER (`#58131D` on `#FBF8F1`) | 12.98 | 4.5 | pass |
| light: maroon line on PAPER (`#8E1F2F` on `#FBF8F1`) | 8.29 | 3 | pass |
| light: maroon border on maroon-50 fill (`#8E1F2F` on `#EFE0E2`) | 6.88 | 3 | pass |
| dark: CREAM on maroon-900 fill (`#EFE6D2` on `#34171F`) | 13.13 | 4.5 | pass |
| dark: CREAM on maroon-700 header (`#EFE6D2` on `#58131D`) | 11.09 | 4.5 | pass |
| dark: maroon-200 text on maroon-900 fill (`#C9939B` on `#34171F`) | 6.31 | 4.5 | pass |
| dark: maroon-200 text on CHARCOAL (`#C9939B` on `#1B1C22`) | 6.58 | 4.5 | pass |
| dark: maroon border on CHARCOAL (`#C9939B` on `#1B1C22`) | 6.58 | 3 | pass |
| dark: maroon border on maroon-900 fill (`#C9939B` on `#34171F`) | 6.31 | 3 | pass |
| dark: maroon-200 line on maroon-900 fill (`#C9939B` on `#34171F`) | 6.31 | 3 | pass |
| light: INK on gold-50 fill (`#24242B` on `#F7F1E2`) | 13.68 | 4.5 | pass |
| light: gold-900 text on gold-50 fill (`#42371E` on `#F7F1E2`) | 10.37 | 4.5 | pass |
| light: ON_500 text on gold-500 header (`#24242B` on `#C59A2E`) | 5.90 | 4.5 | pass |
| light: gold-700 text on PAPER (`#7A5F1D` on `#FBF8F1`) | 5.69 | 4.5 | pass |
| light: gold line on PAPER (`#7A5F1D` on `#FBF8F1`) | 5.69 | 3 | pass |
| light: gold border on gold-50 fill (`#7A5F1D` on `#F7F1E2`) | 5.35 | 3 | pass |
| dark: CREAM on gold-900 fill (`#EFE6D2` on `#42371E`) | 9.42 | 4.5 | pass |
| dark: CREAM on gold-700 header (`#EFE6D2` on `#7A5F1D`) | 4.86 | 4.5 | pass |
| dark: gold-200 text on gold-900 fill (`#E3CF9B` on `#42371E`) | 7.60 | 4.5 | pass |
| dark: gold-200 text on CHARCOAL (`#E3CF9B` on `#1B1C22`) | 11.06 | 4.5 | pass |
| dark: gold border on CHARCOAL (`#C59A2E` on `#1B1C22`) | 6.50 | 3 | pass |
| dark: gold border on gold-900 fill (`#C59A2E` on `#42371E`) | 4.47 | 3 | pass |
| dark: gold-200 line on gold-900 fill (`#E3CF9B` on `#42371E`) | 7.60 | 3 | pass |
| light: INK on vermilion-50 fill (`#24242B` on `#FDEAE2`) | 13.25 | 4.5 | pass |
| light: vermilion-900 text on vermilion-50 fill (`#4E2B1E` on `#FDEAE2`) | 10.69 | 4.5 | pass |
| light: ON_500 text on vermilion-500 header (`#24242B` on `#F26B2D`) | 5.08 | 4.5 | pass |
| light: vermilion-700 text on PAPER (`#96421C` on `#FBF8F1`) | 6.40 | 4.5 | pass |
| light: vermilion line on PAPER (`#96421C` on `#FBF8F1`) | 6.40 | 3 | pass |
| light: vermilion border on vermilion-50 fill (`#96421C` on `#FDEAE2`) | 5.83 | 3 | pass |
| dark: CREAM on vermilion-900 fill (`#EFE6D2` on `#4E2B1E`) | 10.02 | 4.5 | pass |
| dark: CREAM on vermilion-700 header (`#EFE6D2` on `#96421C`) | 5.47 | 4.5 | pass |
| dark: vermilion-200 text on vermilion-900 fill (`#F9B89A` on `#4E2B1E`) | 7.32 | 4.5 | pass |
| dark: vermilion-200 text on CHARCOAL (`#F9B89A` on `#1B1C22`) | 9.99 | 4.5 | pass |
| dark: vermilion border on CHARCOAL (`#F26B2D` on `#1B1C22`) | 5.60 | 3 | pass |
| dark: vermilion border on vermilion-900 fill (`#F26B2D` on `#4E2B1E`) | 4.10 | 3 | pass |
| dark: vermilion-200 line on vermilion-900 fill (`#F9B89A` on `#4E2B1E`) | 7.32 | 3 | pass |
| light: INK on gray-50 fill (`#24242B` on `#EFEFF1`) | 13.42 | 4.5 | pass |
| light: gray-900 text on gray-50 fill (`#34333A` on `#EFEFF1`) | 10.88 | 4.5 | pass |
| light: ON_500 text on gray-500 header (`#24242B` on `#8E8D98`) | 4.71 | 4.5 | pass |
| light: gray-700 text on PAPER (`#58575E` on `#FBF8F1`) | 6.73 | 4.5 | pass |
| light: gray line on PAPER (`#58575E` on `#FBF8F1`) | 6.73 | 3 | pass |
| light: gray border on gray-50 fill (`#58575E` on `#EFEFF1`) | 6.22 | 3 | pass |
| dark: CREAM on gray-900 fill (`#EFE6D2` on `#34333A`) | 10.07 | 4.5 | pass |
| dark: CREAM on gray-700 header (`#EFE6D2` on `#58575E`) | 5.76 | 4.5 | pass |
| dark: gray-200 text on gray-900 fill (`#C9C8CE` on `#34333A`) | 7.52 | 4.5 | pass |
| dark: gray-200 text on CHARCOAL (`#C9C8CE` on `#1B1C22`) | 10.23 | 4.5 | pass |
| dark: gray border on CHARCOAL (`#8E8D98` on `#1B1C22`) | 5.19 | 3 | pass |
| dark: gray border on gray-900 fill (`#8E8D98` on `#34333A`) | 3.82 | 3 | pass |
| dark: gray-200 line on gray-900 fill (`#C9C8CE` on `#34333A`) | 7.52 | 3 | pass |
| light: INK on PAPER (`#24242B` on `#FBF8F1`) | 14.53 | 4.5 | pass |
| light: INK_SOFT on PAPER (`#55545E` on `#FBF8F1`) | 7.03 | 4.5 | pass |
| light: INK on GitHub light (`#24242B` on `#FFFFFF`) | 15.42 | 4.5 | pass |
| dark: CREAM on CHARCOAL (`#EFE6D2` on `#1B1C22`) | 13.69 | 4.5 | pass |
| dark: LIGHT_SOFT on CHARCOAL (`#B8B7C2` on `#1B1C22`) | 8.57 | 4.5 | pass |
| page: PAPER figure edge on GitHub dark (`#FBF8F1` on `#0D1117`) | 17.84 | 3 | pass |
| page: CHARCOAL figure edge on GitHub light (`#1B1C22` on `#FFFFFF`) | 16.99 | 3 | pass |
| mermaid: gray-500 edge on GitHub light (`#8E8D98` on `#FFFFFF`) | 3.27 | 3 | pass |
| mermaid: gray-500 edge on GitHub dark (`#8E8D98` on `#0D1117`) | 5.78 | 3 | pass |
