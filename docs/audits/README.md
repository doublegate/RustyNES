# Audits

Four codebase audits drive the v2.7.x and v2.8.x lines
([ADR 0041](../adr/0041-hardware-release-is-v3.0.0.md)). Each report is kept here
**exactly as it was committed**, and each has a disposition ledger beside it that
records what was done with every finding.

| Scope | Report | Ledger | Acted on in |
| --- | --- | --- | --- |
| Core engine (`rustynes-core`/`-cpu`/`-ppu`/`-apu`/`-mappers`) | [`core-audit-report.md`](core-audit-report.md) | [`core-disposition.md`](core-disposition.md) | v2.7.x |
| Frontend, web, mobile, sandboxing | [`frontend-audit-report.md`](frontend-audit-report.md) | [`frontend-disposition.md`](frontend-disposition.md) | v2.7.x |
| Libretro core | [`libretro-audit-report.md`](libretro-audit-report.md) | [`libretro-disposition.md`](libretro-disposition.md) | v2.8.x |
| `RustyNES_MiSTer` RTL | [`rtl-audit-report.md`](rtl-audit-report.md) | [`rtl-disposition.md`](rtl-disposition.md) | v2.8.x |

## The v2.9.0 re-audit

v2.9.0 re-ran all four scopes against the tree the v2.7.x and v2.8.x lines left
(maintainer decision 2026-09-26: Claude subagents, one per scope, read-only).
Each agent re-verified every ledger row against the current code and then looked
for new defects. Their reports are committed beside the originals, verbatim
(except one trailing space the repository's whitespace hook trimmed), and each
ledger gains a **v2.9.0 re-audit** section.

| Scope | Report | Rows re-verified | Regressed | New findings |
| --- | --- | --- | --- | --- |
| Core | [`v2.9.0-core-reaudit.md`](v2.9.0-core-reaudit.md) | 39 | 0 | 8 (NC-01..NC-08) |
| Frontend | [`v2.9.0-frontend-reaudit.md`](v2.9.0-frontend-reaudit.md) | 51 | 0 | 9 (NF-01..NF-09) |
| Libretro | [`v2.9.0-libretro-reaudit.md`](v2.9.0-libretro-reaudit.md) | 23 | 0 | 10 (NL-01..NL-10) |
| RTL | [`v2.9.0-rtl-reaudit.md`](v2.9.0-rtl-reaudit.md) | 26 | 0 | 12 (NR-01..NR-12) |

Three more came from the release's own work rather than a report, and are in the
ledgers under their scope: a Power Cycle that erased the battery save (frontend),
TAStudio anchoring on the running game while exporting a power-on movie (frontend,
NF-10), and the off-die build's permanent reset under `bootcore=` (RTL, the
SuperStation One audit). Review of the release PRs found more; those are recorded
in the ledgers too, attributed to the review. The same caution applies to these reports as to the first four: each
claim was re-derived before it was acted on.

## The v2.9.2 full audit

A fifth report, added by the maintainer on 2026-09-27: one AI-written audit of
both repositories, 32 findings (AUD-01..AUD-32), kept exactly as supplied in
[`v2.9.2-full-audit-report.md`](v2.9.2-full-audit-report.md) (moved here from
`docs/full-audit-report.md`; the only change is the repository's whitespace hook
trimming a single-space line, line 1275). Every finding is triaged in
[`v2.9.2-full-audit-disposition.md`](v2.9.2-full-audit-disposition.md) under the
same rules as the others: a Rust defect is trusted once a test fails on it, and
every RTL claim and number is re-derived. The work is v2.9.2's
([plan](../../to-dos/archive/plans/v2.x/v2.9.2-candidate-plan.md)).

**Calibration, 2026-09-27.** This report read the Rust code well and the RTL
less well. The pattern held for the fifth time:

- **Rust:** 16 of 20 findings are real: all nine netplay, frontend and mobile
  findings, four of five core findings (AUD-04 removed at v2.9.8), and three
  of six libretro findings. The framing was often wrong even where the defect
  was real. AUD-01's overflow exists only on 32-bit, and its OOM does not exist
  at all. AUD-12's allocation is on the native heap, not the JVM heap. AUD-16's
  "the spec permits it" is contradicted by libretro.h. Two of its patches were
  a no-op at the cited location (AUD-10) or dropped a needed notice (AUD-13).
- **RTL and build:** 3 of 12 real. AUD-24, the NMI edge detector frozen
  during DMA, is the one design defect; the ladder had never exercised it.
  AUD-31 and AUD-32 are Makefile defects. Three claims were refuted outright,
  and the rest are design limits, board questions or framework conventions.
- **Its best result was indirect.** AUD-02's sweep found the same save-state
  RAM gap on nine boards the report never named (row AUD-02b).

## The v3.2.0 Round 2 audit

A sixth report, found on 2026-10-13 with an unpushed AI-agent branch
(`agy/perf_impr`, Antigravity with Codex workers): 61 findings across the core,
mappers, APU, PPU, netplay, frontend, mobile, libretro, security and the MiSTer
RTL, kept as supplied in
[`v3.2.0-round2-audit-report.md`](v3.2.0-round2-audit-report.md) under a header
that marks its self-certification ("clean-room", "certified", "100%
bit-accurate") as unverified. Unlike the others it arrived with its fixes
already applied, so its ledger,
[`v3.2.0-round2-audit-disposition.md`](v3.2.0-round2-audit-disposition.md),
records a verdict on each APPLIED CHANGE: KEPT (the change landed as written --
FIXED in the vocabulary below), FIXED (corrected in a named commit with a
failing test), REVERTED and REJECTED (closer to REJECTED FIX and REFUTED), and
the standard UNTRIAGED, DEFERRED and CHANGED, UNVERIFIED. The work is the
v3.2.0 consolidation's.

**Calibration, 2026-10-14.** The Rust findings were usually real and the
fixes often wrong in detail -- the pattern of every earlier report. Of the 43
applied changes the test suites caught two (the MMC5 IRQ through the
commercial-dump oracle, the FDS audio rounding through the dump coverage
sweep); reading each change against the code it replaced found the rest,
among them a 47% audio regression, open bus broken on two mappers, MMC3 bank
masking, a netplay message that was sent and never decoded, two threads
stepping one core, a heap cap that never fires, and FDS saves that changed a
game's identity. Two of its self-certifying claims were tested and are false.
The seven RTL findings, re-derived in simulation and synthesis, kept the RTL
lane's record: one real cost (the nametable is registers, not block RAM;
deferred), and six refuted, among them a second DC-blocker overflow, a
"clock-domain crossing" between two related, analysed clocks, and a latency
"miss" that was the project's own stress figure for a coincidence the
console never produces. The palette split one of them audited was measured
and adopted (-1,004 ALUTs).

## What these reports are

They were **written by an AI agent** (the Antigravity CLI, `agy`) and committed in
PR #544. They are useful and they are not authoritative. A report states a finding;
it does not establish one. Several of their recommendations also collide with
standing project rules, and the rules win.

**Calibration, 2026-09-22.** Before any release was planned around them, 26 of
their claims were read against the code:

- **Core, libretro and frontend are largely accurate at the cited lines.** The
  save-state panics, the missing battery-SRAM plumbing on five mappers, the MMC5,
  MMC1 and Namco 163 gaps, the dropped egui texture delta, the HD-pack PNG
  allocation, the missing Lua memory limit, the ignored libretro `_game`, the
  Zapper serialize-size growth and the unserialised `internal_data_bus` are all
  real.
- **The RTL report is the least reliable.** Its DC-blocker overflow and pulse-1
  sweep-mute defects are refuted, as is the DQM half of its SDRAM finding. Its
  resource table does not match the Quartus fit report (it claims 21,865 ALMs,
  394 M10K and 0 DSP; the fit says 23,013, 468 and 33). What held up: CKE raised
  with the first PRECHARGE, the arbiter byte-lane select, the unsynchronised reset,
  the MMC1 filter ordering (with its impact misdescribed), and the unconstrained
  SDRAM I/O pins.
- **Headline figures in the reports are stale in places.** For example, the core
  report says AccuracyCoin "141/141"; it has been 144/144 since v2.6.18. The
  ledgers correct such facts; the reports are not edited.

**Working rule:** trust a located Rust defect once a test fails on it; re-derive
every RTL claim and every number before acting.

## How the reports are used

**They are the working reference for every release from v2.7.0 to v3.0.0**, read alongside the plans in `to-dos/plans/` (maintainer instruction, 2026-09-23). A plan compresses each finding to a table cell; the report keeps the mechanism, the file and line locations, the failure scenario and a remediation sketch. Before triaging or fixing a finding, read its section in the report.

| Line | Reports |
| --- | --- |
| v2.7.x | [core](core-audit-report.md), [frontend](frontend-audit-report.md) |
| v2.8.x | [libretro](libretro-audit-report.md), [RTL](rtl-audit-report.md) |
| v2.9.x | all four: the v2.9.0 re-audit is diffed against them and their ledgers |

## How a finding is closed

Every finding goes **triage → pin red → fix → gate**:

1. **Triage** into the ledger with evidence: a file and line, or a command and
   its output.
2. **Pin** a test that fails on `main` first (unit test, fuzz case, test ROM,
   golden or co-simulation gate), and show it failing. The reports' "syntactically
   valid" snippets are treated as unverified suggestions.
3. **Fix** with the smallest correct change. A chip change updates its
   `docs/<subsystem>.md` in the same PR.
4. **Gate** with the full CI set, plus AccuracyCoin 144/144 and nestest 0-diff
   re-run, byte-identity on the goldens for any core or snapshot change, and the
   sibling ladder's `TOTAL:` line for any RTL change.

A fix that would break a standing rule is **escalated to the maintainer**, not
applied or dropped silently. The rules most likely to bite here are NEVER
LAUNDER, the performance adoption rule (byte-identical, plus the evidence-quality
bar in `scripts/perf/ab_check.sh`: a consistent, reproduced, clean gain on two
independent runs, adoptable even below 3%), off-by-default features, and the
ADR 0037 reference firewall.

## Verdicts

| Verdict | Meaning |
| --- | --- |
| CONFIRMED | The defect exists as described, with evidence. |
| PARTIAL | Part of the claim holds; the ledger says which part. |
| REFUTED | The code does not do what the finding says; evidence given. Closed. |
| NOT A DEFECT | Accurate description, but the behaviour is deliberate or correct. Closed. |
| REJECTED FIX | The defect is real but the recommended fix breaks a project rule; a different fix is recorded. |
| INVERTED | The two implementations disagree as the finding says, but the documentation shows the audited side is right and the other one wrong, so the fix lands on the other side (first used for R-3.5a, v2.8.2). |
| UNTRIAGED | Not yet read against the code. Nothing is planned on an untriaged finding. |
| FIXED | Closed by the PR in the ledger row, with the red-first test named. |
| CHANGED, UNVERIFIED | The code changed, but no gate on this machine can run it (first used for the Swift halves of AUD-10 and AUD-14, v2.9.2). Not FIXED until its named check -- a device-checklist row -- has run. |
| DEFERRED | Real, and decided for a later release; the row names who decided and when. |
| DECLINED | A real suggestion not taken; the row gives the reason. |

## The v3.8.0 feature survey

[`feature-uniqueness-survey-2026-12-20.md`](feature-uniqueness-survey-2026-12-20.md)
is not a code audit. It records which RustyNES features the public feature
documentation of other emulators shows no counterpart for, with every page read
and its URL, and it is the source of the list in
[`originality-and-provenance.md`](../originality-and-provenance.md) §4. It read
documentation only, never source, and it is a survey, not a certification.
