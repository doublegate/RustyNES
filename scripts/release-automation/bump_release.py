#!/usr/bin/env python3
"""Move every release anchor to the next version, WITHOUT lying about it.

# The defect this exists to prevent

A first version of this script replaced `<marker><old_version>` with
`<marker><new_version>` and swapped the codename on that line. It was used to
cut v2.4.4 and it produced, in ten documents:

    **Current release: v2.4.4 "Ignition"** -- what the synthesiser accepts, and
    what the licence requires. A touchstone is a stone you rub gold against...

The version moved, the codename moved, and the DESCRIPTION still belonged to
v2.4.3 "Touchstone". That is worse than a stale version: a stale version is
merely old, and this is confidently wrong. `release_anchor_audit` passed --
correctly, because it checks that the anchor NAMES the workspace version, which
it did.

So the rule here is: an anchor whose prose describes a release is either demoted
properly or REPORTED. It is never left mechanically bumped.

# What it does

* Derives the new version and codename from the CHANGELOG's topmost dated
  section, so the CHANGELOG is the single source of truth and a typo in an
  argument cannot disagree with it.
* Derives the old version from `[workspace.package]`, and the old codename from
  the section below the new one.
* Classifies each anchor by SHAPE and applies the matching transform.
* Fails closed on any anchor it cannot classify, naming it, rather than falling
  back to the mechanical bump that caused the defect above.
* Checks afterwards that the old codename SURVIVES (demoted, not erased) and
  that no doubled bold marker was produced -- a bug that reached two separate
  release cuts.

Anchors come from the ANCHORS table in `release_anchor_audit.rs`. A second copy
of "where the version lives" is precisely the drift that audit exists to catch.
"""

from __future__ import annotations

import argparse
import difflib
import re
import subprocess
import sys
from dataclasses import dataclass
from pathlib import Path

AUDIT = "crates/rustynes-test-harness/tests/release_anchor_audit.rs"
CHANGELOG = "CHANGELOG.md"

# `## [2.4.5] - 2026-08-22 - "Compass" (theme)`
SECTION = re.compile(r'^## \[(?P<v>\d+\.\d+\.\d+)\] - (?P<d>\d{4}-\d{2}-\d{2}) - "(?P<c>[^"]+)"')

# Manifests that carry the version and cannot inherit it. `{v}` is the version
# string; `{code}` is `version_code(v)`, the integer form Android needs.
#
# The two mobile entries joined at v3.0.0. Until then nothing moved them, so
# Android sat at 2.0.4 / 20004 and iOS at 2.0.8 while the workspace reached
# 2.9.9 -- the iOS file's own comment said "keep in step with the workspace
# version" and nothing enforced it. They were realigned by hand to the
# workspace version (2.9.9) during v3.0.0's development, so the 3.0.0 cut is
# the first bump that moves them.
#
# The two `Cargo.toml` patterns are anchored to a WHOLE LINE (`\nversion = ...\n`).
# Unanchored, `version = "3.0.0"` also matched every internal path dependency's
# `version = "3.0.0"` requirement, which v3.0.0 moved to the new major: the v3.0.1
# cut found 14 matches and refused. The collision exists only while the outgoing
# release is an X.0.0, so no cut before v3.0.1 could have seen it.
MANIFESTS = [
    ("Cargo.toml", '\nversion = "{v}"\n'),
    ("crates/rustynes-cosim/Cargo.toml", '\nversion = "{v}"\n'),
    ("crates/rustynes-libretro/rustynes_libretro.info", 'display_version = "v{v}"'),
    ("android/app/build.gradle.kts", 'versionName = "{v}"'),
    ("android/app/build.gradle.kts", 'versionCode = {code}'),
    ("ios/project.yml", 'MARKETING_VERSION: "{v}"'),
    # The hosted Worker (v3.4.1, agy on #618): the RA proxy's User-Agent
    # names the release, and its comment said to bump it by hand, which v3.4.1
    # did and nothing enforced. The package root carries the version too; the
    # lockfile's two root entries are matched with the name line before them,
    # because a bare `"version": "X"` also matches any dependency at X.
    ("services/hosted/wrangler.jsonc", '"RA_USER_AGENT": "RustyNES/{v} (Web wasm32)'),
    ("services/hosted/package.json", '"name": "rustynes-hosted",\n  "version": "{v}"'),
    ("services/hosted/package-lock.json", '"name": "rustynes-hosted",\n  "version": "{v}"'),
    ("services/hosted/package-lock.json", '"name": "rustynes-hosted",\n      "version": "{v}"'),
]


# An internal path dependency with a version requirement:
# `rustynes-apu = { path = "crates/rustynes-apu", version = "2.0.0", ... }`.
# The requirement is a caret range, so `"2.0.0"` admits every 2.x and no 3.x.
INTERNAL_REQ = re.compile(
    r'(?P<head>rustynes-[a-z0-9-]+ = \{[^}\n]*?version = ")(?P<req>\d+)\.\d+\.\d+(?P<tail>")'
)


def bump_internal_requirements(text: str, new_version: str) -> tuple[str, int]:
    """Move every internal `rustynes-*` version requirement to `new_version`'s
    major, returning the new text and how many requirements moved.

    Found at the v3.0.0 cut: the workspace's path dependencies had carried
    `version = "2.0.0"` since v2.0.0, and the version move to 3.0.0 left
    `cargo` unable to resolve the workspace at all ("failed to select a version
    for the requirement `rustynes-apu = ^2.0.0`"). No minor or patch bump can
    see it, because `^2.0.0` admits every 2.x; only a MAJOR bump trips it, so
    the first such bump in this script's life was the one that found it. A
    requirement already on the new major is left exactly as written."""
    major = new_version.split(".")[0]
    moved = 0

    def sub(m: re.Match) -> str:
        nonlocal moved
        if m.group("req") == major:
            return m.group(0)
        moved += 1
        return f'{m.group("head")}{major}.0.0{m.group("tail")}'

    return INTERNAL_REQ.sub(sub, text), moved


def version_code(v: str) -> int:
    """Android's `versionCode` for version `v`: MAJOR * 10000 + MINOR * 100 +
    PATCH, the scheme the app has used since v2.0.1 (2.0.4 -> 20004). Play
    requires it to rise with every upload, which this does as long as MINOR and
    PATCH stay below 100."""
    major, minor, patch = (int(x) for x in v.split("."))
    if not (0 <= minor < 100 and 0 <= patch < 100):
        raise ValueError(f"version {v} does not fit the versionCode scheme")
    return major * 10000 + minor * 100 + patch


@dataclass
class Release:
    version: str
    codename: str
    date: str


# Every file this script reads or writes is UTF-8 (the anchors are em-dash
# heavy), so the encoding is stated rather than inherited from the locale.
# Until v3.0.1 it was inherited: on a host whose locale is not UTF-8 the
# documents would fail to decode, or be rewritten in another encoding.
UTF8 = "utf-8"


def run(cmd: list[str], cwd: Path) -> str:
    return subprocess.run(cmd, cwd=cwd, capture_output=True, text=True, encoding=UTF8,
                          check=True).stdout


def refresh_cosim_lock(root: Path) -> str:
    """Refresh `crates/rustynes-cosim/Cargo.lock`; return "" or the failure.

    The excluded cosim crate keeps its own lockfile, and `cargo metadata` is
    what rewrites it to the moved version. Until v3.0.1 a failure here was
    caught as `Exception`, printed as a WARNING and ignored, so `--apply`
    could exit 0 having left that lockfile on the old version. The caller now
    fails on it. Only the two failures this call can have are caught -- cargo
    exiting non-zero, and cargo not being installed -- so a bug in this script
    still surfaces as a traceback rather than as a lockfile message.
    """
    try:
        run(["cargo", "metadata", "--manifest-path",
             "crates/rustynes-cosim/Cargo.toml", "--format-version", "1"], root)
    except subprocess.CalledProcessError as e:
        detail = (e.stderr or "").strip().splitlines()
        return f"`cargo metadata` exited {e.returncode}: {detail[-1] if detail else 'no stderr'}"
    except FileNotFoundError as e:
        return f"cannot run cargo: {e}"
    return ""


def unescape_marker(m: str) -> str:
    """Decode a Rust string literal's escapes (`\\"`, `\\\\`) in an ANCHORS marker.

    The obvious `m.encode().decode("unicode_escape")` -- what this did until
    v3.0.1 -- re-reads the UTF-8 BYTES as Latin-1, so a non-ASCII marker comes
    back garbled (`—` becomes `â\\x80\\x94`) and then matches no line, which
    skips the anchor silently. No marker is non-ASCII today; one written as
    `"Current release — v"` would have been. Encoding as Latin-1 with
    `backslashreplace` turns every non-Latin-1 character into an escape that
    `unicode_escape` decodes back to itself.
    """
    return m.encode("latin-1", "backslashreplace").decode("unicode_escape")


def anchors(root: Path) -> list[tuple[str, str]]:
    src = (root / AUDIT).read_text(encoding=UTF8)
    i = src.index("const ANCHORS")
    blk = src[i: src.index("\n];", i)]
    out = re.findall(r'path:\s*"((?:[^"\\]|\\.)*)".*?marker:\s*"((?:[^"\\]|\\.)*)"', blk, re.S)
    if not out:
        raise SystemExit(f"no anchors parsed from {AUDIT}; the table moved")
    return [(p, unescape_marker(m)) for p, m in out]


def changelog_releases(root: Path) -> list[Release]:
    rel = []
    for line in (root / CHANGELOG).read_text(encoding=UTF8).splitlines():
        m = SECTION.match(line)
        if m:
            rel.append(Release(m["v"], m["c"], m["d"]))
    if len(rel) < 2:
        raise SystemExit("CHANGELOG needs at least two dated sections to demote between")
    return rel


def workspace_version(root: Path) -> str:
    t = (root / "Cargo.toml").read_text(encoding=UTF8)
    seg = t[t.index("[workspace.package]"):]
    m = re.search(r'^version\s*=\s*"([^"]+)"', seg, re.M)
    if not m:
        raise SystemExit("[workspace.package] has no version")
    return m.group(1).split("-")[0].split("+")[0]


# ---- shapes -------------------------------------------------------------
#
# Only the shapes this repository's anchors actually use. Anything else is
# reported rather than guessed at: a wrong guess here is the exact class of
# defect the module docstring describes.

def classify(line: str, marker: str, old: Release) -> str:
    """BARE | DASH | PAREN | CHAIN | PERIOD | DATED_CODE | UNKNOWN."""
    at = line.find(marker + old.version)
    if at < 0:
        return "ABSENT"
    rest = line[at + len(marker) + len(old.version):]
    # `docs/STATUS.md` puts the codename AFTER the date, in its own bold:
    #   **Current release: v2.4.4** (2026-08-22) - **"Ignition"**, <desc>
    # The version and the codename are not adjacent, so the adjacency test below
    # cannot see it.
    if re.match(r'\*{0,2}\s*\(\d{4}-\d{2}-\d{2}\)\s*(?:—|--)\s*\*\*"'
                + re.escape(old.codename) + r'"\*\*', rest):
        return "DATED_CODE"
    if f'"{old.codename}"' not in rest[:40]:
        # No codename beside the version: nothing describes a release here.
        return "BARE"
    raw = rest.split(f'"{old.codename}"', 1)[1]
    # CHAIN is judged on the RAW tail. Stripping the closing bold and an
    # optional date also consumes the space those markers begin with, which is
    # what made `**Project Status:** v2.4.4 "Ignition" released — ...`
    # unclassifiable twice: once from eating the space, once from putting the
    # test after the strip. Judge it before anything is removed.
    if raw.lstrip("*").startswith((", on ", " released ")):
        return "CHAIN"
    tail = re.sub(r'^\*{0,2}\s*(?:\(\d{4}-\d{2}-\d{2}\))?', '', raw)
    head = tail.lstrip()
    if head.startswith(("—", "--", "-")):
        return "DASH"
    if head.startswith("("):
        return "PAREN"
    if head.startswith((".", ";")):
        # A period after the codename is ambiguous, and reading it as "the
        # statement ends here" is how v2.6.12 nearly deleted v2.6.11 from
        # SECURITY.md's lineage. Two real shapes share it:
        #
        #   OVERVIEW.md   ... **v2.6.11 "Exposure"**. The never-tagged v2.4.0 ...
        #   SECURITY.md   ... **v2.6.11 "Exposure"**. Built on **v2.6.10 ...
        #
        # The first genuinely ends -- the next sentence is about something
        # else, so there is nothing to demote INTO. The second continues into a
        # lineage chain, and swapping the head there drops the outgoing release
        # on the floor: not stale, ABSENT, which is the defect v2.6.11 itself
        # found and fixed in the documents that were not this one.
        if re.match(r'[.;]\s*Built on \*\*v', head):
            return "PERIOD_CHAIN"
        return "PERIOD"
    return "UNKNOWN"


def terminate(lead: str) -> str:
    """Give the lead a terminal full stop if it has none.

    Every anchor joins the lead directly to the demoted history -- `{lead} Built
    on **vX.Y.Z ...**` -- so a lead without terminal punctuation runs the two
    sentences together in SIX documents at once. That is what shipped on this
    tool's second use: *"a dead line proves itself dead Built on"*. The `--lead`
    text reads like a sentence and it is easy to write one without the stop,
    which makes this the tool's job rather than the caller's.

    A lead already ending in `.`, `!`, `?`, or a closing quote/bracket after one
    is left exactly as written -- including the `,` and `;` cases, where the
    author is deliberately continuing rather than ending.

    Until v3.0.1 the quote/bracket half of that promise was not kept: only the
    last character was tested, so `... "quote."` and `(... .)` gained a
    second stop. The closers are now looked through before the test.
    """
    s = lead.rstrip()
    if not s:
        return s
    core = s.rstrip("\"')]’”")
    return s if core and core[-1] in '.!?,;:' else s + "."


def extend_chain(line: str, marker: str, old: Release, new: Release,
                 lead: str | None = None) -> tuple[str, str]:
    """Swap the head of a lineage chain and insert the outgoing release into it.

    Returns `(line, error)`; `error` is "" when the insertion succeeded.

    THIS LIVES HERE, NOT INLINE IN `main`, AND THAT IS THE POINT. Through
    v2.6.14 the CHAIN rewrite was two statements inside `main`'s loop, and the
    selftest named `chain names the predecessor once` re-implemented the same
    substitution rather than calling it -- so the one code path that had
    actually gone wrong, twice in consecutive releases, was the one nothing
    executed. A test that reimplements its subject agrees with itself forever.

    WHERE THE INSERTION GOES, AND WHY IT WENT WRONG TWICE. The old rule
    inserted after `, on `, which is the right anchor for the shape it was
    written for (`..., on **v2.4.3 "Touchstone"** ...`). Root `ROADMAP.md` is a
    different shape: a `Built on ...` chain thirty entries long, ending
    `..., on the v2.0.0 "Timebase" MAJOR cut.` -- so `, on ` matched the TAIL,
    and the outgoing release was filed next to the MAJOR cut while the chain's
    head silently lost it. Measured at v2.6.15 by running the tool in a
    worktree: v2.6.15 "Warrant" ... Built on **v2.6.13 "Slack"** -- v2.6.14
    absent from the head -- and `, on **v2.6.14 "Docket"** and the v2.0.0
    "Timebase" MAJOR cut` at the far end. The CHANGELOG recorded this as the
    release "vanishing"; it does not vanish, it is relocated, which is why
    reading the diff rather than the report matters.

    So `Built on ` is tried FIRST, because it names the head of the chain, and
    `, on ` only when there is no `Built on ` to find.

    A HEAD CAN CARRY ITS OWN DESCRIPTION, and it belongs to the outgoing
    release. Root `ROADMAP.md` reads `**Project Status:** vX "C" released —
    <what vX is>. Built on ...`. Swapping only the version left that text
    under the new release: the v3.0.0 cut published v3.0.0 as "the release
    candidate for v3.0.0 ... the tenth release of the v2.9.x line"
    (CodeRabbit on #588). So a described head takes `lead` as its new
    description, and the old text moves into the chain beside its own
    release, as `**vX "C"** (<old text>)`. Without a lead there is nothing
    true to write at the head, so that case is refused.
    """
    m = re.search(
        re.escape(f'{marker}{old.version} "{old.codename}"')
        + r'(?P<rel>\s+released\s+(?:—|--)\s+)(?P<desc>.+?)\.\s+Built on\s+',
        line)
    if m:
        if not lead:
            return line, "CHAIN head carries a description; a lead is needed to replace it"
        desc = m["desc"].rstrip()
        return (line[:m.start()]
                + f'{marker}{new.version} "{new.codename}"{m["rel"]}{terminate(lead)} '
                + f'Built on **v{old.version} "{old.codename}"** ({desc}) and '
                + line[m.end():]), ""
    line = line.replace(
        f'{marker}{old.version} "{old.codename}"',
        f'{marker}{new.version} "{new.codename}"', 1)
    entry = f'**v{old.version} "{old.codename}"** and '
    for pat in (r'(Built on\s+)', r'(,\s*on\s+)'):
        line, n = re.subn(pat, rf'\1{entry}', line, count=1)
        if n == 1:
            return line, ""
    return line, "CHAIN shape has no `Built on ` or `, on ` to extend"


# The documents `release_anchor_audit`'s chain-tail gate reads, and the phrase
# it keys on. Duplicated deliberately and narrowly: this script must be able to
# say "these still need you" without importing a Rust test.
CHAIN_TAIL_PHRASE = ", the current release"
CHAIN_TAIL_DOCS = (
    "to-dos/ROADMAP.md",
    "VERSION-PLAN.md",
    "README.md",
    "AGENTS.md",
    # The release-line chain moved here from AGENTS.md in #663 (v3.7.4 audit
    # of #663's final Antigravity round); keep in step with the Rust list.
    "docs/agents/release-line.md",
    "docs/STATUS.md",
    "ROADMAP.md",
)


def chains_needing_a_summary(texts: dict, root: Path, new: Release) -> list[str]:
    """Chains whose `..., the current release` tail still names an old version.

    Appending an entry to one of these needs a WRITTEN SUMMARY of the release,
    which no script has. The honest behaviour is therefore to refuse -- to say
    which chains are still owed prose -- rather than to swap a token and leave
    a lineage that reads correctly and is wrong. That distinction is the whole
    subject of this file's header.
    """
    out: list[str] = []
    for rel in CHAIN_TAIL_DOCS:
        p = root / rel
        if not p.is_file():
            continue
        text = texts.get(p, p.read_text(encoding=UTF8))
        at = 0
        while True:
            idx = text.find(CHAIN_TAIL_PHRASE, at)
            if idx < 0:
                break
            at = idx + 1
            found = re.findall(r'v(\d+\.\d+\.\d+)', text[:idx])
            if not found:
                out.append(f"{rel}: \"{CHAIN_TAIL_PHRASE}\" preceded by no parseable version")
            elif found[-1] != new.version:
                out.append(
                    f"{rel}: a chain ends \"v{found[-1]}{CHAIN_TAIL_PHRASE}\", "
                    f"but the release is v{new.version}")
    return out


def demote(line: str, marker: str, old: Release, new: Release, lead: str) -> str:
    """Rewrite one anchor line: new release in front, old one demoted behind it."""
    if classify(line, marker, old) == "DATED_CODE":
        # `**Current release: v2.4.4** (2026-08-22) - **"Ignition"**, <desc>`
        pat = (re.escape(marker) + re.escape(old.version)
               + r'(?P<b>\*{0,2})\s*\((?P<d>\d{4}-\d{2}-\d{2})\)\s*(?P<dash>—|--)\s*'
               + r'\*\*"' + re.escape(old.codename) + r'"\*\*(?P<sep>,?\s*)')
        mm = re.search(pat, line)
        if not mm:
            raise ValueError("DATED_CODE shape changed under us")
        rest = line[mm.end():]
        return (line[:mm.start()] + marker + new.version + mm["b"]
                + f' ({new.date}) {mm["dash"]} **"{new.codename}"**, {lead} '
                + f'Built on **v{old.version} "{old.codename}"** ({mm["d"]}) {mm["dash"]} ' + rest)
    at = line.find(marker + old.version)
    head = line[:at + len(marker)]
    rest = line[at + len(marker):]

    # Split `<ver> "<code>"[**][ (date)]` from the description that follows.
    m = re.match(
        r'(?P<ver>' + re.escape(old.version) + r')'
        r'(?P<mid>\s*"' + re.escape(old.codename) + r'")'
        r'(?P<bold>\*{0,2})'
        r'(?P<date>\s*\(\d{4}-\d{2}-\d{2}\))?',
        rest)
    if not m:
        raise ValueError("shape changed under us")
    desc = rest[m.end():]
    date_new = f" ({new.date})" if m["date"] else ""
    date_old = m["date"] or ""

    shape = classify(line, marker, old)
    if shape == "PERIOD":
        # Nothing follows the codename but punctuation, so there is no
        # description to demote. Swap and stop.
        return (f'{head}{new.version} "{new.codename}"{m["bold"]}{date_new}{desc}')
    if shape == "PERIOD_CHAIN":
        # The period is a SEPARATOR, not a terminator: a `Built on ...` chain
        # follows. Insert the outgoing release at the head of that chain, so
        # the lineage stays complete and ordered.
        m2 = re.match(r'([.;]\s*Built on )', desc.lstrip())
        if not m2:
            raise ValueError("PERIOD_CHAIN shape changed under us")
        lead_in = desc[:len(desc) - len(desc.lstrip())] + m2.group(1)
        rest = desc.lstrip()[m2.end():]
        return (f'{head}{new.version} "{new.codename}"{m["bold"]}{date_new}{lead_in}'
                f'**v{old.version} "{old.codename}"**{date_old} and {rest}')
    if shape == "DASH":
        sep = re.match(r'\s*(—|--|-)\s*', desc)
        body = desc[sep.end():]
        return (f'{head}{new.version} "{new.codename}"{m["bold"]}{date_new} — {lead} '
                f'Built on **v{old.version} "{old.codename}"**{date_old} — {body}')
    if shape == "PAREN":
        # `desc` begins with the SPACE before the paren, so slicing [1:]
        # removes the space and leaves the paren. Caught by the selftest.
        inner = desc.lstrip()[1:]             # drop the opening paren
        return (f'{head}{new.version} "{new.codename}"{m["bold"]}{date_new} ({lead.rstrip(". ")}, '
                f'on **v{old.version} "{old.codename}"**{date_old} — {inner}')
    raise ValueError(f"no demotion rule for shape {shape}")



# ---- selftest -----------------------------------------------------------
#
# The original script shipped untested and produced ten confidently-wrong
# anchors. These pin the classifier and the demotion against the real shapes
# this repository uses, including the two that must FAIL.

def selftest() -> int:
    """Pin the classifier and every demotion against the shapes this repo uses.

    Every shape must appear here, including the two that must be REFUSED. The
    script's own history is the argument: `PERIOD` and `DATED_CODE` were added
    without selftests and review caught it, and `PERIOD_CHAIN` exists because
    `PERIOD` silently DELETED a release from `SECURITY.md`'s lineage. A shape
    with no test is a shape whose transform nobody has run.

    Returns 0 when every check passes, 1 otherwise.
    """

    for raw, want in [
        ("a dead line proves itself dead", "a dead line proves itself dead."),
        ("the core learns arithmetic.", "the core learns arithmetic."),
        ("what now?", "what now?"),
        ("stop!", "stop!"),
        ("trailing space   ", "trailing space."),
        ("a clause,", "a clause,"),
        ("", ""),
        # v3.0.1: the docstring's closing quote/bracket promise, which the
        # last-character test did not keep (two stops were appended).
        ('the core says "enough."', 'the core says "enough."'),
        ("the core rests (for now.)", "the core rests (for now.)"),
        ("it reads “done.”", "it reads “done.”"),
        # ...and a closer WITHOUT a stop inside still gets one, outside.
        ("the core rests (for now)", "the core rests (for now)."),
    ]:
        got = terminate(raw)
        assert got == want, f"terminate({raw!r}) = {got!r}, want {want!r}"
    print("  terminate(): 11 cases ok")

    # v3.0.1: ANCHORS markers are Rust string literals. Escapes decode; a
    # non-ASCII character survives (`encode().decode("unicode_escape")`
    # turned `—` into `â\x80\x94`, so the anchor matched nothing).
    for raw, want in [
        ("**Current release: v", "**Current release: v"),
        ('say \\"v', 'say "v'),
        ("Current release — v", "Current release — v"),
        ("café — \\\\v", "café — \\v"),
    ]:
        got = unescape_marker(raw)
        assert got == want, f"unescape_marker({raw!r}) = {got!r}, want {want!r}"
    print("  unescape_marker(): 4 cases ok")
    old = Release("2.4.4", "Ignition", "2026-08-22")
    new = Release("2.4.5", "Compass", "2026-08-22")
    LEAD = "the core reaches memory."
    ok = True

    def check(name, got, want):
        nonlocal ok
        if got != want:
            ok = False
            print(f"  FAIL {name}\n    got  {got!r}\n    want {want!r}")
        else:
            print(f"  ok   {name}")

    cases = [
        ("bare applies-to", "**Applies to:** RustyNES v", "**Applies to:** RustyNES v2.4.4", "BARE"),
        ("bare badge", "badge/version-v", "badge/version-v2.4.4-blue.svg", "BARE"),
        ("dash, dated", "**Current release: v",
         '**Current release: v2.4.4 "Ignition"** (2026-08-22) — the first real RTL.', "DASH"),
        ("dash, undated", "**Current release: v",
         '**Current release: v2.4.4 "Ignition"** — the first real RTL.', "DASH"),
        ("paren", "the current release is **v",
         'the current release is **v2.4.4 "Ignition"** (the first real RTL)', "PAREN"),
        ("chain", "The current release is **v",
         'The current release is **v2.4.4 "Ignition"**, on **v2.4.3 "Touchstone"**', "CHAIN"),
        ("unknown shape", "**Current release: v",
         '**Current release: v2.4.4 "Ignition"** blah blah', "UNKNOWN"),
    ]
    for name, marker, line, want in cases:
        check(f"classify {name}", classify(line, marker, old), want)

    # Demotion must put the NEW lead in front and keep the OLD release named.
    line = '**Current release: v2.4.4 "Ignition"** (2026-08-22) — the first real RTL.'
    got = demote(line, "**Current release: v", old, new, LEAD)
    check("demote dash",
          got,
          '**Current release: v2.4.5 "Compass"** (2026-08-22) — the core reaches memory. '
          'Built on **v2.4.4 "Ignition"** (2026-08-22) — the first real RTL.')

    # The regression that matters: the old description must NOT end up attached
    # to the new codename.
    if "Compass" in got and got.index("Compass") > got.index("first real RTL"):
        ok = False
        print("  FAIL new codename trails the old description")
    else:
        print("  ok   new codename precedes the old description")
    if "Ignition" not in got:
        ok = False
        print("  FAIL demoted release was erased rather than demoted")
    else:
        print("  ok   demoted release survives")

    line_p = 'the current release is **v2.4.4 "Ignition"** (the first real RTL)'
    gp = demote(line_p, "the current release is **v", old, new, LEAD)
    check("demote paren", gp,
          'the current release is **v2.4.5 "Compass"** (the core reaches memory, '
          'on **v2.4.4 "Ignition"** — the first real RTL)')

    # PERIOD and DATED_CODE were added without selftests and review caught it.
    # A shape with no test is a shape whose transform nobody has run.
    line_period = 'The current release is **v2.4.4 "Ignition"**.'
    check("classify period", classify(line_period, "The current release is **v", old), "PERIOD")
    check("demote period", demote(line_period, "The current release is **v", old, new, LEAD),
          'The current release is **v2.4.5 "Compass"**.')

    # PERIOD_CHAIN. A period can END a statement or SEPARATE it from a lineage
    # chain, and reading the second as the first deletes the outgoing release
    # instead of demoting it -- which is what v2.6.12 caught this script doing
    # to SECURITY.md. Both halves are pinned: the terminal case must STILL be
    # PERIOD (or the split silently swallowed it), and the chain case must
    # name the outgoing release at the head of the chain it continues.
    line_pchain = ('The current release is **v2.4.4 "Ignition"**. '
                   'Built on **v2.4.3 "Touchstone"** and **v2.4.2 "Cairn"**.')
    check("classify period_chain",
          classify(line_pchain, "The current release is **v", old), "PERIOD_CHAIN")
    check("demote period_chain",
          demote(line_pchain, "The current release is **v", old, new, LEAD),
          'The current release is **v2.4.5 "Compass"**. '
          'Built on **v2.4.4 "Ignition"** and **v2.4.3 "Touchstone"** '
          'and **v2.4.2 "Cairn"**.')
    # The outgoing release must not vanish -- the defect itself, stated as a
    # test rather than only as a shape.
    got_pc = demote(line_pchain, "The current release is **v", old, new, LEAD)
    if 'v2.4.4 "Ignition"' not in got_pc:
        ok = False
        print("  FAIL period_chain erased the outgoing release")
    else:
        print("  ok   period_chain demotes rather than erases")
    if got_pc.count('v2.4.3 "Touchstone"') != 1:
        ok = False
        print("  FAIL period_chain duplicated the predecessor")
    else:
        print("  ok   period_chain names the predecessor once")

    line_dated = '> **Current release: v2.4.4** (2026-08-22) — **"Ignition"**, the first real RTL.'
    check("classify dated_code", classify(line_dated, "**Current release: v", old), "DATED_CODE")
    check("demote dated_code", demote(line_dated, "**Current release: v", old, new, LEAD),
          '> **Current release: v2.4.5** (2026-08-22) — **"Compass"**, the core reaches memory. '
          'Built on **v2.4.4 "Ignition"** (2026-08-22) — the first real RTL.')

    # ---- CHAIN, through the code that ships -------------------------------
    #
    # These call `extend_chain`. The version of this block through v2.6.14
    # re-implemented the substitution inline with its own `re.sub`, so it
    # passed while the shipped path dropped a release from the head of
    # ROADMAP.md's chain in two consecutive releases. A test that reimplements
    # its subject agrees with itself forever.

    # 1. The `, on ` shape this rule was originally written for, and the
    #    double-insertion that reached ROADMAP.md: exactly ONCE.
    chain_on = 'The current release is **v2.4.4 "Ignition"**, on **v2.4.3 "Touchstone"**'
    got, err = extend_chain(chain_on, "The current release is **v", old, new)
    check("chain: `, on ` shape extends", err, "")
    check("chain: names the predecessor once", got.count('v2.4.4 "Ignition"'), 1)
    check("chain: head becomes the new release",
          got.startswith('The current release is **v2.4.5 "Compass"**'), True)

    # 2. Root ROADMAP.md's real shape -- a `Built on ` chain that ALSO contains
    #    a `, on ` near its tail. The insertion must land at the HEAD. This is
    #    the case that went wrong twice; with the old rule the assertion below
    #    reads `Built on **v2.4.3` and the predecessor sits beside v2.0.0.
    chain_built = ('**Project Status:** v2.4.4 "Ignition" released — the head. '
                   'Built on **v2.4.3 "Touchstone"** and v2.4.2 "Cairn", '
                   'on the v2.0.0 "Timebase" MAJOR cut.')
    got, err = extend_chain(chain_built, "**Project Status:** v", old, new, LEAD)
    check("chain: `Built on ` shape extends", err, "")
    # The head's own description belongs to the OUTGOING release. Until v3.0.0
    # the swap kept it under the new version, so the v3.0.0 cut published
    # `v3.0.0 "Cornerstone" released — the release candidate for v3.0.0 ...
    # the tenth release of the v2.9.x line` (CodeRabbit on #588). This case
    # contained that very shape and asserted only where the insertion landed.
    check("chain: the new head carries the lead, not the old description",
          got.startswith(f'**Project Status:** v2.4.5 "Compass" released — {terminate(LEAD)} Built on'),
          True)
    check("chain: the old description moves with the old release",
          'Built on **v2.4.4 "Ignition"** (the head) and' in got, True)
    _, err = extend_chain(chain_built, "**Project Status:** v", old, new)
    check("chain: a described head without a lead is refused", bool(err), True)
    check("chain: inserts at the HEAD, not the tail",
          'Built on **v2.4.4 "Ignition"** (the head) and **v2.4.3 "Touchstone"**' in got, True)
    check("chain: the tail is left alone",
          'on the v2.0.0 "Timebase" MAJOR cut' in got, True)
    check("chain: predecessor still appears exactly once",
          got.count('v2.4.4 "Ignition"'), 1)

    # 3. Neither anchor present: reported, never silently bumped.
    got, err = extend_chain('**Project Status:** v2.4.4 "Ignition" released — nothing follows.',
                            "**Project Status:** v", old, new)
    check("chain: no anchor is reported", bool(err), True)

    # ---- the chains a script must REFUSE rather than swap ------------------
    #
    # `..., the current release` is a claim about which release is current, and
    # extending the chain it ends needs a written summary. The script cannot
    # write one, so it must say so.
    import tempfile as _tf
    with _tf.TemporaryDirectory() as _td:
        _root = Path(_td)
        (_root / "to-dos").mkdir()
        stale = _root / "to-dos" / "ROADMAP.md"
        stale.write_text('chain ... **v2.4.4 "Ignition"**, the current release\n', encoding=UTF8)
        check("chain tail: a stale `the current release` is refused",
              len(chains_needing_a_summary({}, _root, new)), 1)
        stale.write_text('chain ... **v2.4.5 "Compass"**, the current release\n', encoding=UTF8)
        check("chain tail: a current one is accepted",
              chains_needing_a_summary({}, _root, new), [])
        stale.write_text('nothing here at all\n', encoding=UTF8)
        check("chain tail: absence is not a finding",
              chains_needing_a_summary({}, _root, new), [])
        # v3.0.1: the real documents are em-dash heavy UTF-8. Written as bytes
        # so the test does not depend on the locale it is checking; under a
        # non-UTF-8 locale a locale-default read raised UnicodeDecodeError here.
        stale.write_bytes('chain — **v2.4.4 "Ignition"** — café, the current release\n'
                          .encode(UTF8))
        check("chain tail: UTF-8 is read as UTF-8 whatever the locale",
              len(chains_needing_a_summary({}, _root, new)), 1)

        # v3.0.1: a failed cosim lockfile refresh is REPORTED, not swallowed.
        # This temporary root has no `crates/rustynes-cosim/Cargo.toml`, so
        # `cargo metadata` fails (or cargo is absent): either way a message.
        check("cosim lock: a failed refresh returns an error",
              bool(refresh_cosim_lock(_root)), True)

    # Android's versionCode (v3.0.0): the scheme, its ordering, and refusal of a
    # version it cannot encode without colliding.
    check("version_code 2.0.4", version_code("2.0.4"), 20004)
    check("version_code 3.0.0", version_code("3.0.0"), 30000)
    check("version_code rises across a minor", version_code("3.1.0") > version_code("3.0.99"), True)
    try:
        version_code("3.100.0")
        ok = False
        print("  FAIL version_code accepted a minor of 100")
    except ValueError:
        print("  ok   version_code refuses a minor of 100")

    # Internal requirements (v3.0.0): a MAJOR bump moves them, anything else
    # leaves them byte-identical.
    manifest = ('rustynes-apu = { path = "crates/rustynes-apu", version = "2.0.0", '
                'default-features = false }\nserde = { version = "1.0.0" }\n')
    got, n = bump_internal_requirements(manifest, "3.0.0")
    check("internal requirement moves on a major bump", (n, '"3.0.0", default-features' in got), (1, True))
    check("an external crate is never touched", 'serde = { version = "1.0.0" }' in got, True)
    got, n = bump_internal_requirements(manifest, "2.9.9")
    check("a minor bump leaves requirements alone", (n, got), (0, manifest))

    # The workspace version anchor must not match an internal requirement that
    # happens to carry the same string (v3.0.1: every requirement read "3.0.0").
    ws = ('[workspace.package]\nversion = "3.0.0"\nedition = "2024"\n\n'
          '[workspace.dependencies]\n'
          'rustynes-core = { path = "crates/rustynes-core", version = "3.0.0" }\n')
    want = dict(MANIFESTS)["Cargo.toml"].format(v="3.0.0")
    check("the Cargo.toml anchor matches the package line only", ws.count(want), 1)

    # An unclassifiable line must raise, never be bumped mechanically.
    try:
        demote('**Current release: v2.4.4 "Ignition"** blah', "**Current release: v", old, new, LEAD)
        ok = False
        print("  FAIL unknown shape was demoted instead of refused")
    except ValueError:
        print("  ok   unknown shape refused")

    print("\nselftest: " + ("all checks passed" if ok else "FAILURES"))
    return 0 if ok else 1


def main() -> int:
    """Move every release anchor to the next version, demoting the outgoing one.

    Derives the new version and codename from the CHANGELOG's topmost dated
    entry, classifies each anchor by the prose around it, and rewrites it so
    the outgoing release is demoted into that prose rather than overwritten.
    Prints a unified diff and changes nothing unless `--apply` is given.

    Returns 0 on success, 1 when an anchor cannot be classified.
    """
    ap = argparse.ArgumentParser(description=__doc__,
                                 formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--selftest", action="store_true",
                    help="run the shape tests and exit")
    ap.add_argument("--lead",
                    help="one sentence describing the NEW release; inserted before the demotion")
    ap.add_argument("--apply", action="store_true",
                    help="write the changes (default is a dry run showing a diff)")
    ap.add_argument("--root", default=".", type=Path)
    args = ap.parse_args()
    if args.selftest:
        return selftest()
    if not args.lead:
        ap.error("--lead is required (or use --selftest)")
    args.lead = terminate(args.lead)
    root = args.root.resolve()

    rels = changelog_releases(root)
    new, old = rels[0], rels[1]
    ws = workspace_version(root)
    if ws != old.version:
        raise SystemExit(
            f"[workspace.package] is {ws} but the CHANGELOG's second section is "
            f"{old.version}. Bump the CHANGELOG first, or the manifest is already moved.")
    print(f"{old.version} \"{old.codename}\"  ->  {new.version} \"{new.codename}\"\n")

    edits: dict[Path, str] = {}
    marker_index: dict[Path, list[tuple[str, str]]] = {}
    demoted_files: set[Path] = set()
    unknown: list[str] = []
    counts = {"BARE": 0, "DASH": 0, "PAREN": 0, "CHAIN": 0,
              "PERIOD": 0, "PERIOD_CHAIN": 0, "DATED_CODE": 0}

    for path, marker in anchors(root):
        p = root / path
        marker_index.setdefault(p, []).append((path, marker))
        text = edits.get(p, p.read_text(encoding=UTF8))
        out = []
        for line in text.split("\n"):
            if marker + old.version in line:
                shape = classify(line, marker, old)
                if shape == "BARE":
                    line = line.replace(marker + old.version, marker + new.version)
                    counts["BARE"] += 1
                elif shape in ("DASH", "PAREN", "PERIOD", "PERIOD_CHAIN",
                               "DATED_CODE"):
                    line = demote(line, marker, old, new, args.lead)
                    counts[shape] += 1
                    if shape != "PERIOD":
                        demoted_files.add(p)
                elif shape == "CHAIN":
                    # EXACTLY ONE insertion, at the HEAD of the chain. Both
                    # rules and the reason they matter are in `extend_chain`,
                    # which is a function precisely so the selftest can call
                    # the code that ships rather than a copy of it.
                    line, err = extend_chain(line, marker, old, new, args.lead)
                    if err:
                        unknown.append(f"{path}: {err}: {line[:100]}")
                    counts["CHAIN"] += 1
                    demoted_files.add(p)
                else:
                    unknown.append(f"{path}: {shape}: {line[:100]}")
            out.append(line)
        edits[p] = "\n".join(out)

    for path, pat in MANIFESTS:
        p = root / path
        text = edits.get(p, p.read_text(encoding=UTF8))
        want = pat.format(v=old.version, code=version_code(old.version))
        if text.count(want) != 1:
            unknown.append(f"{path}: expected exactly one {want!r}, found {text.count(want)}")
            continue
        edits[p] = text.replace(
            want, pat.format(v=new.version, code=version_code(new.version)), 1
        )

    # Internal requirements must follow a MAJOR bump, or the workspace stops
    # resolving. Every manifest that declares one is scanned, not a list, so a
    # crate added later cannot be missed.
    for p in [root / "Cargo.toml", *sorted((root / "crates").glob("*/Cargo.toml"))]:
        text = edits.get(p, p.read_text(encoding=UTF8))
        text, moved = bump_internal_requirements(text, new.version)
        if moved:
            edits[p] = text
            print(f"{p.relative_to(root)}: {moved} internal requirement(s) moved to "
                  f"{new.version.split('.')[0]}.0.0")

    if unknown:
        print("REFUSING to write. These anchors were not classified:\n", file=sys.stderr)
        for u in unknown:
            print(f"  {u}", file=sys.stderr)
        print("\nA mechanical bump here would leave the new version beside the OLD "
              "release's description, which is the defect this script exists to "
              "prevent. Handle them explicitly, then re-run.", file=sys.stderr)
        return 1

    problems = []
    for p, text in edits.items():
        rel = p.relative_to(root)
        # The doubled-bold-marker bug, which reached two separate release cuts:
        # `**Current release: ` + `**v2.4.5 ...` yields `**Current release: **v`.
        #
        # Detected against the ACTUAL markers rather than by pattern. A general
        # `\*\*...:\s*\*\*v\d` regex flags ordinary prose -- `**the v2.1.x
        # accuracy line**: **v2.1.0 ...` is correct markdown -- and a check that
        # cries wolf on correct text is a check that gets switched off.
        for _, marker in marker_index.get(p, []):
            if marker.endswith("v"):
                broken = marker[:-1] + "**v"
                if broken in text:
                    problems.append(f"{rel}: doubled bold marker: {broken!r}")
        # A demoted release must still be named. Only meaningful where a
        # demotion was actually expected: a PERIOD or BARE anchor has no
        # description to demote, so the old codename legitimately disappears
        # from a file that carries no release chain.
        if p.suffix == ".md" and p in demoted_files and old.codename not in text:
            problems.append(f"{rel}: {old.codename!r} vanished -- demoted releases must survive, "
                            f"not be overwritten")
    if problems:
        print("REFUSING to write:\n", file=sys.stderr)
        for pr in problems:
            print(f"  {pr}", file=sys.stderr)
        return 1

    # Computed HERE, before either exit path, because the dry run used to return
    # 0 without ever reaching this check -- so `--apply`-less validation, which
    # is how a release is rehearsed, reported success over a chain still owed a
    # summary. Raised in review on the PR that introduced the check, which is
    # the right place for it: the refusal was written for the apply path and
    # tested there, and the mode that does nothing was the mode nobody ran it in.
    owed = chains_needing_a_summary(edits, root, new)

    print("classified: " + ", ".join(f"{v} {k.lower()}" for k, v in counts.items() if v) + "\n")
    for p, text in sorted(edits.items()):
        before = p.read_text(encoding=UTF8)
        if before == text:
            continue
        rel = p.relative_to(root)
        if args.apply:
            p.write_text(text, encoding=UTF8)
            print(f"  wrote {rel}")
        else:
            d = list(difflib.unified_diff(before.split("\n"), text.split("\n"),
                                          f"a/{rel}", f"b/{rel}", lineterm="", n=0))
            print("\n".join(d[:14]))
    def report_owed() -> None:
        print("\nREFUSING to call this done -- these release-line chains are "
              "still owed a written summary:\n", file=sys.stderr)
        for o in owed:
            print(f"  {o}", file=sys.stderr)
        print("\nAppend an entry naming the release and what it did, then re-run "
              "the audits. A token swap here produces a lineage that reads "
              "correctly and is wrong, which is what this script exists to "
              "prevent.", file=sys.stderr)

    if not args.apply:
        print("\n(dry run -- pass --apply to write)")
        if owed:
            report_owed()
            return 1
        return 0

    lock_err = refresh_cosim_lock(root)
    if lock_err:
        # The anchors above are already written; a stale cosim lockfile beside
        # them is an incomplete bump, so this is a failure, not a WARNING.
        print(f"\nERROR: could not refresh crates/rustynes-cosim/Cargo.lock: {lock_err}\n"
              "Fix that and re-run `cargo metadata --manifest-path "
              "crates/rustynes-cosim/Cargo.toml --format-version 1` before committing.",
              file=sys.stderr)
        return 1
    print("  refreshed crates/rustynes-cosim/Cargo.lock")
    # A chain whose tail says "the current release" cannot be extended by a
    # token swap: the new link needs a WRITTEN SUMMARY of the release, which
    # this script does not have and must not invent. Through v2.6.14 it said
    # nothing at all about them, so the operator learned about it from a red
    # audit after committing -- twice, in consecutive releases. Saying so here,
    # and exiting non-zero, is the difference between refusing and forgetting.
    print("\nNow: add the VERSION-PLAN row, write "
          f".github/release-notes/v{new.version}.md, and run the audits.")
    if owed:
        # The writes above ALREADY HAPPENED, deliberately. A chain entry names
        # the NEW release, so it cannot be written before the bump that creates
        # it -- refusing to write until the chain is complete would make the
        # chain unwritable. The exit code is the signal; the anchors are what
        # was wanted. Review proposed moving this ahead of the writes, and that
        # is right for the dry run (fixed above) and wrong here, for that reason.
        report_owed()
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
