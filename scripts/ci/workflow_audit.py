#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 DoubleGate
# SPDX-License-Identifier: GPL-3.0-or-later
"""Rules the workflows keep, checked against the tree on every pull request.

Each rule is a defect this repository had (v3.8.3), in a place no run of the workflow
itself would show it before a release:

  * shell-expression  An expression with outside text (an input, a step's output, an
                      event field, a ref name) pasted into a `run:` script. The runner
                      substitutes it before the shell parses the line, so quoting does
                      not help. Bind it in `env:` and read a shell variable.
  * bare-tag          A checkout of a tag by its short name. A branch of that name wins.
  * download          A tool fetched without a pinned version, or without a checksum of the
                      very file. Also in .github/scripts/, and by `trunk build`, which
                      fetches two tools itself.
  * moving-action     An action taken from a branch.
  * deploy-ref        A job with an environment that a run by hand starts from any branch.
  * trigger-path      A workflow that runs for some paths only, and whose paths lack a script
                      or an action it runs: a change of that one is merged untried.
  * compiled-input    A text file that the Rust sources compile in, or that their tests
                      read, and that `ci.yml`'s `code` filter calls documentation: a
                      change of it alone skipped every Rust job.
  * gate-parity       A check that `ci.yml` runs and `run_gates.sh` does not, or runs
                      differently. `GATES_ELSEWHERE` names the ones left out, and why.

  * release-evidence  `every gate ran`, the job that Auto Release asks for, has to need every
                      other gate, or a release can be published without one of them.

  * lost-failure      A self-test whose `check` is the end of a pipe. It runs in a subshell
                      there, so the failure it notes is gone and the self-test passes.

The files are read as text, with the standard library only: a YAML parser is not on every
runner, and the shapes read here (`run:` blocks, `ref:` lines, one filter list) are held
by actionlint. A shape that is not recognised is an error, never "nothing found".

  python3 -I scripts/ci/workflow_audit.py          # check the tree, exit 1 on a finding
"""

from __future__ import annotations

import itertools
import os
import posixpath
import re
import shlex
import subprocess
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import release_run  # noqa: E402

ROOT = Path(__file__).resolve().parents[2]


# ---- reading -----------------------------------------------------------------


def run_blocks(text: str) -> list[tuple[int, str]]:
    """Every `run:` script of a workflow or action: (line number, script)."""
    lines = text.split("\n")
    blocks: list[tuple[int, str]] = []
    at = 0
    while at < len(lines):
        m = re.match(r"^(\s*)(- )?run:\s*(.*)$", lines[at])
        if not m:
            at += 1
            continue
        indent = len(m[1]) + len(m[2] or "")
        head, start = m[3], at + 1
        at += 1
        body: list[str] = []
        while at < len(lines) and (
            not lines[at].strip() or len(lines[at]) - len(lines[at].lstrip()) > indent
        ):
            body.append(lines[at])
            at += 1
        if re.match(r"^\|[+-]?\d*[+-]?\s*(#.*)?$", head):
            script = "\n".join(body)
        elif re.match(r"^>[+-]?\d*[+-]?\s*(#.*)?$", head):
            script = " ".join(line.strip() for line in body)
        else:
            script = plain_scalar(" ".join([head, *(line.strip() for line in body)]).strip())
        blocks.append((start, script))
    return blocks


def plain_scalar(text: str) -> str:
    """What YAML makes of a value on one line: without its quotes, or without its comment."""
    if text[:1] == "'" and (m := re.match(r"'((?:[^']|'')*)'", text)):
        return m[1].replace("''", "'")
    if text[:1] == '"' and (m := re.match(r'"((?:[^"\\]|\\.)*)"', text)):
        return re.sub(r'\\(["\\/])', r"\1", m[1]).replace("\\n", "\n")
    return re.sub(r"\s+#.*$", "", text)


def without_comments(script: str) -> str:
    """The script without the lines that are only a comment."""
    return "\n".join(x for x in script.split("\n") if not x.lstrip().startswith("#"))


def joined_lines(script: str) -> list[str]:
    """Logical lines: a trailing backslash continues, and comment lines go."""
    return [
        " ".join(line.split())
        for line in re.sub(r"\\\n", " ", without_comments(script)).split("\n")
        if line.strip()
    ]


# ---- shell-expression --------------------------------------------------------

# What an expression inside a script may name: values that GitHub or the workflow file
# sets, never a person. `needs.*.result` is one of four words.
SAFE_EXPRESSION = re.compile(
    r"^(needs\.[\w-]+\.result|toJSON\(needs\)|runner\.[\w-]+"
    r"|matrix\.[\w-]+( == '[^']*' && '[^']*' \|\| '[^']*')?"
    r"|github\.(run_id|run_number|sha|repository|workspace|action_path))$"
)


def shell_expressions(name: str, text: str) -> list[str]:
    found = []
    for line, script in run_blocks(text):
        # Comments too: GitHub puts the value in before the shell reads anything, and a line
        # break in it ends the comment.
        for expression in re.findall(r"\$\{\{\s*(.*?)\s*\}\}", script, re.DOTALL):
            if not SAFE_EXPRESSION.match(expression):
                found.append(
                    f"shell-expression: {name}:{line}: ${{{{ {expression} }}}} is pasted "
                    "into the script; bind it in `env:` and read the shell variable"
                )
    return found


# ---- bare-tag ----------------------------------------------------------------


def names_a_bare_tag(ref: str) -> bool:
    """Whether a tag's name is left when every qualified use of one is taken out."""
    for qualified in (
        r"refs/tags/\$\{\{[^}]*\}\}",
        r"format\('refs/tags/\{0\}', [\w.]+\)",
        r"startsWith\(([\w.]+), 'refs/tags/'\) && \1(?![\w.])",
        r"![\w.]+ && ",
        r"[\w.]+ && ",
        r"refs/tags/[\w./-]+",
    ):
        ref = re.sub(qualified, "", ref)
    return bool(re.search(r"\btag(_name)?\b|\bref_name\b", ref))


def bare_tags(name: str, text: str) -> list[str]:
    """Checkouts whose `ref:` names a tag without `refs/tags/`."""
    found = []
    lines = text.split("\n")
    for number, line in enumerate(lines, 1):
        # A value folded over several lines (`ref: >-`) is read as one.
        if head := re.match(r"^(\s*)ref:\s*[>|][+-]?\s*$", line):
            rest = itertools.takewhile(
                lambda x: not x.strip() or len(x) - len(x.lstrip()) > len(head[1]), lines[number:]
            )
            line = "ref: " + " ".join(x.strip() for x in rest)
        m = re.match(r"^\s*ref:\s*(.*)$", line)
        if m and names_a_bare_tag(m[1]):
            found.append(
                f"bare-tag: {name}:{number}: `ref: {m[1]}` takes a branch of the same "
                "name before the tag; qualify it as refs/tags/..."
            )
    return found


# ---- download ----------------------------------------------------------------


def fetched_file(line: str) -> str | None:
    """The file that a curl or wget line writes, as the line spells it."""
    m = re.search(r"(?:\s-(?:-output|[a-zA-Z]*o)|\s-O|>)\s+(\"[^\"]+\"|[^\s\"]+)", line)
    return m[1].strip('"') if m else None


def checked_file(line: str) -> str | None:
    """The file whose sum this line compares, if a wrong sum ends the step.

    That is one command, which says `SUM  NAME` itself. Behind `if`, `!` or a pipe, or before
    `||`, `&&` or `&`, the shell goes on after a wrong sum; what a file of sums holds is not
    seen here.
    """
    tool = r"(?:sha256sum|shasum -a 256) -c"
    m = re.fullmatch(rf"""(?:echo|printf) (["'])([^"']+)\1[^|;&]*\| {tool}(?: -)?""", line) or re.fullmatch(
        rf"""{tool} - <<< ?(["'])([^"']+)\1""", line
    )
    # `joined_lines` leaves one of the two spaces between the sum and the name.
    named = m and re.fullmatch(r"\S+ \*?([^\s*].*?)(?:\\n)?", m[2])
    return named[1] if named else None


MESSAGE = re.compile(r"""echo ("([^"`$\\]|\\.|\$(?!\())*"|'[^']*')( >&2)?""")


# `set +e` in any spelling: the shell goes on after a command that failed.
GOES_ON = re.compile(r"(?<![\w-])set\s+(?:[^;&|]*\s)?\+(?:[a-z]*e[a-z]*|o\s+errexit)(?!\w)")
QUOTED = r'''"(?:[^"\\]|\\.)*"|'[^']*'|\\.'''


def commands(line: str) -> list[tuple[str, str]]:
    """The commands of a line, each with what stands behind it: `&&`, `||`, `;`, `&` or nothing."""
    joint = r"&&|\|\||;|(?<![<>])&(?!>)"
    found, rest = [], line
    while rest:
        m = re.match(rf"((?:{QUOTED}|(?!{joint}).)*)({joint})?", rest, re.S)
        found.append((m[1].strip(), m[2] or ""))
        rest = rest[m.end() :].strip() if m.end() else ""
    return found


# What makes the shell go on after an error inside it, or is not read here.
NOT_JUDGED = (
    (r"(?<!<)<<(?!<)", "a here-document"),
    (r"(?<!=)\($|^\((?!.*\))", "a subshell of several lines"),
    (r"^(\}|\)|fi|done|esac)\s*[|&]", "a block whose failure is heard by what follows it"),
    (r"^(if|while|until|elif|!)(?!.*\b(then|do)\b)", "a condition of several lines"),
    (r"^(function\b|[\w-]+\s*\(\)(?!\s*\{.*\}$|\s*\{$))", "a function in another form than `name() {`"),
)


def not_judged(lines: list[str], at: int) -> str:
    """Why a wrong sum after line `at` may not end the script, or nothing. What this script
    cannot judge is a reason too: it is never taken for a check."""
    for line in lines:
        if GOES_ON.search(line):
            return "`set +e`"
        for pattern, what in NOT_JUDGED:
            if re.search(pattern, re.sub(QUOTED, "''", line)):
                return what
    inside: list[list[str]] = [[]]  # per line, the open `{` blocks, by the line that opens each
    for line in lines:
        now = inside[-1][:-1] if line.startswith("}") else inside[-1]
        inside.append([*now, line] if line.endswith("{") else now)
    for opener in inside[at]:
        name = re.match(r"([\w-]+)\s*\(\)", opener)
        if not name:
            continue
        # Behind `if`, `||` and the like a function goes on after an error inside it.
        word = re.compile(rf"(?<![\w./-]){re.escape(name[1])}(?![\w./-])")
        for n, line in enumerate(lines):
            if line == opener or not word.search(line):
                continue
            if not line.startswith(name[1]) or len(commands(line)) != 1 or "|" in line or inside[n]:
                return f"`{name[1]}` is not called on a line of its own, outside of any block"
    return ""


def unchecked(lines: list[str], at: int, which: int) -> str:
    """Why the download that is command `which` of line `at` is not surely checked, or nothing.

    One form counts: the download is a plain command, and the next one is the check of its file,
    at the end of a line (only other downloads and their checks may stand between). Then it
    always runs, and a wrong sum ends the step. `a && check` is no such form: `-e` does not hear
    a command in front of `&&`, so a download that breaks off leaves its part behind, unchecked.
    """
    script = [(command, joint or "\n") for line in lines[at:] for command, joint in commands(line)]
    file = None
    for n, (command, joint) in enumerate(script[which:]):
        bare = re.sub(QUOTED, "''", command)
        if re.match(r"(curl|wget)\s", command):
            if re.search(r"[(){}|`]", bare) or re.search(r"\$\(|`", command) or re.search(r"[\"']", bare.replace("''", "")):
                return "the download is more than one plain command"
            if len(re.findall(r"\s(?:--output|-[a-zA-Z]*[oO])\b|(?<![0-9])>\s", bare)) != 1:
                return "it does not write one file by name"
            file = file if n else fetched_file(command)
            if not file:
                return "it does not write one file by name"
        elif not n:
            return "the download is more than one plain command"
        elif not (checked := checked_file(command)):
            return f"the next command is not the check of {file}"
        elif checked == file:
            return "" if joint == "\n" else "the check does not end its line"
        if joint not in ("\n", ";"):
            return f"`{joint}` stands behind a command before the check"
    return f"nothing checks {file}"


def downloads_in(blocks: list[tuple[int, str]], ends: bool = True) -> list[tuple[int, str]]:
    """What the scripts of one machine fetch and do not check: (line, why). `ends`: the shell was
    started with `-e`, as a step's is; otherwise the script's first line has to say it."""
    found: list[tuple[int, str]] = []
    trunk_tools = False
    for number, script in blocks:

        def bad(why: str, line: str, at: int = number) -> None:
            found.append((at, f"{why}: `{line}`"))

        # A message may name any command.
        lines = [x for x in joined_lines(script) if not MESSAGE.fullmatch(x)]
        lines = [re.sub(r"\$\{(\w+)\}", r"$\1", x) for x in lines]
        for at, line in enumerate(lines):
            trunk_tools |= bool(re.fullmatch(r"bash \.github/scripts/install-trunk-tools\.sh", line))
            if re.search(r"\btrunk\b[^|;&]*\s(build|serve|watch)\b", line) and not trunk_tools:
                bad("trunk fetches two tools; run install-trunk-tools.sh before it, in this job", line)
            for which, (command, _) in enumerate(commands(line)):
                if not re.search(r"\b(curl|wget)\b", command):
                    continue
                if re.search(r"\|\s*(sudo\s+)?(tar|bash|zsh|sh|python3?|perl|ruby|node|gunzip|unzip|xz)\b", command):
                    bad("unpacked or run as it arrives, unchecked", line)
                elif not (ends or re.match(r"set (-[a-z]*e[a-z]*( |$)|-o errexit)", lines[0])):
                    bad("a wrong sum does not end this script; begin it with `set -euo pipefail`", line)
                elif why := not_judged(lines, at) or unchecked(lines, at, which):
                    bad(f"no checksum that is sure to stop a wrong file ({why}); give the download a line, and "
                        'the next one to `echo "SUM  FILE" | sha256sum -c -`', line)  # fmt: skip
            for pattern, why in FETCHERS:
                if re.search(pattern, line):
                    bad(why, line)
            if re.search(r"\bpip3? install\b", line) and "--require-hashes" not in line:
                bad("pip without --require-hashes", line)
            if re.search(r"\bcargo (\+\S+ )?install\b", line) and not (
                "--locked" in line and re.search(r"(--version[ =]|@)=?\d", line)
            ):
                bad("cargo install without a version and --locked", line)
    return found


# Other ways to bring a program in that say nowhere what it has to be.
FETCHERS = (
    (r"\bgem install\b", "gem resolves the dependencies anew each time"),
    (r"\bbrew install\b", "brew installs whatever is newest"),
    (r"\bgh release download\b", "a release's file without a checksum"),
    (r"\bgit clone\b", "a clone of whatever is newest; fetch a commit"),
    (r"\bnpm (i|install|add)\b", "npm resolves anew; `npm ci` takes the lock"),
    (r"\bnpx (?!(--?\S+ )*[\"']?@?[\w./-]+@(\d|\$))", "npx takes the newest; name a version"),
    (r"\b(cargo binstall|go install)\b", "a program without a checksum"),
    (r"\bdocker pull (?!.*@sha256:|.*\"\$image\")", "an image by its tag; name its digest"),
    (r"\burllib\.request\b", "a download that no checksum follows"),
)


def units(text: str) -> list[tuple[str, list[tuple[int, str]]]]:
    """The jobs of a workflow, each as its text and its scripts, because each has a machine of
    its own; an action is one unit."""
    heads = [n for n, line in enumerate(text.split("\n"), 1) if re.match(r"^  [\w-]+:\s*(#.*)?$", line)]
    if "\njobs:" not in f"\n{text}":
        heads = []
    jobs: dict[int, list[tuple[int, str]]] = {}
    for number, script in run_blocks(text):
        jobs.setdefault(max((h for h in heads if h < number), default=0), []).append((number, script))
    lines = text.split("\n")
    ends = {h: min((x for x in heads if x > h), default=len(lines) + 1) for h in jobs}
    return [("\n".join(lines[max(h - 1, 0) : ends[h] - 1]), scripts) for h, scripts in jobs.items()]


def downloads(name: str, text: str) -> list[str]:
    found = []
    for around, scripts in units(text):
        found += [f"download: {name}:{line}: {why}" for line, why in downloads_in(scripts)]
        # What decides whether a failed check ends the job, and is not in the script.
        setting = re.search(r"(?m)^[^#\n]*(continue-on-error:|shell: (?!bash\s*(#.*)?$).*|\bwindows-)", around)
        if setting and any(re.search(r"(?m)^\s*(curl|wget)\s", without_comments(script)) for _, script in scripts):
            found.append(f"download: {name}: with `{setting[0].strip()}` in the job, a wrong sum may not end it")
    return found


# ---- deploy-ref --------------------------------------------------------------


def deploy_refs(name: str, text: str) -> list[str]:
    """Jobs with an `environment:` in a workflow that can be started on any branch by hand.
    The environment may refuse the branch, and then the run is red for no fault of the code."""
    if not re.search(r"^  workflow_dispatch:", text, re.M):
        return []
    return [
        f"deploy-ref: {name}: `{where}` deploys from whatever branch it is started on; say "
        "github.ref == 'refs/heads/main' in its `if:`"
        for where in sorted(job_names(text))
        if re.search(r"^    environment:", job(text, where), re.M)
        and not re.search(
            r"^    if: (>-\s+)?.*github\.ref == ('refs/heads/main'"
            r"|format\('refs/heads/\{0\}', github\.event\.repository\.default_branch\))",
            job(text, where), re.M,
        )  # fmt: skip
    ]


# ---- moving-action -----------------------------------------------------------


def moving_actions(name: str, text: str) -> list[str]:
    """Actions taken from a branch. A version's tag is this repository's choice for the rest."""
    return [
        f"moving-action: {name}: `{m[1]}` follows a branch; name a version or a commit"
        for m in re.finditer(r"^\s*(?:- )?uses:\s*[\"']?([\w./-]+@([\w./-]+))", text, re.M)
        if not re.fullmatch(r"v\d+(\.\d+)*|[0-9a-f]{40}", m[2])
    ]


# ---- compiled-input ----------------------------------------------------------


def glob_regex(pattern: str) -> re.Pattern[str]:
    """A pattern as dorny/paths-filter reads it, for the forms used here."""
    out, at = "", 0
    while at < len(pattern):
        if pattern.startswith("**/", at):
            out, at = out + r"(?:.*/)?", at + 3
        elif pattern.startswith("**", at):
            out, at = out + ".*", at + 2
        elif pattern[at] == "*":
            out, at = out + "[^/]*", at + 1
        elif pattern[at] in "?[]{}()!+@":
            raise ValueError(f"glob form not modelled here: {pattern}")
        else:
            out, at = out + re.escape(pattern[at]), at + 1
    return re.compile(f"^{out}$")


def filter_list(text: str, key: str) -> list[str]:
    """The patterns under `key:` in one of ci.yml's paths-filter lists, `*shared`'s with them."""
    return patterns_at(text, rf"{re.escape(key)}:[ ]*(?:&[\w-]+)?", key)


def patterns_at(text: str, head: str, key: str, seen: tuple[str, ...] = ()) -> list[str]:
    """The patterns under the line `head`, and under the anchors that they name."""
    if key in seen:
        raise ValueError(f"filter list `{key}` names itself")
    m = re.search(rf"^( +){head}[ ]*\n((?:\1 +[^\n]*\n)+)", text, re.M)
    if not m:
        raise ValueError(f"no filter list `{key}`")
    patterns = re.findall(r"^\s*- '([^']+)'\s*$", m[2], re.M)
    for alias in re.findall(r"^\s*- \*([\w-]+)\s*$", m[2], re.M):
        patterns += patterns_at(text, rf"[\w-]+:[ ]*&{re.escape(alias)}", f"&{alias}", (*seen, key))
    if not patterns:
        raise ValueError(f"filter list `{key}` is empty")
    return patterns


def is_code(ci: str, path: str) -> bool:
    """Whether a change of `path` alone turns `ci.yml`'s `code` output on."""
    if any(glob_regex(p).match(path) for p in filter_list(ci, "compiled")):
        return True
    # Quantifier `every`: the path has to satisfy all of them.
    for pattern in filter_list(ci, "code"):
        wanted = not pattern.startswith("!")
        if bool(glob_regex(pattern.lstrip("!")).match(path)) != wanted:
            return False
    return True


# Read by a test of a crate at run time, not compiled in.
READ_BY_TESTS = (
    "crates/rustynes-cheevos/vendor/PATCHES.md",
    "docs/user-guide/configuration.md",
    "docs/user-guide/save-states-and-rewind.md",
)
# Compiled in, and still left to the `prose` job.
LEFT_TO_PROSE = {
    # The in-app viewer embeds it. Nearly every change edits it, so a documentation change
    # would run the whole matrix; `prose` runs the audits that read its form.
    "CHANGELOG.md",
}


# What decides where Rust text is code: comments, strings of every kind, character literals.
RUST_TOKEN = re.compile(
    r"""//[^\n]*|(?P<block>/\*)"""
    r"""|\b(?:b|c)?r(?P<hashes>\#*)"(?P<raw>.*?)"(?P=hashes)"""
    r"""|"(?P<string>(?:[^"\\]|\\.)*)\""""
    r"""|'(?:[^'\\\n]|\\[^\n][^'\n]*)'"""
    r"""|(?P<call>\binclude(?:_str|_bytes)?!\s*\()|[()]""",
    re.DOTALL,
)


def after_token(text: str, token: re.Match[str]) -> int:
    """Where the text goes on behind a token; Rust's block comments nest."""
    if not token["block"]:
        return token.end()
    depth, at = 1, token.end()
    while depth and (m := re.compile(r"/\*|\*/").search(text, at)):
        depth += 1 if m[0] == "/*" else -1
        at = m.end()
    return len(text) if depth else at


def include_calls(text: str) -> list[tuple[str, int]]:
    """Each include*!( of the code, not of a comment or a string, and where its argument begins."""
    calls, at = [], 0
    while token := RUST_TOKEN.search(text, at):
        at = after_token(text, token)
        if token["call"]:
            calls.append((token["call"], at))
    return calls


def included_files(root: Path) -> set[str]:
    """Every tracked file that a Rust source compiles in with include*!()."""
    listed = subprocess.run(
        ["git", "-C", str(root), "ls-files", "-z"], check=True, capture_output=True
    ).stdout.decode()
    tracked = set(listed.split("\0")) - {""}
    found = {p for p in tracked if re.search(r"(^|/)proptest-regressions/.*\.txt$", p)}
    for source in sorted(p for p in tracked if p.endswith(".rs")):
        text = (root / source).read_text(encoding="utf-8", errors="replace")
        for call, end in include_calls(text):
            if re.match(r'\s*concat!\(\s*env!\(\s*(?:r#*)?"OUT_DIR"', text[end:]):
                continue  # written by a build script
            # The strings up to the parenthesis that closes the macro.
            parts, depth, at = [], 1, end
            while depth and (token := RUST_TOKEN.search(text, at)):
                at = after_token(text, token)
                depth += {"(": 1, ")": -1}.get(token[0], 0)
                for kind in ("string", "raw"):
                    if token[kind] is not None:
                        parts.append(token[kind])
            if any("$" in p for p in parts) or not parts:
                continue  # inside a macro of ours, whose caller gives the name
            base = os.path.dirname(source)
            if "CARGO_MANIFEST_DIR" in parts:
                parts.remove("CARGO_MANIFEST_DIR")
                while base and f"{base}/Cargo.toml" not in tracked:
                    base = os.path.dirname(base)
            path = posixpath.normpath(posixpath.join(base, "".join(parts).lstrip("/")))
            if path not in tracked:
                # Read wrongly, it would be missed without a word.
                raise ValueError(f"{source}: cannot tell which file {call}{parts} takes in")
            found.add(path)
    return found


def compiled_inputs(root: Path, ci: str) -> list[str]:
    inputs = included_files(root)
    if len(inputs) < 10:
        return [f"compiled-input: only {len(inputs)} include files found; the scan is broken"]
    return [
        f"compiled-input: a change of {path} alone runs no Rust job; add it to the "
        "`compiled` filter in ci.yml"
        for path in sorted(inputs | set(READ_BY_TESTS))
        if path not in LEFT_TO_PROSE and not is_code(ci, path)
    ]


def prose_tests(root: Path, ci: str) -> list[str]:
    """Tests of the harness that read a Markdown file and that `prose` does not run."""
    listed = set(re.findall(r"--test (\w+)", job(ci, "prose")))
    found = []
    for path in sorted((root / "crates/rustynes-test-harness/tests").glob("*.rs")):
        text = re.sub(r"(?m)^\s*//.*$", "", path.read_text(encoding="utf-8"))
        if re.search(r'\.md"', text) and path.stem not in listed:
            found.append(
                f"compiled-input: {path.name} reads a document; ci.yml's `prose` job does "
                "not run it, so a change of documents alone does not meet it"
            )
    return found


# ---- gate-parity -------------------------------------------------------------

# Jobs of ci.yml that check the code, and so belong in the local run as well. `prose` is not
# one of them: `cargo test --workspace` runs its tests too.
GATE_JOBS = ("lint", "test", "test-roms", "no_std", "wasm", "api-compat", "reuse")
# A command of those jobs that `run_gates.sh` leaves out, as a regex, and why.
GATES_ELSEWHERE = {
    r"--no-run\b": "the build half of a step whose run half is compared",
}

CHECK = re.compile(
    r"^(bash scripts/ci/isolated-home\.sh |bash |env )*"
    r"(cargo (fmt|clippy|test|doc|build|check|deny) |python3 -\w+ \S+\.py\b"
    r"|(\./)?\.github/scripts/\S+\.sh|(\./)?scripts/\S+\.(sh|py)|node \S)"
)


# One in a form that CHECK does not read. It equals no gate, and so is reported.
CHECK_SOMEWHERE = re.compile(r"\bcargo (\+\S+ )?(fmt|clippy|test|doc|build|check|deny|hack)\b")


def job(text: str, name: str) -> str:
    m = re.search(rf"^  {re.escape(name)}:\n(.*?)(?=^  [\w-]+:\n|\Z)", text, re.M | re.S)
    if not m:
        raise ValueError(f"ci.yml has no job `{name}`")
    return m[1]


# Settings that decide what a check finds, by the commands they matter to.
STRICTNESS = {"RUSTDOCFLAGS": "cargo doc", "RUSTYNES_REQUIRE_GPU": "frame_colours"}


def env_of(lines: list[str], indent: int) -> dict[str, str]:
    """The strict settings under each `env:` at this indentation; no line of a script is one."""
    found, inside = {}, False
    for text in lines:
        own = len(text) - len(text.lstrip())
        if not text.strip() or text.lstrip().startswith("#"):
            continue
        if own <= indent:
            inside = bool(re.match(rf"^ {{{indent}}}env:\s*$", text.replace("- env:", "  env:", 1)))
        elif inside and (m := re.match(rf"^ {{{indent + 2}}}({'|'.join(STRICTNESS)}):\s*(.+)$", text)):
            found[m[1]] = plain_scalar(m[2])
    return found


def strictness(ci: str, name: str, line: int) -> str:
    """The settings that the workflow, the job and its step at this line give a command."""
    lines = job(ci, name).split("\n")
    steps = [n for n, text in enumerate(lines) if re.match(r"^      - ", text)] + [len(lines)]
    first = max((n for n in steps if n < line), default=0)
    step = lines[first : min(n for n in steps if n > first)]
    found = env_of(ci.partition("\njobs:")[0].split("\n"), 0) | env_of(lines, 4) | env_of(step, 8)
    return "".join(f"{name}={shlex.quote(value)} " for name, value in found.items())


def canonical(command: str) -> str:
    """One spelling for one check: wrappers and the order of arguments do not count, nor does the
    environment, but for what STRICTNESS names."""
    words = shlex.split(command)
    strict = []
    while words and (words[0] == "env" or re.match(r"^[A-Z_]+=", words[0])):
        if STRICTNESS.get(words[0].partition("=")[0], "\0") in command:
            strict.append(words[0])
        words = words[1:]
    return " ".join([*sorted(strict), canonical_words(words)])


def canonical_words(words: list[str]) -> str:
    if words[:2] == ["bash", "scripts/ci/isolated-home.sh"]:
        words = words[2:]
    if words[:1] == ["bash"]:
        words = words[1:]
    if words and words[0].startswith("./"):
        words[0] = words[0][2:]
    if words[:1] != ["cargo"]:
        return " ".join(words)
    head, _, tail = " ".join(words).partition(" -- ")
    if words[:2] == ["cargo", "fmt"]:
        head, tail = head.replace(" --check", ""), "--check"
    pieces = re.sub(r" (-p|--features|--manifest-path|--target|--test) ", r" \1=", head).split()
    for at, piece in enumerate(pieces):
        if piece.startswith("--features="):
            pieces[at] = "--features=" + ",".join(sorted(piece[11:].split(",")))
    return " ".join([*pieces[:2], *sorted(pieces[2:])]) + (f" -- {tail}" if tail else "")


def ci_checks(ci: str) -> dict[str, str]:
    """Canonical command -> the job that runs it."""
    checks: dict[str, str] = {}
    for name in GATE_JOBS:
        for number, script in run_blocks(job(ci, name)):
            for line in joined_lines(script):
                known = CHECK.match(line) or CHECK_SOMEWHERE.search(line)
                if known and not any(re.search(p, line) for p in GATES_ELSEWHERE):
                    checks.setdefault(canonical(strictness(ci, name, number) + line), name)
    return checks


def local_checks(gates: str) -> dict[str, str]:
    """Canonical command -> gate name, from `run_gates.sh`'s `gate NAME COMMAND` lines."""
    cosim = re.search(r"^cosim=(\S+)$", gates, re.M)
    checks: dict[str, str] = {}
    variable, values = "", [""]
    for line in joined_lines(gates):
        m = re.match(r"^for (\w+) in (.*); do$", line)
        if m:
            variable, values = f"${m[1]}", m[2].split()
        elif line == "done":
            variable, values = "", [""]
        if not line.startswith("gate "):
            continue
        for value in values:
            text = line.replace(variable, value) if variable else line
            if cosim:
                text = text.replace('"$cosim"', cosim[1])
            name, _, command = text[5:].partition(" ")
            checks[canonical(command)] = name.strip('"')
    return checks


def gate_parity(ci: str, gates: str) -> list[str]:
    wanted, have = ci_checks(ci), local_checks(gates)
    if len(wanted) < 40:
        return [f"gate-parity: only {len(wanted)} checks read from ci.yml; the reader is broken"]
    return [
        f"gate-parity: ci.yml's `{where}` runs `{command}`, and run_gates.sh does not"
        for command, where in wanted.items()
        if command not in have
    ]


# ---- trigger-path ------------------------------------------------------------


def path_lists(text: str) -> list[list[str]]:
    """The `paths:` lists of a workflow's events (one that is an alias is the other's)."""
    events = text.partition("\njobs:")[0]
    if re.search(r"^ +paths-ignore:", events, re.M):
        raise ValueError("`paths-ignore:` is not read here; name the paths")
    lists = []
    for m in re.finditer(r"^( +)paths:[ ]*(&\S+)?[ ]*\n((?:\1 +[^\n]*\n|[ ]*#[^\n]*\n|\n)+)", events, re.M):
        lists.append(re.findall(r"""^\s*- ["']([^"']+)["']\s*$""", m[3], re.M))
    if len(lists) + len(re.findall(r"^ +paths: \*\S+$", events, re.M)) != len(
        re.findall(r"^ +paths:", events, re.M)
    ) or not all(lists):
        raise ValueError("a `paths:` list in a form not read here")
    return lists


def used_files(text: str, root: Path = ROOT) -> set[str]:
    """The actions and scripts of this repository that a workflow's jobs run."""
    actions = re.findall(r"^\s*(?:- )?uses: \./(\.github/actions/[\w-]+)\s*$", text, re.M)
    scripts = (
        path
        for _, script in run_blocks(text)
        for path in re.findall(r"(?<![\w./-])(?:\.\.?/)*([\w.-]+/[\w./-]+\.(?:sh|py|mjs|cjs|js|txt))\b", without_comments(script))
        if (root / path).is_file()
    )
    return {f"{a}/action.yml" for a in actions} | set(scripts)


def trigger_paths(name: str, text: str, root: Path = ROOT) -> list[str]:
    return [
        f"trigger-path: {name} runs {path}, and a change of it alone does not start {name}"
        for patterns in path_lists(text)
        for path in sorted(used_files(text, root))
        if not any(glob_regex(p).match(path) for p in patterns)
    ]


# What the jobs of ci.yml are made of.
PLUMBING = (".github/workflows/ci.yml", ".github/actions/rust-setup/action.yml", ".github/scripts/x.sh")


def filtered_jobs(ci: str) -> list[str]:
    """Each list by which ci.yml leaves a job out has to hold ci.yml itself. `code` and
    `compiled` are not such lists: they say what is no document."""
    outputs = re.findall(r"^      \w+: \$\{\{ steps\.[\w-]+\.outputs\.(\w+) \}\}$", job(ci, "changes"), re.M)
    if len(outputs) < 4:
        raise ValueError(f"only {outputs} read from the outputs of `changes`")
    return [
        f"trigger-path: ci.yml's `{output}` filter lacks {path}"
        for output in outputs
        for path in PLUMBING
        if not any(glob_regex(p).match(path) for p in filter_list(ci, output))
    ]


# ---- release-evidence --------------------------------------------------------

EVIDENCE_JOB = "every-gate"
# Runs for a change of documents alone, when nothing else does; `test` runs its audits.
NOT_IN_A_FULL_RUN = {"prose"}


def job_names(text: str) -> set[str]:
    return set(re.findall(r"^  ([\w-]+):[ ]*$", text[text.index("\njobs:") :], re.M))


def needs(ci: str, name: str) -> set[str]:
    m = re.search(r"^    needs: \[([^\]]*)\]$", job(ci, name), re.M)
    if not m:
        raise ValueError(f"ci.yml's `{name}` has no one-line list of needs")
    return {x.strip() for x in m[1].split(",")}


# What a push to main says of a version without a tag, when it changes documents only.
CANDIDATE = {"changes": {"code": "true"}, "setup": {"full": "true", "heavy": "true"}}


def answer(expression: str, values: dict[str, str]) -> bool | str:
    """The value of a workflow's expression made of names, texts, comparisons, `&&` and `||`,
    which give one of their two sides in Python as they do there."""
    words = re.findall(r"'[^']*'|[\w.-]+|&&|\|\||[!=]=|[()]|\S", re.sub(r"^\$\{\{|\}\}$", "", expression.strip()))
    python = []
    for word in words:
        if word in ("&&", "||", "true", "false"):
            word = {"&&": "and", "||": "or"}.get(word, word.title())
        elif word not in ("(", ")", "==", "!=") and not word.startswith("'"):
            if word not in values:
                raise ValueError(f"`{word}` in a condition is not read here")
            word = repr(values[word])
        python.append(word)
    return eval(" ".join(python), {"__builtins__": {}})  # noqa: S307 (texts and operators only)


def skipped_on_a_candidate(ci: str) -> dict[str, str]:
    """The gates that such a push leaves out, with the reason. One is enough: `every-gate` is
    skipped with it, and the release waits for a run that never comes."""
    changes = job(ci, "changes")
    values = {f"needs.changes.outputs.{x}": "false" for x in re.findall(r"^      (\w+): \$\{\{", changes, re.M)}
    values |= {f"needs.{where}.outputs.{x}": v for where, said in CANDIDATE.items() for x, v in said.items()}
    gates, found = needs(ci, EVIDENCE_JOB), {}
    code = re.search(r"^      code: (.*)$", changes, re.M)
    steps = {x: "false" for x in re.findall(r"steps\.[\w-]+\.outputs\.\w+", changes)}
    steps |= {"steps.candidate.outputs.full": "true", "github.event_name": "push"}
    if not code or answer(code[1], steps) != "true":
        found["changes"] = "`code` is not true"
    for gate in sorted(gates):
        text = job(ci, gate)
        condition = re.search(r"^    if:((?:.*)(?:\n      .*)*)", text, re.M)
        if condition and not answer(re.sub(r"^\s*>-", "", condition[1]), values):
            found[gate] = " ".join(condition[1].split())
        first = re.search(r"^    needs: \[?([^\]\n]*)", text, re.M)
        if first and (other := {x.strip() for x in first[1].split(",")} - gates):
            found[gate] = f"it waits for {', '.join(sorted(other))}"
    return found


def release_evidence(ci: str, auto: str, name: str) -> list[str]:
    """`name` is what release_run.py looks for among the names of the run's jobs."""
    found = []
    gates = job_names(ci) - {"ci-success", EVIDENCE_JOB}
    for where, wanted in (("ci-success", gates), (EVIDENCE_JOB, gates - NOT_IN_A_FULL_RUN)):
        if wrong := needs(ci, where) ^ wanted:
            found.append(f"`{where}` needs every gate; to add or take out: {', '.join(sorted(wrong))}")
    evidence = job(ci, EVIDENCE_JOB)
    if re.search(r"^    (if|continue-on-error):", evidence, re.M):
        found.append(f"`{EVIDENCE_JOB}` has a condition of its own, so a skipped gate no longer skips it")
    if not re.search(rf"^    name: {re.escape(name)}$", evidence, re.M):
        found.append(f"`{EVIDENCE_JOB}` is not named `{name}`, which release_run.py looks for")
    for gate in sorted(gates):
        if re.search(r"^ +(- )?continue-on-error:", job(ci, gate), re.M):
            found.append(f"`{gate}` may fail and still count (continue-on-error)")
    for gate, why in skipped_on_a_candidate(ci).items():
        found.append(f"`{gate}` is left out when documents alone are pushed for a version without a tag: {why}")
    # The step's own line, its condition, and nothing behind it that hears the answer.
    steps = re.split(r"(?m)^      - ", re.sub(r"(?m)^\s*#.*\n", "", job(auto, "prepare")))
    ask = 'python3 -B scripts/ci/release_run.py evidence "$jobs" --sha "$CI_SHA"'
    asked = [n for n, s in enumerate(steps) if re.search(rf"(?m)^ +{re.escape(ask)}$", s)]
    made = [n for n, s in enumerate(steps) if "gh release create " in s]
    condition = [re.findall(r"(?m)^        (?:if|continue-on-error): .*$", steps[n]) for n in asked[:1] + made]
    if not (asked and made and asked[0] < min(made)) or any(c != condition[0] for c in condition) or len(condition[0]) != 1:
        found.append("release-auto.yml creates a release without asking for the evidence first")
    return [f"release-evidence: {line}" for line in found]


# ---- main --------------------------------------------------------------------


def lost_failures(name: str, text: str) -> list[str]:
    """`... | check NAME` in a self-test that counts its failures in a variable, or `expect`."""
    counting = re.findall(r"(?m)^ *(check|expect)\(\)", text)
    if not counting:
        return []
    return [
        f"lost-failure: {name}: `{line.strip()[:60]}` counts in a subshell; give it its "
        "input with `< <(...)`"
        for line in joined_lines(text)
        # One `|`, or `|&`. What follows `||` runs in the same shell.
        if re.search(rf"(?<!\|)\|&?\s*({'|'.join(counting)})\s", line)
    ]


def script_downloads(root: Path, run: set[str]) -> list[str]:
    """What the shell scripts fetch: those of .github, an action's helpers with them, and
    those that a workflow or an action runs, one level deep."""
    own = (root / ".github").glob
    found = []
    for path in sorted({*own("scripts/**/*.sh"), *own("actions/**/*.sh"), *(root / f for f in run if f.endswith(".sh"))}):
        script, name = path.read_text(encoding="utf-8"), str(path.relative_to(root))
        found += [f"download: {name}: {why}" for _, why in downloads_in([(1, script)], ends=False)]
    return found


def audit(root: Path) -> list[str]:
    found: list[str] = []
    workflows = sorted((root / ".github").glob("workflows/*.yml"))
    actions = sorted((root / ".github").glob("actions/*/action.yml"))
    if not workflows:
        return ["no workflow found"]
    for path in [*workflows, *actions]:
        text, name = path.read_text(encoding="utf-8"), str(path.relative_to(root))
        found += shell_expressions(name, text) + bare_tags(name, text)
        found += downloads(name, text) + moving_actions(name, text)
        if path in workflows:
            found += trigger_paths(name, text, root) + deploy_refs(name, text)
    run = set().union(*(used_files(p.read_text(encoding="utf-8"), root) for p in [*workflows, *actions]))
    found += script_downloads(root, run)
    for path in sorted([*root.glob("scripts/**/*selftest*.sh"), *root.glob(".github/**/*selftest*.sh")]):
        found += lost_failures(str(path.relative_to(root)), path.read_text(encoding="utf-8"))
    ci = (root / ".github/workflows/ci.yml").read_text(encoding="utf-8")
    gates = (root / "scripts/release-automation/run_gates.sh").read_text(encoding="utf-8")
    auto = (root / ".github/workflows/release-auto.yml").read_text(encoding="utf-8")
    found += release_evidence(ci, auto, release_run.EVIDENCE)
    found += filtered_jobs(ci)
    return found + compiled_inputs(root, ci) + prose_tests(root, ci) + gate_parity(ci, gates)


def main() -> int:
    found = audit(ROOT)
    for line in found:
        print(line)
    print(f"workflow_audit: {len(found)} findings")
    return 1 if found else 0


if __name__ == "__main__":
    sys.exit(main())
