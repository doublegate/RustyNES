#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 DoubleGate
# SPDX-License-Identifier: GPL-3.0-or-later
"""Summarise a CDP ``.cpuprofile`` of the web demo by crate (T-WEB-PERF).

``scripts/perf/web_demo_bench.py --profile-dir`` writes one per run. The
function names are readable only in a build that keeps the wasm name section:
add ``data-keep-debug`` to the ``<link data-trunk rel="rust">`` in
``crates/rustynes-frontend/web/index.html`` and ``-g`` to its
``data-wasm-opt-params`` for a profiling build (never for the deployed one: it
adds about 1.6 MB to the wasm).

Prints the share of the busy (non-idle) time by category (self time), the top
functions by self time, and the inclusive share of the frame-loop entry points
(``run_frame``, ``produce_one_frame``, egui, wgpu, the perf view).

Each sample is weighted by its ``timeDeltas`` entry when the profile has them
(as DevTools does): under load the sampling interval stretches, and a raw
sample count would weight a long gap the same as a short one.

usage: web_profile_breakdown.py <file.cpuprofile> [top-N]
"""

from __future__ import annotations

import collections
import json
import re
import sys

IDLE = "(idle)"


def _crate(names: str) -> str:
    """A pattern for a path that starts with one of these crates or a companion (`egui_wgpu`),
    with or without the compiler's hash: `egui::`, `wgpu_core[1f2e]::`."""
    return rf"(?<![A-Za-z0-9_])(?:{names})(?:_[a-z0-9_]+)?(?:\[[0-9a-f]+\])?::"


# The category is the pattern that matches EARLIEST in the symbol (ties go to
# the earlier entry), so `<rustynes_frontend::X as Trait<rustynes_core::Y>>`
# is the frontend's however many core types its generics name.
CATS = [
    (cat, re.compile(rx))
    for cat, rx in (
        # A crate's name, and nothing longer that holds one: `hue_color` is not `ecolor`.
        ("egui", _crate("egui|epaint|emath|ecolor")),
        ("wgpu", _crate("wgpu|naga")),
        ("core.cpu", r"rustynes_cpu"),
        ("core.ppu", r"rustynes_ppu"),
        ("core.apu", r"rustynes_apu"),
        ("core.mappers", r"rustynes_mappers"),
        ("core.other", r"rustynes_core"),
        ("frontend", r"rustynes_frontend"),
        ("alloc/mem", r"dlmalloc|memcpy|memmove|memset|__rust_alloc|__rust_dealloc|realloc"),
        (IDLE, r"^\(idle\)\Z"),
        ("(program)", r"^\(program\)\Z"),
        ("(gc)", r"^\(garbage collector\)\Z"),
    )
]

ENTRY_POINTS = re.compile(
    r"run_frame|produce|snapshot|restore|render|present|egui.*run_pass|run_ui|tessellat"
    r"|write_texture|configure|get_current_texture|PerfStats.*view|push_samples|publish_live|upload"
)


FRONTEND_SNAPSHOT = re.compile(r"runahead|RunAhead|snapshot|restore")


def category(name: str) -> str:
    """The ``CATS`` entry matching earliest in ``name``; frontend run-ahead and
    snapshot code gets its own bucket."""
    best = None
    for order, (cat, rx) in enumerate(CATS):
        m = rx.search(name)
        if m and (best is None or (m.start(), order) < best[0]):
            best = ((m.start(), order), cat)
    if best is None:
        return "other-js/wasm"
    if best[1] == "frontend" and FRONTEND_SNAPSHOT.search(name):
        return "frontend.runahead/snapshot"
    return best[1]


def breakdown(profile: dict) -> dict:
    """Busy time, per-category self time, per-function self and inclusive time.

    All times are in the profile's units (microseconds of ``timeDeltas``, or a
    count of samples when the profile has none). ``(idle)`` is excluded from
    ``busy`` and from the per-function tables.
    """
    nodes = {n["id"]: n for n in profile.get("nodes", [])}
    parent = {c: n["id"] for n in profile.get("nodes", []) for c in n.get("children", [])}
    samples = profile.get("samples") or []
    deltas = profile.get("timeDeltas")  # None: the profile has none; an empty list is malformed
    if deltas is not None and len(deltas) != len(samples):
        raise ValueError(f"malformed profile: {len(deltas)} timeDeltas for {len(samples)} samples")
    weights: collections.Counter = collections.Counter()
    for i, nid in enumerate(samples):
        # timeDeltas[i] is the gap BEFORE sample i; the next gap is the time
        # sample i stood for, so the last sample weighs 0 (its span is
        # unknown). Fall back to 1 per sample without deltas.
        if deltas:
            w = deltas[i + 1] if i + 1 < len(deltas) else 0
            if w > 0:
                weights[nid] += w
        else:
            weights[nid] += 1
    total = sum(weights.values())
    self_t: collections.Counter = collections.Counter()
    cat_t: collections.Counter = collections.Counter()
    incl: collections.Counter = collections.Counter()
    for nid, w in weights.items():
        if nid not in nodes:
            raise ValueError(f"malformed profile: sample names unknown node {nid}")
        frame = nodes[nid]["callFrame"]
        name = frame["functionName"] or "(anon " + frame["url"][-30:] + ")"
        cat_t[category(name)] += w
        if name == IDLE:
            continue
        self_t[name] += w
        seen = set()
        visited = set()
        cur = nid
        while cur is not None:
            if cur in visited:
                raise ValueError(f"malformed profile: a cycle through node {cur}")
            visited.add(cur)
            nm = nodes[cur]["callFrame"]["functionName"]
            if nm and nm not in seen:
                incl[nm] += w
                seen.add(nm)
            cur = parent.get(cur)
    return {
        "total": total,
        "busy": total - cat_t[IDLE],
        "categories": cat_t,
        "self": self_t,
        "inclusive": incl,
    }


def share(part: float, whole: float) -> str:
    """``part`` as a percentage of ``whole``, or ``n/a`` when ``whole`` is 0."""
    return f"{100 * part / whole:6.2f}%" if whole else "   n/a"


def main(argv: list[str]) -> int:
    usage = "usage: web_profile_breakdown.py <file.cpuprofile> [top-N]"
    if len(argv) > 3:
        print(usage, file=sys.stderr)
        return 2
    if len(argv) < 2 or argv[1] in ("-h", "--help"):
        print(usage, file=sys.stderr if len(argv) < 2 else sys.stdout)
        return 2 if len(argv) < 2 else 0
    try:
        top = int(argv[2]) if len(argv) > 2 else 40
    except ValueError:
        top = 0
    if top < 1:
        print(f"top-N must be a positive integer\n{usage}", file=sys.stderr)
        return 2
    try:
        with open(argv[1], encoding="utf-8") as f:
            b = breakdown(json.load(f))
    except (OSError, ValueError, KeyError, TypeError, AttributeError) as e:
        print(f"{argv[1]}: not a readable .cpuprofile: {type(e).__name__}: {e}", file=sys.stderr)
        return 1
    total, busy = b["total"], b["busy"]
    print(f"weight {total}, busy {busy} ({share(busy, total).strip()})")
    if not busy:
        print("no busy samples")
        return 1
    print("\n== category share of busy time (self) ==")
    for cat, w in b["categories"].most_common():
        if cat != IDLE:
            print(f"{share(w, busy)}  {cat}")
    print(f"\n== top {top} self ==")
    for name, w in b["self"].most_common(top):
        print(f"{share(w, busy)}  {name[:150]}")
    print("\n== frame-loop entry points (inclusive) ==")
    for name, w in b["inclusive"].most_common():
        if ENTRY_POINTS.search(name):
            print(f"{share(w, busy)}  {name[:150]}")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
