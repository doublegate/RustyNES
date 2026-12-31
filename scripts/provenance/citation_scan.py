#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""Find places where our own files cite another emulator's SOURCE without attributing it.

The scan behind `docs/originality-and-provenance.md` section 9 (T-PROV-SCAN-EXTEND). It reads
only files tracked in this repository; it never opens, fetches or needs any emulator's source.

A finding is a QUESTION for a human reviewer, not a verdict: whether code is derived is not
something a pattern can decide, and a clean run does not clear anything. Never answer a finding
by rewording or deleting the comment it points at. Attribute the file, or record the reason in
section 9.

What it matches, in one comment block or Markdown paragraph (joined, so a citation split across
lines is one text):

  path    a C / C++ / C# / HDL source-file name (`NesApu.cpp`, `rtl/apu.sv`)
  member  a `_camelCase` identifier, the private-member style of the C++ and C# emulators
  symbol  a `Class::Member` next to an emulator's name
  named   a class or function name right behind an emulator's (`GeraNES`'s `DesyncMonitor`)
  claim   "ported from", "mirrors", "derived from", "follows", "in the style of", "the X approach"
          and the like next to an emulator's name

A block that names no emulator is reported as `unnamed` for a path or a member alone.

A finding is settled when the file's `Provenance:` header names that emulator, or when
`docs/originality-and-provenance.md` has a table row whose FIRST cell names the file and whose
text names that emulator (sections 1, 3 and 9). `unnamed` is settled by any header or row.
`citation_reviewed.tsv` holds the findings already triaged; see `--check`.

Usage:
  citation_scan.py              every unsettled finding, with the line and the text
  citation_scan.py --summary    one line per file and emulator
  citation_scan.py --check      fail on a finding citation_reviewed.tsv does not list, and on a
                                line in it that matches nothing any more
"""

from __future__ import annotations

import argparse
import re
import subprocess
import sys
from collections import Counter, defaultdict
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
REVIEWED = Path(__file__).with_name("citation_reviewed.tsv")
RECORD = "docs/originality-and-provenance.md"
# How a triaged finding reads. `open`: a question for the maintainer, listed in section 9.
# `comparison`: output or documented behaviour compared, nothing said to come from the source.
# `record`: prose about a derivation or a consultation that is attributed where the code lives.
# `statement`: a firewall statement, or an upstream that is not an emulator.
# The headings of section 9 whose rows are questions. A file can be in a resolved table for some
# of its values and in an open one for the rest (`vs_db.rs`); the open row wins.
OPEN_HEADINGS = ("### Still open", "### Found by the wider scan")
CLASSES = ("open", "comparison", "record", "statement")

# Canonical name -> how our text spells it. A name may open a sentence or sit in capitals, so each
# is matched in those forms too; nothing looser, because "mame" and "ares" are also parts of words.
EMULATORS = {
    "Mesen": ("Mesen", "Mesen2", "MesenCE", "mesen", "mesen2"),
    "TriCNES": ("TriCNES", "tricnes"),
    "TetaNES": ("TetaNES", "tetanes"),
    "FCEUX": ("FCEUX", "FCEU", "fceux"),
    "Nestopia": ("Nestopia", "nestopia"),
    "puNES": ("puNES", "punes"),
    "higan/ares": ("higan", "ares", "bsnes"),
    "GeraNES": ("GeraNES", "geranes"),
    "BizHawk": ("BizHawk", "bizhawk"),
    "MAME": ("MAME", "Mame"),
    "NES_MiSTer": ("NES_MiSTer", "fpganes"),
    "Nintendulator": ("Nintendulator",),
    "NSFPlay": ("NSFPlay", "nsfplay"),
    "rustico": ("rustico",),
}


def _alternatives(spellings: tuple[str, ...]) -> str:
    forms = {f for w in spellings for f in (w, w[0].upper() + w[1:], w.upper())}
    return "|".join(sorted(map(re.escape, forms), key=lambda f: (-len(f), f)))


# A name may be the first part of a camel-case word (`GeraNESWindow`), but not of a longer lower-case
# one or of a file name: `mesen2_irq_trace.lua` is a script of ours.
_AFTER = r"(?![a-z0-9_])"
EMU_RE = {k: re.compile(rf"(?<!\w)(?:{_alternatives(v)}){_AFTER}") for k, v in EMULATORS.items()}

# A base name may hold dots and hyphens: `GeraNESApp.MenuUI.inl`, `lua-engine.cpp`.
# Not before `.c` or `.h`, where `cpu.p.c` is a field.
PATH_RE = re.compile(
    r"(?<![\w.])[\w/-]{0,200}\w(?:(?:\.\w+){0,4}\.(?:cpp|cxx|cc|hpp|hxx|inl|cs)|\.[ch])(?![\w(.])"
)
# HDL counts only beside NES_MiSTer: every other `.sv` / `.v` here is our own sibling core's or
# the MiSTer framework's.
HDL_RE = re.compile(r"(?<![\w.])[\w/]*\w\.(?:sv|v)(?![\w(.])")
MEMBER_RE = re.compile(r"(?<![\w$.{])_[a-z]+[a-z0-9]*[A-Z]\w*")
SYMBOL_RE = re.compile(r"\b[A-Z]\w+(?:<\w+>)?::~?\w+")
# "mirroring" alone is nametable mirroring, so only the verb forms count.
CLAIM_RE = re.compile(
    r"\b(?:port(?:ed)?\s+(?:of|from)|mirrors|mirrored\s+from|derived\s+from|transcribed"
    r"|adapted\s+from|copied\s+from|translated\s+from|verbatim|line-for-line|bit-for-bit"
    r"|(?:taken|sourced|vendored|lifted|mined|extracted)\s+from|comes?\s+from|derives?\s+from"
    r"|based\s+on|modell?ed\s+(?:on|after)"
    # Whose design it is, said without a word for copying (`nsf.rs`: "follows the Mesen2 / FCEUX
    # / rustico approach"). "-style" and "-class" are left out: they compare features.
    r"|follow(?:s|ed|ing)?(?!-)|in\s+the\s+(?:style|spirit|manner)\s+of|à\s+la"
    r"|inspired|inspiration|clean-room)\b",
    re.IGNORECASE,
)
# The same, where the claim is the noun after the name: "the BizHawk atomic-edit pattern". Singular
# only: "Mesen2 models the latch" says what that emulator does. The noun must be in the same sentence:
# "Does Mesen2 agree? Our model is independent." is about ours.
NOUN_RE = re.compile(
    r"[^.;:()|?!]{0,40}?\b(?:approach|model|idea|convention|pattern|technique|scheme|design)\b",
    re.IGNORECASE,
)
# ... or where only its place tells "after" from a time: "the drive model, after `puNES`".
# "mirroring" likewise: apart from a name right behind it, it is nametable mirroring.
BEFORE_NAME_RE = re.compile(
    r"\b(after|mirroring|mirrored|(?:mirror|copy|clone)\s+of)\s+(?:the\s+)?[`*]*$",
    re.IGNORECASE,
)
# What stands between two names of one list: "mirroring Mesen2 / FCEUX", "the Mesen2 and the FCEUX".
LIST_RE = re.compile(
    r"(?:['’]s?)?[`*]{0,3}(?:['’]s?)?\s{0,3}(?:,\s{1,3}(?:and|or)\b|[/,&]|and\b|or\b)\s{0,3}(?:the\s{1,3})?[`*]{0,3}",
    re.IGNORECASE,
)
# A class or function named without its member, right behind the emulator: `GeraNES`'s
# `DesyncMonitor`, GeraNES-style `DesyncMonitor`. Ours may have the same name, so `ours` does not
# excuse it. The pattern takes one whole word, and `is_identifier` looks at it: a pattern for the
# humps themselves backtracks exponentially.
NAMED_RE = re.compile(
    r"[`*]{0,3}(?:['’]s?)?[`*]{0,3}(?:\s{1,3}|-)(?:(?:style|class)\s{1,3})?[`*]{0,3}(\w{4,})"
)
# These have capitals inside and are nobody's source.
NOT_NAMED = {"AccuracyCoin", "RustyNES", "NESdev", "GitHub", "TASVideos", "OpenBus", "iNES"}
IDENTIFIER_RE = re.compile(
    r"[a-z][A-Z]|^[A-Z][a-z]{2,20}\d{2,}|[A-Z]{2}[a-z]{2}|[A-Z]\w{0,40}_|_\w{0,40}[A-Z]"
)


def is_identifier(word: str) -> bool:
    """Whether a word is spelled like a class or function: humps, or an underscore and a capital."""
    return word not in NOT_NAMED and not names(word) and bool(IDENTIFIER_RE.search(word))


# A credit: one emulator, or several joined by "/", ",", "and" or "or", then a licence in
# parentheses. A disclaimer: a negation, at most a few linking words, and such a list.
_ONE = (
    rf"(?<!\w)(?:{'|'.join(_alternatives(v) for v in EMULATORS.values())}){_AFTER}(?: UE)?(?:'s)?"
)
_LIST = rf"{_ONE}(?:(?:\s*[/,&]\s*(?:(?:and|or)\s+)?|\s+(?:and|or)\s+){_ONE})*"
CREDIT_RE = re.compile(rf"{_LIST}(?=\s*\((?:L?GPL|MIT|ISC|BSD|Apache))")
_LINK = (
    r"(?:a|an|the|by|from|of|on|to|in|any|way|derived|ported|copied|taken|based|port|copy|code)\s+"
)
DISCLAIMER_RE = re.compile(
    rf"\b(?:[Nn]ot|[Nn]ever|[Nn]or|[Nn]either|[Uu]nlike)\s+(?:{_LINK})*{_LIST}"
)
CLAIM_REACH = 60  # characters between a claim and the emulator it is about

# C files that are cited often and belong to no emulator: the libretro API and RetroArch, the
# vendored rcheevos, Lua, the C library, the MiSTer framework, Verilator, our own generated bridging headers and test
# programs. The sibling's testbench (`tb/*.cpp`) is ours too.
NOT_EMULATOR = re.compile(
    r"^(?:\w*libretro|rc_\w+|rcheevos|consoleinfo|hash\w*|md5|aes|cdreader|static_asserts|lstrlib"
    r"|math|stdlib|stdint|errno|processthreadsapi|checkpoint\w*|rustynes_\w+|RustyNESCore|RustyNES-Bridging-Header"
    r"|dapdemo|hello|game|main|runloop|core_info|user_io|file_io|cart_map|verivalue_elab"
    r"|libc-header-start|start|cdefs)\.(?:c|h|cpp)$"
)

# Everything of ours that is a program, or the data of one (since v3.8.3 the web page, the
# services, the fuzz targets, the examples and the tests too).
CODE_DIRS = (
    "crates/", "scripts/", "android/", "ios/", "services/", "fuzz/", "examples/", "tests/",
    "deploy/", ".github/",
)  # fmt: skip
CODE_EXT = (
    ".rs", ".py", ".lua", ".sh", ".wgsl", ".kt", ".swift", ".txt", ".tsv",
    ".js", ".mjs", ".cjs", ".ts", ".c", ".h", ".css", ".kts", ".yml", ".toml", ".s", ".asm",
)  # fmt: skip
DATA_EXT = (".txt", ".tsv")
SKIP = ("/vendor/", "/target/")
SELF = ("scripts/provenance/", RECORD)

# The sections of RECORD whose tables say where code comes from, so that only they settle a file.
RECORD_SECTIONS = ("## 1. ", "## 3. ", "## 9. ")

LINE_COMMENT = {
    ".rs": "//", ".wgsl": "//", ".kt": "//", ".swift": "//",
    ".py": "#", ".sh": "#", ".lua": "--", ".txt": "#", ".tsv": "#",
    ".js": "//", ".mjs": "//", ".cjs": "//", ".ts": "//", ".c": "//", ".h": "//", ".css": "",
    ".kts": "//", ".yml": "#", ".toml": "#", ".s": ";", ".asm": ";",
}  # fmt: skip


def tracked_files(root: Path) -> list[str]:
    out = subprocess.run(
        ["git", "-C", str(root), "ls-files", "-z"], check=True, capture_output=True
    ).stdout.decode()
    keep = []
    for f in out.split("\0"):
        if not f or f.startswith(SELF) or any(s in f"/{f}" for s in SKIP):
            continue
        if (f.startswith(CODE_DIRS) and f.endswith(CODE_EXT)) or (
            f.startswith("docs/") and f.endswith(".md")
        ):
            keep.append(f)
    return keep


# The marks of the languages that have `/* ... */`; CSS has no other comment.
STARS = ("//", "")


def inline_comments(line: str, ext: str) -> tuple[list[str], str | None]:
    """The comments behind code on a line that has a `/*`: the whole ones, a `//` at the end
    included, and the start of one that goes on over the next lines. Not what a string holds, such
    as the glob "src/**/*.ts" or the address "https://x"."""
    # In Rust, Kotlin and Swift a single quote is a lifetime or a character, and opens no string.
    quotes = '"`' if ext in (".rs", ".kt", ".kts", ".swift") else "\"`'"
    character = r"'(?:[^'\\]|\\.[^']*)'|" if "'" not in quotes else ""
    strings = character + "|".join(rf"{q}(?:[^{q}\\]|\\.)*(?:{q}|$)" for q in quotes)
    # A `//` needs white space or the end of a comment before it, to be told from an address.
    slashes = r"|(?:(?<=\s)|(?<=\*/))//[/!#-]*(?P<rest>.*)" if LINE_COMMENT[ext] == "//" else ""
    whole: list[str] = []
    for m in re.finditer(rf"/\*(?P<text>.*?)(?P<end>\*/|$){slashes}|{strings}", line):
        found = m.groupdict()
        if found.get("rest") is not None:
            whole.append(found["rest"].strip())
        elif found["text"] is not None:
            if not found["end"]:
                return whole, found["text"].strip("* ")
            whole.append(found["text"].strip("* "))
    return whole, None


def goes_on(line: str, ext: str) -> bool:
    """Whether a `/*` comment that this line is part of is open at its end, or another one that the
    line opens behind it. A `/*` in a string or behind a `//` opens none."""
    _, closed, code = line.partition("*/")
    return not closed or inline_comments(f" {code}", ext)[1] is not None


def uncomment(line: str) -> str:
    """The text of one comment line, without its marker or a bullet's dash."""
    return line.strip().lstrip("/#-! ").rstrip()


def blocks(path: str, text: str) -> list[tuple[int, str]]:
    """(first line, joined text) of each run of comment lines, or of each Markdown paragraph."""
    ext = Path(path).suffix
    out: list[tuple[int, str]] = []
    start, buf = 0, []
    in_star = in_doc = in_long = False

    def flush() -> None:
        nonlocal buf
        if buf:
            out.append((start, " ".join(buf)))
        buf = []

    for n, raw in enumerate(text.splitlines(), 1):
        line = raw.strip()
        piece: str | None = None
        if ext == ".md":
            # A table row is a block of its own: its neighbours are about other things.
            if line.startswith("|"):
                flush()
                out.append((n, line))
                continue
            piece = line or None
        else:
            mark = LINE_COMMENT[ext]
            if in_star:
                piece = line.strip("*/ ")
                in_star = goes_on(line, ext)
            elif in_long:
                piece = line.strip("] ")
                in_long = "]]" not in line
            elif in_doc:
                piece = line.replace('"""', " ").strip()
                in_doc = '"""' not in line
            elif ext == ".lua" and line.startswith("--[["):
                piece = line.strip("-[] ")
                in_long = "]]" not in line
            elif mark and line.startswith(mark):
                piece = uncomment(line)
            elif mark in STARS and line.startswith("/*"):
                piece = line.strip("*/ ")
                in_star = goes_on(line[2:], ext)
            elif ext == ".py" and re.match(r'[rRbBfF]?"""', line):
                piece = line.replace('"""', " ").strip()
                in_doc = line.count('"""') == 1
            elif mark in STARS and "/*" in line and (inline := inline_comments(line, ext)) != ([], None):
                flush()
                whole, piece = inline
                out.extend((n, text) for text in whole if text)
                if piece is None:
                    continue
                in_star = True
            elif ext not in DATA_EXT and mark and (
                trailing := re.search(rf"\s{re.escape(mark)}[/!#-]*\s*(\S.*)", line)
            ):
                # A trailing comment stands alone. The space before the marker is what tells it
                # from a URL or a `#` inside a word. A data row has none: "Game #2" is a title.
                flush()
                out.append((n, trailing[1]))
                continue
            if piece == "":
                piece = None  # a bare `//` separates two paragraphs of one comment
        if piece is None:
            flush()
        else:
            if not buf:
                start = n
            buf.append(piece)
    flush()
    return out


def signals(text: str, ours: frozenset[str] = frozenset()) -> dict[str, list[str]]:
    """Emulator (or `unnamed`) -> the signals the block carries for it.

    `ours` is the set of type names this repository defines, so that `Ppu::tick` is not taken
    for a foreign symbol. A foreign `Class::Member` must also have a PascalCase member.
    """
    named = {k: [m.span() for m in r.finditer(text)] for k, r in EMU_RE.items()}
    named = {k: v for k, v in named.items() if v}
    hard = [
        f"path {m}"
        for m in PATH_RE.findall(text)
        if not m.startswith("tb/") and not NOT_EMULATOR.match(m.rsplit("/", 1)[-1])
    ]
    hard += [f"member {m}" for m in MEMBER_RE.findall(text)]
    if not named:
        return {"unnamed": hard} if hard else {}
    for m in SYMBOL_RE.findall(text):
        cls, member = re.split(r"(?:<\w+>)?::~?", m, maxsplit=1)
        if cls not in ours and cls != "Self" and member[0].isupper():
            hard.append(f"symbol {m}")
    out = {}
    # The spans a "mirroring" or "after" stands before, and the rest of the list each one opens.
    before: dict[tuple[int, int], str] = {}
    last: tuple[int, int] | None = None
    for b, e in sorted(x for v in named.values() for x in v):
        if m := BEFORE_NAME_RE.search(text, 0, b):
            before[b, e] = m[1]
        elif last in before and LIST_RE.fullmatch(text, last[1], b):
            before[b, e] = before[last]
        last = (b, e)
    for emu, spans in named.items():
        found = list(hard)
        if emu == "NES_MiSTer":
            found += [f"path {m}" for m in HDL_RE.findall(text)]
        for c in CLAIM_RE.finditer(text):
            if any(c.start() - e < CLAIM_REACH and b - c.end() < CLAIM_REACH for b, e in spans):
                found.append(f"claim {c.group()}")
        for b, e in spans:
            if m := NOUN_RE.match(text, e):
                found.append(f"claim {m.group().split()[-1]}")
            if (b, e) in before:
                found.append(f"claim {before[b, e]}")
            if (m := NAMED_RE.match(text, e)) and is_identifier(m[1]):
                found.append(f"named {m[1]}")
        if found:
            out[emu] = found
    return out


def our_types(root: Path, files: list[str]) -> frozenset[str]:
    out: set[str] = set()
    for f in files:
        if f.endswith(".rs"):
            text = re.sub(r"//.*", "", (root / f).read_text(encoding="utf-8"))
            out.update(re.findall(r"\b(?:struct|enum|trait|union|type)\s+([A-Z]\w*)", text))
    return frozenset(out)


def names(text: str) -> set[str]:
    return {k for k, r in EMU_RE.items() if r.search(text)}


def rows(record: str) -> list[tuple[str, str, list[str]]]:
    """(section, heading in force, cells) of each table row in the sections that record
    provenance."""
    out = []
    section = heading = ""
    for line in record.splitlines():
        if line.startswith("## "):
            section = heading = line
        elif line.startswith("### "):
            heading = line
        elif line.startswith("|") and section.startswith(RECORD_SECTIONS):
            cells = [c.strip() for c in line.strip().strip("|").split("|")]
            out.append((section, heading, cells))
    return out


def paths(cell: str, by_name: dict[str, list[str]]) -> list[str]:
    """The files a first cell names: whole, `src/..` after a crate path, or by base name."""
    out = []
    crate = ""
    for piece in re.findall(r"`([^`]+)`", cell):
        if piece.startswith("crates/"):
            crate = piece.split("/src/")[0]
        elif piece.startswith("src/") and crate:
            piece = f"{crate}/{piece}"
        elif len(by_name.get(piece, ())) == 1:
            piece = by_name[piece][0]  # section 3 names a file by its base name
        out.append(piece)
    return out


def base_names(files: list[str]) -> dict[str, list[str]]:
    out: dict[str, list[str]] = defaultdict(list)
    for f in files:
        out[f.rsplit("/", 1)[-1]].append(f)
    return out


def settled(root: Path, files: list[str]) -> dict[str, set[str]]:
    """File -> the emulators a row of the provenance record already names for it."""
    out: dict[str, set[str]] = defaultdict(set)
    by_name = base_names(files)
    record = (root / RECORD).read_text(encoding="utf-8")
    for _, heading, cells in rows(record):
        if heading.startswith(OPEN_HEADINGS):
            continue  # a question is not an answer: those rows settle nothing
        for path in paths(cells[0], by_name):
            out[path] |= names(" ".join(cells)) | {"unnamed"}
    for path, emu in open_rows(record, by_name):
        out[path].discard(emu)
    return out


def open_rows(record: str, by_name: dict[str, list[str]] | None = None) -> set[tuple[str, str]]:
    """(file, emulator) of each question; `unnamed` where the second cell names no emulator."""
    out = set()
    for _, heading, cells in rows(record):
        if heading.startswith(OPEN_HEADINGS) and len(cells) > 1:
            for path in paths(cells[0], by_name or {}):
                out |= {(path, emu) for emu in names(cells[1]) or {"unnamed"}}
    return out


def header_text(path: str, text: str) -> str:
    """The text of a code file's `Provenance:` header, or nothing. A document has none: it only
    talks about code.

    The rule is the one `header_block` in provenance_record_audit.rs follows, and
    header_cases.toml holds the cases both are tested on.
    """
    if path.endswith(".md"):
        return ""
    lines = text.splitlines()
    for n, line in enumerate(lines[:8]):
        if not (m := re.match(r"(//|#|--) Provenance:", line)):
            continue
        # Only the header comment itself. A module doc (`//!`) right under it is a different text:
        # it compares the file with emulators it does not come from.
        pieces = []
        for part in lines[n:]:
            if part != m[1] and not part.startswith(f"{m[1]} "):
                break
            pieces.append(uncomment(part))
        return " ".join(filter(None, pieces))
    return ""


def header_names(path: str, text: str) -> set[str]:
    """What the header settles for `scan`: every emulator it names and does not disclaim."""
    head = DISCLAIMER_RE.sub("", header_text(path, text))
    return names(head) | {"unnamed"} if head else set()


def miscredited(root: Path) -> list[str]:
    """Where a code file's header and its section 1 row do not credit the same emulators.

    A header also names emulators it only compares with, so from it only those count that carry
    a licence in parentheses, `Mesen2 (GPL-3.0-or-later)`. In the other direction any mention
    answers a section 1 credit, because older headers write the licence elsewhere. A disclaimer
    ("not from FCEUX"), with a licence or without, is neither.
    """
    rowed: dict[str, set[str]] = defaultdict(set)
    files = tracked_files(root)
    by_name = base_names(files)
    for section, _, cells in rows((root / RECORD).read_text(encoding="utf-8")):
        if section.startswith("## 1. ") and len(cells) > 1:
            for path in paths(cells[0], by_name):
                if re.search(r"\.\w+$", path):  # a file, not a label
                    rowed[path] |= names(re.sub(r"\([^)]*\)", "", cells[1]))
    out = []
    for f in sorted({*files, *rowed}):
        if not (root / f).is_file():
            out.append(f"{f}: section 1 names it, and no one file has that name")
            continue
        if f.endswith(".md"):
            continue
        head = DISCLAIMER_RE.sub("", header_text(f, (root / f).read_text(encoding="utf-8")))
        credited = names(" ".join(CREDIT_RE.findall(head)))
        row = rowed.get(f, set())
        out += [
            f"{f}: section 1 credits {e}, its header does not" for e in sorted(row - names(head))
        ]
        out += [f"{f}: its header credits {e}, section 1 does not" for e in sorted(credited - row)]
    return out


def scan(root: Path) -> list[tuple[str, int, str, list[str], str]]:
    files = tracked_files(root)
    record = settled(root, files)
    ours = our_types(root, files)
    out = []
    for f in files:
        text = (root / f).read_text(encoding="utf-8")
        ok = record.get(f, set()) | header_names(f, text)
        for line, block in blocks(f, text):
            for emu, sig in signals(block, ours).items():
                # Swift and Kotlin name their own private members `_camelCase`.
                if emu == "unnamed" and f.endswith((".swift", ".kt")):
                    sig = [s for s in sig if not s.startswith("member ")]
                if sig and emu not in ok:
                    out.append((f, line, emu, sorted(set(sig)), block))
    return out


def read_reviewed(path: Path) -> dict[tuple[str, str], tuple[str, int]]:
    """(file, emulator) -> its class, and how many citations were read when it was given."""
    out = {}
    for n, line in enumerate(path.read_text(encoding="utf-8").splitlines(), 1):
        if not line or line.startswith("#"):
            continue
        cells = line.split("\t")
        if len(cells) != 5 or not re.fullmatch("[1-9][0-9]*", cells[2]) or cells[3] not in CLASSES or not cells[4].strip():
            sys.exit(
                f"{path}:{n}: want file<TAB>emulator<TAB>count<TAB>{'|'.join(CLASSES)}<TAB>reason"
            )
        if (cells[0], cells[1]) in out:
            sys.exit(f"{path}:{n}: {cells[0]} / {cells[1]} is listed twice")
        out[cells[0], cells[1]] = (cells[3], int(cells[2]))
    return out


def check(root: Path, reviewed_path: Path) -> int:
    reviewed = read_reviewed(reviewed_path)
    found = scan(root)
    wrong = miscredited(root)
    for line in wrong:
        print(line)
    if wrong:
        print(
            "\nA credit is missing from one of the two places. Add it there; never remove it from\n"
            "the other to make them agree.\n"
        )
    new = [x for x in found if (x[0], x[2]) not in reviewed]
    stale = sorted(set(reviewed) - {(f, emu) for f, _, emu, _, _ in found})
    for f, line, emu, sig, block in new:
        print(f"{f}:{line}: [{emu}] {', '.join(sig)}\n    {block[:300]}")
    for f, emu in stale:
        print(f"{reviewed_path.name}: {f} / {emu} matches nothing now")
    # One reason was given for the citations that were there. Another in the same file, of the
    # same emulator, is a new question (v3.8.3: before, it passed unseen).
    now = Counter((f, emu) for f, _, emu, _, _ in found)
    moved = [(k, n, now[k]) for k, (_, n) in sorted(reviewed.items()) if now[k] and now[k] != n]
    for (f, emu), n, count in moved:
        print(f"{f}: {count} citation(s) of {emu} now, and {n} were reviewed:")
        for line, sig, block in ((x[1], x[3], x[4]) for x in found if (x[0], x[2]) == (f, emu)):
            print(f"    {line}: {', '.join(sig)}: {block[:160]}")
    if moved:
        print(
            f"\nRead them. If the reason in {reviewed_path.name} holds for each, write the new count;\n"
            "if one is gone, ask why before you do.\n"
        )
    if new:
        print(
            f"\n{len(new)} citation(s) of emulator source that nothing attributes or records.\n"
            "DO NOT reword or delete the comment to make this pass: it is the evidence. Ask the\n"
            "maintainer whether the code is derived. If it is, or if that is uncertain, attribute\n"
            f"it (header, section 1 of {RECORD},\n"
            f"NOTICE, REUSE.toml). If it is not, add a line with the reason to {reviewed_path.name}."
        )
    if stale:
        print(
            "\nA listed citation is gone. If its file was attributed or moved, update the line. If\n"
            "the comment was reworded or deleted, put it back (the firewall: never launder)."
        )
    n_open = sum(c == "open" for c, _ in reviewed.values())
    print(f"{len(found)} citation(s), {len(reviewed)} reviewed, {n_open} of those open")
    return 1 if new or stale or wrong or moved else 0


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--root", type=Path, default=ROOT)
    ap.add_argument("--reviewed", type=Path, default=REVIEWED)
    mode = ap.add_mutually_exclusive_group()
    mode.add_argument("--summary", action="store_true")
    mode.add_argument("--check", action="store_true")
    args = ap.parse_args()
    if args.check:
        return check(args.root, args.reviewed)
    found = scan(args.root)
    if args.summary:
        agg: dict[tuple[str, str], list] = defaultdict(list)
        for f, line, emu, sig, _ in found:
            agg[f, emu].append((line, sig))
        for (f, emu), v in sorted(agg.items()):
            print(f"{f}\t{emu}\t{len(v)}\t{v[0][0]}\t{', '.join(v[0][1][:3])}")
        return 0
    for f, line, emu, sig, block in found:
        print(f"{f}:{line}: [{emu}] {', '.join(sig)}\n    {block[:400]}")
    print(f"{len(found)} finding(s)", file=sys.stderr)
    return 0


if __name__ == "__main__":
    sys.exit(main())
