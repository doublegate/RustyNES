#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 DoubleGate
# SPDX-License-Identifier: GPL-3.0-or-later
"""Tests for workflow_audit.py: each rule finds the defect it was written for, in the
form it had here, and the fixed form passes. No network, no build."""

from __future__ import annotations

import os
import re
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import workflow_audit as audit  # noqa: E402

CI = (audit.ROOT / ".github/workflows/ci.yml").read_text(encoding="utf-8")
GATES = (audit.ROOT / "scripts/release-automation/run_gates.sh").read_text(encoding="utf-8")


def step(script: str) -> str:
    lines = "".join(f"          {line}\n" for line in script.split("\n"))
    return f"jobs:\n  a:\n    steps:\n      - name: x\n        run: |\n{lines}      - uses: y\n"


class Reading(unittest.TestCase):
    def test_every_form_of_a_script(self) -> None:
        text = (
            "      - run: one\n      - name: b\n        run: |\n          two\n\n          three\n"
            "      - run: >-\n          four\n          five\n        env:\n          A: b\n"
            "      - run: |2-\n          six\n"
        )
        self.assertEqual(
            [s.split() for _, s in audit.run_blocks(text)],
            [["one"], ["two", "three"], ["four", "five"], ["six"]],
        )


class ShellExpressions(unittest.TestCase):
    def found(self, script: str) -> int:
        return len(audit.shell_expressions("w", step(script)))

    def test_outside_text_is_refused(self) -> None:
        for name in (
            "steps.tag.outputs.tag",
            "inputs.tag",
            "github.head_ref",
            "github.event.pull_request.title",
            "needs.a.outputs.b",
            "\n            inputs.tag\n         ",
        ):
            self.assertEqual(self.found(f'x="${{{{ {name} }}}}"'), 1, name)

    def test_what_the_workflow_itself_sets_is_not(self) -> None:
        for name in ("needs.a.result", "matrix.target", "matrix.b == 'x' && 'y' || 'z'"):
            self.assertEqual(self.found(f'x="${{{{ {name} }}}}"'), 0, name)
        self.assertEqual(audit.shell_expressions("w", "        env:\n          T: ${{ inputs.tag }}\n"), [])


class BareTags(unittest.TestCase):
    def test_a_tag_is_named_in_full(self) -> None:
        self.assertTrue(audit.bare_tags("w", "          ref: ${{ inputs.tag || github.ref }}"))
        for good in (
            "          ref: ${{ inputs.tag && format('refs/tags/{0}', inputs.tag) || github.ref }}",
            "          ref: refs/tags/${{ needs.a.outputs.tag }}",
            "          ref: ${{ github.event.workflow_run.head_sha }}",
        ):
            self.assertEqual(audit.bare_tags("w", good), [], good)
        # A name that is qualified in one place and used bare in another, and the other
        # names a tag goes by (review of #870).
        for bad in (
            "          ref: ${{ startsWith(inputs.tag, 'refs/tags/') && inputs.tag || inputs.tag }}",
            "          ref: ${{ github.event.release.tag_name }}",
            "          ref: ${{ github.ref_name }}",
        ):
            self.assertEqual(len(audit.bare_tags("w", bad)), 1, bad)
        folded = "          ref: >-\n            {}\n          path: tag\n"
        self.assertEqual(len(audit.bare_tags("w", folded.format("${{ inputs.tag }}"))), 1)
        self.assertEqual(audit.bare_tags("w", folded.format("refs/tags/${{ inputs.tag }}")), [])


class LostFailures(unittest.TestCase):
    def test_a_check_at_the_end_of_a_pipe(self) -> None:
        for call, want in (
            ("{ build 1; } | check a 0 x", 1),
            ("build 1 |\\\n  check a 0 x", 1),
            ("build 1 |& check a 0 x", 1),
            ("check a 0 x < <(build 1)", 0),
            ("false || check a 0 x", 0),
            ("build 1 | grep x || check a 0 x", 0),
            ("# build 1 | check a", 0),
            ("build 1 | expect a 0 x", 1),
        ):
            self.assertEqual(len(audit.lost_failures("s", f"check() {{\n  fail=1\n}}\nexpect() {{\n  fail=1\n}}\n{call}\n")), want, call)


class Downloads(unittest.TestCase):
    def found(self, script: str) -> int:
        return len(audit.downloads("w", step(script)))

    def test_what_is_refused(self) -> None:
        for bad in (
            "curl -fsSL \\\n  https://x/t.tgz \\\n  | tar -xz -C /usr/local/bin t",
            "curl -o a https://x/a",
            "curl -fsSL https://x/t.zip | unzip -",
            "curl -fsSL https://x/t.js | node",
            "pip install -r r.txt",
            "python3 -m pip install zensical==1",
            "gem install fastlane --no-document",
            "cargo install cargo-pgo",
            "cargo install cargo-pgo --version =0.3.0",
            "brew install xcodegen",
        ):
            self.assertEqual(self.found(bad), 1, bad)

    def test_each_download_has_its_own_check(self) -> None:
        one = 'curl -o {0} https://x/{0}\n'
        check = 'echo "$SUM  {0}" | sha256sum -c -\n'
        both = one.format("a") + one.format("b")
        self.assertEqual(self.found(both + check.format("a")), 1)
        # Two checks of one file, and a check before the download (v3.8.4: both passed).
        self.assertEqual(self.found(both + check.format("a") * 2), 1)
        self.assertEqual(self.found(check.format("a") + one.format("a")), 1)
        self.assertEqual(self.found(both + check.format("a") + check.format("b")), 0)

    def test_a_check_names_the_whole_file(self) -> None:
        # Review of #870: `a` is in the word `sha256sum`, and `foo.tar` in `foo.tar.gz`.
        for file, checked in (("a", "b"), ("foo.tar", "foo.tar.gz"), ("t.gz", "dir/t.gz"), ("$f", "$file")):
            fetch = f'curl -o "{file}" https://x/y\n'
            for form in ('echo "$SUM  {0}" | sha256sum -c -', "echo '$SUM *{0}' | shasum -a 256 -c -",
                         'sha256sum -c - <<<"$SUM  {0}"', "printf '%s  {0}\\n' \"$SUM\" | sha256sum -c -"):  # fmt: skip
                self.assertEqual(self.found(fetch + form.format(checked)), 1, (form, file, checked))
                self.assertEqual(self.found(fetch + form.format(file)), 0, (form, file))

    def test_a_check_whose_no_is_not_heard_is_none(self) -> None:
        fetch, check = "curl -o a https://x/a\n", 'echo "$SUM  a" | sha256sum -c -'
        for deaf in (f"{check} || true", f"{check} && tar -xf a", f"{check}; true", f"if {check}; then x; fi",
                     f"! {check}", f"{check} | tee log", f"{check} &", f"set +e\n{check}", "sha256sum -c sums.txt",
                     f"tar -xf a\n{check}", f"chmod +x a && ./a\n{check}"):  # fmt: skip
            self.assertEqual(self.found(fetch + deaf), 1, deaf)

    def test_every_way_to_go_on_after_an_error(self) -> None:
        fetch, check = "curl -o a https://x/a\n", 'echo "$SUM  a" | sha256sum -c -'
        for off in ("set +e", "set +eu", "set +ue", "set -u +e", "set +o errexit", "set\t+e", "set +o  errexit", "set +e; true", "cd x && set +ex"):
            self.assertEqual(self.found(f"{off}\n{fetch}{check}"), 1, off)
            self.assertEqual(self.found(f"{fetch}{off}\n{check}"), 1, off)
        for on in ("set -e", "set +x", "set +u", "set +o pipefail", "set -euo pipefail", "offset +e"):
            self.assertEqual(self.found(f"{on}\n{fetch}{check}"), 0, on)

    def test_a_check_counts_only_where_bash_always_runs_it(self) -> None:
        fetch, check = "curl -o {0} https://x/{0}", 'echo "$SUM  {0}" | sha256sum -c -'
        a, b, ca, cb = fetch.format("a"), fetch.format("b"), check.format("a"), check.format("b")
        for script in (
            f"{a}\n{ca}\ntar -xf a",
            f"{a}; {ca}\ntar -xf a",
            f"cd x && {a}\n{ca}",
            f"{a}\n{b}\n{ca}\n{cb}",
            f"curl -H 'x: 1; y && z' -o a 'https://x/a?b&c'\n{ca}",
            f"{a} 2>/dev/null\n{ca}",
            f"if [ -n x ]; then\n{a}\n{ca}\nfi",
            f"get() {{\n{a}\n{ca}\n}}\nget x\nget y",
        ):
            self.assertEqual(self.found(script), 0, script)
        for script in (
            # The check is skipped, or its no is lost.
            f"{a} || {ca}\ntar -xf a",
            f"{a} && {ca}\ntar -xf a",
            f"{a} && {ca} && tar -xf a",
            f"{a} && {ca} || true",
            f"{a} & {ca}",
            f"{a}\n{ca} &",
            f"{a}\nif [ -n x ]; then\n{ca}\nfi",
            f"if [ -n x ]; then\n{a}\n{ca}\nfi || true",
            f"{{\n{a}\n{ca}\n}} || true",
            f"{{\n{a}\n{ca}\n}} | tee log",
            f"if {{\n{a}\n{ca}\n}}; then\nx\nfi",
            f"if\n{a}\n{ca}\nthen\nx\nfi",
            f"get() {{\n{a}\n{ca}\n}}\nget x || true",
            f"get() {{\n{a}\n{ca}\n}}\nif get x; then\ny\nfi",
            f"get() {{\n{a}\n{ca}\n}}\nall() {{\nget x\n}}\nall || true",
            f"get() {{ {a}; {ca}; }}\nget",
            # Used before the check, or never checked.
            f"{a} && tar -xf a\n{ca}",
            f"{a}; tar -xf a\n{ca}",
            f"{a} & tar -xf a\n{ca}",
            f"{a} && {b}\n{ca}",
            "curl -o a https://x/a -o b https://x/b\n" + ca,
            # Not judged here, and so no pass.
            f"(\n{a}\n{ca}\n)",
            f"cat <<E\n{a}\n{ca}\nE",
            f"{a} || {{ echo no; exit 1; }}\n{ca}",
            f"FOO=1 {a}\n{ca}",
            f"curl -o a https://x/$(uname -m)\n{ca}",
        ):
            self.assertGreaterEqual(self.found(script), 1, script)

    def test_what_bash_does_with_a_wrong_sum(self) -> None:
        # Why a check behind `&&` is none: `-e` does not hear a command in front of one.
        for chain, goes_on in (("{0}\n{1}", False), ("{0}; {1}", False), ("{0} && {1} && :", True), ("{0} || {1}", True)):
            script = chain.format("echo data > a", f'echo "{"0" * 64}  a" | sha256sum -c -') + "\necho used\n"
            with tempfile.TemporaryDirectory() as tmp:
                done = subprocess.run(["bash", "-e"], input=script, cwd=tmp, capture_output=True, text=True, check=False)
            self.assertEqual("used" in done.stdout, goes_on, chain)
        # And a download that breaks off in front of `&&` leaves its part behind, unchecked.
        done = subprocess.run(["bash", "-e"], input="false && echo check\necho used\n", capture_output=True, text=True, check=False)
        self.assertEqual(done.stdout, "used\n")

    def test_a_script_ends_at_an_error_only_if_it_says_so(self) -> None:
        pair = 'curl -o a https://x/a\necho "$SUM  a" | sha256sum -c -\n'
        for first, want in (("set -euo pipefail\n", 0), ("set -e\n", 0), ("set -o errexit\n", 0), ("", 1), ("set -u\n", 1), ("x\nset -e\n", 1)):
            with tempfile.TemporaryDirectory() as tmp:
                path = Path(tmp) / ".github/scripts/deep/er.sh"
                path.parent.mkdir(parents=True)
                path.write_text("#!/usr/bin/env bash\n" + first + pair)
                self.assertEqual(len(audit.script_downloads(Path(tmp), set())), want, first)
        for more in ("        shell: bash {0}\n", "        continue-on-error: true\n"):
            text = step(pair).replace("      - name: x\n", "      - name: x\n" + more)
            self.assertEqual(len(audit.downloads("w", text)), 1, more)

    def test_commands_keep_what_joins_them(self) -> None:
        self.assertEqual(
            audit.commands("a 'x && y' && b 2>&1 || c &>f; d & e"),
            [("a 'x && y'", "&&"), ("b 2>&1", "||"), ("c &>f", ";"), ("d", "&"), ("e", "")],
        )
        self.assertEqual(audit.commands("a\nb"), [("a\nb", "")])
        self.assertEqual(audit.commands('a " && b'), [('a "', "&&"), ("b", "")])

    def test_the_helpers_of_an_action_are_read(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            helper = Path(tmp) / ".github/actions/x/lib/fetch.sh"
            helper.parent.mkdir(parents=True)
            helper.write_text("curl -o a https://x/a\n")
            found = audit.script_downloads(Path(tmp), set())
            self.assertEqual(len(found), 1)
            self.assertIn("actions/x/lib/fetch.sh", found[0])

    def test_a_variable_has_two_spellings(self) -> None:
        fetch, check = 'curl -o "$f" https://x/a\n', 'echo "$SUM  {0}" | sha256sum -c -'
        self.assertEqual(self.found(fetch + 'tar -xf "${f}"\n' + check.format("$f")), 1)
        self.assertEqual(self.found(fetch + check.format("${f}")), 0)

    def test_other_ways_to_fetch(self) -> None:
        for bad in ("gh release download v1 -p t.gz", "git clone https://x/y", "npm install -g x", "npm i x",
                    "npx --yes x", "cargo binstall x", "docker pull x:latest", "go install x@latest",
                    "python3 -c 'import urllib.request'", "curl -oa https://x/a"):  # fmt: skip
            self.assertEqual(self.found(bad), 1, bad)
        for good in ("npm ci --ignore-scripts", 'npx --yes "x@$ver" a', "npx --yes x@1.2.3", "git fetch origin main",
                     "docker pull x@sha256:" + "0" * 64):  # fmt: skip
            self.assertEqual(self.found(good), 0, good)

    def test_an_action_follows_no_branch(self) -> None:
        for ref, want in (("main", 1), ("master", 1), ("v7", 0), ("v2.91.12", 0), ("3d3c42e5aac5ba805825da76410c181273ba90b1", 0)):
            self.assertEqual(len(audit.moving_actions("w", f"      - uses: a/b@{ref} # x\n")), want, ref)
        self.assertEqual(audit.moving_actions("w", "      - uses: ./.github/actions/x\n"), [])

    def test_trunk_fetches_two_tools_itself(self) -> None:
        tools = "bash .github/scripts/install-trunk-tools.sh\n"
        self.assertEqual(self.found("trunk build --release"), 1)
        self.assertEqual(self.found("trunk build --release\n" + tools), 1)
        self.assertEqual(self.found(tools + "trunk build --release"), 0)
        # Review of #870: with something before it, and with the tools in another job.
        for call in ("cd web && trunk build", "FOO=1 trunk  build", "trunk --log debug build", "trunk serve"):
            self.assertEqual(self.found(call), 1, call)
            self.assertEqual(self.found(tools + call), 0, call)
        for not_it in (tools.strip() + " --used\n", "echo .github/scripts/install-trunk-tools.sh\n"):
            self.assertEqual(self.found(not_it + "trunk build"), 1, not_it)
        other = step(tools) + "  b:\n" + step("trunk build").partition("  a:\n")[2]
        self.assertEqual(len(audit.downloads("w", other)), 1)

    def test_what_is_pinned(self) -> None:
        for good in (
            'curl -o a https://x/a\necho "$SUM  a" | sha256sum -c -',
            'curl -o a https://x/a\necho "$SUM  a" | shasum -a 256 -c -',
            "python3 -m pip install --require-hashes -r r.txt",
            "cargo install cargo-pgo --version =0.3.0 --locked",
        ):
            self.assertEqual(self.found(good), 0, good)


class Scalars(unittest.TestCase):
    def test_a_quoted_command_is_read_as_yaml_reads_it(self) -> None:
        for line in (
            '      - run: "cargo test -p new-crate"',
            "      - run: 'cargo test -p new-crate'",
            "      - run: cargo test -p new-crate  # why",
            '        run: "cargo test -p new-crate" # why',
        ):
            self.assertEqual([s for _, s in audit.run_blocks(line)], ["cargo test -p new-crate"], line)
        self.assertEqual(audit.plain_scalar("'it''s'"), "it's")

    def test_an_expression_in_a_comment_is_pasted_in_all_the_same(self) -> None:
        self.assertEqual(len(audit.shell_expressions("w", step("# ${{ inputs.tag }}\ntrue"))), 1)


class CompiledInputs(unittest.TestCase):
    def files(self, source: str) -> set[str]:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            for path, text in {
                "crates/a/Cargo.toml": "", "crates/a/src/lib.rs": source, "docs/x.txt": "", "crates/a/b.txt": "",
            }.items():  # fmt: skip
                (root / path).parent.mkdir(parents=True, exist_ok=True)
                (root / path).write_text(text)
            for args in (["init", "-q"], ["add", "-A"]):
                subprocess.run(["git", "-C", tmp, *args], check=True)
            return audit.included_files(root)

    def test_every_way_a_file_is_taken_in(self) -> None:
        for source, want in (
            ('include_str!("../b.txt")', "crates/a/b.txt"),
            ('include_bytes!(\n    "../../../docs/x.txt"\n)', "docs/x.txt"),
            ('include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/x.txt"))', "docs/x.txt"),
            ('include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/b", ".txt",))', "crates/a/b.txt"),
            ('include_str!(/* not "x" ) */ "../b.txt" // nor "y"\n)', "crates/a/b.txt"),
            ("const Q: char = '\"'; const B: &str = include_str!(\"../b.txt\");", "crates/a/b.txt"),
            ("fn a<'x>() {} const B: &str = include_str!(\"../b.txt\");", "crates/a/b.txt"),
            ('include_str!(r"../b.txt")', "crates/a/b.txt"),
            ('include_str!(concat!(r#"../"#, "b.txt"))', "crates/a/b.txt"),
            ('/* a /* b */ include_str!("no") */ const B: &str = include_str!("../b.txt");', "crates/a/b.txt"),
        ):
            self.assertEqual(self.files(source), {want}, source)

    def test_an_example_is_no_file(self) -> None:
        for source in (
            'pub const E: &str = r#"include_str!("not-a-file")"#;',
            'pub const E: &str = "include_str!(\\"not-a-file\\")";',
            '/* include_str!("not-a-file") */',
            'fn a() {} // include_str!("not-a-file")',
            '/// include_str!("not-a-file")',
        ):
            self.assertEqual(self.files(source), set(), source)

    def test_one_that_cannot_be_read_is_an_error_and_not_a_gap(self) -> None:
        with self.assertRaisesRegex(ValueError, "cannot tell"):
            self.files('include_str!("../gone.txt")')
        self.assertEqual(self.files('include!(concat!(env!("OUT_DIR"), "/x.rs"))'), set())
        self.assertEqual(self.files('include!(concat!(env!(r"OUT_DIR"), r"/x.rs"))'), set())
        self.assertEqual(self.files('include!(concat!(env!(r#"OUT_DIR"#), "/x.rs"))'), set())

    def test_globs(self) -> None:
        for pattern, path, want in (
            ("**", "a/b.c", True),
            ("**/*.txt", "a.txt", True),
            ("**/*.txt", "a/b/c.txt", True),
            ("crates/**/*.txt", "crates/a.txt", True),
            ("crates/**/*.txt", "docs/a.txt", False),
            ("LICENSE*", "LICENSE-MIT", True),
            ("LICENSE*", "LICENSES/x", False),
            ("tests/roms/epsm/**", "tests/roms/epsm/a/b", True),
        ):
            self.assertEqual(bool(audit.glob_regex(pattern).match(path)), want, (pattern, path))

    def test_the_real_filter(self) -> None:
        for path in ("crates/rustynes-gamedb/src/game_database.txt", "docs/epsm.md", "NOTICE", "a.rs"):
            self.assertTrue(audit.is_code(CI, path), path)
        for path in ("README.md", "docs/STATUS.md", "ref-docs/x.txt", "screenshots/a.png"):
            self.assertFalse(audit.is_code(CI, path), path)

    def test_a_missing_entry_is_found(self) -> None:
        # As ci.yml was: a change of the game database alone ran no Rust job.
        before = CI.replace("              - 'crates/**/*.txt'\n", "")
        self.assertNotEqual(before, CI)
        found = "\n".join(audit.compiled_inputs(audit.ROOT, before))
        self.assertIn("crates/rustynes-gamedb/src/game_database.txt", found)
        self.assertEqual(audit.compiled_inputs(audit.ROOT, CI), [])

    def test_a_test_of_documents_is_in_the_prose_job(self) -> None:
        self.assertEqual(audit.prose_tests(audit.ROOT, CI), [])
        fewer = CI.replace("--test release_notes_render_audit", "")
        found = audit.prose_tests(audit.ROOT, fewer)
        self.assertEqual(len(found), 1)
        self.assertIn("release_notes_render_audit", found[0])

    def test_the_scan_sees_each_form(self) -> None:
        files = audit.included_files(audit.ROOT)
        self.assertIn("crates/rustynes-gamedb/src/game_database.txt", files)
        self.assertIn("CHANGELOG.md", files)
        self.assertIn("tests/roms/hazards/expected.txt", files)


class GateParity(unittest.TestCase):
    def test_one_check_has_one_spelling(self) -> None:
        a = audit.canonical("cargo clippy -p rustynes-x --features b,a --all-targets -- -D warnings")
        b = audit.canonical("cargo clippy --all-targets -p rustynes-x --features a,b -- -D warnings")
        self.assertEqual(a, b)
        self.assertNotEqual(a, audit.canonical("cargo clippy -p rustynes-x --all-targets -- -D warnings"))
        self.assertEqual(
            audit.canonical("bash scripts/ci/isolated-home.sh cargo test --workspace"),
            audit.canonical("cargo test --workspace"),
        )
        self.assertNotEqual(
            audit.canonical("cargo test --release -p a"), audit.canonical("cargo test -p a")
        )

    def test_a_gate_taken_out_is_found(self) -> None:
        self.assertEqual(audit.gate_parity(CI, GATES), [])
        for gone in ("gate platform-filter ", "gate clippy-dap-no-lua ", "gate test-mappers-noaudio "):
            self.assertIn(gone, GATES)
            fewer = "\n".join(x for x in GATES.split("\n") if not x.startswith(gone))
            self.assertEqual(len(audit.gate_parity(CI, fewer)), 1, gone)

    def test_a_setting_that_makes_a_check_strict_counts(self) -> None:
        strict = 'RUSTDOCFLAGS="-D warnings" '
        self.assertEqual(GATES.count(strict), 2)
        self.assertEqual(len(audit.gate_parity(CI, GATES.replace(strict, ""))), 2)
        self.assertEqual(len(audit.gate_parity(CI, GATES.replace(" RUSTYNES_REQUIRE_GPU=1", ""))), 1)
        # And the other way round: one that CI has lost.
        self.assertTrue(audit.gate_parity(CI.replace("RUSTDOCFLAGS: -D warnings", "OTHER: x"), GATES))

    def test_a_setting_is_read_where_yaml_has_it(self) -> None:
        ci = "env:\n  RUSTDOCFLAGS: a\njobs:\n  lint:\n    steps:\n      - run: |\n          RUSTDOCFLAGS: b\n"
        self.assertEqual(audit.strictness(ci, "lint", 3), "RUSTDOCFLAGS=a ")
        self.assertEqual(audit.strictness(ci + "        env:\n          RUSTDOCFLAGS: c\n", "lint", 3), "RUSTDOCFLAGS=c ")

        # A comment does not end the block, however far out it stands.
        for block in ("env:\n# why\n  RUSTDOCFLAGS: a\njobs:\n  lint:\n", "jobs:\n  lint:\n    env:\n    # why\n      RUSTDOCFLAGS: a\n"):
            self.assertEqual(audit.strictness(block + "    steps:\n      - run: x\n", "lint", block.partition("  lint:\n")[2].count("\n") + 1), "RUSTDOCFLAGS=a ")

    def test_a_program_run_by_node_counts(self) -> None:
        more = CI.replace("      - name: rustfmt\n", "      - run: node scripts/x.mjs\n      - name: rustfmt\n")
        self.assertEqual(len(audit.gate_parity(more, GATES)), 1)

    def test_a_check_behind_something_else_is_not_left_out(self) -> None:
        for call in ("cd x && cargo test -p y", "FOO=1 cargo clippy", "cargo hack check", "if cargo test; then :; fi"):
            more = CI.replace("      - name: rustfmt\n", f"      - run: {call}\n      - name: rustfmt\n")
            self.assertEqual(len(audit.gate_parity(more, GATES)), 1, call)

    def test_a_new_step_in_ci_is_found(self) -> None:
        more = CI.replace(
            "      - name: rustfmt\n", "      - run: cargo clippy -p new-crate -- -D warnings\n      - name: rustfmt\n"
        )
        self.assertNotEqual(more, CI)
        self.assertEqual(len(audit.gate_parity(more, GATES)), 1)


class TriggerPaths(unittest.TestCase):
    def workflow(self, name: str) -> str:
        return (audit.ROOT / f".github/workflows/{name}.yml").read_text(encoding="utf-8")

    def test_what_a_workflow_runs_starts_it(self) -> None:
        # Each was missing until v3.8.4, but for the last.
        for name, path, lists in (
            ("android", "- '.github/actions/**'", 1),
            ("android", "- 'scripts/check-uniffi-kotlin-java8.sh'", 1),
            ("web", '- ".github/actions/**"', 2),
            ("web", '- "scripts/render_privacy.py"', 2),
        ):
            text = self.workflow(name)
            self.assertEqual(audit.trigger_paths(name, text), [], name)
            self.assertIn(path, text)
            self.assertEqual(len(audit.trigger_paths(name, text.replace(path, "# gone"))), lists, path)

    def test_any_file_of_ours_that_runs_counts(self) -> None:
        with self.assertRaises(ValueError):
            audit.path_lists("on:\n  push:\n    paths-ignore:\n      - 'x'\njobs:\n")
        for script, want in (
            ("python3 -B tests/web/test_harness.py", "tests/web/test_harness.py"),
            ("bash ../../scripts/wasm_size_budget.sh dist", "scripts/wasm_size_budget.sh"),
            ("node scripts/perf/wasm_core_bench/run.mjs", "scripts/perf/wasm_core_bench/run.mjs"),
        ):
            self.assertEqual(audit.used_files(step(script)), {want}, script)

    def test_the_files_are_those_of_the_tree_that_is_read(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            (Path(tmp) / "scripts").mkdir()
            (Path(tmp) / "scripts/only-here.sh").touch()
            text = step("bash scripts/only-here.sh\nbash scripts/wasm_size_budget.sh")
            self.assertEqual(audit.used_files(text, Path(tmp)), {"scripts/only-here.sh"})

    def test_a_list_it_cannot_read_is_an_error(self) -> None:
        with self.assertRaises(ValueError):
            audit.path_lists("on:\n  push:\n    paths: [a, b]\njobs:\n")

    def test_the_filters_of_ci_hold_its_plumbing(self) -> None:
        self.assertEqual(audit.filtered_jobs(CI), [])
        at = CI.index("            accuracy:\n")
        less = CI[:at] + CI[at:].replace("              - '.github/workflows/ci.yml'\n", "", 1)
        self.assertEqual(len(audit.filtered_jobs(less)), 1)
        # A filter that is new has to hold them too.
        new = CI.replace(
            "      platform: ${{", "      other: ${{ steps.filter-targets.outputs.other }}\n      platform: ${{", 1
        ).replace("            nostd:\n", "            other:\n              - 'x/**'\n            nostd:\n", 1)
        self.assertEqual(len(audit.filtered_jobs(new)), 3)


class DeployRefs(unittest.TestCase):
    def test_a_deployment_names_its_branch(self) -> None:
        text = (audit.ROOT / ".github/workflows/web.yml").read_text(encoding="utf-8")
        self.assertEqual(audit.deploy_refs("web", text), [])
        for condition in ("if: github.event_name != 'pull_request'", "if: ${{ github.ref == 'refs/heads/x' }}"):
            old = re.sub(r"if: \$\{\{ github\.ref == 'refs/heads/main'.*", condition, text)
            self.assertEqual(len(audit.deploy_refs("web", old)), 1, condition)


class ReleaseEvidence(unittest.TestCase):
    AUTO = (audit.ROOT / ".github/workflows/release-auto.yml").read_text(encoding="utf-8")

    def found(self, ci: str = CI, auto: str = "", name: str = audit.release_run.EVIDENCE) -> int:
        return len(audit.release_evidence(ci, auto or self.AUTO, name))

    def changed(self, old: str, new: str, text: str = CI) -> str:
        self.assertIn(old, text)
        return text.replace(old, new, 1)

    def test_the_tree(self) -> None:
        self.assertEqual(self.found(), 0)

    def test_a_push_of_an_untagged_version_skips_no_gate(self) -> None:
        # Documents only: `code` is forced on, and no path filter matches.
        self.assertEqual(audit.skipped_on_a_candidate(CI), {})
        for gate, less in (
            ("test-roms", "needs.changes.outputs.accuracy == 'true') }}"),
            ("no_std", "needs.changes.outputs.nostd == 'true') }}"),
            ("libretro-cross", "needs.changes.outputs.libretro == 'true') }}"),
        ):
            at = CI.index(f"\n  {gate}:\n")
            only = CI[:at] + CI[at:].replace("(needs.setup.outputs.full == 'true'", "(false", 1)
            self.assertIn(less, only)
            self.assertEqual(list(audit.skipped_on_a_candidate(only)), [gate])
            self.assertEqual(self.found(only), 1)
        forced = "steps.candidate.outputs.full == 'true' || "
        self.assertEqual(list(audit.skipped_on_a_candidate(self.changed(forced, ""))), ["changes"])
        waits = self.changed("    needs: [changes, setup]\n", "    needs: [changes, setup, prose]\n")
        self.assertEqual(len(audit.skipped_on_a_candidate(waits)), 1)
        with self.assertRaises(ValueError):
            audit.skipped_on_a_candidate(CI.replace("needs.setup.outputs.full == 'true' }}", "github.actor == 'x' }}"))

    def test_a_push_to_main_is_a_full_run(self) -> None:
        script = next(s for _, s in audit.run_blocks(audit.job(CI, "setup")) if "full=true" in s)
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp) / "out"
            out.touch()
            env = {"PATH": os.environ["PATH"], "GITHUB_OUTPUT": str(out), "EVENT_NAME": "push", "HEAD_REF": "", "IS_DRAFT": ""}
            subprocess.run(["bash", "-e"], input=script, env=env, text=True, check=True)
            said = dict(line.split("=", 1) for line in out.read_text().splitlines())
        self.assertEqual({k: said[k] for k in audit.CANDIDATE["setup"]}, audit.CANDIDATE["setup"])

    def test_every_way_to_lose_the_evidence(self) -> None:
        needs = "needs: [changes, setup, lint, test, full-build, test-roms, no_std"
        at = CI.index("\n  every-gate:")
        for less in (
            CI[:at] + self.changed(needs, needs.replace(" test-roms,", ""), CI[at:]),
            self.changed("    name: every gate ran\n", "    name: every gate ran\n    if: ${{ always() }}\n"),
            self.changed("    name: every gate ran\n", "    name: all gates ran\n"),
        ):
            self.assertEqual(self.found(less), 1)
        # A new job that nothing waits for is missing from both lists.
        self.assertEqual(self.found(self.changed("\n  prose:\n", "\n  new-gate:\n    runs-on: x\n  prose:\n")), 2)
        ask = 'python3 -B scripts/ci/release_run.py evidence "$jobs" --sha "$CI_SHA"'
        for auto in (
            self.changed(ask, "true", self.AUTO),
            # Asked, and the answer not heard (review of #870, and the same question again).
            self.changed(ask, f"# {ask}", self.AUTO),
            self.changed(ask, f"{ask} || true", self.AUTO),
            self.changed(ask, f"echo {ask}", self.AUTO),
            self.changed(
                "      - name: The CI run tested this commit, all of it\n",
                "      - name: The CI run tested this commit, all of it\n        continue-on-error: true\n", self.AUTO,
            ),
            self.changed(
                "all of it\n        if: steps.decide.outputs.should_release == 'true'",
                "all of it\n        if: github.actor == 'x'", self.AUTO,
            ),
        ):  # fmt: skip
            self.assertEqual(self.found(auto=auto), 1)
        # A gate that may fail is no gate.
        self.assertEqual(self.found(self.changed("    name: fmt + clippy + rustdoc\n", "    name: fmt + clippy + rustdoc\n    continue-on-error: true\n")), 1)


class RunGates(unittest.TestCase):
    def test_a_test_runs_in_a_home_of_its_own(self) -> None:
        """`cargo test` from run_gates.sh must not see the settings of whoever runs it."""
        with tempfile.TemporaryDirectory() as tmp:
            stub = Path(tmp) / "cargo"
            stub.write_text('#!/bin/sh\necho "HOME=$HOME CONFIG=$RUSTYNES_CONFIG_DIR"\n')
            stub.chmod(0o755)
            env = dict(os.environ, PATH=f"{tmp}:{os.environ['PATH']}", GATES_LOG_DIR=f"{tmp}/logs")
            env.pop("RUSTYNES_CONFIG_DIR", None)
            done = subprocess.run(
                ["bash", str(audit.ROOT / "scripts/release-automation/run_gates.sh"),
                 "--only", "^(test-workspace|fmt)$"],
                env=env, capture_output=True, text=True, cwd=audit.ROOT,
            )
            self.assertEqual(done.returncode, 0, done.stdout + done.stderr)
            log = (Path(tmp) / "logs/test-workspace.log").read_text()
            self.assertIn(f"HOME={tmp}/logs/rustynes-test-home.", log)
            self.assertIn(f"CONFIG={tmp}/logs/rustynes-test-home.", log)
            self.assertIn(f"HOME={os.environ.get('HOME', '')} ", (Path(tmp) / "logs/fmt.log").read_text())


    def run_gates(self, only: str, **settings: str) -> str:
        """What a stand-in for cargo sees of the environment."""
        with tempfile.TemporaryDirectory() as tmp:
            stub = Path(tmp) / "cargo"
            stub.write_text("#!/bin/sh\nenv\n")
            stub.chmod(0o755)
            env = dict(os.environ, PATH=f"{tmp}:{os.environ['PATH']}", GATES_LOG_DIR=f"{tmp}/logs", **settings)
            subprocess.run(
                ["bash", str(audit.ROOT / "scripts/release-automation/run_gates.sh"), "--only", f"^{only}$"],
                env=env, check=True, capture_output=True, cwd=audit.ROOT,
            )  # fmt: skip
            return (Path(tmp) / f"logs/{only}.log").read_text()

    def test_what_a_search_for_a_fault_left_behind_decides_nothing(self) -> None:
        saw = self.run_gates(
            "test-workspace", RUSTYNES_COVERAGE_FILTER="x", RUSTYNES_MASK_DELAY="1", INSTA_UPDATE="always",
            INSTA_FORCE_PASS="1", RUSTYNES_BLESS_EPOCH_FINGERPRINT="1", RUSTYNES_COVERAGE_JOBS="2",
            RUSTYNES_FDS_BIOS="/nowhere/a", RUSTYNES_DAP_FIXTURES="/nowhere/b",
        )  # fmt: skip
        names = {line.partition("=")[0] for line in saw.splitlines() if line.startswith(("RUSTYNES_", "INSTA_"))}
        self.assertEqual(
            names, {"INSTA_UPDATE", "RUSTYNES_CONFIG_DIR", "RUSTYNES_DATA_DIR", "RUSTYNES_COVERAGE_JOBS",
                    "RUSTYNES_FDS_BIOS", "RUSTYNES_DAP_FIXTURES"},
        )  # fmt: skip
        self.assertIn("INSTA_UPDATE=no\n", saw)

    def test_a_test_with_a_setting_has_the_empty_home_too(self) -> None:
        saw = self.run_gates("test-frame-colours")
        self.assertIn("RUSTYNES_REQUIRE_GPU=1\n", saw)
        self.assertRegex(saw, r"(?m)^HOME=.*rustynes-test-home\.")


class FilterLists(unittest.TestCase):
    def test_an_alias_names_an_anchor_and_no_key(self) -> None:
        text = "      one: &two\n        - 'a'\n      two:\n        - 'b'\n      three:\n        - *two\n        - 'c'\n"
        self.assertEqual(audit.filter_list(text, "three"), ["c", "a"])
        self.assertEqual(audit.filter_list(text, "two"), ["b"])
        with self.assertRaises(ValueError):
            audit.filter_list(text.replace("*two", "*one"), "three")
        hyphen = text.replace("&two", "&t-wo").replace("*two", "*t-wo")
        self.assertEqual(audit.filter_list(hyphen, "three"), ["c", "a"])
        with self.assertRaises(ValueError):
            audit.filter_list("      one: &two\n        - *two\n        - 'a'\n", "one")


class Tree(unittest.TestCase):
    def test_the_tree_keeps_the_rules(self) -> None:
        self.assertEqual(audit.audit(audit.ROOT), [])


if __name__ == "__main__":
    unittest.main()
