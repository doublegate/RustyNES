<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
# v3.8.4 ledger: building, testing, describing

Two read-only audits of v3.8.3 (`8e640e65`), each checked by the other's author, and what
became of every finding. Each was seen in the code before anything was changed, and the
"Test" fails on v3.8.3's version of the file. IDs: `CX-TO` is Codex's report on the tooling,
`AG-TO` Antigravity's, `AG+tooling 1` to `5` and `CX+tooling 1` to `6` what each added when it
checked the other's, in the order they are listed there. `CX-UN` and `AG-UN` are this
track's share of the reports on unfinished work, `CX-CH` and `AG-CH` of those on the changes
of v3.8.3. No frame, sample or bus cycle moves in any row.

## Releases

| Finding | Severity | Verdict | What became of it | Test |
| --- | --- | --- | --- | --- |
| `CX-TO-01`: a CI run of documents alone can publish untested code | high | real | A version without a tag runs everything on `main`, and Auto Release asks that run for a job that needs every gate | `test_release_run.py`, rule `release-evidence` |
| `CX-TO-05`, `AG+tooling 3`: a tag is never compared with the version of its commit | medium | real for a tag set by hand | Refused before `release.yml` makes a release and before `ios.yml` builds, which also names its runner image | `test_release_run.py` |
| `CX-TO-06`: two broken digests can agree | medium | real | One line for every ROM that git tracks, with a hash | `test_gate.py` |
| `CX-TO-14`: a crash of the training program reads as "not faster" | medium | real | A status of its own, which fails the job | `test_gate.py` |
| `AG+tooling 2`: training goes on without a ROM it should have | medium | real | It stops | tried by hand: exit 1 with the ROM moved away |
| `CX-CH-10`: the timing lets the sound pile up | low | real; what it does to the result is not measured | The sound is taken after each frame, for both builds | none |
| `AG-TO-08`, `AG-CH-08`, `CX-UN-14`, `AG-UN-11`, `T-CI-BOLT-PROFILE`: BOLT optimizes without a profile | low | real; that the frontend cannot run without a window is not | The job is removed: nothing used it, and its gates were off | none |
| `AG-TO-03`: Trunk fetches two tools without a checksum | medium | real, read in Trunk 0.22.3's source | Both are put where it looks first, checked, and a step shows that it fetched none | rule `download`; a build without a network |
| `CX-TO-09`: the homebrew action can test another program than it built | medium | real | cargo says where the program is, and that one is tested | `homebrew-ci-selftest.sh` |

## What the tools delete

| Finding | Severity | Verdict | What became of it | Test |
| --- | --- | --- | --- | --- |
| `CX-TO-02`: the handbook's builder empties folders that are not its own | medium | real, for a caller who names one | A mark in its own folders; any other with files is refused | `test_build_docs_site.py` |
| `CX-TO-03`: the ROM import removes a nested repository and stages any file | medium | real | Removed, with eight more scripts of one job each from 2026 | none |
| The same fault in `web_demo_selfbench.py`, found on the way | medium | real | Its lock file is the mark | `test_web_perf_tools.py` |
| `bless.sh` removes the pictures of every other checkout, found on the way | low | real | A folder of its own | none |

## What CI and the local gates run

| Finding | Severity | Verdict | What became of it | Test |
| --- | --- | --- | --- | --- |
| `CX-TO-07`, `AG-TO-01`: the local gates pass without a graphics driver, and never run the wasm core | medium | real | The setting and the runs are in both, and the parity check reads both | `test_workflow_audit.py` |
| `CX-TO-08`, `AG+tooling 1`: settings of the shell narrow or change the gates | medium | real | Left out, but for three | same |
| `CX-TO-10`, `AG+tooling 4`: two crates outside the workspace escape the dependency checks | low | real | Checked, in CI and locally. The licence check leaves the fuzz crate out: its engine's NCSA is not on the list, and the list is the maintainer's | none |
| `AG-TO-04`, `AG-TO-05`: a change of the CI's own files skips the jobs it changes | medium | real | The paths are complete | rule `trigger-path` |
| `CX+tooling 2`: checksums are counted, not matched | medium | real for the rule; no download was unchecked | Each check names its file, behind the download | `test_workflow_audit.py` |
| `CX-TO-11`, `CX+tooling 1`, `AG-TO-02`, `CX-UN-15`, `AG-UN-18`, `T-CI-API-COMPAT`: the API comparison misses a whole library, can compare a release with itself, and runs late | low to medium | real | All three, and a job of its own | `test_api_compat.py` |
| `CX-TO-12`: impossible means and a rounded limit | low | real | One rule for both gates, and the limit in full | `bench_relative_check-selftest.sh` |
| `AG-TO-07`: the commercial battery in the debug profile | low | half: the proposal would lose a test of `rustynes-mobile` and the overflow checks | Left as it is | none |
| `CX+tooling 5`: a stray file in `external/` counts as a corpus | low | real, and loud: the gate fails | Left as it is | none |
| `AG+tooling 5`, `AG-TO-09`: the changelog's own tests are not in the `prose` job | low | the stated case is refuted, `release_anchor_audit` asks for `[Unreleased]`. That a change of the changelog alone does not run the frontend's tests is so by decision (`LEFT_TO_PROSE`) | None | none |

## Tests

| Finding | Severity | Verdict | What became of it | Test |
| --- | --- | --- | --- | --- |
| `CX-TO-04`, `CX-CH-04`: a jam can be reset away, or come behind a result | low to medium | real for the `$6000` runners. The screen runners read a stopped machine on purpose | A jam comes first, in one place | `a_jam_just_before_the_reset_is_a_jam` |
| `CX-TO-13`: the reset comes after 99.8 ms, not 100 | low | real | Seven frames | `a_reset_comes_a_tenth_of_a_second_after_the_request` |
| `AG-TO-06`: the AccuracyCoin battery is run more often than needed | low | real for one run that asserts nothing | That one runs on request. The others stay: what sharing them saves is not measured | none |
| `CX+tooling 4`: a diagnosis setting of one test reaches the others | low | real, by hand only | `run_gates.sh` leaves it out | none |
| `AG-TO-10`, `CX+tooling 3`: versions compared as text, and a second chain never read | low | real | Numbers, and every chain | `every_chain_of_a_document_is_read_and_versions_are_numbers` |

## Documents and tickets

| Finding | Severity | Verdict | What became of it |
| --- | --- | --- | --- |
| `CX-TO-15`, `CX+tooling 6`, `AG-TO-11`: ROMs called CC0, MIT or public domain | low | real; some state no licence | The texts point to `tests/roms/LICENSES.md` |
| `AG-TO-12`: counts, editions and commands | low | real but for "16 sub-ROMs", which is right beside two images that hold them all | Corrected |
| `CX-UN-20`, `AG-UN-20`, `CX-UN-21`, `AG-UN-21`, `CX-UN-23`, `CX-UN-24`, `CX-UN-22`, `AG-UN-22`: done and listed as open | low | real, but for the merge queue and the next boards, which are open on purpose | Corrected; the comment in `nsf.rs` belongs to the core's track |
| `AG-UN-19`, `AG-UN-23`: promises without a ticket | low | half: the debugger adapter leaves writes out by decision (ADR 0049), and `docs/android.md` has its own limits | For the maintainer: which of the rest get a ticket |
| `T-CI-SCRIPT-POLISH` | low | each looked at | Ten points done (ROADMAP); the rest cannot happen with today's tree, or is cosmetic |

## Not done here

- Hosted runs: the new job, the changed workflows and the time of `api-compat` are known with
  the first run.
- `T-CI-BENCH-ZEN5-PLACEMENT`: done afterwards, on hosted runners. The cause is the memory
  dependence predictor, and the speed gate times copies on such a processor. No desktop Zen 5
  was tried.
