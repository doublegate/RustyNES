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
import time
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

    FETCH = (
        "on:\n  push:\njobs:\n  a:\n    runs-on: ubuntu-26.04\n    steps:\n      - name: x\n        env:\n"
        '          A_VERSION: "1"\n          A_SHA256: "' + "0" * 64 + '"\n        run: |\n          set -euo pipefail\n'
        '          curl -fsSL -o "$RUNNER_TEMP/a.gz" \\\n'
        '            "https://github.com/x/a/releases/download/${A_VERSION}/a.gz"\n'
        '          echo "$A_SHA256  $RUNNER_TEMP/a.gz" | sha256sum -c -\n          tar -xzf "$RUNNER_TEMP/a.gz"\n'
        "      - name: y\n        run: true\n"
    )

    def curls(self, text: str, name: str = ".github/workflows/w.yml") -> int:
        return len(audit.curls(name, text))

    def test_our_downloads_have_the_one_form(self) -> None:
        self.assertEqual(self.curls(self.FETCH), 0)
        own = [p.read_text(encoding="utf-8") for p in (audit.ROOT / ".github/workflows").glob("*.yml")]
        steps = sum(len(audit.download_steps(audit.without_comments(text).split("\n"))[0]) for text in own)
        self.assertEqual(steps, sum(text.count("curl -") for text in own))
        self.assertGreaterEqual(steps, 5)

    def test_any_other_form_is_a_finding(self) -> None:
        curl = self.FETCH[self.FETCH.index("          curl") : self.FETCH.index("          echo")]
        check = '          echo "$A_SHA256  $RUNNER_TEMP/a.gz" | sha256sum -c -\n'
        pair = curl + check
        for old, new in (
            # The check is missing, of another file, skipped, late, or its no is not heard.
            (check, ""),
            (check, check.replace("a.gz", "b.gz")),
            (check, check.replace("-c -\n", "-c - || true\n")),
            (check, check.replace("-c -\n", "-c - &\n")),
            (check, '          tar -xzf "$RUNNER_TEMP/a.gz"\n' + check),
            (check, "          if x; then\n" + check + "          fi\n"),
            ('a.gz"\n          echo', 'a.gz" &&\n          echo'),
            ('a.gz"\n          echo', 'a.gz" ||\n          echo'),
            ('a.gz"\n          echo', 'a.gz"; echo'),
            # Something around the two.
            ("set -euo pipefail", "set +e"),
            ("set -euo pipefail", "if x; then"),
            ("set -euo pipefail", "get() {"),
            ("set -euo pipefail", "cat <<E"),
            ("curl -fsSL", "cd x && curl -fsSL"),
            ("curl -fsSL", "curl -fsSL -K config"),
            ("          curl", "          curl -o b https://x/b\n          curl"),
            (pair, pair.replace("          ", "            ")),
            # A right pair in a block or a function whose failure is not heard (reviews of #872).
            (pair, "          {\n" + pair + "          } >/dev/null || true\n"),
            (pair, "          get() {\n" + pair + "          }\n          get x &\n"),
            (pair, "          get() {\n" + pair + "          }\n          get x &&\n            true\n"),
            # The download is hidden in the rest of a good step, or in another.
            (check, check + "          curl https://x/y | sh\n"),
            (check, check + "          x; wget https://x/y\n"),
            ("run: true", "run: cd x && curl -o a https://x/y"),
            ("run: true", 'run: "curl https://x/y"'),
            ("run: true", "env:\n          GET: /usr/bin/curl"),
            # The step, the job or the workflow lets a wrong sum pass.
            ("        env:\n", "        continue-on-error: true\n        env:\n"),
            ("      - name: y", "        continue-on-error: true\n      - name: y"),
            ("      - name: y", "      # why\n        continue-on-error: true\n      - name: y"),
            ("        env:\n", "        shell: bash {0}\n        env:\n"),
            ("    steps:\n", "    continue-on-error: true\n    steps:\n"),
            ("    steps:\n", "    defaults:\n      run:\n        shell: sh\n    steps:\n"),
            ("    steps:\n", "    strategy:\n      matrix:\n        os: [x]\n    steps:\n"),
            ("ubuntu-26.04", "windows-2025"),
            ("ubuntu-26.04", "${{ matrix.os }}"),
            ("on:\n", "env:\n  GET: wget\non:\n"),
            # Another key at the top, wherever it stands and however it is written.
            ("jobs:\n", "defaults:\n  run:\n    shell: bash {0}\njobs:\n"),
            ("on:\n", "defaults:\n  run:\n    shell: bash {0}\non:\n"),
            ("        run: true\n", "        run: true\ndefaults:\n  run:\n    shell: bash {0}\n"),
            ("on:\n", '"defaults" :\n  run:\n    shell: bash {0}\non:\n'),
            ("on:\n", "defaults : {run: {shell: 'bash {0}'}}\non:\n"),
            ("on:\n", "env:\n  BASH_ENV: x\non:\n"),
            # The same steps, or the same job, under other settings further down.
            ("    steps:\n", "    steps: &tools\n"),
            ("  a:\n", "  a: &job\n"),
            # Keys at another depth.
            ("on:\n  push:\njobs:\n", " on:\n  push:\n defaults:\n  run:\n   shell: bash {0}\n jobs:\n"),
            ("    runs-on: ubuntu-26.04\n    steps:\n",
             "     runs-on: ubuntu-26.04\n     defaults:\n       run:\n         shell: bash {0}\n     steps:\n"),
            # A step that begins inside a quoted name.
            ("      - name: x\n", '      - continue-on-error: true\n        name: "a      - name: b"\n'),
            ("name: x", 'name: "x"'),
            # What is fetched, and the sum it has to have, are in the step and in the commit.
            ('A_VERSION: "1"', 'A_VERSION: "${{ vars.A }}"'),
            ("0" * 64, "${{ vars.A }}"),
            ("0" * 64, "0" * 63),
            ('          A_VERSION: "1"\n', ""),
            ("/${A_VERSION}/", "/$A_VERSION/"),
            ("download/${A_VERSION}", "latest/download"),
            ("releases/download/${A_VERSION}", "raw/main"),
        ):
            self.assertIn(old, self.FETCH)
            self.assertGreaterEqual(self.curls(self.FETCH.replace(old, new, 1)), 1, (old, new))
        # No script and no action downloads, in whatever form.
        for name in (".github/scripts/x.sh", ".github/actions/x/action.yml", "scripts/x.sh"):
            self.assertEqual(self.curls(self.FETCH, name), 1, name)
        self.assertEqual(self.curls("# curl https://x\nlibcurl4-openssl-dev\n"), 0)

    def test_a_long_hostile_text_takes_no_time(self) -> None:
        # CodeQL on #874: the pattern for the address tried every way to divide `00$00$...`.
        for part in ("00$", "a/", "${A_VERSION}", "$A_VERSION"):
            text = self.FETCH.replace("${A_VERSION}/a.gz", "${A_VERSION}/" + part * 50_000 + "!")
            begin = time.monotonic()
            self.assertGreaterEqual(self.curls(text), 1, part)
            self.assertLess(time.monotonic() - begin, 5, part)

    def test_trunks_tools_are_those_of_its_settings(self) -> None:
        toml = '[tools]\nwasm_bindgen = "1.2"\nwasm_opt = "version_3.a"\n'
        web = (audit.ROOT / ".github/workflows/web.yml").read_text(encoding="utf-8")
        own = (audit.ROOT / "crates/rustynes-frontend/web/Trunk.toml").read_text(encoding="utf-8")
        self.assertEqual(audit.trunk_tools("web.yml", web, own), [])
        self.assertEqual(len(audit.trunk_tools("web.yml", web, toml)), 1)
        # Another workflow's archives, or one that comes between the check and its use.
        put = "      - name: Put both where trunk looks\n"
        self.assertIn(put, web)
        between = web.replace(put, "      - uses: actions/download-artifact@v8\n" + put)
        self.assertEqual(len(audit.trunk_tools("web.yml", between, own)), 1)
        # Nor may a line behind the check, or beside the call, put another archive there.
        call = "run: bash .github/scripts/install-trunk-tools.sh\n"
        check = '$RUNNER_TEMP/binaryen.tar.gz" | sha256sum -c -\n'
        for old, new in ((check, check + "          cp x y\n"), (call, "run: |\n          cp x y\n          " + call[5:])):
            self.assertIn(old, web)
            self.assertEqual(len(audit.trunk_tools("web.yml", web.replace(old, new, 1), own)), 1, new)
        # A script that calls it has no such steps before it.
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "scripts/web.sh"
            path.parent.mkdir()
            path.write_text("bash .github/scripts/install-trunk-tools.sh\ntrunk build\n")
            self.assertEqual(len(audit.script_downloads(Path(tmp), {"scripts/web.sh"})), 1)
        self.assertEqual(len(audit.trunk_tools("w", step("bash .github/scripts/install-trunk-tools.sh"), own)), 1)

    def test_what_is_refused(self) -> None:
        for bad in (
            "pip install -r r.txt",
            "python3 -m pip install zensical==1",
            "gem install fastlane --no-document",
            "cargo install cargo-pgo",
            "cargo install cargo-pgo --version =0.3.0",
            "brew install xcodegen",
        ):
            self.assertEqual(self.found(bad), 1, bad)

    def test_other_ways_to_fetch(self) -> None:
        for bad in ("gh release download v1 -p t.gz", "git clone https://x/y", "npm install -g x", "npm i x",
                    "npx --yes x", "cargo binstall x", "docker pull x:latest", "go install x@latest",
                    "python3 -c 'import urllib.request'"):  # fmt: skip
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
