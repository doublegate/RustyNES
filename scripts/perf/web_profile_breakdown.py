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

Prints the share of the busy (non-idle) samples by category (self time), the
top functions by self time, and the inclusive share of the frame-loop entry
points (``run_frame``, ``produce_one_frame``, egui, wgpu, the perf view).

usage: web_profile_breakdown.py <file.cpuprofile> [top-N]
"""

from __future__ import annotations

import collections
import json
import re
import sys

CATS = [
    ("core.cpu", r"rustynes_cpu"),
    ("core.ppu", r"rustynes_ppu"),
    ("core.apu", r"rustynes_apu"),
    ("core.mappers", r"rustynes_mappers"),
    ("core.other", r"rustynes_core"),
    ("frontend.runahead/snapshot", r"runahead|snapshot|restore"),
    ("egui", r"egui|epaint|emath|ecolor"),
    ("wgpu", r"wgpu|naga"),
    ("frontend", r"rustynes_frontend"),
    ("alloc/mem", r"dlmalloc|memcpy|memmove|memset|__rust_alloc|__rust_dealloc|realloc"),
    ("(idle)", r"^\(idle\)$"),
    ("(program)", r"^\(program\)$"),
    ("(gc)", r"^\(garbage collector\)$"),
]


def cat(name):
    for c, rx in CATS:
        if re.search(rx, name):
            return c
    return "other-js/wasm"


def main(path, top=40):
    p = json.load(open(path))
    nodes = {n["id"]: n for n in p["nodes"]}
    parent = {}
    for n in p["nodes"]:
        for c in n.get("children", []):
            parent[c] = n["id"]
    hits = collections.Counter()
    for s in p["samples"]:
        hits[s] += 1
    total = sum(hits.values())
    selft = collections.Counter()
    catt = collections.Counter()
    incl = collections.Counter()
    for nid, h in hits.items():
        name = (
            nodes[nid]["callFrame"]["functionName"]
            or "(anon " + nodes[nid]["callFrame"]["url"][-30:] + ")"
        )
        selft[name] += h
        catt[cat(name)] += h
        seen = set()
        cur = nid
        while cur is not None:
            nm = nodes[cur]["callFrame"]["functionName"]
            if nm and nm not in seen:
                incl[nm] += h
                seen.add(nm)
            cur = parent.get(cur)
    busy = total - catt["(idle)"]
    print(f"samples {total}, busy {busy} ({100 * busy / total:.1f}%)")
    print("\n== category share of busy samples (self time) ==")
    for c, h in catt.most_common():
        if c != "(idle)":
            print(f"{100 * h / busy:6.2f}%  {c}")
    print(f"\n== top {top} self ==")
    for n, h in selft.most_common(top):
        print(f"{100 * h / busy:6.2f}%  {n[:150]}")
    print("\n== selected inclusive ==")
    for n, h in incl.most_common(400):
        if re.search(
            r"run_frame|produce|run_frame_ahead|snapshot|restore|render|present|egui|run_ui|tessellat|write_texture|configure|get_current_texture|perf.*view|stats|latch|publish_live|audio|push_samples|blit|upload",
            n,
        ):
            print(f"{100 * h / busy:6.2f}%  {n[:150]}")


if __name__ == "__main__":
    main(sys.argv[1], int(sys.argv[2]) if len(sys.argv) > 2 else 40)
