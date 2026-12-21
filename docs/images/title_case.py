#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 DoubleGate
# SPDX-License-Identifier: GPL-3.0-or-later
"""Title case for figure titles, headers and names (docs/images/STYLE.md, "Roles").

Chicago-style: capitalize every major word; keep articles, coordinating
conjunctions and prepositions lowercase unless first or last (or first after
a colon); capitalize every part of a hyphenated word except such a minor
word. Words that are not plain lowercase English are left exactly as written:
acronyms and names with capitals (NES, PPU, MiSTer, iOS, RustyNES, SystemBus),
code and identifiers (Cpu::step, rustynes-core, $2000, .rnm, tb/regress.sh),
numbers and units (2 KiB, 21.477272 MHz, 4 ns), and the lowercase product
names in KEEP. A phrase that reads as a sentence is left alone (see
``is_title``).

Usage as a script: python3 title_case.py "some phrase" ...  (prints the result)
"""

from __future__ import annotations

import re
import sys

MINOR = {
    "a", "an", "the", "and", "or", "nor", "but", "of", "to", "in", "on", "at", "by", "for",
    "per", "vs", "vs.", "as", "via", "from", "into", "onto", "over", "with",
}  # fmt: skip
# Inside a hyphenated word only these stay lowercase ("Power-On", "Add-On").
HYPH_MINOR = {"a", "an", "the", "and", "or", "nor", "but", "of", "to", "by", "per", "vs"}
# Lowercase words that are names or units, kept as written.
KEEP = {
    "wgpu", "egui", "cpal", "winit", "nestest", "blargg", "mlua", "piccolo", "rcheevos", "uniffi",
    "ns", "ms", "us", "mc", "px", "dp", "hz", "khz", "mhz", "db", "kib", "mib", "x", "w", "v",
    "t", "m", "n", "i", "e", "x1", "x2", "x3", "x4", "no_std", "std", "alloc", "gdb", "lldb", "dap-reader",
    "dap-session", "gdb-reader", "mcp-realtime", "nes", "llvm-mos", "libretro", "cc65",
}  # fmt: skip
# A phrase with one of these reads as a sentence and keeps its case.
VERBS = {
    "is", "are", "was", "were", "be", "been", "has", "have", "had", "does", "do", "did", "can",
    "will", "would", "should", "must", "may", "owns", "holds", "stops", "reads", "writes",
    "takes", "becomes", "goes", "runs", "never", "not", "keeps", "drops", "comes", "gets",
    "leaves", "lands", "rises", "moves", "answers", "attaches", "regenerates", "covers",
    "counts", "depends", "borrows", "inhibits", "says", "unless", "if", "when", "while", "passes", "picks", "starts", "replays", "shows", "uses",
}  # fmt: skip
CODE = re.compile(r"[_/.:$#<>\[\]=*`@\\&{}|+]|::|\d")


def _cap(word: str) -> str:
    return word[:1].upper() + word[1:]


def _case_word(core: str, minor_ok: bool) -> str:
    """Case one word (no surrounding punctuation)."""
    if not core or not core.isascii():
        return core
    if CODE.search(core) or core.lower() in KEEP or core.lower().startswith("rustynes"):
        return core  # code, units, numbers: as written
    parts = core.split("-")
    out = []
    for k, part in enumerate(parts):
        if (
            not part
            or CODE.search(part)
            or part.lower() in KEEP
            or any(c.isupper() for c in part)
            or (part in MINOR and minor_ok and k == 0)
            or (k > 0 and part in HYPH_MINOR)
        ):
            out.append(part)
        else:
            out.append(_cap(part))
    return "-".join(out)


def is_title(text: str, inner: bool = False) -> bool:
    """True for a name or heading, False for a sentence (which keeps its case)."""
    plain = re.sub(r"\([^)]*\)", " ", text)
    words = [w.strip(".,;:!?\"'()[]").lower() for w in plain.split()]
    words = [w for w in words if w]
    if not words or len(words) > 7:
        return False
    # A comma lists names in a heading ("Registers, Memory Map"), but makes a
    # parenthetical an aside ("(levels, sampled at the end of each cycle)").
    if re.search(r"[;!?,]\s*$|[;!?]|\.\s|\.$", plain) or (inner and "," in plain):
        return False
    return not any(w in VERBS for w in words)


def title_case(text: str, first: bool = True) -> str:
    """Title-case a heading; a parenthetical that reads as a sentence keeps its case."""
    if "(" in text:
        out, k = [], 0
        for m in re.finditer(r"\(([^()]*)\)", text):
            out.append(
                _title_case_flat(text[k : m.start()], first and k == 0)
                if text[k : m.start()].strip()
                else text[k : m.start()]
            )
            inner = m.group(1)
            out.append(
                "("
                + (_title_case_flat(inner, first=True) if is_title(inner, True) else inner)
                + ")"
            )
            k = m.end()
        tail = text[k:]
        out.append(_title_case_flat(tail, False) if tail.strip() else tail)
        return "".join(out)
    return _title_case_flat(text, first)


def _title_case_flat(text: str, first: bool = True) -> str:
    """Title-case a run of words with no parentheses."""
    tokens = re.split(r"(\s+)", text)
    words = [i for i, t in enumerate(tokens) if t.strip()]
    out = list(tokens)
    after_colon = True
    for n, i in enumerate(words):
        tok = tokens[i]
        m = re.match(r"^([\"'(\[]*)(.*?)([\"')\].,;:]*)$", tok)
        if not m:
            continue
        lead, core, trail = m.groups()
        last = n == len(words) - 1
        # A last word is capitalized too, unless it is a minor word: a figure
        # label that wraps ("EmuFrame event to the / window thread") ends on one.
        minor_ok = not ((after_colon and first) or lead.startswith("("))
        if last and core not in MINOR:
            minor_ok = False
        out[i] = lead + _case_word(core, minor_ok) + trail
        after_colon = trail.endswith(":")
    return "".join(out)


def heading(text: str) -> str:
    """Title-case text if it reads as a heading; return it unchanged otherwise."""
    return title_case(text) if is_title(text) else text


if __name__ == "__main__":
    for a in sys.argv[1:]:
        print(heading(a))
