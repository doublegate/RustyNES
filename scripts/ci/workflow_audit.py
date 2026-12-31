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
        m = re.match(r"^\s*ref:\s*(.*\btag\b.*)$", line)
        if m and "refs/tags/" not in m[1]:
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


def downloads(name: str, blocks: list[tuple[int, str]]) -> list[str]:
    found = []

    def bad(line: int, why: str) -> None:
        found.append(f"download: {name}:{line}: {why}")

    whole = "\n".join(line for _, script in blocks for line in joined_lines(script))
    for number, script in blocks:
        lines = joined_lines(script)
        for at, line in enumerate(lines):
            if re.match(r"trunk build\b", line):
                tools = whole.partition(line)[0]
                if ".github/scripts/install-trunk-tools.sh" not in tools:
                    bad(number, "`trunk build` without install-trunk-tools.sh before it")
            if re.search(r"\b(curl|wget)\b", line):
                file = fetched_file(line)
                # The check names the file, and comes behind the download.
                checks = [x for x in lines[at + 1 :] if re.search(r"\b(sha256sum|shasum -a 256) -c\b", x)]
                if re.search(r"\|\s*(sudo\s+)?(tar|bash|zsh|sh|python3?|perl|ruby|node|gunzip|unzip|xz)\b", line):
                    bad(number, f"unpacked or run as it arrives, unchecked: `{line}`")
                elif not file or not any(file in x for x in checks):
                    bad(number, f"no checksum of the file it writes: `{line}`")
            if re.search(r"\bpip3? install\b", line) and "--require-hashes" not in line:
                bad(number, f"pip without --require-hashes: `{line}`")
            if re.search(r"\bgem install\b", line):
                bad(number, f"gem resolves the dependencies anew each time: `{line}`")
            if re.search(r"\bcargo (\+\S+ )?install\b", line) and not (
                "--locked" in line and re.search(r"(--version[ =]|@)=?\d", line)
            ):
                bad(number, f"cargo install without a version and --locked: `{line}`")
            if re.search(r"\bbrew install\b", line):
                bad(number, f"brew installs whatever is newest: `{line}`")
    return found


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
    m = re.search(rf"^( +){re.escape(key)}:[ ]*(?:&\w+)?\n((?:\1 +[^\n]*\n)+)", text, re.M)
    if not m:
        raise ValueError(f"no filter list `{key}:`")
    patterns = re.findall(r"^\s*- '([^']+)'\s*$", m[2], re.M)
    for alias in re.findall(r"^\s*- \*(\w+)\s*$", m[2], re.M):
        patterns += filter_list(text, alias)
    if not patterns:
        raise ValueError(f"filter list `{key}:` is empty")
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
        if text.strip() and own <= indent:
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
                if CHECK.match(line) and not any(re.search(p, line) for p in GATES_ELSEWHERE):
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
    lists = []
    for m in re.finditer(r"^( +)paths:[ ]*(&\S+)?[ ]*\n((?:\1 +[^\n]*\n|[ ]*#[^\n]*\n|\n)+)", events, re.M):
        lists.append(re.findall(r"""^\s*- ["']([^"']+)["']\s*$""", m[3], re.M))
    if len(lists) + len(re.findall(r"^ +paths: \*\S+$", events, re.M)) != len(
        re.findall(r"^ +paths:", events, re.M)
    ) or not all(lists):
        raise ValueError("a `paths:` list in a form not read here")
    return lists


def used_files(text: str) -> set[str]:
    """The actions and scripts of this repository that a workflow's jobs run."""
    actions = re.findall(r"^\s*(?:- )?uses: \./(\.github/actions/[\w-]+)\s*$", text, re.M)
    scripts = (
        path
        for _, script in run_blocks(text)
        for path in re.findall(r"(?<![\w./-])(?:\./)?((?:\.github/)?scripts/[\w./-]+\.(?:sh|py|txt))\b", without_comments(script))
    )
    return {f"{a}/action.yml" for a in actions} | set(scripts)


def trigger_paths(name: str, text: str) -> list[str]:
    return [
        f"trigger-path: {name} runs {path}, and a change of it alone does not start {name}"
        for patterns in path_lists(text)
        for path in sorted(used_files(text))
        if not any(glob_regex(p).match(path) for p in patterns)
    ]


# What the jobs of ci.yml are made of.
PLUMBING = (".github/workflows/ci.yml", ".github/actions/rust-setup/action.yml", ".github/scripts/x.sh")


def filtered_jobs(ci: str) -> list[str]:
    """Each list by which ci.yml leaves a job out has to hold ci.yml itself."""
    return [
        f"trigger-path: ci.yml's `{output}` filter lacks {path}"
        for output in ("accuracy", "libretro", "nostd", "platform")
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
    asked = auto.find("scripts/ci/release_run.py evidence ")
    if not 0 <= asked < auto.find("gh release create "):
        found.append("release-auto.yml creates a release without asking for the evidence first")
    return [f"release-evidence: {line}" for line in found]


# ---- main --------------------------------------------------------------------


def lost_failures(name: str, text: str) -> list[str]:
    """`... | check NAME` in a self-test that counts its failures in a variable."""
    if not re.search(r"(?m)^ *check\(\)", text):
        return []
    return [
        f"lost-failure: {name}: `{line.strip()[:60]}` runs `check` in a subshell; give it its "
        "input with `< <(...)`"
        for line in joined_lines(text)
        # One `|`, or `|&`. What follows `||` runs in the same shell.
        if re.search(r"(?<!\|)\|&?\s*check\s", line)
    ]


def audit(root: Path) -> list[str]:
    found: list[str] = []
    workflows = sorted((root / ".github").glob("workflows/*.yml"))
    actions = sorted((root / ".github").glob("actions/*/action.yml"))
    if not workflows:
        return ["no workflow found"]
    for path in [*workflows, *actions]:
        text, name = path.read_text(encoding="utf-8"), str(path.relative_to(root))
        found += shell_expressions(name, text) + bare_tags(name, text)
        found += downloads(name, run_blocks(text))
        if path in workflows:
            found += trigger_paths(name, text)
    for path in sorted((root / ".github").glob("scripts/*.sh")):
        script = path.read_text(encoding="utf-8")
        found += downloads(str(path.relative_to(root)), [(1, script)])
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
