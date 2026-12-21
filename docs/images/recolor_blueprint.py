#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 DoubleGate
# SPDX-License-Identifier: GPL-3.0-or-later
"""Put an agy blueprint, illustration or wireframe onto STYLE.md's palette.

Usage: python3 recolor_blueprint.py FILE.svg [FILE.svg ...]   (rewrites in place)
       python3 recolor_blueprint.py --check FILE.svg ...        (report only)

What it changes, and nothing else:

1. Every color in a tag's attributes or in a <style> block is mapped to the
   palette: the pale blue text and line colors to WHITE and LIGHT_SOFT, the
   cyan accent to lavender 200, the yellow, green and purple accents to their
   ramps. The navy ground, panels and the grid pattern stay as drawn: the
   blueprints keep their own blue, so one file reads the same in GitHub's
   light and dark modes.
2. Boxes get their subject's color (STYLE.md, "Subjects", "Which step for
   what"): a box whose own title (the top-most text inside it that no smaller
   box holds) names a subject is drawn as that subject: up to 4.5 % of the
   drawing, a leaf takes the 200 tint with a 500 border and a small group the
   50 tint, the title in the 700 shade and body text INK; a larger panel keeps
   its blue and takes the DARK_LINE border, its header text BLUE_TEXT. Lines
   that start or end on a subject box (pins, arrows) take its line color;
   short floating labels that name one subject take its BLUE_TEXT; boxes with
   no subject of their own inherit a small group's. A refusal is dashed and
   never filled. No 700 or 900 fill is used on the blue (darkened hues read
   as brown). The overrides are inline ``style`` properties, which win over
   the drawing's CSS classes.
3. Per-file decisions in ``OVERRIDES`` (a box title matched to a subject, or
   to None) take precedence over the keywords; crate names keep one subject.
4. Wireframes (``*-layout.svg``) get the on-screen pad's colors
   (``controller_marks``) and no key; other figures get a color key.
5. Box titles get the wording rules (``fix_wording``): no leading "the" on a
   short name, a capital first letter, CPU and NES in capitals, RustyNES
   spelled so. Each change is printed. Code, crate names, wireframe UI
   strings and sentences keep their wording.

Apart from those titles, text content is never touched: the script refuses to
write a file whose other text nodes differ from the input. Geometry is read
from absolute x/y/width/height; the agy drawings use no transforms (the script
refuses a file that does).
"""

from __future__ import annotations

import html
import os
import re
import sys
from collections.abc import Mapping
from dataclasses import dataclass, field
from pathlib import Path


def _load_palette():
    """Load docs/images/palette.py from beside this file (no sys.path edits)."""
    import importlib.util

    spec = importlib.util.spec_from_file_location(
        "palette", Path(__file__).resolve().parent / "palette.py"
    )
    assert spec is not None and spec.loader is not None
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


P = _load_palette()


def _load_title_case():
    import importlib.util

    spec = importlib.util.spec_from_file_location(
        "title_case", Path(__file__).resolve().parent / "title_case.py"
    )
    assert spec is not None and spec.loader is not None
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


TC = _load_title_case()

R = P.RAMP
# "current" marks the current release (STYLE.md, "Status marks"): gold, no key entry.
SUBJ = {**P.SUBJECT, "current": "orange"}  # the current release (coordinator, 2026-12-20)
WHITE, LIGHT_SOFT = P.WHITE, P.LIGHT_SOFT

# ---------------------------------------------------------------------------
# 1. Global color map.
# ---------------------------------------------------------------------------
_PALE = "#e8eef6 #f7f9fc #f1f5f9 #ffffff #e2e8f0 #dbe9ff #d4e2f4 #d0dff0 #d5dfec #d4e3f4"
_SOFT = "#c8dcf2 #9ec0e6 #a9c3e0 #9fb6d4 #c6d7eb #c3d4ec #b9d7f5 #cbd5e1 #9bb4d1 #8fb0d6 #c6d8ee #c4d7ee #c2d6ee"
EXPLICIT = {
    **dict.fromkeys(_PALE.split(), WHITE),
    **dict.fromkeys(_SOFT.split(), LIGHT_SOFT),
    **dict.fromkeys(["#7fc8ff", "#7ec8ff", "#8be0ff", "#8ab4f8"], R["lavender"][200]),
    "#1d4ed8": R["blue"][500],
    # The drawings' generic amber highlight is not a subject: it becomes white
    # (yellow means the cartridge in every figure, STYLE.md).
    **dict.fromkeys(["#ffd27f", "#ffd166", "#f0b84c", "#f0b45a", "#ffe8c2", "#ebd1a7"], WHITE),
    "#fff7ed": R["yellow"][50],
    "#92400e": R["yellow"][700],
    "#543612": P.BLUEPRINT_PANEL,  # a brown fill: never a darkened yellow on the blue
    "#8be9a8": R["green"][200],
    "#5b21b6": R["purple"][500],
    "#a78bfa": R["purple"][200],
    "#e6e0ff": R["lavender"][50],
    "#cfc6f5": R["lavender"][200],
    "#000080": P.BLUEPRINT,
    "#1b2430": P.BLUEPRINT,
}
NAMED = {"white": "#ffffff", "black": "#000000", "navy": "#000080"}


def _norm(c: str) -> str:
    c = NAMED.get(c.lower(), c.lower())
    if re.fullmatch(r"#[0-9a-f]{3}", c):
        c = "#" + "".join(ch * 2 for ch in c[1:])
    return c


def map_color(c: str) -> str:
    """Map one source color to the palette (unchanged if it is unknown)."""
    n = _norm(c)
    if n in EXPLICIT:
        return EXPLICIT[n]
    if not re.fullmatch(r"#[0-9a-f]{6}", n) or n == "#000000":
        return c
    # Navy and slate structure (the blueprint ground, panels, header bands)
    # stays: the blueprints keep their own blue (STYLE.md).
    return c


def _navy(c: str) -> bool:
    n = _norm(c)
    if not re.fullmatch(r"#[0-9a-f]{6}", n):
        return False
    r, g, b = (int(n[i : i + 2], 16) for i in (1, 3, 5))
    return b > r and b >= g and max(r, g, b) < 0x90


COLOR_RE = re.compile(r"#[0-9A-Fa-f]{6}\b|#[0-9A-Fa-f]{3}\b|\b(?:white|[Nn]avy)\b")
PALETTE_HEX = {v.lower() for ramp in R.values() for v in ramp.values()} | {
    x.lower() for x in (P.WHITE, P.LIGHT_SOFT, P.BLUEPRINT, P.INK, P.INK_SOFT, P.PAPER)
}


def recolor_fragment(s: str, unknown: set[str]) -> str:
    def sub(m: re.Match[str]) -> str:
        out = map_color(m.group(0))
        if out == m.group(0) and m.group(0).lower() not in PALETTE_HEX and not _navy(out):
            unknown.add(out)
        return out

    return COLOR_RE.sub(sub, s)


# ---------------------------------------------------------------------------
# 2. Subjects.
# ---------------------------------------------------------------------------
KEYWORDS = [
    ("refused", r"(?<!not )\b(refus\w*|reject\w*|fail\w*|errors?)\b"),
    (
        "mister",
        r"\b(mister|fpga|rtl|verilog|systemverilog|quartus|bitstreams?|co-?sim\w*|de10\w*|rbf)\b",
    ),
    (
        "service",
        r"\b(worker|cloudflare|hosted|lobby|relay|turn|webrtc|udp|spectat\w*|netplay|peers?|network)\b",
    ),
    (
        "cartridge",
        (
            r"\b(mappers?|cartridge|cart|prg\w*|chr\w*|mmc\d\w*|boards?|ines|nes 2\.0|fds|vrc\d*\w*|epsm|ym2608|"
            r"n163|sunsoft|fme-7|rustynes-mappers)\b"
        ),
    ),
    (
        "apu",
        r"\b(apu|audio|mixer|dmc|pulse|triangle|noise|frame counter|cpal|samples?|sound|rustynes-apu)\b",
    ),
    (
        "ppu",
        r"\b(ppu|2c02|video|nametables?|oam|palettes?|sprites?|rustynes-ppu|pixels?|framebuffer|vram|loopy)\b",
    ),
    ("cpu", r"\b(cpu|6502|rustynes-cpu|opcodes?)\b"),
    ("bus", r"\b(bus|systembus|clock|scheduler|master clock|timing|lockstep|dma|nmi|irq)\b"),
    (
        "frontend",
        (
            r"\b(frontend|desktop|window|web|wasm|browser|libretro|retroarch|android|ios|ipados|windows|macos|linux|egui|"
            r"winit|mobile|"
            r"hosts?)\b"
        ),
    ),
]

# Per-file decisions: {file name: {box title (exact): subject or None}}.
OVERRIDES: dict[str, dict[str, str | None]] = {
    "*": {
        "tools": None,
        "CURRENT": "current",
        # Crates keep one subject in every figure (as in modern-features/crates.dot).
        "rustynes-core": "bus",
        "rustynes-gfx-shaders": "ppu",
        "rustynes-hdpack": "ppu",
        "rustynes-ra": "service",
        "rustynes-cheevos": "service",
    },  # the tools layer is structure (gray), whatever it lists
    # Not refusals: a mutation that makes a gate fail, a test outcome, a decision.
    # The ladder takes the same colors in every figure (ART-DIRECTION 2.8):
    # rung 4 (2A03) green, rung 5 (NROM + AccuracyCoin) yellow, rung 0 neutral.
    "cosim-blueprint.svg": {
        "every gate is first shown by mutation to fail (caught / not caught)": None,
        "2A03": "apu",
        "NROM + AccuracyCoin": "cartridge",
    },
    "mister-blueprint.svg": {
        "pass, fail or": None,
        "NROM + AccuracyCoin: status vector entry for entry (closed)": "cartridge",
        "2A03: integer channel levels (closed; independent oracle: blargg APU suites)": "apu",
    },
    # Every route is the service's (ART-DIRECTION 4.1).
    "hosted-blueprint.svg": {
        "/signal": "service",
        "/ra/dorequest.php": "service",
        "/challenge/...": "service",
        "an IPv6 caller is counted by its network;": None,
    },
    "mapper-blueprint.svg": {
        "IRQ counter families": "cartridge",  # the counters live on the cart
        "Box<dyn Mapper>": "cartridge",
        "System bus": "bus",
    },
    "performance-blueprint.svg": {
        "Adopt or reject, and": None,
        "5": None,
        "no timing verdict; nothing slower than about 2% reproduces": None,
    },
    # Settings tabs are UI, not subjects (ART-DIRECTION 4.2).
    "desktop-layout.svg": {"Video": None, "Audio": None},
    # The relay and the spectators are the hosted service's (ART-DIRECTION 4.1).
    "rollback-spectate.svg": {
        "The relay: /spectate/<match>": "service",
        "EdgeSpectator": "service",
    },
    "apu-blueprint.svg": {
        "Sum": "apu",
        "$4000-$4003": "apu",
        "$4004-$4007": "apu",
        "$4008-$400B": "apu",
        "$400C-$400F": "apu",
        "$4015": "apu",
        "$4017": "apu",
        "Frame IRQ flag:": "apu",  # the APU's own IRQ (ART-DIRECTION 4.1)
        "No IRQ": "apu",
    },
    "RustyNES_Arch-Blueprint_1-v2.svg": {
        "$4020-$FFFF": "cartridge"
    },  # the mixer's sum is the APU's, not the CPU's
    "cpu-blueprint.svg": {
        "Registers": "cpu",
        # ART-DIRECTION 4.1: the register boxes and the CPU's own interrupts are the CPU's.
        "A": "cpu",
        "X": "cpu",
        "Y": "cpu",
        "PC": "cpu",
        "S": "cpu",
        "Power-on": "cpu",
        "8 bits": "cpu",  # A, X and Y: the value line sits above the name
        "NMI": "cpu",
        "Reset": "cpu",
        "Cartridge space": "cartridge",
    },
    # The PPU's own registers, as the CPU sees them, are the PPU's.
    "ppu-blueprint.svg": {"CPU-facing registers": "ppu", "Internal registers": "ppu"},
    "divergence-lens-concept.svg": {"FOR DIFFERS: RE-RUN & READ": "ppu"},
    "scheduler-blueprint.svg": {
        # The read and write cycle bars show timing: the bus's lavender (4.1).
        "5 master clocks before the access": "bus",
        "7 after (read at 5)": "bus",
        "7 before": "bus",
        "5 after (write at 7)": "bus",
        "Clocks": "bus",
        "One counter": "bus",
        "NTSC: CPU = master / 12 = 1.789773 MHz; PPU = master / 4 = 5.369318 MHz": "bus",
        "PAL: CPU / 16; PPU / 5; 3.2 dots per CPU cycle": "bus",
        "Dendy: CPU / 15; PPU / 5; 3 dots per CPU cycle": "bus",
    },
}
VERSION_RE = re.compile(r"v\d+\.\d+(\.\d+)?\b")


@dataclass(eq=False)
class Box:
    idx: int  # index of the tag in the token list
    x: float
    y: float
    w: float
    h: float
    texts: list[tuple[float, float, str, int]] = field(default_factory=list)
    subject: str | None = None
    parent: Box | None = None
    header: bool = False
    title_block: bool = False
    subject_panel: bool = False  # the figure's own subject panel (ART-DIRECTION 2.4)
    inherited: bool = False  # took its subject from a group, so outline only
    outline: bool = False  # drawn with fill="none"

    def contains(self, x: float, y: float) -> bool:
        return (
            self.x - 0.5 <= x <= self.x + self.w + 0.5
            and self.y - 0.5 <= y <= self.y + self.h + 0.5
        )

    def inside(self, o: Box) -> bool:
        return (
            o.x - 0.5 <= self.x
            and o.y - 0.5 <= self.y
            and self.x + self.w <= o.x + o.w + 0.5
            and self.y + self.h <= o.y + o.h + 0.5
        )

    @property
    def area(self) -> float:
        return self.w * self.h


TOKEN_RE = re.compile(r"(<!--.*?-->|<style\b.*?</style>|<[^>]+>)", re.DOTALL)
ATTR_RE = re.compile(r'([\w:-]+)\s*=\s*"([^"]*)"')


def _f(v: str | None) -> float | None:
    m = re.match(r"-?[\d.]+", v) if v else None
    return float(m.group(0)) if m else None


def classify(title: str, overrides: dict[str, str | None], limit: int = 45) -> str | None:
    if title in overrides:
        return overrides[title]
    low = {k.lower(): v for k, v in overrides.items()}
    if title.lower() in low:  # the same title after the title-case pass
        return low[title.lower()]
    first = title.split()[0].strip(":,") if title.split() else ""
    if first.startswith("rustynes-") and first in overrides:
        return overrides[first]  # a crate keeps its subject whatever follows its name
    t = title.lower()
    for subj, rx in KEYWORDS:
        # A long sentence names many things: only a refusal, or a subject
        # named in its first words (a lead-in such as "6502 functional:"),
        # colors it.
        if re.search(rx, t) and (len(t) <= limit or subj == "refused" or re.search(rx, t[:24])):
            return subj
    return None


def set_style(tag: str, props: Mapping[str, str | None]) -> str:
    """Add or replace properties in a start tag's style attribute (None: skip)."""
    props = {k: v for k, v in props.items() if v is not None}
    m = re.search(r'\sstyle="([^"]*)"', tag)
    if m:
        items = [p.strip() for p in m.group(1).split(";") if p.strip()]
        keep = [p for p in items if p.split(":")[0].strip() not in props]
        new = ";".join(keep + [f"{k}:{v}" for k, v in props.items()])
        return tag[: m.start(1)] + new + tag[m.end(1) :]
    end = -2 if tag.endswith("/>") else -1
    return (
        tag[:end].rstrip()
        + f' style="{";".join(f"{k}:{v}" for k, v in props.items())}"'
        + tag[end:]
    )


def text_nodes(src: str) -> list[str]:
    return TOKEN_RE.split(src)[::2]


def _endpoints(tag: str, a: dict[str, str]) -> tuple[float, float, float, float] | None:
    """First and last point of a line, polyline or path (absolute coordinates only)."""
    if tag == "line":
        v = [_f(a.get(k)) for k in ("x1", "y1", "x2", "y2")]
        return None if None in v else (v[0], v[1], v[2], v[3])  # type: ignore[return-value]
    raw = a.get("points") if tag == "polyline" else a.get("d")
    if not raw or (tag == "path" and re.search(r"[a-z]", raw.replace("e", ""))):
        return None  # relative path commands: skip
    nums = [float(n) for n in re.findall(r"-?\d+(?:\.\d+)?", raw)]
    if len(nums) < 4:
        return None
    if tag == "path" and re.search(r"[HV]", raw):
        return None
    return nums[0], nums[1], nums[-2], nums[-1]


def _on_edge(b: Box, x: float, y: float, tol: float = 3.0) -> bool:
    near_x = b.x - tol <= x <= b.x + b.w + tol
    near_y = b.y - tol <= y <= b.y + b.h + tol
    on_v = near_y and (abs(x - b.x) <= tol or abs(x - b.x - b.w) <= tol)
    on_h = near_x and (abs(y - b.y) <= tol or abs(y - b.y - b.h) <= tol)
    return on_v or on_h


def _keeps_color(tag: str) -> bool:
    """A text already drawn in a subject color (not white, soft or an accent) keeps it."""
    m = re.search(r'\bfill="(#[0-9A-Fa-f]{6})"', tag)
    if not m:
        return False
    c = m.group(1).lower()
    plain = {
        WHITE.lower(),
        LIGHT_SOFT.lower(),
        R["lavender"][200].lower(),
        R["yellow"][200].lower(),
    }
    return c in PALETTE_HEX and c not in plain


def _small(b: Box, boxes: list[Box], canvas: float) -> bool:
    """A box drawn as the subject itself (a chip, a tile, a crate): a leaf under 4.5 % of the drawing."""
    return (
        b.area < 0.045 * canvas
        and not b.outline
        and not any(c.parent is b and not c.header and not c.outline for c in boxes)
    )


def _filled_parent(b: Box, boxes: list[Box], canvas: float, wireframe: bool) -> bool:
    p = b.parent
    return (
        p is not None
        and p.subject == b.subject
        and p.subject != "refused"
        and not p.outline
        and (p.area < 0.045 * canvas or p.subject_panel)  # tinted, or the subject panel
    )


# Short crate names and other identifiers that stay lowercase as titles.
_KEEP_LOWER = {
    "nestest",
    "mcp-realtime",
    "dap-reader",
    "dap-session",
    "gdb-reader",
    "script",
    "mcp",
    "dap",
    "netplay",
    "probe",
    "gamedb",
    "frontend",
    "libretro",
    "mobile",
    "core",
    "hdpack",
    "ra",
    "cheevos",
    "android",
    "ios",
    "cosim",
    "harness",
    "goldens",
    "rtl",
    "wgpu",
    "egui",
    "cpal",
    "winit",
    "pacer",
    "run-ahead",
    "x",
    "w",
    "v",
    "t",
}


# Blue-ramp steps set by role (ART-DIRECTION 3.4), by box title.
BLUE_STEPS: dict[str, dict[str, int]] = {
    "divergence-lens-concept.svg": {
        t: 2
        for t in (
            "RUNNING GAME",
            "CONSOLE SNAPSHOT",
            "PUT BACK",
            "DETECT",
            "IDENTICAL",
            "INCONCLUSIVE",
            "DIFFERS",
        )
    },
    "tool-paths-blueprint.svg": {
        t: 2
        for t in (
            "MCP Client",
            "rustynes-mcp",
            "Editor",
            "GDB Client",
            "Engine",
            "Read-only tools:",
        )
    },
    "ghost-blueprint.svg": {
        "Composite": 2,
        "Your console never reads the ghost's state: your run is unchanged": 1,
        "without a ghost map,": 1,
        "if one does not match,": 3,
        "which sprites are the player": 2,  # every Ghost Map bullet on one step
    },
    "apu-blueprint.svg": {
        "Filter model": 2,
        "Quarter frame clocks envelopes and the triangle linear counter": 1,
    },
    "bus-blueprint.svg": {
        t: 2
        for t in (
            "$2000-$3FFF",
            "$0000-$1FFF",
            "$4000-$4013, $4015, $4017 (write)",
            "$4016, $4017 (read)",
            "$4014",
            "$4020-$FFFF",
        )
    },
    "datapaths-blueprint.svg": {
        "it rises in the same change as anything that moves a frame, a sample or a bus cycle": 1,
        "The emulation epoch": 2,
        "save states are not": 3,
        "the ghost stops at the first mismatch": 3,
    },
    "performance-blueprint.svg": {
        "v3.8.0 against v3.7.6": 2,
        "instructions per frame +0.30% to +0.78%": 2,
        "no timing verdict; nothing slower than about 2% reproduces": 2,
        "CI gates": 2,
        "absolute ceiling: 10 ms a frame": 2,
        "relative check: no more than 10% slower than the base commit": 2,
    },
    "ppu-blueprint.svg": {"Addr": 2},
    # The arrow legend: white arrows need a dark ground (4.1).
    "mapper-blueprint.svg": {"Read / write path": 1},
    "mister-blueprint.svg": {
        "Device: 41,910 ALMs, 553 M10K blocks": 2,
        "Both builds: NSF player, Vs. System cabinet (mappers 1, 2, 206": 2,
    },
    "libretro-layout.svg": {
        "Four Score (players 3 and 4)": 2,
        "Per-Game Picture Corrections": 2,
        "Sublabel (all eight)": 2,
    },
    "android-layout.svg": {"Game screen overlays": 2, "Controllers (ModalBottomSheet)": 2},
    "mister-layout.svg": {"[headline only] = headline (off-die) build (needs SDRAM)": 1},
    "shared-core.svg": {
        t: 2 for t in ("LAYER 1 (TOP)", "LAYER 2", "LAYER 3", "LAYER 4", "LAYER 5 (BOTTOM)")
    },
    "layers-blueprint.svg": {"not built from": 2},
    "architecture-blueprint.svg": {"EmuHandle: one mutex around the emulator": 2},
}

# Boxes drawn as a subject group (the 50 tint, a 500 border, INK text), by title.
SUBJECT_GROUPS: dict[str, tuple[str, ...]] = {
    "apu-blueprint.svg": (
        "$4000-$4003",
        "$4004-$4007",
        "$4008-$400B",
        "$400C-$400F",
        "DMC: IRQ enable, loop, rate; direct DAC load;",
        "$4015",
        "$4017",
    ),
    # README blueprint 2 drawn as blueprint 1: a chip is a light subject
    # group with deeper boxes inside (maintainer, 2026-12-20).
    "rollback-spectate.svg": ("The relay: /spectate/<match>", "EdgeSpectator"),
    "RustyNES_Arch-Blueprint_2-v2.svg": (
        "CPU (6502)",
        "PPU (2C02)",
        "APU (2A03 audio)",
        "CARTRIDGE (MAPPER)",
    ),
}

# The figure's own subject panel(s), by title (ART-DIRECTION 2.4, the 60-30-10
# guard): every other large box is a neutral panel.
SUBJECT_PANELS: dict[str, dict[str, str]] = {
    "architecture-blueprint.svg": {"desktop process": "frontend"},
    "bus-blueprint.svg": {"systembus": "bus"},
    "cpu-blueprint.svg": {"cpu address space": "cpu"},
    "ppu-blueprint.svg": {"ppu address space": "ppu"},
    "apu-blueprint.svg": {"signal path": "apu"},
    "mapper-blueprint.svg": {"what a mapper decides": "cartridge"},
}

# Darkened palette steps (700, 900): never a fill on the blueprint blue.
DARK_STEPS = {ramp[st].upper() for ramp in R.values() for st in (700, 900)}

# (file, role, before, after) for every text the last process() call saw.
ROLES: list[tuple[str, str, str, str]] = []


def _role(text: str, title: bool) -> str:
    t = html.unescape(text).strip()
    if not t:
        return "empty"
    if re.fullmatch(r"[-+\d.,:%/ x$#A-F]+|[\d.]+\s*[a-zA-Z%]{1,4}", t):
        return "number"
    first = t.split()[0]
    if re.search(
        r"[_/$#<>\[\]=*`]|::|\(\)|\.(rs|sh|toml|nes|rnm|php|ts|dbg)$", first
    ) or first.startswith("rustynes"):
        return "code"
    if t.lower() in TC.MINOR:
        return "body"  # a lone "or" between two drawings
    if title:
        return "title" if TC.is_title(t) else "title-sentence"
    return "body"


def fix_wording(text: str, title: bool, first: bool = True) -> str:
    """Box-title wording: drop a leading "the", capitalize, CPU/NES in capitals.

    ``first`` is False for the second line of a title that wraps onto two
    texts ("2A03 CPU: registers, memory map" / "and the bus cycle"): its
    leading "the" stays and a leading minor word stays lowercase.
    """
    first_line = first
    lead = text[: len(text) - len(text.lstrip())]
    trail = text[len(text.rstrip()) :]
    s = text.strip()
    # Struct names written as words become the chips' names (not in code: X::y).
    s = re.sub(r"(?<![:\w])Cpu(?![:\w])", "CPU", s)
    s = re.sub(r"(?<![:\w])Nes(?![:\w])", "NES", s)
    # The project's name, where it is a word (not a crate, a path or a command).
    s = re.sub(r"(?<![\w/.-])rustynes(?![\w/.-])", "RustyNES", s)
    if title and re.fullmatch(r"[\d.,]+\s*(bits?|bytes?|KiB|MiB|ms|s|Hz|kHz|MHz|dots?|cycles?)", s):
        title = False  # a measured value ("8 bits") is not a title
    if title:
        # "the" goes only from a short name ("the PPU", "the DMA engine"),
        # never from a sentence or a "name: value" label.
        rest = re.sub(r"^(the|The)\s+(?=\S)", "", s) if first else s
        if (
            rest != s
            and len(re.sub(r"\(.*?\)", "", rest).split()) <= 3
            and ":" not in rest
            and not re.search(r"\b(is|are|was|has|have|holds|stops|runs)\b", rest)
        ):
            s = rest
        word = re.split(r"[\s(]", s, maxsplit=1)[0]
        code = (
            re.search(r"[_/.$#<>\[\]=*`]|::", word)
            or word.lower().rstrip(":") in _KEEP_LOWER
            or re.search(r"[A-Z]", word[1:])  # macOS, iOS: written as their makers write them
        )
        cont = not first_line and s.split()[0].lower() in TC.MINOR if s.split() else False
        if s and s[0].islower() and not code and not word.startswith("rustynes") and not cont:
            s = s[0].upper() + s[1:]
        # Title case (STYLE.md, "Roles"): names and headings, not sentences.
        # (title_case itself leaves macOS, iOS, code and acronyms as written.)
        plain_code = (
            re.search(r"[_/.$#<>\[\]=*`]|::", word) or word.lower().rstrip(":") in _KEEP_LOWER
        )
        if not plain_code and not word.startswith("rustynes") and TC.is_title(s):
            s = TC.title_case(s, not cont)
    return lead + s + trail


def _title_idx(b: Box) -> int:
    return min(b.texts, key=lambda t: (t[1], t[0]))[3] if b.texts else -1


# Fill step for boxes drawn as a subject (maintainer's choice, 2026-12-20):
# 200, a light tint, with a 500 border, INK body text and the title in the
# subject's darker 700 shade. RECOLOR_FILL=500 gives the saturated variant
# (ON_500 text) kept for comparison.
FILL_STEP = int(os.environ.get("RECOLOR_FILL", "200"))


def _fill_props(ramp: str) -> dict[str, str]:
    if FILL_STEP == 500:
        return {"fill": R[ramp][500], "fill-opacity": "1", "stroke": P.DARK_LINE[ramp]}
    # The subject box fill (ART-DIRECTION 2.4): one step deeper than the 200 tint.
    return {
        "fill": P.BOX[ramp],
        "fill-opacity": "1",
        "stroke": P.box_border(ramp),
        "stroke-width": "1.5",
    }


def _on_fill(ramp: str, title: bool = False) -> str:
    if FILL_STEP == 500:
        return P.ON_500[ramp]
    # On a subject box fill: the title in the hue's dark shade (or INK, or
    # WHITE on the wine maroon), the body in INK (WHITE on maroon).
    return P.box_title(ramp) if title else P.box_body(ramp)


# Controller buttons in wireframes take the Super Famicom button colors
# (STYLE.md): an NES pad, so A and B are both red; Select, Start and the d-pad gray.
_BUTTON = {
    "A": "red",
    "B": "red",
    "SELECT": "gray",
    "START": "gray",
    "▲": "gray",
    "▼": "gray",
    "◀": "gray",
    "▶": "gray",
}


def controller_marks(
    parts: list[str], texts: list[tuple[float, float, str, int]], boxes: list[Box]
) -> tuple[dict[int, dict[str, str]], dict[int, str]]:
    """Colors for an on-screen controller drawn in a wireframe (STYLE.md, "Controllers").

    The body is the light SNES gray (gray 200, gray 500 edge); the d-pad and
    its keys the darkest gray (gray 900); Select, Start and the menu pill the
    Start/Select gray (gray 700, white text); A and B both red, as on an NES
    pad (500, ON_500 text); labels printed on the body INK.
    """
    shapes: dict[int, dict[str, str]] = {}
    labels: dict[int, str] = {}
    dpad_next = False
    G = R["gray"]

    def paint(idx: int, fill: str, stroke: str) -> None:
        shapes[idx] = {"fill": fill, "fill-opacity": "1", "stroke": stroke}

    anchors: list[tuple[float, float]] = []  # where the pad's parts are, to find its body
    for i, p in enumerate(parts):
        if i % 2 == 0:
            continue
        if p.startswith("<!--"):
            dpad_next = bool(re.search(r"d-?pad", p, re.IGNORECASE))
            continue
        m = re.match(r"<(circle|ellipse|rect|path)\b", p)
        if not m:
            continue
        a = dict(ATTR_RE.findall(p))
        if m.group(1) == "path" and dpad_next:
            paint(i, G[900], G[900])
            nums = [float(n) for n in re.findall(r"-?\d+(?:\.\d+)?", a.get("d", ""))]
            if len(nums) >= 2:
                anchors.append((nums[0], nums[1]))
            dpad_next = False
            continue
        if m.group(1) == "circle":
            cx, cy, r = (_f(a.get(k)) or 0.0 for k in ("cx", "cy", "r"))
            if not 10 <= r <= 30:
                continue
            x0, y0, x1, y1 = cx - r, cy - r, cx + r, cy + r + 46
        elif m.group(1) == "rect":
            x, y, w, h = (_f(a.get(k)) or 0.0 for k in ("x", "y", "width", "height"))
            if w > 90 or h > 40 or not (_f(a.get("rx")) or 0.0) and h < 26:
                continue
            x0, y0, x1, y1 = x, y - 24, x + w, y + h
        else:
            continue
        near = [
            t
            for t in texts
            if x0 - 2 <= t[0] <= x1 + 2
            and y0 <= t[1] <= y1
            and (t[2].upper() in _BUTTON or t[2].replace(" ", "") == "MENU")
        ]
        if not near:
            continue
        t = min(near, key=lambda t: abs(t[1] - (y0 + y1) / 2))
        word = t[2].upper().replace(" ", "")
        on_shape = (m.group(1) == "rect" and y0 + 24 <= t[1] <= y1 + 2) or (
            m.group(1) == "circle" and t[1] <= y1 - 46 + 4
        )
        if word in ("A", "B"):
            ramp = _BUTTON[word]
            paint(i, R[ramp][500], P.DARK_LINE[ramp])
            if on_shape:
                labels[t[3]] = P.ON_500[ramp]
        elif word in ("▲", "▼", "◀", "▶"):
            paint(i, G[900], G[900])
            labels[t[3]] = P.WHITE
        else:  # SELECT, START, MENU
            paint(i, G[700], G[700])
            if on_shape:
                labels[t[3]] = P.WHITE
        anchors.append(((x0 + x1) / 2, (y0 + y1) / 2))
    # The body: the smallest box that holds every part of one pad. Wireframes
    # may draw several pads; group the parts by the smallest box around each.
    bodies: set[int] = set()
    for ax, ay in anchors:
        holders = [b for b in boxes if b.contains(ax, ay) and b.w >= 200 and b.h >= 80]
        body = _smallest(holders)
        if body is not None and body.w < 700:
            bodies.add(body.idx)
    for b in boxes:
        if b.idx in bodies:
            paint(b.idx, G[200], G[500])
            for t in texts:
                if b.contains(t[0], t[1] - 3) and t[3] not in labels:
                    labels[t[3]] = P.INK
            # Outlines drawn on the body (a dashed stripe) take the gray edge.
            for c in boxes:
                if c.parent is b and c.idx not in shapes:
                    shapes[c.idx] = {"fill": G[200], "fill-opacity": "1", "stroke": G[500]}
    return shapes, labels


def _smallest(cands: list[Box]) -> Box | None:
    return min(cands, key=lambda o: (o.area, -o.idx)) if cands else None


def process(path: Path, write: bool, key: bool = True) -> list[str]:
    src = path.read_text()
    wireframe = path.name.endswith("-layout.svg")  # UI wireframes: controller colors, no key
    parts = TOKEN_RE.split(src)  # even: character data, odd: tags, comments, style
    boxes: list[Box] = []
    texts: list[tuple[float, float, str, int]] = []
    open_text: tuple[float, float, int] | None = None
    buf: list[str] = []
    in_defs = 0
    anchors: dict[int, tuple[str, float]] = {}
    bold_texts: set[int] = set()
    # Classes the drawing's CSS sets in bold: their texts are titles and labels.
    bold_classes = {
        c
        for css in re.findall(r"<style\b.*?</style>", src, re.DOTALL)
        for sel, body in re.findall(r"([^{}]+)\{([^}]*)\}", css)
        if re.search(r"font-weight\s*:\s*(bold|[6-9]00)", body)
        for c in re.findall(r"\.([\w-]+)", sel)
    }
    lines: list[tuple[int, float, float, float, float]] = []
    for i, p in enumerate(parts):
        if i % 2 == 0:
            if open_text is not None:
                buf.append(p)
            continue
        if p.startswith(("<!--", "<style", "<?")):
            continue
        name = re.match(r"</?\s*([\w:-]+)", p)
        if not name:
            continue
        tag = name.group(1)
        if tag in ("defs", "pattern", "marker", "clipPath", "mask", "symbol"):
            if p.startswith("</"):
                in_defs -= 1
            elif not p.endswith("/>"):
                in_defs += 1
            continue
        if in_defs:
            continue
        if " transform=" in p and tag != "svg":
            raise SystemExit(f"{path}: transform found, refusing: {p[:90]}")
        attrs = dict(ATTR_RE.findall(p))
        closing = p.startswith("</")
        if tag == "rect" and not closing:
            x, y, w, h = (_f(attrs.get(k)) for k in ("x", "y", "width", "height"))
            if w is not None and h is not None and "%" not in attrs.get("width", ""):
                boxes.append(Box(i, x or 0.0, y or 0.0, w, h))
                boxes[-1].outline = bool(re.search(r'fill="none"|fill:\s*none', p))
        elif tag == "text" and not closing:
            open_text = (_f(attrs.get("x")) or 0.0, _f(attrs.get("y")) or 0.0, i)
            anchors[i] = (attrs.get("text-anchor", "?"), _f(attrs.get("font-size")) or 14.0)
            weight = attrs.get("font-weight", "")
            classes = set(attrs.get("class", "").split())
            if weight in ("bold", "600", "700", "800", "900") or classes & bold_classes:
                bold_texts.add(i)
            buf = []
        elif tag in ("line", "polyline", "path") and not closing:
            pts = _endpoints(tag, attrs)
            if pts:
                lines.append((i, *pts))
        elif tag == "text" and closing and open_text is not None:
            tx, ty, ti = open_text
            plain = re.sub(r"<[^>]+>", "", "".join(buf))
            texts.append((tx, ty, html.unescape(plain).strip(), ti))
            open_text = None
        elif open_text is not None:
            buf.append("")
    canvas = max((b.area for b in boxes), default=1.0)
    big = 0.6 * canvas
    for b in boxes:
        cands = [
            o for o in boxes if o is not b and b.inside(o) and (o.area > b.area or o.idx < b.idx)
        ]
        b.parent = _smallest(cands)
    # A text belongs to the smallest box that holds its anchor.
    owner: dict[int, Box] = {}
    for t in texts:
        holder = _smallest([b for b in boxes if b.contains(t[0], t[1] - 3)])
        if holder is not None:
            holder.texts.append(t)
            owner[t[3]] = holder
    ov = {**OVERRIDES["*"], **OVERRIDES.get(path.name, {})}
    top = min(texts, key=lambda t: (t[1], t[0])) if texts else None
    # The drawing's title: the first text of the widest box near the top
    # (a side box such as "One counter" can sit higher than the title).
    height = max((b.y + b.h for b in boxes), default=1.0)
    near_top = [
        b
        for b in boxes
        if b.texts and b.y < 0.12 * height and b.h < 0.12 * height and b.area < 0.25 * canvas
    ]
    if near_top:
        widest = max(near_top, key=lambda b: b.w)
        top = min(widest.texts, key=lambda t: (t[1], t[0]))
    # Title blocks (the top-most text's box, and any box naming a drawing
    # number or title) and everything inside them stay neutral.
    titled = [
        b
        for b in boxes
        if b.area < 0.25 * canvas
        and (
            (top and top in b.texts and b.w > 0.5 * max(o.w for o in boxes))
            or any(
                re.search(r"DRAWING (NO|NUMBER|TITLE)|DWG NO", t[2], re.IGNORECASE) for t in b.texts
            )
        )
    ]
    # A drawing-number cell's parent is the title block.
    titled += [
        b.parent
        for b in titled
        if b.parent is not None and b.parent.area < 0.25 * canvas and not (top and top in b.texts)
    ]
    for b in boxes:
        if any(b is t or b.inside(t) for t in titled) and b.area < big:
            b.title_block = True
    title_texts = {t[3] for b in boxes if b.title_block for t in b.texts}
    if top:
        title_texts.add(top[3])
    for b in boxes:
        if b.texts and b.area < big and not b.title_block:
            ordered = sorted(b.texts, key=lambda t: (t[1], t[0]))
            if VERSION_RE.match(ordered[0][2]):
                continue  # a release on a roadmap is not a subject
            b.subject = classify(ordered[0][2], ov)
            joined = " ".join(t[2] for t in ordered)
            # Only a leaf whose lines stack (not a header with a right-hand note).
            leaf = not any(c.parent is b for c in boxes) and len(
                {round(t[1]) for t in ordered}
            ) == len(ordered)
            if b.subject is None and leaf and ordered[0][2] not in ov and len(joined) <= 60:
                found = {sj for sj, rx in KEYWORDS if re.search(rx, joined.lower())}
                if len(found) == 1:
                    b.subject = classify(joined, {}, 60)
    # A header bar and the box it sits on share a subject.
    for b in boxes:
        p = b.parent
        if (
            p
            and abs(p.x - b.x) < 3
            and abs(p.y - b.y) < 3
            and abs(p.w - b.w) < 3
            and b.h < 0.5 * p.h
        ):
            b.header = True
            # The header names the group: its subject (or none) is the group's.
            if b.texts:
                p.subject = b.subject
            elif p.subject:
                b.subject = p.subject

    def ancestor_subject(b: Box) -> str | None:
        p = b.parent
        while p is not None:
            if p.subject and p.area < big:
                return p.subject
            p = p.parent
        return None

    # Boxes with no subject of their own take the nearest subject group's
    # (a tint of the group's color), unless that group is a large share of
    # the drawing, where the subject is too broad to color everything in it.
    def group_subject(b: Box) -> str | None:
        p = b.parent
        while p is not None:
            if p.subject and p.area < big:
                if p.subject_panel:
                    return None  # a neutral leaf in a subject panel stays neutral (WHITE)
                return p.subject if p.area < 0.045 * canvas else None
            p = p.parent
        return None

    # An untitled outline around titled boxes of one subject (a chip's
    # package around its label box) takes that subject.
    for b in sorted(boxes, key=lambda o: o.area):
        if b.subject is None and not b.texts and b.area < big:
            kids = {c.subject for c in boxes if c.parent is b}
            if len(kids) == 1 and None not in kids:
                b.subject = kids.pop()
    # The 60-30-10 guard (ART-DIRECTION 2.4): a large box (over 4.5 % of the
    # drawing) keeps its subject only when it is the figure's own subject panel;
    # every other large box becomes a neutral panel on the blue ramp.
    sp = SUBJECT_PANELS.get(path.name, {})
    for b in boxes:
        if b.area >= big or b.area < 0.045 * canvas or b.header or b.outline:
            continue
        if b.subject and any(t[2] in ov for t in b.texts[:1]):
            b.subject_panel = True  # an explicit per-file decision: a subject group
            continue
        if not b.subject and not sp:
            continue
        head = [c for c in boxes if c.parent is b and c.header and c.texts]
        cand = [t[2].lower() for t in b.texts] + [t[2].lower() for c in head for t in c.texts]
        hit = next((sp[t] for t in cand if t in sp), None)
        if hit:
            b.subject = hit
            b.subject_panel = True
            for c in head:
                c.subject = b.subject
        elif b.subject not in ("refused", "current"):
            b.subject = None
            for c in head:
                c.subject = None
    for b in sorted(boxes, key=lambda o: -o.area):
        if b.subject is None and b.area < big and not b.header and not b.title_block:
            b.subject = group_subject(b)
            b.inherited = b.subject is not None
    # Bars of a bar chart: an untitled filled bar takes the subject its
    # row label (a text just left of it, on its centre line) names.
    for b in boxes:
        if b.texts or b.outline or b.h > 30 or b.w <= 14 or b.area >= big or b.title_block:
            continue
        cy = b.y + b.h / 2
        row = [
            t for t in texts if abs(t[1] - 4 - cy) <= b.h / 2 + 4 and b.x - 260 < t[0] <= b.x + 2
        ]
        if row:
            lab = max(row, key=lambda t: t[0])
            subj = classify(lab[2], ov)
            if subj and subj != "refused":
                b.subject, b.inherited = subj, False
    # Lines that start or end on a subject box's edge (pins, arrows from it)
    # take the subject's line color.
    line_subject: dict[int, str] = {}
    for li, x1, y1, x2, y2 in lines:
        for px, py in ((x1, y1), (x2, y2)):
            hit = [b for b in boxes if b.subject and b.area < big and _on_edge(b, px, py)]
            if hit:
                line_subject[li] = _smallest(hit).subject  # type: ignore[union-attr]
                break
    # Short labels that float in a group (not inside a leaf box) and name one
    # subject take that subject's 200 step.
    label_subject: dict[int, str] = {}
    for t in texts:
        h = owner.get(t[3])
        floating = h is None or (
            h.area >= 0.02 * canvas and any(c.parent is h and not c.header for c in boxes)
        )
        if floating and len(t[2]) <= 22 and t[3] not in title_texts:
            found = {subj for subj, rx in KEYWORDS if re.search(rx, t[2].lower())}
            if len(found) == 1:
                label_subject[t[3]] = found.pop()
    ctrl_shape, ctrl_text = controller_marks(parts, texts, boxes) if wireframe else ({}, {})
    # The blueprint blue ramp (STYLE.md): a box with no subject gets lighter
    # with nesting depth, ground (0), panel (1), box (2), small leaf (3, 4).
    blue_step: dict[int, int] = {}
    white_leaf: set[int] = set()

    def is_neutral(b: Box) -> bool:
        return (not b.subject or b.area >= big) and not b.outline

    for b in sorted(boxes, key=lambda o: -o.area):
        if b.area >= big or not is_neutral(b):
            continue
        p = b.parent
        while p is not None and p.outline:
            p = p.parent
        if p is None or p.area >= big:
            up = 0
        elif p.idx in blue_step:
            up = blue_step[p.idx]
        elif p.subject_panel:
            white_leaf.add(b.idx)  # a neutral leaf in a subject panel: WHITE, gray edge
            continue
        elif p.subject and _small(p, boxes, canvas):
            continue  # inside a tinted subject box: leave it to the subject
        else:
            up = 1
        leaf = not any(c.parent is b and not c.header and not c.outline for c in boxes)
        if b.header:
            step = min(up + 1, 4) if up else 1
        elif leaf and b.area < 0.045 * canvas and b.w <= 520:
            step = 4 if up >= 3 else 3
        else:
            step = min(up + 1, 2)
        blue_step[b.idx] = step
    # Per-file steps from the art direction (3.4): an element's role decides
    # its step, which size alone cannot tell.
    steps = {k.lower(): v for k, v in BLUE_STEPS.get(path.name, {}).items()}
    groups = {k.lower() for k in SUBJECT_GROUPS.get(path.name, ())}
    solid: set[int] = set()
    for b in boxes:
        t0 = min(b.texts, key=lambda t: (t[1], t[0]))[2].lower() if b.texts else ""
        if t0 in steps and b.area < big:
            blue_step[b.idx] = steps[t0]
            b.subject = None
            solid.add(b.idx)  # a dash means refused only (2.5): these are not
        if t0 in groups and b.subject and b.area < big:
            b.subject_panel = True  # drawn as a subject group: the 50 tint
            blue_step.pop(b.idx, None)
    # The title block (2.3, the mister-blueprint reference): the frame on
    # step 1 with a 2 px WHITE border, its cells on step 3 with INK text.
    tb_frame: set[int] = set()
    for b in boxes:
        if not b.title_block or b.area >= big:
            continue
        outer = b.parent is None or not b.parent.title_block
        dwg = any(
            re.search(r"DRAWING|DWG|TITLE BLOCK|PROJECT", t[2], re.IGNORECASE)
            for c in boxes
            if c is b or c.inside(b)
            for t in c.texts
        )
        if outer and dwg and b.y > 0.5 * height:
            blue_step[b.idx] = 1
            tb_frame.add(b.idx)
        elif not outer and b.parent is not None and b.parent.y > 0.5 * height:
            # The header bar on step 2; cells on step 1 with light text (the
            # README blueprint 1 title strip, the maintainer's reference).
            blue_step[b.idx] = 2 if b.header else 1
    by_idx = {b.idx: b for b in boxes}
    accents = {R["lavender"][200].lower(), WHITE.lower()}
    unknown: set[str] = set()
    out = []
    in_pattern = 0
    tinted_groups: set[int] = set()
    forced_text: str | None = None
    span_fill: str | None = None
    for i, p in enumerate(parts):
        if i % 2 == 0 or p.startswith(("<!--", "<?")):
            out.append(p)
            continue
        if re.match(r"<pattern\b", p) and not p.endswith("/>"):
            in_pattern += 1
        elif p.startswith("</pattern"):
            in_pattern -= 1
        if in_pattern or p.startswith("</pattern"):
            out.append(p)  # the grid keeps its own light blue lines
            continue
        q = recolor_fragment(p, unknown)
        b = by_idx.get(i)
        if b is not None and b.subject and b.area < big:
            ramp = SUBJ[b.subject]
            if b.header and _filled_parent(b, boxes, canvas, wireframe):
                props = _fill_props(ramp)  # the header bar of a tinted box is tinted too
            elif b.header:
                props = {}  # the header keeps its blue; its text and rule carry the color
                fm = re.search(r'fill="(#[0-9A-Fa-f]{6})"|fill:\s*(#[0-9A-Fa-f]{6})', q)
                if fm and (fm.group(1) or fm.group(2)).upper() in DARK_STEPS:
                    props = {"fill": P.BLUE_RAMP[2], "fill-opacity": "1"}
            elif b.subject_panel and not b.outline and b.subject != "refused":
                # A subject panel or group: the 50 tint, a 500 border (2.4).
                props = {
                    "fill": R[ramp][50],
                    "fill-opacity": "1",
                    "stroke": P.box_border(ramp) if ramp != "maroon" else R[ramp][500],
                    "stroke-width": "1.5",
                    "stroke-dasharray": "none",
                }
            elif (
                _small(b, boxes, canvas)
                and b.subject != "refused"  # a refusal stays an outline: dashed, never filled
            ):
                props = _fill_props(ramp)
            elif (
                FILL_STEP != 500
                and b.area < 0.045 * canvas
                and not b.outline
                and b.subject != "refused"
            ):
                # A small group (a chip with its parts): the lightest tint, so
                # the parts drawn inside it in the 200 tint still stand out.
                props = {"fill": R[ramp][50], "fill-opacity": "1", "stroke": R[ramp][500]}
                tinted_groups.add(b.idx)
            else:
                props = {"stroke": P.DARK_LINE[ramp]}  # colored border on a blue-ramp fill
                if b.subject_panel:
                    # The figure's own subject panel: the 50 tint, a 500 border.
                    props = {
                        "fill": R[ramp][50],
                        "fill-opacity": "1",
                        "stroke": P.box_border(ramp) if ramp != "maroon" else R[ramp][500],
                        "stroke-width": "1.5",
                        "stroke-dasharray": "none",
                    }
                elif not b.outline:
                    pp = b.parent
                    inner = pp is not None and pp.area < big
                    props["fill"] = P.BLUE_RAMP[2 if inner else 1]
                    props["fill-opacity"] = "1"
                fm = re.search(r'fill="(#[0-9A-Fa-f]{6})"|fill:\s*(#[0-9A-Fa-f]{6})', q)
                fc = (fm.group(1) or fm.group(2)).upper() if fm else ""
                if fc in DARK_STEPS:
                    props["fill"] = P.BLUE_RAMP[1]  # never a darkened hue as a fill on the blue
            if b.subject == "refused":
                props["stroke-dasharray"] = "6 3"
            if re.search(r'fill="none"|fill:\s*none', q):
                props.pop("fill", None)
                props.pop("fill-opacity", None)
            if props:
                q = set_style(q, props)
        elif b is not None and b.idx in blue_step:
            q = set_style(q, {"fill": P.BLUE_RAMP[blue_step[b.idx]], "fill-opacity": "1"})
            if b.idx in solid:
                q = set_style(q, {"stroke-dasharray": "none"})
            if b.idx in tb_frame:
                q = set_style(q, {"stroke": WHITE, "stroke-width": "2", "stroke-dasharray": "none"})
        elif b is not None and b.idx in white_leaf and not b.outline:
            q = set_style(
                q,
                {"fill": WHITE, "fill-opacity": "1", "stroke": R["gray"][500], "stroke-width": "1"},
            )
        if i in line_subject and not re.match(r"<text\b", q):
            lr = SUBJ[line_subject[i]]
            q = set_style(q, {"stroke": P.DARK_LINE[lr]})
        holder = owner.get(i)
        is_title = holder is not None and i == _title_idx(holder)
        # Text in an outline drawn inside a filled box (a chip's label frame)
        # sits on that box's fill.
        if (
            holder is not None
            and holder.outline
            and holder.parent is not None
            and holder.parent.subject == holder.subject
            and _small(holder.parent, boxes, canvas)
        ):
            holder = holder.parent
        hs = holder.subject if holder is not None and holder.area < big else None
        if (
            holder is not None
            and holder.header
            and hs
            and hs != "refused"
            and _filled_parent(holder, boxes, canvas, wireframe)
        ):
            span_fill = _on_fill(SUBJ[hs], True)
            q = set_style(q, {"fill": span_fill})
            forced_text = None
            out.append(q)
            continue
        light = holder is not None and (
            blue_step.get(holder.idx, 0) >= 3 or holder.idx in white_leaf
        )
        if (
            holder is not None
            and holder.subject_panel
            and re.match(r"<text\b", p)
            and i not in title_texts
        ):
            # Body text on a subject panel's 50 tint: INK; its own title in 700.
            has_head = any(c.parent is holder and c.header for c in boxes)
            forced_text = R[SUBJ[holder.subject]][700] if is_title and not has_head else P.INK
            q = set_style(q, {"fill": forced_text})
        elif light and re.match(r"<text\b", p):
            forced_text = (
                P.INK if holder.idx in white_leaf else P.blue_text(blue_step[holder.idx])  # type: ignore[union-attr]
            )
            q = set_style(q, {"fill": forced_text})
        elif i in title_texts:
            pass  # the drawing's title and title block keep white and soft text
        elif (
            hs
            and holder is not None
            and _small(holder, boxes, canvas)
            and not holder.header
            and hs != "refused"
        ):
            forced_text = _on_fill(SUBJ[hs], is_title)
            q = set_style(q, {"fill": forced_text})
        elif (
            hs
            and holder is not None
            and hs != "refused"
            and FILL_STEP != 500
            and not holder.outline
            and not holder.header
            and holder.area < 0.045 * canvas
            and any(c.parent is holder and not c.header and not c.outline for c in boxes)
        ):
            # Text on a small tinted group (its fill is set when its tag is
            # reached, before its texts): title in 700, the rest INK.
            forced_text = R[SUBJ[hs]][700] if i == _title_idx(holder) else P.INK
            q = set_style(q, {"fill": forced_text})
        elif i in label_subject:
            q = set_style(q, {"fill": P.BLUE_TEXT[SUBJ[label_subject[i]]]})
        elif (
            hs
            and holder is not None
            and (holder.header or (i == _title_idx(holder) and not holder.inherited))
            and not _keeps_color(q)
        ):
            q = set_style(q, {"fill": P.BLUE_TEXT[SUBJ[hs]]})
        elif holder is not None and not holder.title_block:
            subj = hs or ancestor_subject(holder)
            if subj:
                m = re.search(r'\bfill="(#[0-9A-Fa-f]{6})"', q)
                if m and m.group(1).lower() in accents:
                    q = set_style(q, {"fill": P.BLUE_TEXT[SUBJ[subj]]})
        # Spans inside a text on a filled box take that text's color.
        if re.match(r"<tspan\b", p) and span_fill:
            q = set_style(q, {"fill": span_fill})
        if re.match(r"<text\b", p):
            span_fill = forced_text
        elif p.startswith("</text"):
            span_fill = None
        forced_text = None
        if i in ctrl_shape:
            q = set_style(q, ctrl_shape[i])
        if i in ctrl_text:
            q = set_style(q, {"fill": ctrl_text[i]})
        out.append(q)
    # Wording of box titles (maintainer, 2026-12-20): no leading "the", a
    # capital first letter, CPU/NES in capitals, RustyNES spelled as the
    # project. Only whole, simple text elements change; each change is logged.
    edits: list[str] = []
    if not wireframe:
        # A box with a header bar is titled by the header; its body's first
        # line is body text (the first item of a list), not a title.
        headed = {c.parent.idx for c in boxes if c.header and c.texts and c.parent is not None}
        titles = {
            _title_idx(b)
            for b in boxes
            if b.texts and not b.title_block and b.area < big and b.idx not in headed
        }
        # Bold texts (headers, box titles, table headers) are title-role too, and
        # every entry of a legend box.
        titles |= bold_texts
        for b in boxes:
            if b.texts and re.match(r"(?i)legend\b", min(b.texts, key=lambda t: (t[1], t[0]))[2]):
                titles |= {t[3] for t in b.texts}
        # The drawing's own title too, unless it is set in capitals (its style).
        if top is not None and not top[2].isupper():
            titles.add(top[3])
        for i, p in enumerate(parts):
            if i % 2 == 0 or not re.match(r"<text\b", p) or i + 2 >= len(parts):
                continue
            # The character data of this text, across any <tspan>s.
            j = i + 1
            segs: list[int] = []
            while j < len(parts) and not parts[j].startswith("</text"):
                if j % 2 == 0:
                    segs.append(j)
                j += 1
            old_join = "".join(out[k] for k in segs)
            role = _role(old_join, i in titles)
            if len(segs) == 1:
                # A title line right under another title line of the same box
                # continues it.
                own = owner.get(i)
                ty = next((t[1] for t in texts if t[3] == i), 0.0)
                cont_line = own is not None and any(
                    t[3] in titles and t[3] != i and 0 < ty - t[1] <= 32 for t in own.texts
                )
                new = fix_wording(out[segs[0]], i in titles, not cont_line)
                if new != out[segs[0]]:
                    edits.append(f"    wording: {out[segs[0]].strip()!r} -> {new.strip()!r}")
                    out[segs[0]] = new
            elif i in titles and TC.is_title(html.unescape(old_join).strip()):
                # Spans: change letter case only, so each span keeps its length.
                cased = TC.title_case(old_join)
                if cased != old_join:
                    k0 = 0
                    for k in segs:
                        n = len(out[k])
                        out[k] = cased[k0 : k0 + n]
                        k0 += n
                    edits.append(f"    wording: {old_join.strip()!r} -> {cased.strip()!r}")
            new_join = "".join(out[k] for k in segs)
            ROLES.append(
                (str(path), role, html.unescape(old_join).strip(), html.unescape(new_join).strip())
            )
    elif wireframe:
        for i, p in enumerate(parts):
            if i % 2 == 1 and re.match(r"<text\b", p) and i + 1 < len(parts):
                t = html.unescape(re.sub(r"<[^>]+>", "", parts[i + 1])).strip()
                if t:
                    ROLES.append((str(path), "ui", t, t))
    res = "".join(out)
    allowed = {k for k in range(0, len(parts), 2) if out[k] != parts[k]}
    a_nodes = [t for k, t in enumerate(TOKEN_RE.split(res)[::2]) if 2 * k not in allowed]
    b_nodes = [t for k, t in enumerate(text_nodes(src)) if 2 * k not in allowed]
    if a_nodes != b_nodes:
        raise SystemExit(f"{path}: text changed, refusing")
    used = sorted({b.subject for b in boxes if b.subject and b.area < big})
    notes = [f"{path}: subjects {used}; unmapped colors {sorted(unknown) or 'none'}", *edits]
    for b in boxes:
        if b.texts and b.area < big:
            title = min(b.texts, key=lambda t: (t[1], t[0]))[2]
            notes.append(f"    {'hdr' if b.header else 'box'} {b.subject or '-':9} {title[:80]}")
    if key and len([u for u in used if u not in ("neutral", "current")]) >= 2 and not wireframe:
        res, where = add_key(res, boxes, texts, used, path, anchors, blue_step)
        notes.append(f"    key: {where}")
    if write and res != src:
        path.write_text(res)
    return notes


KEY_LABEL = {
    "cpu": "CPU",
    "ppu": "PPU",
    "apu": "APU",
    "cartridge": "Cartridge",
    "bus": "Bus",
    "frontend": "Frontend",
    "service": "Service",
    "mister": "MiSTer",
    "refused": "Refused",
    "neutral": "Structure",
}
KEY_ORDER = list(P.SUBJECT)


def add_key(
    src: str,
    boxes: list[Box],
    texts: list[tuple[float, float, str, int]],
    used: list[str],
    path: Path,
    anchors: dict[int, tuple[str, float]],
    blue_step: dict[int, int] | None = None,
) -> tuple[str, str]:
    """Append a color key (STYLE.md) in the title block, right-aligned, if it fits."""
    if "color-key" in src:
        return src, "already present"
    items = [u for u in KEY_ORDER if u in used and u not in ("neutral", "current")]
    size = 11.0
    widths = [12 + 5 + _text_width(KEY_LABEL[u], size) + 16 for u in items]
    total = sum(widths) - 14
    pos = KEY_POS.get(path.name)
    if pos is None:
        top = min(texts, key=lambda t: (t[1], t[0]))
        holder = _smallest([b for b in boxes if b.contains(top[0], top[1] - 3)])
        if holder is None:
            return src, "NO ROOM (no title block)"
        x0 = holder.x + holder.w - 16 - total
        y0 = holder.y + holder.h / 2 - 6
        for tx, ty, tt, ti in texts:
            anchor, fs = anchors.get(ti, ("?", 14.0))
            tw = len(tt) * fs * 0.62
            left = {"start": tx, "middle": tx - tw / 2, "end": tx - tw}.get(anchor, tx - tw)
            right = {"start": tx + tw, "middle": tx + tw / 2, "end": tx}.get(anchor, tx + tw)
            if left < x0 + total + 8 and right > x0 - 8 and ty > y0 - 2 and ty - fs < y0 + 14:
                return src, f"NO ROOM in title block at x {x0:.0f} (text '{tt[:30]}')"
    else:
        x0, y0 = pos
    under = _smallest([b for b in boxes if b.contains(x0 + 4, y0 + 6)])
    step = (blue_step or {}).get(under.idx, 0) if under is not None else 0
    tinted = under is not None and under.subject_panel
    label_fill = P.INK if step >= 3 or tinted else LIGHT_SOFT  # labels read on what is under them
    parts = [f'<g id="color-key" font-family="{P.FONT_SANS_CONDENSED}" font-size="{size:g}">']
    x = x0
    for u, w in zip(items, widths):
        ramp = SUBJ[u]
        dash = ' stroke-dasharray="3 2"' if u == "refused" else ""
        parts.append(
            f'<rect x="{x:.1f}" y="{y0:.1f}" width="12" height="12" '
            f'fill="{"none" if u == "refused" else P.BOX[ramp]}" '
            f'stroke="{P.box_border(ramp)}" stroke-width="1"{dash}/>'
        )
        parts.append(
            f'<text x="{x + 17:.1f}" y="{y0 + 10:.1f}" fill="{label_fill}">{KEY_LABEL[u]}</text>'
        )
        x += w
    parts.append("</g>")
    i = src.rfind("</svg>")
    return src[:i] + "  <!-- Color key (docs/images/STYLE.md) -->\n  " + "".join(
        parts
    ) + "\n" + src[i:], f"at {x0:.0f},{y0:.0f}"


def _text_width(s: str, size: float) -> float:
    """Width of s in DejaVu Sans Condensed (PIL if present, else an estimate)."""
    try:
        from PIL import ImageFont

        font = ImageFont.truetype("DejaVuSansCondensed.ttf", int(size * 4))
        return font.getlength(s) / 4
    except (ImportError, OSError):
        return len(s) * size * 0.52


# Hand-placed key positions where the title block has no room: {file: (x, y)}.
KEY_POS: dict[str, tuple[float, float]] = {
    "RustyNES_Arch-Blueprint_1-v2.svg": (40, 937),
    "RustyNES_Arch-Blueprint_2-v2.svg": (700, 800),
    "apu-blueprint.svg": (1180, 58),
    "bus-blueprint.svg": (740, 72),
    "scheduler-blueprint.svg": (850, 86),
    "datapaths-blueprint.svg": (1090, 86),
    "divergence-lens-concept.svg": (1210, 84),
    "mister-blueprint.svg": (420, 121),
    "mapper-blueprint.svg": (70, 645),
    "shared-core.svg": (1200, 896),
    "tool-paths-blueprint.svg": (1180, 103),
    "cpu-blueprint.svg": (1180, 58),
    "ppu-blueprint.svg": (950, 46),
}


def main(argv: list[str]) -> int:
    write = "--check" not in argv
    key = "--no-key" not in argv
    for a in argv:
        if not a.startswith("--"):
            for line in process(Path(a), write, key):
                print(line)
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
