<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
# v3.8.3 ledger: building, testing, describing

Two read-only audits of v3.8.2 (`d26bd97e`), each checked by the other's author, and what
became of every finding. The verdict in a row was reached by reading the code, not taken
from either report. IDs: `CX-TO` is Codex's report on build, tests and documents, `AG-TO`
Antigravity's. `AG+tooling 1` to `6` are the items Antigravity's check added to Codex's
report, `CX+tooling 1` to `5` those Codex's check added to Antigravity's, in the order they
are listed there. `CX-UN` and `AG-UN` are this track's share of the two reports on
unfinished work.

"Test" names what fails on v3.8.2's version of the file. No frame, sample or bus cycle of
the emulated console moves in any row.

## Releases

| Finding | Severity | Verdict | What became of it | Test |
| --- | --- | --- | --- | --- |
| `CX-TO-01`: the iOS release can build a branch of the tag's name | medium | real | The checkout names `refs/tags/<tag>` | `workflow_audit.py`, rule `bare-tag` |
| `AG-TO-05`, `AG+tooling 1`: a tag given as `refs/tags/vX.Y.Z` breaks the release build, and tags are pasted into shell text | low to medium | real; who can reach it may already push | One step cleans and checks the tag, every other takes it from there; no expression stands inside a `run:` text any more, in any workflow | rules `shell-expression`, `bare-tag` |
| `AG-TO-06`: downloads without a pin or a checksum | medium | real for Trunk, XcodeGen, fastlane and the handbook's Python packages. The report's account of the manual iOS trigger is wrong | Trunk and XcodeGen by SHA-256, fastlane from a lockfile with checksums, Python packages by hash (`T-DOCS-SITE-PIP-HASHES`), the iOS type check from the workspace's lockfile | rule `download` |
| `CX-TO-03`, `AG+tooling 4`: the profile-guided build is judged on a path nobody runs, and trained with other features | medium | real, and worse than reported: the profile never reached the emulator's code at all (`docs/performance.md`, "CI promotion gate") | One selection of packages, features and programs for training and shipping, and `scripts/pgo/gate.py`: was the profile used, is the output the same, is the program faster. A hosted run is owed | `test_gate.py`, rule in `release_anchor_audit.rs` |

## What CI runs

| Finding | Severity | Verdict | What became of it | Test |
| --- | --- | --- | --- | --- |
| `CX-TO-02`, `AG-TO-03`, `AG+tooling 3`, `CX+tooling 3`: a change of a compiled text file, the game database among them, skips the compiled jobs | high | real. That the accuracy battery reads the database is true of the commercial dumps only, which CI does not have | A filter for text that is compiled in; the list is compared with the sources | rule `compiled-input` |
| `CX-TO-09`: a change of the release notes skips the tests that read them | medium | real | A `prose` job runs them when nothing else would, and `CI success` waits for it | rule `prose_tests` |
| `AG-TO-08`: `run_gates.sh` has drifted from `ci.yml` | medium | real in part: the report calls gates missing that were there | About 20 gates added, tests run in an empty home, the ROM suites in the release profile; a gate added to one and not the other now fails | rule `gate-parity` |
| `AG-TO-07`: the speed job builds its two steps with different alignment | low | real for the first step; that it costs a whole rebuild is not | The flags belong to the job | `check-release-align.sh` |

## Measuring

| Finding | Severity | Verdict | What became of it | Test |
| --- | --- | --- | --- | --- |
| `CX-TO-06`, `CX+tooling 4`, `AG+tooling 5`: an estimate of an earlier run can stand for a missing one | low on hosted machines, medium at a desk | real in `bench_relative_check.sh` and `ab_check.sh` | Each run has a result folder of its own | both self-tests |
| `CX-TO-07`: the ceiling passes a result it cannot read | medium | real | One reader refuses a missing, short or impossible estimate | `bench_regression_check-selftest.sh` (new) |
| `CX-UN-11`, `AG-UN-04`, `T-BENCH-SHIPPED-TELEMETRY`: the `shipped` rows time the HD record, which the programs switch off | medium | real | Off, as in the programs, and a row of its own has it on. Both commits are timed by the newer one's bench | `bench_relative_check-selftest.sh` |
| `T-CI-BENCH-ZEN5-PLACEMENT` | medium | real | The gate's half: a row that fails twice is decided on six copies of each program, or not at all. The cause needs such a processor at hand | same |
| `CX-TO-10`: the race benchmark builds without the release's alignment | low | real; what it changes there is not measured | The release's flags | `test_race_bench.py` compares them with `release.yml` |
| `CX-TO-11`, `T-RACE-BENCH-FOLLOWUPS`: a wait for the lock is counted as playing time | low | real at the start; at the end it is the other way round | Built by the desktop track; it is on that track's branch and lands with it (`desktop.md`) | there |
| `CX-UN-15`: a race that runs too fast is taken as healthy | low | real | The same, and open until that branch lands | there |
| A move of the compiler's pin was timed as a change of the code (the plan's own review) | medium | real | `ab_check.sh` builds both sides with one compiler, or each with its own if asked | `ab_check-selftest.sh` |

## Tests

| Finding | Severity | Verdict | What became of it | Test |
| --- | --- | --- | --- | --- |
| `AG-TO-01`, `AG-TO-02`, `CX-UN-04`, `CX+tooling 2`, and items 1 to 3 that Antigravity's check added to Codex's report on unfinished work: tests that cannot fail | high | real | Done by track T (#855, `T-DMC-DMA-READ-ALIGNMENT`) | there |
| `CX+tooling 1`: the runners' looking changes the machine they look at | the report says high; measured, no verdict moved | real: a poll left its byte on the data bus and its address behind | They look without a trace | `watching_a_rom_leaves_no_trace_in_it` |
| Eight points of the last review of #855: a jam between a cleared status and its signature, a clock that goes back, "Passed" as a word, `Error #n`, titles that hold `$NN`, the image's magic, the source scan without its feature, one way to set a run up | low to medium | real | Fixed | `outcome.rs`, `nes_runner.rs`, `status_protocol_audit.rs` |
| `CX-TO-08`: the check that no BestEffort board stands for accuracy never asks which board runs | medium | real: one kept picture was of a BestEffort board, 176 submapper 2, standing for mapper 30, and of a dump that stops in its first frames | The two suites ask the console that was built, after the database's corrections. Mapper 30 has a picture of a dump that runs on it | `a_board_without_an_oracle_is_refused_whatever_its_folder_says` |
| `tests/framework/`, a manifest without a target and three programs of the first phase | low | Not built or run since December 2025, by its own README; the harness does the work | Removed (maintainer, 2026-12-29) | none |
| `mmc3_r1r2_phase_probe.rs` | low | It asserts failures that have passed since v3.0.0, behind a feature no job turns on | Removed with its feature and counters; ADR 0002 has a note | none |

## Reviewing and merging

| Finding | Severity | Verdict | What became of it | Test |
| --- | --- | --- | --- | --- |
| `CX-TO-04`, `T-CI-REVIEW-HELPERS`: the merge check takes an acknowledgement the reviewer refused | medium | real | Its writer must be allowed to write, and the reviewer must have taken it | `pr-merge-ready-selftest.sh` |
| `AG+tooling 2`: the review helper reads old rounds as the newest | medium | real | One rule for the gate and the helper | `agy-review-selftest.sh`, `review-helpers-selftest.sh` (new) |
| `AG-TO-04`: the self-hosted achievement proxy | medium | real for who hosts it | Done by the platforms track (`platforms.md`) | there |

The same corrections are in the MiSTer repository's copies.

## Documents, licences, the site

| Finding | Severity | Verdict | What became of it | Test |
| --- | --- | --- | --- | --- |
| `AG-TO-09`: architecture, security, tooling and ROM-licence pages contradict the code | low to medium | real, each point | Corrected | `documents_count_what_is_there` for what can be counted |
| `AG+tooling 6`: `rustynes-gamedb` says who reads it, wrongly | low | real | Corrected | none |
| `AG-UN-14`: shipped things called missing in the user guide and the Android page | medium | real | Done by the platforms track (`platforms.md`) | none |
| `AG-UN-13`, `CX-UN-17`: MiSTer items that are done and listed as open | low | real; the menu's options came in v2.9.8 to v3.8.0, not in v3.2.0 alone | Marked in the ROADMAP and `mister/TASKS.md`, their history kept | none |
| `AG-UN-15`: limits named in release notes without a ticket | medium | real | NSF2's interrupt and INIT are done in the core track. Five tickets: `T-GHOST-POSTFILTER-OVERLAY`, `T-MISTER-PAL-YC`, `T-MOBILE-FORENSICS-UI`, `T-FDS-ENVELOPE-SPEED`, `T-2A03H-DOUBLE-HALT` | none |
| `AG-UN-17`: what #846 left | low | real | The Python hashes and four points of `build_docs_site.py` here; the shader count in the desktop track; `sw.js` in the platforms track. `MD060` stays off (`T-DOCS-MD060-TABLES`) | `test_build_docs_site.py` |
| `CX-TO-05`: the handbook's builder can empty the folder a link points at | medium | real | It refuses a link, and any folder with contents that is no handbook | `test_build_docs_site.py` |
| `CX-TO-12`: a preloaded image in several sizes is not looked at for other hosts | low | real | Looked at | same |
| `CX-TO-13`: four patches of our own are filed under upstream's name alone | low | real | `REUSE.toml` names both holders. For the maintainer to confirm | `our_own_patches_name_both_holders` |
| `AG-TO-10`, `CX+tooling 5`: the citation scan skips languages and folders, and one reason covers any later citation in a file | low | real | It reads every program of ours, and a reason holds for the number of citations it was written for | `test_citation_scan.py` |

## Not done here

- The two changes in the core of `T-WASM-CORE-BENCH-FOLLOWUPS` need a quiet machine: v3.9.0.
- `T-CI-TESTROMS-LTO` and `T-CI-COVERAGE-SLOW` were settled before (v3.7.2, v3.8.2).
