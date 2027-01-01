# Performance

**References:** `ref-docs/research-report.md` §Architecture options; `docs/scheduler.md` §Performance targets.

## Purpose

Set quantitative performance targets, identify expected hot paths, and lay out the profiling and optimization plan.

> **Naming.** The bus type was `LockstepBus` until v2.9.8 renamed it
> `SystemBus` (ADR 0042). The measurement records below keep the name under
> which each profile was taken; in a current profile the symbols read
> `<rustynes_core::bus::SystemBus as rustynes_cpu::bus::Bus>::...`.

<a id="where-it-stands-at-v380"></a>

<a id="where-it-stands-at-v381"></a>

<a id="where-it-stands-at-v382"></a>

## Where it stands at v3.8.3

![Blueprint of RustyNES performance at v3.8.0: frame cost from the v2.7.0 table (nestest 3.950 ms fast and 4.458 ms exact, flowing_palette 2.654 and 2.672 ms) against a 16.639 ms NTSC frame and the 10 ms CI ceiling; where a frame goes at v2.3.1 (PPU 52.1%, APU 18.7%, CPU 10.1%, bus 9.9%, std 6.7%, mappers 2.5%); the five measurement rules; v3.8.0 instructions +0.30% to +0.78%; the CI gates](images/performance/performance-blueprint.png)

*Blueprint drawn as SVG by the agy CLI from a fact sheet written from this page
(`images/performance/src/`), every label checked against it.*

**Frame cost.** No full re-baseline of absolute frame times has been taken since
the v2.7.0 core ([Current figures](#current-figures-and-a-correction-to-every-stock-bench-row-since-v223-2026-09-23),
i9-10850K, 2026-09-23): `nestest` 3.950 ms on the shipped fast dot path (4.458 ms
exact), `flowing_palette` 2.654 ms (2.672 ms exact), against an NTSC frame of
16.639 ms. Since then each release has been measured against the one before,
not in absolute time:

| Release | What was measured | Result | Section |
| --- | --- | --- | --- |
| v2.9.7 | the hardware A12 stream | about +1.9% on `nestest`, nothing reproducible on the palette workloads | [v2.9.7](#v297--the-cost-of-reporting-the-hardware-a12-stream-an-accuracy-fix-measured-and-accepted) |
| v3.7.4 | `ab_check.sh` against v3.7.3, twice | one reproduced ~2-3% slowdown on `flowing_palette` (general path), accepted | [v3.7.4 release cut](#v374-release-cut--ab_checksh-against-v373-twice-one-reproduced-2-3-regression-on-flowing_palette-general-path-accepted) |
| v3.7.5 | counters and timings against v3.7.4 | instructions +0.17% to +0.22%; the aligned Linux release binary 0% to 2.3% faster; an EPSM game costs about 1.2 ms more a frame | [v3.7.5 release cut](#v375-release-cut--the-whole-release-against-v374-gate-g6) |
| v3.8.0 | counters against v3.7.6, `ab_check.sh` four times | instructions +0.30% to +0.78% (four-screen RAM is most of it); no timing verdict, nothing slower than about 2% reproduces | [v3.8.0 release cut](#v380-release-cut--counters-against-v376-and-ab_checksh-four-times-no-verdict-nothing-slower-than-about-2-reproduces) |
| v3.8.0 | the release tree (`4439531c`): counters, 167 boards, cycles, `ab_check.sh` four times | the release cut's counts repeat (+0.30% to +0.78%; boards -0.61% to +1.20%, median +0.73%); no timing verdict, the host never got quiet | [v3.8.0 release tree](#v380-release-tree--the-counters-repeat-the-release-cut-cycles-and-ab_checksh-give-no-verdict-the-host-never-got-quiet) |
| v3.8.0 | the window's wait for the emulator lock (#799) | longest wait 20.1 s in v3.7.6 in fast-forward; one to four turns with the hand-over | [v3.8.0, #799](#v380--the-window-waits-for-the-emulator-lock-no-longer-799-decision-adopted) |
| v3.8.0 | `ab_check.sh` against v3.7.6, twice, on an idle host | `flowing_palette_fast` reproduces at +1.83% and +1.70%; no result on the other three | [v3.8.1 S4.14](#v381-s414-v380-against-v376-ab_checksh-twice-on-an-idle-host-t-perf-wallclock-380-decision-one-reproduced-slowdown) |
| v3.8.1 | two byte-identical core changes against their base commit, twice | `full_frame` 0.6% to 3.5% faster natively; the core alone 3.6% to 3.9% faster in WebAssembly under node; no difference a browser could show | [v3.8.1 hot paths](#v381-the-cores-hot-paths-for-the-browser-build-t-core-hotpath-v381-decision-two-adopted-seven-rejected) |
| v3.8.2 | the release against v3.8.1 on an idle machine, twice; ghost races in the real program | races hold 60 fps under load, where v3.8.1 fell to 54; the core as RetroArch runs it +0.4% to +2.4% time; in the desktop program an ordinary game costs the core 7% to 9% fewer instructions, one with an HD pack 7% to 8% more | [v3.8.2 release](#v382-release-against-v381) |
| v3.8.3 | the release's code against v3.8.2 on a quiet machine, twice; ghost races in the real program | races and plain play hold 60 fps, under load too; the core as RetroArch runs it +0.0% to +1.7% time; a turn of the desktop program -1.6% to +0.3% | [v3.8.3 release](#v383-release-against-v382) |

v3.8.1 as a whole has not been timed against v3.8.0 or v3.7.6; those are the
increments, not a sum. v3.8.2 is the first release since v3.7.5 that was timed as a whole
against the one before it on an idle machine; v3.8.3 is the second.

So the core's frame cost is the v2.7.0 figure plus a few percent of growth: about
4 ms a frame on that desktop, about a quarter of an NTSC frame.
The timings taken at the v3.8.0 release were all on a loaded host (load average 2.1 at
best), so they bound the change to a few percent rather than measure it; the
instruction counts are the load-free figure, and the per-crate criterion
benches, the other platforms and the #799 hand-over were not re-run for the
release ([what that section does not show](#v380-release-tree--the-counters-repeat-the-release-cut-cycles-and-ab_checksh-give-no-verdict-the-host-never-got-quiet)).

<picture><source media="(prefers-color-scheme: dark)" srcset="images/performance/counters-v380-dark.svg"><img src="images/performance/counters-v380-light.svg" alt="Grouped bar chart of user-mode instructions per frame, v3.7.6 against v3.8.0: nestest 49.38 to 49.53 million (+0.31%), flowing_palette 37.35 to 37.46 (+0.30%), nestest_fast 41.56 to 41.89 (+0.78%), flowing_palette_fast 37.27 to 37.40 (+0.34%), the EPSM notes ROM 48.38 to 48.55 (+0.34%)"></picture>

**What the targets mean now.** The [Targets](#targets) table is the design-phase
wish list. The ≤ 2 ms frame was never met and is not pursued at the cost of
accuracy; the gates that run are CI's absolute ceiling (10 ms a frame) and its
relative same-runner check (10%), described under
[Benchmarks](#benchmarks-criterion--landed-in-v090).

**The rules** (`docs/agents/conventions.md`):

- An optimization must leave every frame and sample byte-identical; the test-ROM
  battery and the goldens say so.
- It is adopted only when `scripts/perf/ab_check.sh` shows a reproduced gain
  with a clean order-bias control, in two independent runs.
- Profile before changing anything: `scripts/perf/frame_breakdown.sh` attributes
  time by source file, which the symbol profile cannot do under fat LTO
  ([v2.3.1](#v231--where-a-frame-actually-goes-and-why-the-symbol-profile-lies)).
- A rejected change is a result: its section and its number stay in this file.

<picture><source media="(prefers-color-scheme: dark)" srcset="images/performance/frame-breakdown-dark.svg"><img src="images/performance/frame-breakdown-light.svg" alt="Horizontal bar chart of where a frame went at v2.3.1 on nestest: PPU 52.1%, APU 18.7%, CPU 10.1%, bus and scheduler coupling 9.9%, standard library inlined at emulator call sites 6.7%, mappers 2.5%"></picture>

## How to measure

<!-- Diagram source: images/performance/measure-steps.mmd (both versions: python3 docs/images/render_mermaid.py) -->
<picture><source media="(prefers-color-scheme: dark)" srcset="images/performance/measure-steps-dark.svg"><img src="images/performance/measure-steps-light.svg" alt="How to measure: a question (is X slow, or would Y be faster?), profile first (frame_breakdown.sh, perf, counters), make one change; if the output is not byte-identical it is not an optimization; if it is, run ab_check.sh against the reference with its self-control and again independently; if both runs show a gain beyond the control, adopt it, otherwise reject it, recording the section and the number here either way"></picture>

- Instruction counts (`perf stat -e instructions:u`) do not depend on host load
  and settle "did the work grow"; timings answer "is it slower", and need a quiet
  host and the control.
- For a quick local look, Criterion baselines:
  `cargo bench -p rustynes-core --bench full_frame -- --save-baseline main`, then
  the same with `--baseline main` after the change.
- The benches select the dot path explicitly (`*_fast` is what ships).

## Index of the measurement records

Every `###` section below, sorted by version. "Decision" is the section's own
verdict; "Key number" is the figure its heading or summary gives (— where there
is none to quote without reading the section). A section a later one corrects is
noted; its text is left as recorded.

| Version | Section | Decision | Key number | Note |
| --- | --- | --- | --- | --- |
| v0.9.0 | [Benchmarks (criterion) — landed in v0.9.0](#benchmarks-criterion--landed-in-v090) | built | — |  |
| v1.4.0 | [v1.4.0 Workstream F — measure-first micro-opt pass (core)](#v140-workstream-f--measure-first-micro-opt-pass-core) | measured | — |  |
| v1.5.0 | [v1.5.0 "Lens" Workstream H — frontend pacing & audio-sync pass](#v150-lens-workstream-h--frontend-pacing--audio-sync-pass) | measured | — |  |
| v1.7.0 | [v1.7.0 "Forge" Workstream H7 — tier-1 perf (measure-first): no change adopted](#v170-forge-workstream-h7--tier-1-perf-measure-first-no-change-adopted) | no change | — |  |
| engine v2.0 | [Headline — `full_frame` (end-to-end `Nes::run_frame`, the whole scheduler)](#headline--full_frame-end-to-end-nesrun_frame-the-whole-scheduler) | finding (R1 against legacy) | +6.3% to +8.1% | absolute figures superseded by "Current figures" |
| engine v2.0 | [Scheduler-invariant controls (identical across both configs)](#scheduler-invariant-controls-identical-across-both-configs) | measured | — | figures from 2026-06-10, not re-taken |
| v2.0.1 | [v2.0.1 legacy-flag-cleanup PR — measure-first `full_frame` re-check: no change adopted](#v201-legacy-flag-cleanup-pr--measure-first-full_frame-re-check-no-change-adopted) | no change | — |  |
| v2.1.5 | [v2.1.5 — fat-LTO vs thin-LTO release-profile A/B (decision: retain fat)](#v215--fat-lto-vs-thin-lto-release-profile-ab-decision-retain-fat) | adopted (fat LTO kept) | — |  |
| v2.1.8 | [v2.1.8 "Performance" (A2) — software palette-index -> RGBA blitter (decision: keep scalar-`u32` default)](#v218-performance-a2--software-palette-index---rgba-blitter-decision-keep-scalar-u32-default) | no change (scalar default kept) | — |  |
| v2.1.8 | [v2.1.8 "Performance" (A4) — release wasm size/startup](#v218-performance-a4--release-wasm-sizestartup) | measured | — |  |
| v2.1.8 | [v2.1.8 "Performance" A1 — specialized visible-scanline fast dot path](#v218-performance-a1--specialized-visible-scanline-fast-dot-path) | adopted (the shipped fast dot path) | -11.3% |  |
| v2.2.3 | [v2.2.3 P4 — every-cycle bus cost `cpu_clock` (decision: no change adopted)](#v223-p4--every-cycle-bus-cost-cpu_clock-decision-no-change-adopted) | no change | — |  |
| v2.2.3 | [v2.2.3 P3 — `emit_pixel` bounds-check elision (decision: REJECTED, reverted)](#v223-p3--emit_pixel-bounds-check-elision-decision-rejected-reverted) | rejected | — |  |
| v2.2.3 | [v2.2.3 P2 — specialized idle-line dot path (decision: implemented, gated OFF)](#v223-p2--specialized-idle-line-dot-path-decision-implemented-gated-off) | implemented, gated off | — | re-measured by v2.3.1 G1 |
| v2.3.0 | [v2.3.0 P1 — per-dot sprite-eval / OAM-bus call cost (decision: ADOPTED)](#v230-p1--per-dot-sprite-eval--oam-bus-call-cost-decision-adopted) | adopted | — |  |
| v2.3.1 | [v2.3.1 — where a frame actually goes (and why the symbol profile lies)](#v231--where-a-frame-actually-goes-and-why-the-symbol-profile-lies) | finding | PPU 52.1%, APU 18.7% |  |
| v2.3.1 | [v2.3.1 G7/G8/G9/G10 — inline hints, typed indices, capability gate, adapter hoist (decision: all REJECTED)](#v231-g7g8g9g10--inline-hints-typed-indices-capability-gate-adapter-hoist-decision-all-rejected) | rejected | — |  |
| v2.3.1 | [v2.3.1 G4/G5/G6 — three "obvious waste" items, all ceiling-zero (decision: REJECTED)](#v231-g4g5g6--three-obvious-waste-items-all-ceiling-zero-decision-rejected) | rejected | — |  |
| v2.3.1 | [v2.3.1 G3 — sink dead per-dot derivations to their use site (decision: REJECTED, reverted)](#v231-g3--sink-dead-per-dot-derivations-to-their-use-site-decision-rejected-reverted) | rejected | — |  |
| v2.3.1 | [v2.3.1 G2 — `Ppu` field layout (decision: REJECTED — and it exposed a harness bug)](#v231-g2--ppu-field-layout-decision-rejected--and-it-exposed-a-harness-bug) | rejected | — |  |
| v2.3.1 | [v2.3.1 G1 — idle-line fast path, re-measured (decision: REJECTED again, stays default-OFF)](#v231-g1--idle-line-fast-path-re-measured-decision-rejected-again-stays-default-off) | rejected | — |  |
| v2.3.3 | [v2.3.3 F5 — run-ahead blows the frame budget at the shipped default (decision: FINDING, fix deferred)](#v233-f5--run-ahead-blows-the-frame-budget-at-the-shipped-default-decision-finding-fix-deferred) | finding | — |  |
| v2.3.3 | [v2.3.3 F0 — sizing the frontend items before building any of them](#v233-f0--sizing-the-frontend-items-before-building-any-of-them) | measured | — |  |
| v2.3.3 | [v2.3.3 F1 — dropped frames traced to presentation, not emulation (decision: root cause found; snapshot slimming REJECTED on frame-time grounds)](#v233-f1--dropped-frames-traced-to-presentation-not-emulation-decision-root-cause-found-snapshot-slimming-rejected-on-frame-time-grounds) | rejected | — |  |
| v2.3.3 | [v2.3.3 F3 — the judder is a produce-interval tail, and rewind causes it (root cause found)](#v233-f3--the-judder-is-a-produce-interval-tail-and-rewind-causes-it-root-cause-found) | finding | — |  |
| v2.3.3 | [v2.3.3 F2 — display-synchronised pacing, generalised (decision: ADOPTED)](#v233-f2--display-synchronised-pacing-generalised-decision-adopted) | adopted | — |  |
| v2.3.3 | [v2.3.3 F4 — sourcing the refresh from the compositor (decision: redraw-interval measurement REJECTED and removed; `wp_presentation` ADOPTED)](#v233-f4--sourcing-the-refresh-from-the-compositor-decision-redraw-interval-measurement-rejected-and-removed-wp_presentation-adopted) | adopted and rejected | — |  |
| v2.3.3 | [v2.3.3 F6 — refresh-counted produce phase + run-ahead hysteresis (decision: PARTIAL; the reported symptom is NOT fixed)](#v233-f6--refresh-counted-produce-phase--run-ahead-hysteresis-decision-partial-the-reported-symptom-is-not-fixed) | partial | — |  |
| v2.3.3 | [v2.3.3 F7 — the display-sync occlusion watchdog was unreachable (decision: FIXED)](#v233-f7--the-display-sync-occlusion-watchdog-was-unreachable-decision-fixed) | fixed | — |  |
| v2.3.3 | [v2.3.3 F8 — splitting render WORK from vblank WAIT (decision: ADOPTED, instrument only)](#v233-f8--splitting-render-work-from-vblank-wait-decision-adopted-instrument-only) | adopted | — |  |
| v2.3.3 | [v2.3.3 F9 — re-arm the redraw before the present (decision: REJECTED, reverted)](#v233-f9--re-arm-the-redraw-before-the-present-decision-rejected-reverted) | rejected | — |  |
| v2.3.3 | [v2.3.3 F10 — two named suspects, both refuted; a ragged present cadence found instead (decision: MEASUREMENT; no fix proposed)](#v233-f10--two-named-suspects-both-refuted-a-ragged-present-cadence-found-instead-decision-measurement-no-fix-proposed) | measured | — |  |
| v2.3.3 | [v2.3.3 F11 — the display misses 4.6% of refreshes (decision: MEASURED, in the right unit at last)](#v233-f11--the-display-misses-46-of-refreshes-decision-measured-in-the-right-unit-at-last) | measured | 4.6% |  |
| v2.3.3 | [v2.3.3 F12 — the mechanism, found: winit-thread lock contention (decision: ROOT CAUSE IDENTIFIED; fix deferred to its own change)](#v233-f12--the-mechanism-found-winit-thread-lock-contention-decision-root-cause-identified-fix-deferred-to-its-own-change) | finding | — | its display reading retracted by F14 |
| v2.3.3 | [v2.3.3 F13 — the redraw-path lock acquisition, removed (decision: ADOPTED on its own merits; the shudder outcome is UNRESOLVED)](#v233-f13--the-redraw-path-lock-acquisition-removed-decision-adopted-on-its-own-merits-the-shudder-outcome-is-unresolved) | adopted | — | its outcome metric corrected by F14 |
| v2.3.3 | [v2.3.3 F14 — the display metric was measuring the producer (F12 and F13 corrected)](#v233-f14--the-display-metric-was-measuring-the-producer-f12-and-f13-corrected) | finding (corrects F12, F13) | — |  |
| v2.3.3 | [v2.3.3 F16 — a silent wall-clock fallback, and a counter nobody read](#v233-f16--a-silent-wall-clock-fallback-and-a-counter-nobody-read) | finding | — |  |
| v2.3.3 | [v2.3.3 F17 — the between-session spread is emulation budget margin](#v233-f17--the-between-session-spread-is-emulation-budget-margin) | finding | — |  |
| v2.3.3 | [v2.3.3 F19 — slim restore for run-ahead (decision: REJECTED, not implemented)](#v233-f19--slim-restore-for-run-ahead-decision-rejected-not-implemented) | rejected | — |  |
| v2.3.3 | [v2.3.3 F15 — the trigger is late, not the emulator](#v233-f15--the-trigger-is-late-not-the-emulator) | finding | — |  |
| v2.3.3 | [v2.3.3 F18 — run-ahead's cost is the frames, and depth 3 throttles itself](#v233-f18--run-aheads-cost-is-the-frames-and-depth-3-throttles-itself) | finding | — |  |
| v2.3.3 | [v2.3.3 F21 — the run-ahead throttle: lower, and one step at a time (ADOPTED)](#v233-f21--the-run-ahead-throttle-lower-and-one-step-at-a-time-adopted) | adopted | — |  |
| v2.3.3 | [v2.3.3 F27 — the throttle was pacing itself against a fifth of a window (ADOPTED)](#v233-f27--the-throttle-was-pacing-itself-against-a-fifth-of-a-window-adopted) | adopted | — |  |
| v2.3.3 | [v2.3.3 F28 — the engage arm computes instead of waiting (ADOPTED; one arm REJECTED)](#v233-f28--the-engage-arm-computes-instead-of-waiting-adopted-one-arm-rejected) | adopted and rejected | — |  |
| v2.3.5 | [v2.3.5 C0 — the APU had no throughput instrument (BUILT)](#v235-c0--the-apu-had-no-throughput-instrument-built) | built | — |  |
| v2.3.5 | [v2.3.5 C1 — the default-configuration APU mix (decision: ADOPTED, with an unexplained magnitude)](#v235-c1--the-default-configuration-apu-mix-decision-adopted-with-an-unexplained-magnitude) | adopted | — |  |
| v2.3.6 | [Workstream D (the APU at 18.7% of frame time) — CLOSED, v2.3.6](#workstream-d-the-apu-at-187-of-frame-time--closed-v236) | closed | 18.7% |  |
| v2.3.6 | [v2.3.6 D1 + D6 — DMC-idle fast path and length-reload early-out (decision: REJECTED, reverted)](#v236-d1--d6--dmc-idle-fast-path-and-length-reload-early-out-decision-rejected-reverted) | rejected | — |  |
| v2.3.6 | [v2.3.6 D3 — caching the C1 fast-path gain predicate (decision: REJECTED, reverted)](#v236-d3--caching-the-c1-fast-path-gain-predicate-decision-rejected-reverted) | rejected | — |  |
| v2.3.7 | [v2.3.7 C2 — the cost a default-OFF feature charged the default path (three findings, all REJECTED-then-fixed)](#v237-c2--the-cost-a-default-off-feature-charged-the-default-path-three-findings-all-rejected-then-fixed) | rejected | — |  |
| v2.7.0 | [Current figures, and a correction to every stock-bench row since v2.2.3 (2026-09-23)](#current-figures-and-a-correction-to-every-stock-bench-row-since-v223-2026-09-23) | finding (the bench correction) | nestest_fast 3.950 ms, exact 4.458 ms |  |
| v2.7.5 | [v2.7.5 — the core audit's performance proposals (decision: one ADOPTED, the rest REJECTED)](#v275--the-core-audits-performance-proposals-decision-one-adopted-the-rest-rejected) | adopted and rejected | — |  |
| v2.7.6 | [v2.7.6 — the six v2.7.5 deletions measured one at a time (decision: all REJECTED as performance; IMP-06 kept as an assertion)](#v276--the-six-v275-deletions-measured-one-at-a-time-decision-all-rejected-as-performance-imp-06-kept-as-an-assertion) | rejected | — |  |
| v2.8.0 | [v2.8.0 — the libretro core built with `panic = "unwind"` (decision: ADOPTED; the cost is ~0.1% of instructions)](#v280--the-libretro-core-built-with-panic--unwind-decision-adopted-the-cost-is-01-of-instructions) | adopted | ~0.1% |  |
| v2.8.1 | [v2.8.1 — the libretro audit's three performance proposals (decision: all REJECTED; one premise refuted)](#v281--the-libretro-audits-three-performance-proposals-decision-all-rejected-one-premise-refuted) | rejected | — |  |
| v2.9.0 | [v2.9.0 — the Vs. `DualSystem` serialize (libretro re-audit NL-09; decision: NOT CHANGED, measured, handed to the core)](#v290--the-vs-dualsystem-serialize-libretro-re-audit-nl-09-decision-not-changed-measured-handed-to-the-core) | no change | — |  |
| v2.9.1 | [v2.9.1 — the Vs. `DualSystem` serialize, adopted; and `ab_check.sh` compared the reference with itself](#v291--the-vs-dualsystem-serialize-adopted-and-ab_checksh-compared-the-reference-with-itself) | adopted | — |  |
| v2.9.1 | [v2.9.1 — the code-mode rejections, re-measured with the fixed tool](#v291--the-code-mode-rejections-re-measured-with-the-fixed-tool) | measured | — |  |
| v2.9.3 | [v2.9.3 — frame pacing after the wgpu 29 -> 30 move (#570): presents are now even](#v293--frame-pacing-after-the-wgpu-29---30-move-570-presents-are-now-even) | finding | — |  |
| v2.9.7 | [v2.9.7 — the cost of reporting the hardware A12 stream (an accuracy fix, measured and accepted)](#v297--the-cost-of-reporting-the-hardware-a12-stream-an-accuracy-fix-measured-and-accepted) | accepted (an accuracy fix) | about +1.9% on nestest |  |
| v2.9.8 | [v2.9.8 — removing the /NMI edge detector, measured](#v298--removing-the-nmi-edge-detector-measured) | measured | — |  |
| v2.9.8 | [v2.9.8 campaign — the leads the broken tool measured, re-measured](#v298-campaign--the-leads-the-broken-tool-measured-re-measured) | measured | — |  |
| v2.9.8 | [v2.9.8 — pacing coverage: 60 Hz, Fifo, and run-ahead (the configurations v2.9.3 left unmeasured)](#v298--pacing-coverage-60-hz-fifo-and-run-ahead-the-configurations-v293-left-unmeasured) | measured | — |  |
| v2.9.9 | [v2.9.9 campaign — the leads, measured (one adopted)](#v299-campaign--the-leads-measured-one-adopted) | adopted | — |  |
| v3.2.0 | [v3.2.0 APU — an imported 47% regression, bisected; the import's APU changes adopted without it](#v320-apu--an-imported-47-regression-bisected-the-imports-apu-changes-adopted-without-it) | adopted | 47% |  |
| v3.2.0 | [v3.2.0 import — the rest of the branch's speed-ups, measured against the tree it joined](#v320-import--the-rest-of-the-branchs-speed-ups-measured-against-the-tree-it-joined) | measured | — |  |
| v3.3.0 | [v3.3.0 — the mapper-read drift is code placement (`T-PERF-MAPPER-READ-DRIFT` closed)](#v330--the-mapper-read-drift-is-code-placement-t-perf-mapper-read-drift-closed) | closed | — |  |
| v3.3.0 | [v3.3.0 — the Round 2 CPU and bus candidates (CORE-R2-03, CORE-R2-05: rejected)](#v330--the-round-2-cpu-and-bus-candidates-core-r2-03-core-r2-05-rejected) | rejected | — |  |
| v3.4.0 | [v3.4.0 — the egui 0.36 -> 0.37 move: no pacing or frame-time change resolvable on a contended host](#v340--the-egui-036---037-move-no-pacing-or-frame-time-change-resolvable-on-a-contended-host) | no verdict | — |  |
| v3.7.0 | [CPU-target comparison (v3.7.0, 2026-11-08): no build is faster](#cpu-target-comparison-v370-2026-11-08-no-build-is-faster) | no change (no build is faster) | — |  |
| v3.7.4 | [v3.7.4 release cut — `ab_check.sh` against v3.7.3, twice (one reproduced ~2-3% regression on `flowing_palette`, general path; accepted)](#v374-release-cut--ab_checksh-against-v373-twice-one-reproduced-2-3-regression-on-flowing_palette-general-path-accepted) | accepted | ~2-3% on flowing_palette |  |
| v3.7.4 | [v3.7.4 wave 3D — the PAL OAM refresh hook, the C4 NMI poll and the open-bus option (instruction counts; `ab_check.sh` deferred to the cut)](#v374-wave-3d--the-pal-oam-refresh-hook-the-c4-nmi-poll-and-the-open-bus-option-instruction-counts-ab_checksh-deferred-to-the-cut) | measured | — |  |
| v3.7.5 | [v3.7.5 release code alignment — 64-byte functions and 32-byte jump targets in the Linux x86-64 release binary (decision: ADOPTED, release workflow only)](#v375-release-code-alignment--64-byte-functions-and-32-byte-jump-targets-in-the-linux-x86-64-release-binary-decision-adopted-release-workflow-only) | adopted | — |  |
| v3.7.5 | [v3.7.5 D5 — the EPSM's per-cycle hook, and what code placement does to `flowing_palette`](#v375-d5--the-epsms-per-cycle-hook-and-what-code-placement-does-to-flowing_palette) | measured | — |  |
| v3.7.5 | [v3.7.5 D1 — the EPSM's FM unit: no added work for ordinary games](#v375-d1--the-epsms-fm-unit-no-added-work-for-ordinary-games) | measured | — |  |
| v3.7.5 | [v3.7.5 D6 — mixing the EPSM: where the check goes](#v375-d6--mixing-the-epsm-where-the-check-goes) | measured | — |  |
| v3.7.5 | [v3.7.5 release cut — the whole release against v3.7.4 (gate G6)](#v375-release-cut--the-whole-release-against-v374-gate-g6) | accepted | +0.17% to +0.22% instructions; EPSM games about 1.2 ms a frame |  |
| v3.8.0 | [v3.8.0 release tree — the counters repeat the release cut; cycles and `ab_check.sh` give no verdict (the host never got quiet)](#v380-release-tree--the-counters-repeat-the-release-cut-cycles-and-ab_checksh-give-no-verdict-the-host-never-got-quiet) | no verdict; accepted | +0.30% to +0.78% instructions; boards median +0.73% | repeats the release cut on `4439531c` |
| v3.8.0 | [v3.8.0 release cut — counters against v3.7.6, and `ab_check.sh` four times (no verdict; nothing slower than about 2% reproduces)](#v380-release-cut--counters-against-v376-and-ab_checksh-four-times-no-verdict-nothing-slower-than-about-2-reproduces) | no verdict; accepted | +0.30% to +0.78% instructions |  |
| v3.8.0 | [v3.8.0 — the window waits for the emulator lock no longer (#799, decision: ADOPTED)](#v380--the-window-waits-for-the-emulator-lock-no-longer-799-decision-adopted) | adopted | longest wait 20.1 s -> 1 to 4 turns |  |
| v3.8.1 | [v3.8.1 — the web demo in the browser (T-WEB-PERF, decision: FINDING, no code change)](#v381-the-web-demo-in-the-browser-t-web-perf-decision-finding-no-code-change) | finding | core 78.7% of the main thread; renderer 1.55-1.74x native CPU per frame (core alone about 1.22-1.37x) | all under load 22-49 |
| v3.8.1 | [v3.8.1 — Firefox (T-WEB-FIREFOX-SLOW, decision: FINDING, the slow Firefox is Playwright's build)](#v381-firefox-t-web-firefox-slow-decision-finding-the-slow-firefox-is-playwrights-build) | finding | Mozilla Firefox 162 58.7-60.7 emulated Hz; Playwright's 148 build 15.9-24.8 (no Ion for WebAssembly, and 3x slower than baseline-only even so); core 12.8 against 62.5 ms a frame | all under load 14-28 |
| v3.8.1 | [v3.8.1 — the core's hot paths, for the browser build (T-CORE-HOTPATH-V381, decision: two ADOPTED, seven REJECTED)](#v381-the-cores-hot-paths-for-the-browser-build-t-core-hotpath-v381-decision-two-adopted-seven-rejected) | two adopted | the core under V8 3.6-3.9% faster a frame; native `full_frame` 0.6-3.5% faster; `debug-hooks` costs 4.2-5.0% of the shipped build's instructions | idle host (load 0.7-2.2 at start) |
| v3.8.1 | [v3.8.1 — web Run-Ahead 1 against 0 on an idle host (T-WEB-IDLE-BASELINE, decision: the default stays 1)](#v381-web-run-ahead-1-against-0-on-an-idle-host-t-web-idle-baseline-decision-default-stays-1) | **corrected in v3.8.2** | 60 Hz emulated, 119 Hz presented; both builds were the same program, as the browser has no run-ahead | load 1.4-3.0 |
| v3.8.1 | [v3.8.1 S4.14 — v3.8.0 against v3.7.6 (T-PERF-WALLCLOCK-380, decision: one reproduced slowdown)](#v381-s414-v380-against-v376-ab_checksh-twice-on-an-idle-host-t-perf-wallclock-380-decision-one-reproduced-slowdown) | measured | `flowing_palette_fast` 1.1-1.8% slower; the other three flip sign | load 1.85-2.16 |
| v3.8.2 | [v3.8.2 release — against v3.8.1 on an idle machine (races, frames, instructions, the browser)](#v382-release-against-v381) | races PASS; `-ocimfs 300` rejected; three web tickets closed | races 60.1 fps under load (v3.8.1: 53.6 to 54.4); `core` +0.4% to +2.4% time; the desktop's core work -7% to -9%, with an HD pack +7% to +8% | load under 1.5 before each step |
| v3.8.2 | [v3.8.2 S3.8 — what rewind and the history viewer cost (instruction counts)](#v382-s38-what-rewind-and-the-history-viewer-cost-instruction-counts) | adopted | a ring pop -48%, a whole rewind step -0.35% / -1.35%, a history anchor without its thumbnail | counts, not time |
| v3.8.2 | [v3.8.2 S3.9 — HD packs: one picture for each frame, and a third of its cost (instruction counts)](#v382-s39-hd-packs-one-picture-for-each-frame) | adopted | a composite -70%, with a content condition -74%; no composite for a redraw with nothing new | counts, not time |
| v3.8.2 | [v3.8.2 S3.10 — the EPSM reads its registers when they change (instruction counts)](#v382-s310-the-epsm-reads-its-registers-when-they-change) | adopted | a frame of an EPSM game -18.6%, output identical | counts, not time |
| v3.8.2 | [v3.8.2 S3.11 — the browser frame, without what the desktop stopped doing (instruction counts)](#v382-s311-the-browser-frame) | adopted | 0.30 M instructions and two buffers a frame | too small to see in a browser at load 9-12 |
| v3.8.2 | [v3.8.2 S3.12 — where the shipped program spends its frame (a profile, and what followed)](#v382-s312-where-the-shipped-program-spends-its-frame) | finding, two adopted | the core is 99.8% or more of a turn; Namco 163 -2.5%; an HD picture is uploaded once | counts, not time |
| — | [Performance-pass optimization landings (core micro-opts)](#performance-pass-optimization-landings-core-micro-opts) | adopted | — |  |

## Targets

> **These are DESIGN-PHASE targets, written before the cycle-accurate core
> existed — they are aspirations, not gates.** The frame-cost row in particular
> was never met and is knowingly accepted: the implemented core measures
> **~3.95 ms** (`nes_run_frame_nestest_fast`) on the shipped fast dot path and
> **~2.65 ms** (`nes_run_frame_flowing_palette_fast`, a rendering-disabled
> control: the fast path's guard bails, so it never enters that path), and
> ~4.46 / ~2.67 ms on the exact path, on a 2020 desktop (i9-10850K; see
> "Current figures" below, measured 2026-09-23). The gate that
> actually runs in CI is the **relative, same-runner regression check** (§CI
> gate), not this table. Do not treat ≤ 2 ms as a goal to optimize toward by
> trading away accuracy — the dominant costs are work the accuracy model
> requires (APU BLEP synthesis in `cpu_clock`; the per-dot loop in `Ppu::tick`),
> and the obvious levers were measured and **rejected** (v2.2.3 P3/P4 below).

| Metric | Target (aspirational) | Stretch |
|--------|--------|---------|
| Frame cost (NTSC, headless core) | ≤ 2 ms on 2018-era x86_64 (Skylake) — **not met; ~3.95 ms accepted** | ≤ 1 ms |
| Frame cost (full frontend) | ≤ 5 ms | ≤ 3 ms |
| Cold-start to first frame | ≤ 100 ms | ≤ 50 ms |
| Save state size (uncompressed) | ≤ 64 KB typical | — |
| Save state save/load latency | ≤ 1 ms | ≤ 0.2 ms |
| Rewind buffer (60s @ 60 fps) | ≤ 32 MB | ≤ 16 MB |
| Audio underrun rate | 0 under normal operation | — |

NTSC frame is 16.639 ms (60.0988 Hz); PAL is 19.997 ms (50.007 Hz). Even the
conservative target leaves >65% budget for the OS + browser tab + other apps the
user is running.

## Measured baselines (engine v2.0 line — R1 master clock vs. legacy)

> **Engine-lineage note.** The benchmark version markers in this file
> (`v2.0.x`, `v2.8.0`) are anchors for the internal engine development line that
> produced RustyNES v1.0.0, not RustyNES releases of their own (the current
> release is v3.8.0); these are the numbers for the technology it shipped then.
>
> **Engine v2.0.1:** the legacy integer-lockstep scheduler was removed; R1 is the only
> path. The A/B below was measured during the engine's v2.0 line and is kept as the historical
> rationale for that removal — the R1 numbers remain current; the legacy column
> is no longer reproducible. See [`docs/benchmarks.md`](benchmarks.md).

The headline measurement is the A/B between the two v2.0.0 scheduler
configurations. The full, reproducible record — methodology, host, derived
real-time factors, all benches — lives in
**[`docs/benchmarks.md`](benchmarks.md)**; this section is the summary.

Numbers from `cargo bench` on the development host (Intel Core i9-10850K @
3.6 GHz, CachyOS Linux, `powersave` governor, Rust 1.86, release profile
`opt-level = 3 lto = "fat" codegen-units = 1 panic = "abort"`), captured
2026-06-10. (This repo's `[profile.release]` has always been `lto = "fat"` —
see "fat-LTO vs thin-LTO release-profile A/B" below for the measured rationale.) They are **hardware-specific**; replicate on your machine before
treating any delta as a regression, and trust the *deltas* (same host,
back-to-back Criterion baselines) over the absolute ms figures (~±3% host noise
on a shared desktop). The benches live under `crates/*/benches/` and are wired
via `[[bench]] harness = false`.

### Current figures, and a correction to every stock-bench row since v2.2.3 (2026-09-23)

**The latest full table: the v2.7.0 core, i9-10850K, Criterion 3 s warm-up /
10 s measurement, each dot path selected explicitly.** It is historical as
absolute numbers: v2.9.7's A12 change added about 1.9% on the `nestest`
workloads and nothing reproducible on the palette ones (see
[its section](#v297--the-cost-of-reporting-the-hardware-a12-stream-an-accuracy-fix-measured-and-accepted)
for the A/B against v2.9.6). No full re-baseline has been taken since.

| Workload | Exact dot path (`nes_run_frame_*`) | Fast dot path, **shipped** (`*_fast`) | Δ |
|---|---|---|---|
| `nestest` (rendering enabled) | 4.458 ms (3.73× realtime) | **3.950 ms** (4.21× realtime) | −11.4% |
| `flowing_palette` (rendering disabled) | 2.672 ms (6.23× realtime) | **2.654 ms** (6.27× realtime) | −0.7% (neutral) |

The −11.4% reproduces the −11.3% recorded when the fast path landed (v2.1.8
A1 below), and `flowing_palette` staying neutral is that section's
guard-bail control behaving as designed.

**The correction.** v2.2.3 P1 made the fast dot path the PPU's default
(`fast_dotloop: true` in the constructor, commit `2db927c7`, 2026-07-23). The
stock `full_frame` benches never selected a path, so from that commit until
2026-09-23 **they measured the fast path too**: each stock/`*_fast` pair
measured the same routine (3.936 vs 3.937 ms for nestest on one run), and every
figure recorded below for `nes_run_frame_nestest` or
`nes_run_frame_flowing_palette` after P1 -- including rows labelled "exact
path" -- is a fast-path figure. That covers v2.2.3 P3 (measured after P1, as its
own text says) and every section from v2.3.1 on: the v2.3.1 gate
calibration, v2.3.1 G1, v2.3.5 C1, and v2.3.6 D1/D6 and D3. The ordering of
v2.2.3 P2 relative to P1 is not established. Those rows are left as recorded,
because they are the record; this paragraph is how to read them. None of their
conclusions depended on the exact-path figure: each decision rested on the
`*_fast` rows, which were always the shipped configuration.

The benches now call `set_fast_dotloop` explicitly for both pairs, so a future
default change cannot repeat this. The CI relative gate
(`scripts/bench_relative_check.sh`) watches the `*_fast` pair -- the shipped
configuration, and the one that measures the same routine on both sides of
this change -- and the absolute ceiling (`scripts/bench_regression_check.sh`)
covers all four.

<a id="headline--full_frame-end-to-end-nesrun_frame-the-whole-scheduler"></a>

### Headline — `full_frame` (end-to-end `Nes::run_frame`, the whole scheduler)

| Workload | Legacy (integer-lockstep) | R1 (default, master clock) | Δ |
|---|---|---|---|
| `nes_run_frame_nestest`        | 3.62 ms (4.59× realtime, 276 fps) | 3.92 ms (4.25× realtime, 255 fps) | **+8.14%** |
| `nes_run_frame_flowing_palette`| 2.34 ms (7.12× realtime, 428 fps) | 2.49 ms (6.69× realtime, 402 fps) | **+6.32%** |

**R1 trades ~6–8% headless frame time for the move from 94.24% → 100.00%
AccuracyCoin** (the +5.76-point accuracy gain). Both configs clear the 16.639 ms
NTSC wall by 4.25–7.1× even on this 2020 desktop. The realtime/fps figures are
against the NTSC deadline; legacy is reachable via `--no-default-features`.

> **v2.0.3 — 2-cycle-ALE PPU-fetch model promoted to default (ADR 0030).** Making
> each background VRAM access a genuine two-dot transaction (an ALE-drive dot + a
> multiplexed-bus splice on the read dot, replacing the whole-dot fetch) is now the
> only PPU fetch path. It costs **~10% over the R1 baseline**: `nes_run_frame_nestest`
> is now **~4.15 ms/frame (~4× realtime)** vs the ~3.77 ms R1 figure above. Accepted
> as the cost of AccuracyCoin **141/141** (both the "ALE + Read" `$0491` and "Hybrid
> Addresses" `$0492` PPU tests now pass on the shipped default). Still ~4× under the
> NTSC wall. This is the current headless-frame baseline for the default build.

The +6–8% is **bus-side, not the CPU core** — in isolation the R1 CPU cycle
loop is *faster*:

| Bench | Legacy | R1 substrate (`mc-r1-substrate`) | Δ |
|---|---|---|---|
| `cpu_throughput::cpu_nop_step_x1000` | 1.08 µs | 0.70 µs | **−34.6%** |

R1's run-to-timestamp model batches `master_clock` advancement instead of a
per-cycle `on_cpu_cycle` callback. Since the core gets cheaper yet the frame
gets dearer, the full +6–8% comes from `LockstepBus::run_ppu_to` (master-clock
PPU catch-up) + `unified_dma_cycle` (per-cycle unified-DMA dispatch) — the
accuracy machinery, doing its job.

### Scheduler-invariant controls (identical across both configs)

| Bench | Crate | Measured | Notes |
|-------|-------|----------|-------|
| `ppu_throughput::ppu_tick_one_frame` | `rustynes-ppu` | ~497 µs per NTSC frame (89,342 dots) | Synthetic `PpuBus` returns 0xA5 for every read. PPU dot loop alone ≈ 33× realtime. |
| `mapper_dispatch::cpu_read` (NROM)   | `rustynes-mappers` | ~1.67 µs per 1024 reads | Real ROMs through `parse()`. |
| `mapper_dispatch::cpu_read` (MMC1)   | `rustynes-mappers` | ~1.51 µs per 1024 reads | Serial 5-write protocol overhead. |
| `mapper_dispatch::cpu_read` (MMC3)   | `rustynes-mappers` | ~1.51 µs per 1024 reads | A12 filter is on the write path; reads are cheap. |
| `mapper_dispatch::cpu_read` (MMC5)   | `rustynes-mappers` | ~2.28 µs per 1024 reads | Most expensive: ExRAM mode + multiple bank slots dispatched in the read path. |
| `mapper_dispatch::cpu_read` (M34)    | `rustynes-mappers` | ~1.57 µs per 1024 reads | BNROM/NINA-001 variant detection. |
| `mapper_dispatch::cpu_read` (FME-7)  | `rustynes-mappers` | ~2.78 µs per 1024 reads | Per-CPU-cycle IRQ counter tick. |
| `spectral::blip_square_wave_0_1s_ntsc` | `rustynes-apu`   | ~611 µs per 0.1 s NTSC audio (~179k samples) | BLEP synthesis ≈ 164× realtime; ~3.4 ns/sample. |
| `spectral::blip_silence_0_1s_ntsc`     | `rustynes-apu`   | ~593 µs | Drain-path baseline. |

> **What two of these rows did not measure (v3.8.2, S3.4).** `mapper_dispatch`
> was described as reading `$4020-$FFFF`. Its 1,024 reads, eleven bytes apart from
> `$4020`, end at `$6C15`: 742 of them hit the register space and 282 PRG-RAM,
> and none ROM, which is what a game reads most. `ppu_tick_one_frame` never turned
> rendering on, so no background or sprite was ever fetched, shifted or drawn.
> Both keep their names and their numbers, here and in every later table. New
> beside them: `mapper_dispatch_prg_rom_read` (about 256 reads in each 8 KiB
> window from `$8000`), and `ppu_tick_one_frame_rendering` and
> `ppu_tick_one_frame_rendering_fast` (background and 64 sprites, through the
> general and the fast dot path). Each prints what it reached (reads per window,
> each of which must return more than one value; background and sprite pixels
> drawn, 30,720 and 2,048) and panics at zero. That check paid for itself while it
> was written: an MMC5 powers on with PRG-RAM at `$8000-$DFFF`, so the obvious
> version of its row read no ROM either, and a PPU without a CPU never leaves the
> span in which it ignores `$2001`, so the obvious rendering row drew nothing.
> No times for the new rows yet: they want a quiet host.

The mapper-dispatch spread (~1.5 µs NROM → ~2.78 µs FME-7) is the evidence for
the D1 ADR on `Box<dyn Mapper>` vs. monomorphized `MapperEnum`: even the dearest
mapper is well under 1% of frame cost, so dynamic dispatch is not the
bottleneck (ADR-0001). Real frontend cost is additionally gated by wgpu
submission and cpal callback scheduling, both within the 5 ms full-frontend
target.

> Historical note: the prior v0.9.0/v1.6.0 baselines (≈2.06 ms nestest,
> ≈0.86 µs NROM) were captured on a different host (Ryzen 9) and predate the R1
> scheduler. The absolute drift vs. the numbers above is host/toolchain, not a
> branch regression; see `docs/benchmarks.md` §6.

## Hot paths (expected)

Based on architectural reasoning + cross-validation with TetaNES profiling notes (`ref-docs/research-report.md` §State of the art):

1. **PPU `tick()`** — called 89,342 times per NTSC frame (262 × 341). Each call updates loopy registers, performs at most one memory fetch, and conditionally emits one pixel.
2. **CPU `tick()`** — called ~29,780 times per NTSC frame. Most cycles are simple state updates; instruction-boundary cycles do interrupt polling.
3. **APU sample emission** — called per sample (44,100/s or 48,000/s). The blip_buf-style step convolution is O(kernel width).
4. **Mapper `cpu_read/write` and `ppu_read/write`** — called once per CPU/PPU memory access. Trait dispatch overhead is the concern.

## Optimization plan

### Always-on

- **Inlining**: mark hot functions `#[inline]`; let the compiler decide on `#[inline(always)]` only after profiling shows benefit.
- **No unnecessary allocation in the hot loop**: framebuffer is a fixed `[u8; 256*240*4]`; OAM is fixed-size; nothing in `tick()` paths calls `Vec::push` or `Box::new`.
- **Branch-free pixel composition** where it pays: BG vs sprite priority can be computed with masks rather than branches.
- **Cargo profile**: `[profile.release] opt-level = 3, lto = "fat", codegen-units = 1, panic = "abort"` for the frontend binary; library crates honor the workspace profile. The `lto = "fat"` + `codegen-units = 1` choice is measured, not assumed — see "fat-LTO vs thin-LTO release-profile A/B" below for the byte-identical +8–21% win that justifies it.

### Profile-guided

After Phase 2 (CPU + basic PPU working), run:

```bash
cargo build --release --profile bench
perf record --call-graph dwarf -- ./target/release/rustynes [headless 600 frames]
perf report --stdio | head -50
```

Top 5 hot functions get a focused optimization pass. Specifically watch:

- Mapper trait dispatch — if it appears in top 3, switch from `Box<dyn Mapper>` to a `MapperEnum` with all implemented mappers as variants.
- Cycle-counting overflow checks — `opt-level = 2` in dev keeps them; release strips them. Verify no UB introduced.

<a id="benchmarks-criterion--landed-in-v090"></a>

### Benchmarks (criterion) — landed in v0.9.0

- `crates/rustynes-cpu/benches/cpu_throughput.rs` — NOP `Cpu::step` x1000 latency.
- `crates/rustynes-ppu/benches/ppu_throughput.rs` — `Ppu::tick` x 89,342 dots (one NTSC frame), with rendering off and, since v3.8.2, on.
- `crates/rustynes-mappers/benches/mapper_dispatch.rs` — `Box<dyn Mapper>::cpu_read` x1024 across NROM / MMC1 / MMC3 / MMC5 / M34 / FME-7, over the registers and PRG-RAM and, since v3.8.2, over PRG-ROM.
- `crates/rustynes-core/benches/full_frame.rs` — end-to-end `Nes::run_frame` on `nestest.nes` (`nes_run_frame_nestest`) and the CC0 `flowing_palette.nes` (`nes_run_frame_flowing_palette`, added v1.6.0), a rendering-disabled control; since 2026-09-23 each also has a `*_fast` twin that selects the shipped fast dot path explicitly ("Current figures" above).

See **"Measured baselines"** and **"Current figures"** above for the values, or
[`docs/benchmarks.md`](benchmarks.md) for the full reproducible record.

**CI regression gates.** The `bench` job in `.github/workflows/ci.yml` runs
**two** gates, deliberately different in kind. Both are FULL-run only (merge /
release), not per-PR-push.

1. **Absolute ceiling** (`scripts/bench_regression_check.sh`, v1.6.0) — fails if
   headless frame production exceeds a wall-clock ceiling (default 10 ms — 60%
   of the 16.67 ms NTSC deadline). Deliberately generous, and never flaky: it
   protects the property that matters — headless production stays comfortably
   real-time.

2. **Relative same-runner A/B** (`scripts/bench_relative_check.sh`, v2.2.3 P6) —
   builds the **base commit and HEAD**, each into a target directory of its own,
   benches them back to back on the same runner, and fails if HEAD is more than
   `BENCH_MAX_REGRESSION_PCT` (default 10%) slower.

   **What both gates build (v3.8.2, S3.2).** Until then they built the core with
   its default features, which only the libretro core and the headless tools run.
   The absolute gate now builds it twice, the second time with `hd-pack` and
   `debug-hooks`, as the desktop and mobile apps do. The relative gate, and
   `scripts/perf/ab_check.sh` without an option, compare three sets:

   | Set | Bench | Features | Rows |
   | --- | --- | --- | --- |
   | `core` | `rustynes-core/full_frame` | default | `nestest`, `flowing_palette` |
   | `shipped` | the same | `hd-pack,debug-hooks` | the same |
   | `frontend` | `rustynes-frontend/frame_turn` | `full` | a turn of the emulation thread plain, with run-ahead 1, in a race with a ghost; the ghost's own thread |

   A race row by itself would miss the ghost: since
   [ADR 0056](adr/0056-a-ghost-runs-on-its-own-thread.md) its console is not on the
   thread the row times, and a worker that slows down costs a turn nothing until
   it can no longer keep up. So `race_ghost_block` times the worker, from the start
   of a race to its first confirmed block. The frontend rows print how many turns
   were what their name says and panic at none. The CI gate builds that set
   without LTO, to stay within an hour; `ab_check.sh` uses the release profile.
   `BENCH_SETS` and `--set` pick sets.

   **The per-pixel record for HD packs (v3.8.3, `T-BENCH-SHIPPED-TELEMETRY`).** The
   programs switch it off while nothing reads it, and since v3.8.3 the `shipped` rows do
   too. In v3.8.2 they left it on, and so were the cost of a game with an HD pack
   ([the release's figures](#v382-release-against-v381)). A row of its own,
   `nestest_fast_hd`, has it on. Both builds are timed by the **newer** commit's bench
   program, so that a change of what a row measures is not read as a change of speed; a
   base too old for it is timed by its own, and rows it lacks are named, not passed over.

   **The same code is not timed (v3.8.2, `T-CI-BENCH-IDENTICAL-CODE`).** The CI
   gate failed #840 for `core`'s `flowing_palette`: +74.2%, and +58.7% on the
   repeat, at 4 to 5% noise, on an AMD EPYC 9V45. The branch changed no file the
   core's bench compiles, and the same code had read +0.11% on a Xeon 8370C. The
   two binaries differ all the same, because each holds the path it was built at.
   So the gate first compares the files a set is built from (its package, the
   packages of this repository it depends on, what their sources include, the test
   ROMs, `Cargo.toml`, `Cargo.lock` and the toolchain pin) and leaves out a set
   with no difference, with a note. What it cannot read, it times. Checked against
   that branch: `core` and `shipped` are left out, `frontend` (26 files) is timed.
   A change to one core file can still meet the same effect on that processor.
   Count the instructions of both builds then: different counts are the change,
   while equal ones point to placement without proving it, because one
   instruction (`rep movsb`) can copy more bytes. `cycles:u` in interleaved
   pairs settles it (`docs/agents/perf-and-panels.md`).

   **What it was (2026-12-28, `T-CI-BENCH-ZEN5-PLACEMENT`).** The merge of v3.8.2
   failed the same row by +140%, and +124% on the repeat, on the same processor,
   with a new version number as the only difference. On that processor the speed
   belongs to the *copy* of the program. 32 copies of one binary, byte for byte the
   same, were timed in turn, three rounds: 12 took about 2.2 ms a frame in every
   round and 20 took 3.2 to 5.1 ms. A copy keeps its physical pages in the page
   cache from one process to the next, which is why a repeat repeats the fault. Two
   EPYC 9V74 and a Xeon 6975P-C showed no such copies. The gate no longer counts
   the workspace's own version as a change.

   **Which part of the processor (2027-01-01, `T-CI-BENCH-ZEN5-PLACEMENT`).** The
   memory dependence predictor. A load that follows a store whose address is not yet
   known can wait for it or go ahead and be thrown away if it was wrong, and the
   predictor remembers which loads have to wait. Probes on hosted EPYC 9V45 machines
   changed one thing at a time, always with the same bytes (7 of 59 job runs met that
   processor):

   | what was changed | result |
   | --- | --- |
   | speculative store bypass switched off (bit 2 of MSR `0x48`, which Linux calls SSBD) | every slow copy tried runs at full speed, one on each of two machines and all three of a third: 4.85 to 2.05 ms, 4.39 to 2.06, 3.13 to 1.91. Switched back on, the last one took 3.13 ms again. A fast copy hardly changes (at most 1.91 to 2.08) |
   | two of the program's 1,290 read-only pages in a fast copy replaced by a slow copy's | slow: 1.9 to 3.0 ms. Both pages are PPU code. A second machine named the same two, a third one of them |
   | all read-only pages of a slow copy replaced by a fast copy's | fast |
   | those two pages on other physical pages that agree with the slow ones in the low 0 to 14 bits of the page number | slow in 0 to 3 of 8 processes whatever the number of bits, so it is no cache or table that low address bits choose |
   | virtual addresses random or fixed | no difference |
   | copies written in one piece, so in physical order | 60 of 60 fast on three machines; but 2 of 12 slow on a `tmpfs` with huge pages, so a larger page size does not end it |
   | every read-only page on a physical page whose number has the published hash (below) of the slow copy's | 11 of 20 processes above 2.0 ms, three of them above 2.4; with the fast copy's hashes 2 of 20, with any hash 1 of 20 |

   Why it goes with the copy: on Zen 3, 4 and 5 the predictor finds a load by a hash of
   the *physical* address of the instruction, twelve bits, each the parity of address bits
   twelve apart (Liu et al., "SSBench: Automated Characterization of Memory Dependence
   Predictors on Modern CPUs", 2026, table II). Two loads on different pages that
   meet on one entry teach it opposite things, and which loads meet is settled by the
   pages the file was given. A small program that looks for such pairs of loads agrees: on
   the 9V45, 94 of the 102 it found had one of four values as the difference of that hash,
   where chance gives each value about once in 4,096. Intel's predictor uses the low
   bits of the *virtual* address, which no copy changes: on a Xeon 6975P-C the same
   program found the nine low bits which that paper gives for newer Intel cores.

   **What is not known.** The hash alone does not settle it: pages with the slow copy's
   hashes were slow more often, not always (last row of the table), so something else
   counts too, and it was not found. The hosted machines give no performance counters, so
   the thrown-away or waiting loads were not counted, and which two loads meet was
   not worked out. No desktop Zen 5 was tried. That paper measured the same hash on
   a Ryzen 9 9950X, which makes the same effect likely there and does not show it. EPYC
   7763 and 9V74 (Zen 3 and 4) have such a predictor too, and no copy of this program was
   slow on them (48 and 64 copies).

   **Copies decide (v3.8.3, completed in v3.8.4).** A row that is too slow in both A/Bs
   is timed on six fresh copies of each program (`BENCH_COPIES`), in turn, and the slowest
   copy of each is left out, so that one that was disturbed decides nothing (with two or
   three copies all of them count). Where the copies of each program agree within the limit,
   their medians are compared. Where they do not, the three fastest copies of each stand
   for it, if they are no further apart than a third of the limit: a meeting in the predictor
   makes a copy slower than its program, never faster. A slow-down, a speed-up or no
   agreement is believed only after 24 copies of each (`BENCH_COPIES_MAX`), because six can
   all be unlucky. For the same reason a pass needs twelve of each on a Zen 5 and wherever
   copies differ. If the three fastest still do not agree, the row fails if every copy of
   the newer program is slower than every copy of the older by more than the limit, and
   has NO VERDICT otherwise, with a warning on the run. **The job is green then, and that is not
   a pass**: run it again until it lands on another machine, or count instructions.

   On a Zen 5 one file of each cannot be compared at all: the older program's copy can be
   the slow one, and then a slow-down reads as a speed-up. So there the A/Bs are left out
   and copies decide on every row (`BENCH_BY_COPIES`; the log says so).

   Tried on the `shipped` rows of one EPYC 9V45 and one Xeon 6975P-C, three times each: code
   that is the same passed every time, and a loop of about 0.4 ms in every frame failed
   every time (+12% to +20% by row on the 9V45, where copies of one program were up to 133%
   apart; +10% to +17% on the Xeon). With the builds, a pass of that set took about four
   minutes on the 9V45 and a failure nine. That was before a pass needed twelve copies, which
   adds about two; no reading of a slowed program in those runs was within the limit after
   any batch, so the change could not have let one pass.

   **The longest it can take there.** All three sets with 24 copies of each program in every row
   are 9 rows and 432 timings. One took 3.3 s on the 9V45, and 5.5 s is the most a row of the
   longer A/B took on a Xeon 6973P-C, so 24 to 40 minutes. What comes before it, builds
   included, took 12 minutes on that Xeon. Together 36 to 52 minutes, of the 90 the job
   has. That is worked out and was not run. The copies of one row are on disk together and are
   deleted after it: 48 files of at most 11 MB (`frame_turn`; `full_frame` has 6), 0.5 GB.

   **The risk that is left.** The older program's copies can all be slow ones, and then a
   slowed program looks the same. How often was calculated, not counted: 20,000 draws from
   the copies timed on EPYC 9V45 machines, 32 of one program (20 slow, mostly 4.1 to 5.1 ms
   against 2.2) and 120 of another (13 slow, 3.3 to 5.4). A program made 15% slower passed

   | passes after | 20 of 32 copies slow | 13 of 120 copies slow |
   | --- | --- | --- |
   | 6 copies of each | 0.035% | 0.5% |
   | 12 (the rule) | 0.025% | 0.005% |
   | 24 | 0 of 20,000 | 0 of 20,000 |

   Made 20% slower it passed 0 times in 20,000 after 12. The same code failed in 0.005% at most,
   and had no verdict in about 1.2% where most copies are slow. The draws take the copies as
   independent and the slow-down as the same in each.

   What this does not see: a change that makes such meetings more likely and the program no
   slower otherwise.

   On every other processor one kind of row is judged more strictly: if it failed the first A/B
   and was too noisy to judge on the rerun, copies that disagree are more of the same noise,
   so the first failure stands and the job is red. A row that was slow on the rerun alone is
   asked for its copies too. Without copies (`BENCH_COPIES=0`) a row that was slow in both A/Bs
   fails, and so does one that was slow and whose rerun was too noisy; one that was slow on
   the rerun alone passes with a warning, or has no verdict if the first A/B was too noisy
   there. Every row has its own state, the header of `scripts/bench_relative_check.sh` has the
   whole table, and the self-test walks it.

   **Until v3.8.2 it compared the base with itself.** Both commits were built
   into one target directory. Cargo names a workspace member's files by its path
   within the workspace, which is the same in both checkouts, and judges them by
   their time, and the base's worktree is always the newer: the head's build
   finished in 0.09 s without compiling, and its "head" was the base's binary
   (same SHA-256, with the base worktree's path inside). A sleep of 3 ms planted
   in every frame read +1.25% and passed; a head that did not compile at all
   passed as well. Read every verdict of this gate from v2.2.3 to v3.8.1 as void,
   passes and failures alike. With the fix the same planted sleep reads
   +73% and +111% and fails. Before it times anything the gate now checks that
   each binary carries the path of its own checkout and that the two differ, and
   exits 1 if not. (`ab_check.sh` had the same fault and was fixed at v2.9.1.)

<a id="v231--where-a-frame-actually-goes-and-why-the-symbol-profile-lies"></a>

### v2.3.1 — where a frame actually goes (and why the symbol profile lies)

`scripts/perf/frame_breakdown.sh` profiles `frame_probe` and buckets samples by
**source file**, which follows inlined code back to the crate that wrote it.
Measured on nestest, 1500 frames at 1500 Hz, quiet host:

| subsystem | % of frame | top source files |
| --- | ---: | --- |
| PPU (`rustynes-ppu`) | **52.1%** | `ppu.rs` 51.7% |
| APU (`rustynes-apu`) | **18.7%** | `apu.rs` 8.4%, `frame_counter.rs` 2.1%, `blip.rs` 2.1% |
| CPU (`rustynes-cpu`) | 10.1% | `cpu.rs` 9.4%, `status.rs` 0.7% |
| Bus / scheduler coupling | 9.9% | `bus.rs` 9.9% |
| std inlined at emulator call sites | 6.7% | `range.rs` 1.9%, `uint_macros.rs` 1.6% |
| Mappers | 2.5% | `m000_nrom.rs` 1.4%, `mapper.rs` 0.8% |

**The symbol-level profile does not contain the APU at all.** Under
`lto = "fat"` + `codegen-units = 1` the APU is inlined wholesale into
`<LockstepBus as Bus>::cpu_clock`, so `perf report --no-children` shows
`Ppu::tick` 31%, `cpu_clock` 18%, `emit_pixel` 10% — and **zero**
`rustynes_apu::` symbols at any percent limit. Roughly **a fifth of the frame is
attributed to the wrong subsystem** by the naive view. `perf report --inline`
does not help: measured, it produces output byte-identical to the non-inline
report, because those frames are not recoverable as call frames.

This corrects the working figure used when the v2.3.x campaign was scoped
("PPU ~53%, CPU+bus ~39%"): the PPU share holds, but the CPU+bus share is really
CPU 10% + APU 19% + coupling 10%, and the CPU proper is a third of what it
appeared to be. Note this does *not* reopen §P4 — that experiment measured the
one remaining APU lever at a **≤1.9% ceiling** and its conclusion stands. The APU
being large and the APU being *reducible* are different claims; only the first is
established here.

`std inlined at emulator call sites` is real emulator work whose source path
belongs to the standard library. It is reported as its own line rather than
redistributed proportionally, which would invent precision the data does not
contain.

Source attribution needs DWARF, which `[profile.release]` does not emit, so the
script rebuilds the probe with `CARGO_PROFILE_RELEASE_DEBUG=2`. Debuginfo does
not change codegen, and the script prints the probe's own frame cost so that
assumption is checkable against a stock release build rather than asserted.

**Why gate 2 exists.** The ceiling answers "is the emulator still real-time?",
not "did this change make it worse". On the ~4 ms/frame the core actually runs
at, a change could get **2.5x slower and still pass** — the gate would sleep
through it. That is a real hole, not a hypothetical: this repo's own history has
a 10% swing (the v2.1.8 fast dot path) that the ceiling would not have noticed
in either direction.

**Why a percentage gate is sound now when v1.6.0 judged it too flaky.** That
judgement was right about *cross-run* comparison — this run's number against a
figure recorded on another machine — where hosted runners differ by tens of
percent. Gate 2 never does that. It compares two builds measured back to back on
one runner, so runner-to-runner variance is common-mode and cancels. This is the
identical technique `pgo.yml` has relied on since v1.2.0 for its >3% promotion
bar, and the measured back-to-back noise floor is **±0.7%** (§P2, where an
identical configuration benched against its own baseline reported "no change" on
all four workloads, p > 0.05). The 10% default is nonetheless far above that: a
CI runner is noisier than a quiet desktop, and this gate's job is to catch the
gross regression the ceiling misses, not to adjudicate a 2% micro-optimization.

The base commit is benched in a **throwaway git worktree**, never via
`git checkout` — the gate must not touch the working tree it runs in. It
**skips with exit 0** (rather than inventing a verdict) when no base commit is
resolvable: a shallow clone, a root commit, a brand-new branch whose
`github.event.before` is all-zeros, or a `workflow_dispatch` with no base at
all. The job checks out with `fetch-depth: 0` precisely so the normal case does
*not* skip.

#### v2.3.1 — the gate declines to conclude on a contended host

The common-mode cancellation above holds only while the two back-to-back runs
see a comparable machine. On a contended host they do not, and the delta stops
measuring the code. **v2.3.0 P1 is the worked example: profiled on a busy
machine it read +2%; re-measured quiet, the same commit was −5.13%.** The number
was not merely imprecise — it had the wrong sign.

The gate therefore reads criterion's own artifacts (`sample.json` +
`tukey.json`) for both runs and reports two figures per bench:

- **robust CV** — `1.4826 × MAD / median`. This is the **trigger**. Unlike
  stddev it is not itself dragged around by the outliers being measured, so it
  stays a usable yardstick on exactly the contended runs that matter.
- **outlier %** — criterion's own "Found N outliers among M measurements",
  recovered as a number. Reported as evidence only, deliberately **not** the
  trigger.

**Outlier % looks like the obvious signal and is a trap.** Criterion's fences
are IQR-derived, so a benchmark whose bulk is unusually *tight* flags a large
outlier fraction from tiny absolute excursions. Measured against this repo's own
saved baselines while building the gate:

| bench | outliers | robust CV |
| --- | --- | --- |
| `nes_run_frame_flowing_palette_fast` | **30.0%** | **0.19%** |
| `nes_run_frame_nestest` | 20.0% | 0.58% |
| `nes_run_frame_flowing_palette` | 6.0% | 1.18% |
| `nes_run_frame_nestest_fast` | **0.0%** | **2.79%** |

The two signals do not merely disagree, they invert: the run with the most
outliers is the quietest in the set, and the run with none is the noisiest.
Gating on outlier % would have refused a verdict on the best measurement here.

The CV threshold is derived, not picked: a gate cannot adjudicate an effect it
cannot resolve, so the host counts as contended once `3 × CV` exceeds
`BENCH_MAX_REGRESSION_PCT` — once the noise band is wide enough to swallow the
very regression being tested for. At the default 10% limit that is a **3.33%**
CV, overridable via `BENCH_MAX_NOISE_CV_PCT`.

When contended the gate emits **NO VERDICT** (exit 0, loudly) rather than a pass
or a fail. A clean delta on a noisy host is not evidence that nothing regressed,
any more than a dirty one is evidence that something did — reporting either
would be manufacturing a conclusion from data that cannot support one. The one
exception: a delta beyond **3× the measured CV** still FAILs, because contention
inflates a measurement but does not invent a 40% one. Gate 1's absolute ceiling
applies throughout, so declining never leaves a branch ungated.

For an ad-hoc local comparison, criterion baselines directly:

```bash
cargo bench -p rustynes-core --bench full_frame -- --save-baseline main
# ... make changes ...
cargo bench -p rustynes-core --bench full_frame -- --baseline main
```

or run the CI gate itself against any base:

```bash
scripts/bench_relative_check.sh HEAD~1
BENCH_MAX_REGRESSION_PCT=5 scripts/bench_relative_check.sh origin/main
```

Per the v1.6.0 gap-analysis plan §5, do **not** monomorphize `Box<dyn Mapper>`
to chase dispatch cost — the `mapper_dispatch` benches above measure it at <1%
of frame cost; a profile must contradict that first (ADR 0001).

### Performance-pass optimization landings (core micro-opts)

- **Mapper capability flags** (`Mapper::caps() -> MapperCaps`, cached on the
  bus): the per-CPU-cycle fan-out (`notify_cpu_cycle` / `mix_audio` /
  `notify_frame_event` / `irq_pending` — up to 4 virtual calls × ~30 k
  cycles/frame) is skipped on boards whose hooks are the default no-ops.
  Contract is mechanical (a flag is `false` only when the method is not
  overridden — skipping a no-op is provably byte-identical), pinned by
  `mapper::caps_tests` + the full oracle gauntlet. Measured: **−4.0%**
  (nestest) / **−10.1%** (flowing_palette) full-frame time. This addresses
  the per-cycle dispatch population ADR-0001's `cpu_read` benches never
  measured, without monomorphizing anything.

<a id="v201-legacy-flag-cleanup-pr--measure-first-full_frame-re-check-no-change-adopted"></a>

### v2.0.1 legacy-flag-cleanup PR — measure-first `full_frame` re-check: no change adopted

Re-measured `cargo bench -p rustynes-core` (`full_frame`, the end-to-end
`Nes::run_frame` scheduler bench) after the `mc-r1-dmc-abort-probe` diagnostic
removal, to confirm the removal is neutral and to satisfy the standing
measure-first gate before any micro-opt. Development host (Intel Core i9-10850K),
release profile, criterion medians:

| Workload | v2.0.1 `full_frame` median | vs. 16.639 ms NTSC budget | vs. ≤ 2 ms core target |
|---|---|---|---|
| `nes_run_frame_nestest`         | **3.77 ms** | 4.42× realtime (~23% of budget) | above (as documented for the R1 master clock) |
| `nes_run_frame_flowing_palette` | **2.26 ms** | 7.37× realtime (~14% of budget) | ~13% over |

Both clear the hard 16.639 ms NTSC real-time deadline by 4.4–7.4× and are within
noise of the documented R1 baseline (3.92 / 2.49 ms) — the probe removal changed
nothing measurable (as expected: the flag was default-off, so the shipped build
never compiled it in). The `nestest` figure sits above the aspirational ≤ 2 ms
core stretch target, unchanged from and consistent with the R1 master-clock trade
already recorded in "Measured baselines" above (R1 buys +5.76 AccuracyCoin points
for ~6–8% frame time; ADR 0001 / ADR 0029).

**No optimization was adopted.** Per the standing contract (v1.7.0 H7, above):
adopt a micro-opt only on a **> 3% Criterion-stable + byte-identical** bar, and
the core has already had multiple measure-first passes (v1.4.0 F, v1.5.0 H,
v1.7.0 H7) that exhausted the neutral-win candidates. This PR is a flag-cleanup,
not a perf pass; the number is recorded as the honest current baseline and to
prove the removal is neutral, not to justify a speculative change that would risk
byte-identity for a marginal gain.

<a id="v218-performance-a2--software-palette-index---rgba-blitter-decision-keep-scalar-u32-default"></a>

### v2.1.8 "Performance" (A2) — software palette-index -> RGBA blitter (decision: keep scalar-`u32` default)

A2 adds a frontend-only, reusable software blitter
(`crates/rustynes-frontend/src/gfx_blit.rs`) that reconstructs the RGBA frame
from the PPU's palette-index framebuffer (`&[u16]`, `(emphasis << 6) | colour`)
through the same 512-entry LUT the core emits with — so its output is
**byte-identical to `Ppu::framebuffer` by construction** (asserted by
`scalar_matches_core_lut_contract` against `build_rgba_lut`). The A2 brief called
for vectorizing this conversion with portable SIMD; the honest, measure-first
result is that it is **memory-bandwidth bound and does not vectorize
profitably**.

Method: the Criterion bench `benches/gfx_blit.rs` converts a full 256x240 frame
whose indices sweep the entire `0..512` LUT domain, comparing three
byte-identical paths — the naive per-pixel `[u8; 4]` `copy_from_slice`
(`copy4`, the shape `emit_pixel` uses), a tight scalar-`u32` gather+store, and
the `wide::u32x8` portable-SIMD path (scalar 8-wide gather + one 256-bit store).
Run on the same host as the fat-LTO A/B below (Intel Core i9-10850K, CachyOS,
Rust 1.96, release + fat-LTO bench profile, `--warm-up-time 1 --measurement-time
3`). Criterion medians:

| Path | median | throughput | vs `copy4` (Δ time, + = slower) |
|---|---|---|---|
| `copy4` (scalar reference) | 12.003 µs | 19.07 GiB/s | — |
| `u32` (scalar gather+store) | 12.034 µs | 19.02 GiB/s | **+0.3%** (within noise) |
| `simd` (`wide::u32x8`) | 12.225 µs | 18.72 GiB/s | **+1.8%** (measurably *slower*) |

All three land at ~12 µs / ~19 GiB/s — which is the single-thread DRAM
bandwidth ceiling of this host, the tell-tale signature of a memory-bound
kernel. The conversion is a **table gather** (`out[i] = lut[idx[i]]`), and no
stable-target portable SIMD has a hardware gather, so the load side stays scalar
and SIMD only widens the store; the store was never the bottleneck, so the
`wide` path is not just within noise but marginally slower (non-overlapping CIs,
~1.8% over the scalar reference — the extra shuffle/pack around a store that
`copy4`/`u32` already lower to a single move).

**Decision: the `blit` dispatcher stays scalar-`u32` on every target.** No path
clears the project's **> 3% Criterion-stable + byte-identical** adoption bar, so
the memory-bound hot loop keeps the simplest reference-equivalent form. The SIMD
variants (`blit_simd` via `wide` on desktop, `blit_simd_wasm` via
`core::arch::wasm32` `v128` under `+simd128` on wasm, both with the scalar
fallback) are implemented, **byte-identical** (guarded by
`simd_equals_scalar_byte_identical`, which asserts each target's SIMD path
byte-for-byte against the scalar reference over the full corpus for both the
composite and an RGB LUT), and remain directly callable — they are the requested
deliverable and a ready building block, just not the default because the
measurement did not justify displacing scalar. **Determinism unaffected:** the
core and its golden vectors are untouched — AccuracyCoin **141/141**,
`visual_regression` byte-identical (the shipped on-screen frame path stays
GPU-resident and does not route through this module). This is the frontend
counterpart to the "measure, don't assume" discipline the fat-LTO A/B below
applies to the release profile: there the measurement *cleared* the bar and the
choice was retained; here it *did not*, and the SIMD path is provided-but-not-adopted.

<a id="v218-performance-a4--release-wasm-sizestartup"></a>

### v2.1.8 "Performance" (A4) — release wasm size/startup

The release wasm build now runs `wasm-opt -O4` (Binaryen's aggressive speed
pipeline, SIMD + bulk-memory preserved) instead of trunk's default `-Oz`,
selected via `data-wasm-opt="4"` in `crates/rustynes-frontend/web/index.html`.
`-O4` optimizes for runtime speed (the per-frame emulator hot loop) rather than
raw size; the wasm-opt pass still shrinks the wasm-bindgen output **12.7 MiB ->
11.1 MiB raw** (~13%), and the shippable bundle lands well inside the 5 MiB gzip
budget enforced by `scripts/wasm_size_budget.sh` + the CI `web` gate. Measured on
the real `trunk build --release` artifact:

| Asset | raw | gzip | brotli |
|---|---|---|---|
| `rustynes-frontend-*_bg.wasm` | 11.61 MB | 4.16 MB | 2.97 MB |
| `rustynes-frontend-*.js` (glue) | 168.7 KB | 25.7 KB | 21.3 KB |
| `sw.js` | 3.5 KB | 1.5 KB | 1.2 KB |
| **TOTAL** | 11.78 MB | **3.99 MiB** | 2.85 MiB |

**gzip total 3.99 MiB vs the 5.00 MiB budget — PASS, 1.01 MiB headroom.** Startup
uses streaming instantiation (trunk's loader calls `WebAssembly.instantiateStreaming`;
`sw.js` serves cached responses with the `application/wasm` content-type
preserved, so a warm PWA cache still streams). On code-splitting: the two heavy
optional features are already out of the wasm bundle by construction —
`scripting` (mlua) and `hd-pack` are `cfg(not(target_arch = "wasm32"))`-only, and
the lightweight `wasm-canvas` embed is the existing feature-flag split; single-
cdylib dynamic-`import()` splitting is not supported by the pinned trunk
toolchain (documented in `docs/frontend.md`).

<a id="v215--fat-lto-vs-thin-lto-release-profile-ab-decision-retain-fat"></a>

### v2.1.5 — fat-LTO vs thin-LTO release-profile A/B (decision: retain fat)

`[profile.release]` ships `lto = "fat"` + `codegen-units = 1` (see the "Cargo
profile" bullet above and `Cargo.toml`). That has been the profile since the
v1.0.0 engine transplant, but the choice had never been backed by an in-repo
A/B on the current core — and the historical caption at the top of this file
even mis-stated it as `thin`. This pass measures the difference the shipped
profile actually buys, against the standing **> 3% Criterion-stable +
byte-identical** adoption bar.

Method: with `codegen-units = 1` and `panic = "abort"` held fixed, the release
profile was flipped between `lto = "fat"` (the shipped default) and
`lto = "thin"`, each rebuilt from clean and benched back-to-back on the same
host (Intel Core i9-10850K, CachyOS, `powersave` governor, Rust 1.96, bench
process pinned with `taskset -c 0-7`) via
`cargo bench -p rustynes-cpu -p rustynes-ppu -p rustynes-core`
(`--warm-up-time 1 --measurement-time 5`). Criterion medians:

| Bench | Crate | thin | fat (shipped) | fat vs thin |
|---|---|---|---|---|
| `cpu_throughput::cpu_nop_step_x1000` | `rustynes-cpu` | 217.5 ns | 216.8 ns | **+0.3%** (within noise) |
| `ppu_throughput::ppu_tick_one_frame` | `rustynes-ppu` | 725.6 µs | 574.5 µs | **+20.8%** |
| `full_frame::nes_run_frame_nestest` | `rustynes-core` | 4.667 ms | 4.277 ms | **+8.4%** |
| `full_frame::nes_run_frame_flowing_palette` | `rustynes-core` | 3.004 ms | 2.378 ms | **+20.8%** |

fat-LTO clears the > 3% bar decisively on every bench that spans a crate
boundary — the whole-scheduler `full_frame` paths (+8.4% / +20.8%) and the
PPU dot loop (+20.8%, which calls across into `rustynes-mappers` for every
CHR/nametable fetch). The single-crate `cpu_throughput` bench is the control:
its cycle loop links essentially one crate, so cross-crate LTO has nothing to
inline and the delta sits in the noise (+0.3%) — exactly the signature of a
*cross-crate-inlining* win, not a codegen-quality artifact.

**Byte-identity — verified, not assumed.** Both profiles were rebuilt in
**release** mode (so the actual LTO codegen is exercised, unlike a default
`cargo test` dev build) and run against the golden oracle:

```bash
cargo test --release -p rustynes-test-harness --features test-roms \
    --test accuracycoin --test visual_regression --test nestest --test apu_mixer
```

Both `lto = "fat"` and `lto = "thin"` pass byte-for-byte identically — AccuracyCoin
**141/141**, the `nestest` golden-log 0-diff, the golden-framebuffer
`visual_regression` suite, and the APU `apu_mixer`/volume audio suites all
green under each profile — confirming LTO level affects inlining and code
layout only, never the emulated framebuffer/audio/cycle hashes (Rust emits no
fast-math).

**Decision: retain `lto = "fat"`.** It was already the shipped default; this
A/B retroactively validates it well above the adoption bar at zero byte-identity
cost. No default-build change was made — this is the measured justification for
the existing profile, filling the gap the mis-stated caption had left. The one
tradeoff is release build time (fat-LTO + `codegen-units = 1` serializes the
final codegen: a clean `full_frame` bench rebuild ran ~55–80 s here); that is a
build-time-only cost paid once per release, never at runtime, and is acceptable
for the shipping binary.

#### Host-tuned / target-CPU release variants (opt-in, non-default)

The portable release build targets the baseline `x86-64` ISA so the shipped
binary runs everywhere. Two opt-in variants trade portability for a tuned
instruction set (`release-native`, `release-v3`), and a third,
`release-baseline` (`cargo full-baseline`, described under the first), pins the
shipped `x86-64` target explicitly for comparisons. The tuned two keep the emulated output byte-identical (Rust enables no
fast-math / FP contraction under `target-cpu`), but **verify with the oracle
suite anyway** when benchmarking with them, and never ship them as the portable
artifact:

- **`release-native` (host-tuned).** `cargo full-native` builds the `full`
  feature set in the `[profile.release-native]` profile (inherits `release`)
  with `-C target-cpu=native`, at `target/release-native/rustynes`; the
  separate profile keeps host-tuned objects out of the portable release
  cache. Without the alias (cargo profiles cannot carry rustflags):

  ```bash
  RUSTFLAGS="-C target-cpu=native" cargo build --profile release-native -p rustynes-frontend
  ```

  **The aliases have precedence traps, and the canonical statement of them is
  the comment above `[alias]` in `.cargo/config.toml`** (not repeated here, so
  the two cannot drift). In short: the aliases override both
  `build.rustflags` and the per-triple `rustflags` of the triples they list,
  because a user's per-triple flags otherwise win silently; an exported `RUSTFLAGS` or
  `CARGO_ENCODED_RUSTFLAGS` (even empty), a `target-cpu` in a user
  `[target.'cfg(...)']` table, or a user `-C target-feature` still defeats
  them; a string-form user `rustflags` makes Cargo refuse the configuration.
  Check the last `-C target-cpu` on the final rustc line of a `-v` build.
  `full-native` works on any host, and carries per-triple keys for the four
  x86-64 desktop triples and for `aarch64-apple-darwin`,
  `aarch64-unknown-linux-gnu` and `aarch64-pc-windows-msvc`. A host triple
  outside that list gets `target-cpu=native` from `build.rustflags` only, so
  a user config that sets that triple's own `rustflags` wins and the build is
  not tuned (#654 review). `full-baseline` and `full-v3` are x86-64 only.

  **The three-way comparison is `scripts/perf/cpu_target_ab.sh`** (v3.7.0).
  `scripts/perf/ab_check.sh` compares two REVISIONS (or feature sets) at one
  CPU configuration, running `cargo bench` without these profiles or flags,
  so pointing it at the aliases would bench the same configuration on both
  sides. `cpu_target_ab.sh` builds `full-baseline`, `full-v3` and
  `full-native`, checks each final rustc line for the CPU it asked for, and
  times the binaries' headless `speedrun` frame loop under `ab_check.sh`'s
  evidence rule (a second independent run, a balanced-order control, a
  mixed-sign result is a rejection). The baseline pins `target-cpu=x86-64`
  explicitly because a user config that sets `target-cpu=native` makes plain
  `full-build` a native build too. Its measured result is under "CPU-target
  comparison" below.

- **`x86-64-v3` (portable-but-modern desktop).** A middle ground between the
  baseline and one exact CPU. It requires the WHOLE x86-64-v3 level -- AVX,
  AVX2, BMI1, BMI2, F16C, FMA, LZCNT, MOVBE and XSAVE, on top of v2's SSE4.2
  and POPCNT -- not merely AVX2: Intel Core from Haswell and AMD from
  Excavator / Zen qualify, while many Pentium, Celeron and Atom parts of the
  same years lack AVX entirely and will not run it. On Linux,
  `/lib64/ld-linux-x86-64.so.2 --help` lists `x86-64-v3 (supported)` on a
  host that does. `cargo full-v3` builds it with the `full` features in the
  `release-v3` profile, at `target/release-v3/rustynes`; without the alias:

  ```bash
  RUSTFLAGS="-C target-cpu=x86-64-v3" cargo build --profile release-v3 -p rustynes-frontend
  ```

  Useful for a self-built desktop binary; not wired into the release matrix
  (which ships the maximally-portable baseline `x86-64` build). On a host that has x86-64-v3,
  `target-cpu=native` enables a superset of v3's features plus the host's own
  scheduling model (the maintainer's i9-10850K, reported by rustc as
  `skylake`: 26 target features under native, 18 under v3), so v3 is the
  binary for another machine rather than a faster one for this one.

### CPU-target comparison (v3.7.0, 2026-11-08): no build is faster

`scripts/perf/cpu_target_ab.sh` run with its defaults: three fresh builds,
each final rustc line confirmed (`target-cpu=x86-64`, `x86-64-v3` and
`native`), then 3,600 frames per invocation, five balanced rounds (B V N N V
B) and two independent runs, pinned to core 2. Host: the maintainer's
i9-10850K, load average 5.8 / 5.0 / 4.4 out of 20 hardware threads (two
Verilator ladders were running on other cores). Negative is faster than the
baseline; `drift_%` is the baseline's own change from first to last
invocation.

| run | workload | baseline ms | v3 % | native % | drift % |
|---|---|---|---|---|---|
| 1 | nestest | 16,943.2 | +0.87 | -0.34 | +0.66 |
| 1 | flowing_palette | 12,262.1 | +0.51 | -2.47 | +0.58 |
| 1 | AccuracyCoin | 16,088.7 | +1.61 | -0.36 | +0.84 |
| 2 | nestest | 16,990.0 | +1.46 | +0.64 | +0.91 |
| 2 | flowing_palette | 12,009.4 | -0.84 | -2.16 | -1.32 |
| 2 | AccuracyCoin | 16,207.9 | +0.83 | -0.77 | -0.20 |

**Verdict under `ab_check.sh`'s rule: both are rejected.**

- **`full-v3`** is slower on five of the six readings, by +0.5 to +1.6%, and
  the sixth reverses the sign. It is not a gain, and there is weak evidence
  of a small loss.
- **`full-native`** is faster on five of six, but run 2's nestest is +0.64%:
  a mixed sign. Apart from flowing_palette's -2.5 / -2.2%, every difference is
  inside the drift floor (up to 1.32%). flowing_palette is the one workload
  where native looks consistently ahead; that is a hypothesis for a
  per-workload study, not an adopted result.

So the release binaries' baseline `x86-64` build loses nothing measurable on
this host. The aliases stay what they were added as: a way to build for a
specific CPU, not a recommended speed-up. A quieter host or longer runs could
resolve differences below about 1%. They are not worth chasing, given that
run-ahead is what multiplies frame cost in practice (see the frame-cost note
above).

<a id="v218-performance-a1--specialized-visible-scanline-fast-dot-path"></a>

### v2.1.8 "Performance" A1 — specialized visible-scanline fast dot path

**Profile first (mandatory).** A `perf record` of a representative mixed
workload (the PGO training corpus — `nestest`, `flowing_palette`, `oam_stress`,
`db_apu`, `AccuracyCoin`, and the MMC1/MMC3 Holy Mapperel boards, self-driven
past their title screens) attributes frame self-time as:

| Function | Self-time |
|---|---|
| `rustynes_ppu::ppu::Ppu::tick` | **46.5%** |
| `LockstepBus::cpu_clock` | 22.5% |
| `Cpu::end_cycle` | 10.4% |
| `Cpu::read1` | 8.0% |
| `LockstepBus::raw_cpu_read` / `Cpu::dispatch` / mapper reads | remainder |

So the PPU per-dot FSM is the single dominant hot function — **the correct
target** (this also corrects a stale inference from the synthetic
`ppu_tick_one_frame` bench, whose no-op `PpuBus` and rendering-disabled default
under-represent the real per-dot cost). The overwhelming majority of `tick`'s
89,342 per-frame calls are visible-scanline background-render dots whose
surrounding event/bookkeeping branches (scanline-241 VBL set, pre-render clear,
sprite-tile fetch dots 260..=316, the OAMADDR-reset window, the dot-257
hori-copy, the PPUDATA state machine, the OAM-corruption commit, the odd-frame
skip) are all statically dead.

**Design.** A default-OFF runtime knob (`Nes::set_fast_dotloop`) gates a
specialized straight-line handler (`Ppu::tick_visible_render_fast`). When ON,
the `tick` dispatch tests a conservative guard — a visible scanline, dots
`1..=256`, rendering stably enabled (immediate == 1-dot-delayed == previous
dot), and no sub-dot disturbance (no `$2006` copy-V delay, no PPUMASK
write-delay, no PPUDATA state machine in flight, no armed/pending
OAM-corruption, warm classification cache) — and, when it holds, runs the
handler and returns. The handler executes the **identical** helper sequence the
general path would for such a dot (`tick_oam_corruption`,
`tick_sprite_eval_per_dot`, `tick_oam_bus`, `reload_bg_shift_regs`, the
`ale_drive_*` / `fetch_*` pair, `inc_hori_v` / `inc_vert_v`, `emit_pixel`,
`shift_bg`) with the dead branches elided, so it is **byte-identical by
construction**; any disturbance falls instantly back to the exact per-dot path.
The guard is ordered to short-circuit cheaply for non-covered dots (dot range →
rendering-enabled → cache/visible → the rare disturbance flags), so the knob
costs ~nothing when the fast path does not apply. Compiled out under
`ppu-state-trace` (whose end-of-tick hook must observe every dot).

**Why a per-dot specialization and not a whole-scanline batch.** The
Mesen2/tetanes-style approach batches an entire visible scanline in one
straight-line renderer. That is **architecturally precluded** here by the v2.0.0
"Timebase" lockstep every-cycle-bus-access scheduler: `LockstepBus::run_ppu_to`
is called twice per CPU cycle (split around the bus access) and advances the PPU
by **≤3 dots per CPU cycle**, and the CPU observes PPU side-effects
(A12→MMC3 IRQ at dot 260, the /NMI edge sampled between dots, sprite-0 hit and
VBL via `$2002`, `$2004` / `$2007` reads) at that 3-dot granularity. The PPU is
therefore **never invited to run a scanline uninterrupted** — a true batch would
require reintroducing the catch-up scheduler v2.0.0 deliberately removed and
would break the exact-dot event delivery. So A1 optimizes the per-dot *work*
(pruning dead branches on the hot dots), not the dot *cadence*.

**Byte-identity — proven, not assumed.** With the knob OFF (the shipped default)
the build is byte-identical to one without the field. With it ON, the
differential test `crates/rustynes-test-harness/tests/fast_dotloop_diff.rs`
runs a corpus (`nestest`, `flowing_palette`, `oam_stress`, `AccuracyCoin`, the
Holy Mapperel MMC1/MMC3 boards, and a mid-frame raster demo) through BOTH paths
and asserts bit-for-bit identical framebuffer + palette-index framebuffer +
audio + CPU-cycle count + full core snapshot, **every frame**. AccuracyCoin
holds **141/141**, `nestest` 0-diff, the `visual_regression` golden set and the
APU oracle all byte-identical.

**Measured — interleaved per-frame A/B (drift-robust).** The development host
(Intel Core i9-10850K, 20 logical cores) was under heavy concurrent build load
during this pass, which contaminates the cross-bench Criterion `full_frame`
comparison (later benches absorb the load spike). An interleaved harness that
alternates OFF/ON at **per-frame** granularity cancels that slow drift; measured
at low load, rock-stable across three rounds:

| Workload (rendering state) | exact (OFF) | fast (ON) | fast is faster by |
|---|---|---|---|
| `nestest` (rendering **enabled**, rendered menu) | ~4.54 ms/frame | ~3.98 ms/frame | **+12.3%** |
| `flowing_palette` (rendering **disabled** — 64-colour backdrop-override demo) | ~2.64 ms/frame | ~2.64 ms/frame | +0.3% (neutral) |

The +12.3% on rendering-enabled content clears the standing **>3% + byte-identical**
adoption bar decisively; the rendering-disabled demo never enters the fast path
(the guard bails at `rendering_enabled()`), so it is neutral. Real games render
the vast majority of the time, so the representative effect is the +12.3% figure.
Criterion `full_frame` baselines this pass (stock, same host): `nes_run_frame_nestest`
~4.26 ms, `nes_run_frame_flowing_palette` ~2.55 ms, `ppu_tick_one_frame` ~541 µs.

**Decision (v2.1.8): shipped default-OFF (opt-in).** The optimization is a pure,
byte-identical speedup, so per this file's convention it *could* be the default.
It is nonetheless kept **default-OFF** for this cut — it is the roadmap's single
highest-risk item, and shipping it off keeps the default build unchanged and
byte-identical while the differential test + oracle prove correctness and the
A/B proves the win. Recommended for promotion to default after maintainer review
and a clean-host Criterion confirmation.

**Decision (v2.2.3): PROMOTED TO DEFAULT.** Both conditions the v2.1.8 decision
named are now met, so the knob defaults to ON and the shipped build takes the
fast path.

*Clean-host Criterion confirmation* (quiet host, stock `cargo bench -p
rustynes-core --bench full_frame`, no concurrent build load — the contamination
that forced v2.1.8's interleaved harness):

| Workload (rendering state) | exact (OFF) | fast (ON) | Δ |
|---|---|---|---|
| `nes_run_frame_nestest` (rendering **enabled**) | 4.4343 ms | 3.9331 ms | **−11.3%** |
| `nes_run_frame_flowing_palette` (rendering **disabled**) | 2.6741 ms | 2.6723 ms | −0.07% (noise) |

This independently reproduces v2.1.8's interleaved +12.3% / neutral pair on a
different measurement method, and clears the standing **>3% + byte-identical**
bar. The rendering-disabled demo is unchanged because its guard bails at
`rendering_enabled()`; real games render nearly all the time, so −11.3% is the
representative figure.

*Byte-identity* was never in question and is not newly asserted here: it has been
held continuously since v2.1.8 by `fast_dotloop_diff.rs`, which runs both paths
over the corpus and compares framebuffer + palette-index framebuffer + audio +
CPU-cycle count + full core snapshot **every frame**. Promotion was re-verified
against the whole `--features test-roms` suite with the new default in place:
**2218 passed / 0 failed**, identical to the pre-promotion tally — AccuracyCoin
141/141, nestest 0-diff, `visual_regression` and the APU oracles unmoved.

*User surface.* The desktop frontend exposes it as
`[emulation] fast_dotloop` (Settings → Accuracy, labelled "performance, not
accuracy"), defaulted through `default_fast_dotloop()` rather than
`#[serde(default)]` so an existing on-disk config loads as `true` instead of
silently opting the user out — pinned by
`emulation_fast_dotloop_defaults_on_for_pre_v2_2_3_configs`. It is an escape
hatch, not a tuning knob: there is no accuracy reason to turn it off.
`rustynes-libretro` and `rustynes-mobile` inherit the win from the core default
and deliberately gain **no** new option — neither exposes any comparable knob
today (libretro's `CoreOptions` impl is empty), and adding each crate's first one
for a byte-identical escape hatch is not justified.

**Prior to this, the win was unreachable in practice:** `Nes::set_fast_dotloop`
had zero callers outside the core and its tests, so no shipped configuration of
any frontend could enable it.

<a id="v233-f5--run-ahead-blows-the-frame-budget-at-the-shipped-default-decision-finding-fix-deferred"></a>

### v2.3.3 F5 — run-ahead blows the frame budget at the shipped default (decision: FINDING, fix deferred)

The p99 gate F2 added was supposed to catch frontend stutter. Measuring it on
real hardware showed it catching the wrong thing — and, in the process, found a
real one it had been blind to.

**The gate was measuring the display.** Two clean 90 s captures reproduce
`produced_p99` = 34.4 ms with **zero** catch-up bursts, underruns and
snap-forwards — the same p99 as the worst archived run. `produced_mean_ms` is
16.64 ms (the NTSC budget) in all eight captures on file, so the emulator always
*paces* correctly. The p99 is the wall-clock pacer beating against vsync, which
v2.3.0's notes predicted; on a 120 Hz Wayland host `winit` cannot read the
refresh rate at all (`monitor unknown`), so the beat is a property of the
monitor. An absolute-millisecond p99 threshold therefore reports the host's
display configuration as a regression. p99 is now reported, not gated.

> **RETRACTED IN v2.3.3 — the numbers in this subsection were contaminated and
> the conclusion drawn from them was wrong.** The claim below that `cost_*` is
> "emulation work … therefore independent of the display" was false: until
> v2.3.3 the produce paths started their timer *before* `emu.lock()`, so
> `cost_*` included time blocked on the winit thread and was very much a
> function of the display. The corrected figures and the actual root cause are
> in **v2.3.3 F1**; the original text is kept below, struck through in intent,
> because deleting a wrong measurement hides that it was ever acted on.
>
> Corrected `cost_*` (work only), same host and ROM:
>
> | `run_ahead` | rewind | cost_mean | cost_p95 |
> | --- | --- | --- | --- |
> | 0 | off | 4.09 ms | 4.73 ms |
> | 0 | on | 4.39 ms | 6.22 ms |
> | 1 | off | 5.93 ms | 6.14 ms |
> | 1 | on | 6.11 ms | 6.31 ms |
>
> So run-ahead at the default costs ~6 ms of a 16.639 ms budget, not 24 ms, and
> "60 fps is not sustainable" was never true. **No core optimisation verdict is
> affected**: every adopt/reject decision in this document is adjudicated by
> criterion's `--baseline` change analysis on `rustynes-core`'s headless
> `full_frame` bench, which has no mutex and no winit thread and therefore
> could not have been contaminated by this bug. What *was* affected is this
> table and the frontend pacing gate thresholds derived from it.

**The signal believed to be real at the time was `cost_*`** — emulation work per
displayed frame, with the pacer's sleep excluded, and *believed* to be
independent of the display. Varying only `[input] run_ahead` on one host and one
ROM:

| `run_ahead` | cost_mean | cost_p95 | cost_p99 | produced_dropped (45 s) |
| --- | --- | --- | --- | --- |
| 0 | 3.91 ms | 4.51 ms | 5.83 ms | 10 |
| **1 (the shipped default)** | 8.50 ms | **24.15 ms** | 26.76 ms | **303** |
| 2 | 9.82 ms | **19.56 ms** | 26.34 ms | 201 |

At the **default**, the p95 *appeared* to be 24.15 ms against a 16.639 ms
budget, reading as "60 fps is not sustainable and ~300 frames drop in 45
seconds". Both readings were artefacts of the timing bug — see the retraction
above.

The mechanism is not new — run-ahead snapshots (~250 KB) and restores the core
once per displayed frame on top of running N+1 frames. What is new is the
measurement: this was assumed to be affordable and never checked at the default.

**Not fixed here.** The lever is snapshot slimming (a frame-boundary variant
that omits the 245,760-byte framebuffer, which the next `run_frame` regenerates),
and that is a core-format change with its own verification burden — not
something to improvise while cutting a release. It is the single highest-value
performance item currently known, and it now has a number attached.

`scripts/perf/perf_log_check.py` gates `cost_p95` at the frame budget and
`produced_dropped` at 60, both of which fail every run-ahead-enabled capture
above and pass every clean one.

<a id="v233-f0--sizing-the-frontend-items-before-building-any-of-them"></a>

### v2.3.3 F0 — sizing the frontend items before building any of them

The v2.3.3 "Grain" frontend campaign was scoped from code reading: three full
720 KiB framebuffer memcpys per displayed frame, a `perf.view()` doing five heap
allocations and three 600-element sorts every frame, and a `format!` storm under
the emulator lock the plan called "the single easiest win in the plan". After the
core campaign rejected ten of ten items, each was **measured first**.

| item | the claim | measured cost | % of the 16.639 ms frame |
| --- | --- | ---: | ---: |
| 1 — framebuffer copy chain | "the largest *absolute* waste" | 13.2 µs (3 × 4.39 µs) | **0.079%** |
| 4 — `perf.view()` for a closed panel | 5 heap `Vec`s + 3 sorts of ≤600 | 16.2 µs | **0.098%** |
| 3 — `mapper_info()` per redraw | "the single easiest win" | 1.37 µs | **0.008%** |
| | | **~31 µs** | **0.19%** |

Every claim is factually true. `mapper_info()` really does run ~25 `format!`
calls and four `Vec` allocations per displayed frame under `self.emu.lock()`,
discarding everything but `.name`. The copy chain really is three full
245,760-byte memcpys. They are simply *small*: **eliminating all three entirely
would recover under a fifth of one percent of a frame.**

**The denominator was the mistake, and it is worth stating plainly.** These items
were ranked by how wasteful they *look* in source — "three 720 KiB memcpys" reads
as enormous — without anyone dividing by the frame budget. A 245,760-byte memcpy
costs 4.4 µs; there are 16,639 µs in a frame. Modern memory bandwidth makes
whole-framebuffer copies cheap in a way that per-frame *counts* do not convey.

**What this means for the frontend.** The core needs ~3.78 ms of the 16.639 ms
budget, so the frontend runs with ~12.8 ms of slack. Mean frame time was never
the constraint. The frontend's real failure mode is **p99 / stutter**, which is a
question of *lock-hold windows and scheduling*, not throughput — and v2.3.0
already fixed the dominant instance of it by splitting the emulator lock out of
the blocking swapchain acquire and present. Shaving 31 µs of throughput off a
path with 12.8 ms of slack cannot move a stutter metric.

Items 1, 3 and 4 are therefore **not worth implementing for performance**. Item 3
remains defensible as allocation hygiene (~1,500 allocations/second discarded),
and item 2 (skipping the GPU upload when no new frame arrived) remains defensible
as not doing obviously-pointless work — but neither is a performance claim, and
neither should be described as one.

<a id="v275--the-core-audits-performance-proposals-decision-one-adopted-the-rest-rejected"></a>

### v2.7.5 — the core audit's performance proposals (decision: one ADOPTED, the rest REJECTED)

The core audit ([`docs/audits/core-audit-report.md`](audits/core-audit-report.md)
§3, and IMP-12 in §4.6) proposed twelve hot-path changes, plus a buffer cap
(IMP-07's second half) that is a behaviour change and is judged separately
below. This project's record was already heavily against micro-optimising this
core — the v2.3.1 campaign above measured ten items and adopted none — so
v2.7.5 measured before building, and measured most of them at once first.

**Method: one combined ceiling probe.** Every proposal was applied at its
MAXIMUM in a single tree, knowingly breaking correctness where the real change
would have been subtle, so that the result bounds what the set could win:

| item | what the probe did | per-frame volume the audit cited |
| --- | --- | --- |
| §3.1 A | CPU divider hard-coded to 12 (NTSC) in `start_cycle` / `end_cycle` | two trait calls + `div / 2` per CPU cycle |
| §3.1 B | `take_dma_mc_consumed` removed from `end_cycle` | one store per CPU cycle |
| §3.1 C | `sample_nmi_edge` removed from all three PPU catch-up loops | one call per PPU dot |
| IMP-04 | `Status::set_nz` rewritten branchless | two branches per ALU instruction |
| IMP-06 | the four redundant rendering-state stores deleted from `tick_visible_render_fast` | 245,760 stores |
| §3.5b | the pulse channels' `muted()` check deleted from `output()` | two sweep-target computations per CPU cycle |
| §3.6 | the `cpu_read_unmapped` virtual call skipped for every cartridge read | one dynamic call per `$4020+` read |

(IMP-07's capacity change was also in the probe tree, but **the probe could not
see it**: the `full_frame` benches restore a snapshot per iteration, which
replaces the `BlipBuf`, and never drain audio, so `drain_all` never runs in
them. The record first counted it among the zeros; review on #553 prompted the
check that found this. It was measured separately below, and adopted.)

`scripts/perf/ab_check.sh`, `AB_MEASUREMENT_TIME=25`, i9-10850K, fat LTO,
shipped workloads, each with its A/B/A order-bias control:

| run | `nestest` | `flowing_palette` | `nestest_fast` | `flowing_palette_fast` |
| --- | ---: | ---: | ---: | ---: |
| 1, candidate | +0.63% (p = 0.00) | +1.29% (p = 0.00) | +1.14% (p = 0.00) | −0.54% (p = 0.14) |
| 1, control | +0.25% | +0.39% | +0.93% | +2.48% |
| 2, candidate | +0.05% (p = 0.55) | −3.59% (p = 0.08) | −5.13% (p = 0.07) | +3.26% (p = 0.00) |
| 2, control | +0.59% | **−5.51%** | −4.67% | **+12.07%** |
| 3, candidate | +0.14% (p = 0.00) | −0.07% (p = 0.19) | +0.13% (p = 0.01) | +0.08% (p = 0.25) |
| 3, control | +0.16% | +0.06% | −0.16% | −0.00% |

Run 2 is void: its control swung from −5.5% to +12.1% while background
indexers and Syncthing were busy, and it is reported only so the record is
complete. Runs 1 and 3 agree: **the ceiling is zero** — within the control's own
movement, with no consistent sign. The mechanisms are the ones the v2.3.1
campaign already named: fat LTO with one codegen unit has inlined and merged the
calls, perfectly predicted branches and store-buffer-absorbed stores cost
nothing on the critical path.

**A combined bound is a bound on the SUM**, and review on #553 rightly pointed
out that offsetting effects could hide an individual gain. (v2.7.6 then
measured the six deletions one at a time as well: five are zero individually,
and §3.5b, which neither this probe nor the first individual run ever reached,
bounds at about 0.2%; see the next section.) Six of the seven are
deletions of work, which cannot make the core slower except through code
layout; the seventh, IMP-04, is a rewrite that could move either way. So IMP-04
was also run alone, twice:

| run | `nestest` | `flowing_palette` | `nestest_fast` | `flowing_palette_fast` |
| --- | ---: | ---: | ---: | ---: |
| 1, candidate | −2.55% (p = 0.07) | +0.17% (p = 0.05) | +0.19% (p = 0.00) | −0.04% (p = 0.46) |
| 1, control | −2.49% | +0.21% | +0.11% | −0.04% |
| 2, candidate | +0.09% (p = 0.02) | +0.24% (p = 0.00) | +0.26% (p = 0.00) | +0.10% (p = 0.20) |
| 2, control | −0.03% | +0.11% | +0.24% | +0.07% |

The candidate tracks its control in both runs (run 1's `nestest` dip hit both
sides): **zero**, if anything marginally slower.

**IMP-07's capacity change, measured where it acts: ADOPTED.** A temporary
(uncommitted) bench ran the shape `Nes::drain_audio` callers have — one frame,
then a drain, on the same machine every iteration — as a manual A/B/A with
criterion baselines, pinned to cores 2-5, 25 s per measurement:

| run | reference | candidate | control (reference again) |
| --- | ---: | ---: | ---: |
| 1 | 3.958 ms | 3.924 ms (−0.89%, p = 0.00) | 3.939 ms (−0.52%) |
| 2 | 3.952 ms | 3.916 ms (−0.89%, p = 0.00) | 3.959 ms (+0.22%) |

The candidate is the fastest measurement in both runs, the same −0.89% each
time, with the controls on either side of the reference: a consistent,
reproduced, clean gain, adoptable under `ab_check.sh`'s rule (the v2.3.1
maintainer decision) though below 3%. It affects only callers of
`Nes::drain_audio` — the mobile bridge and the wasm build; the desktop and
libretro drain into their own buffer with `drain_audio_into`, which allocates
nothing. The samples are untouched, so audio is byte-identical by construction.
Why ~35 µs for about nine small reallocations is not established; the number is
reported as measured. The kept capacity is clamped at 4,096 samples (from
review on #553): otherwise a caller that once let audio pile up, such as the probe
engine's ~24,000-sample undrained trials, would keep a buffer that size
resident. A per-frame drain keeps about 1,024 slots, below the clamp, so the
measured path is unchanged by it.

Some of the audit's premises were also simply wrong, which the measurement
makes moot but is worth recording:

- §3.1 A's "integer division" is `div / 2` on a `u64`, a shift.
- §3.1 B's accumulator is structurally zero in production for a different reason
  than the audit gives: the production bus overrides `cpu_clock`, so the only
  path that feeds it (`on_cpu_cycle` -> `tick_one_cpu_cycle`) is reached from
  unit tests alone. (v2.9.8 removed the accumulator, the fold and that path,
  ADR 0042.)
- IMP-12 (hoist `PpuBusAdapter`) is v2.3.1's **G10**, already measured and
  rejected: no adapter symbol survives codegen, and the hoist conflicts with the
  borrow of `self.mapper` in the same loop.
- IMP-07's "eliminates per-frame allocations" cannot hold for an API that
  returns a `Vec` by value; the change only turns about ten reallocations into
  one, which the frame-then-drain bench above shows is measurable. The **second half of IMP-07 — capping
  the buffered samples at 16,384 — is rejected as a behaviour change with no
  user.** Every host drains every frame (desktop, web, libretro, both mobile
  apps, and the test suites checked), so no real consumer grows without bound.
  The one consumer that does accumulate is the probe engine's undrained
  framebuffer trials — about 24,000 samples over 30 frames, per
  `rustynes-probe/tests/restore_audio_pin.rs` — and a cap would silently
  truncate that audio instead. The drain contract stays "kept until drained".

**IMP-05 (`#[inline]` and cold-path outlining in `Cpu`) was measured
separately**, because it is a candidate rather than a ceiling and could move
either way. Unlike v2.3.1's G7, which hinted `bus.rs` functions that fat LTO
had already inlined, the premise here is TRUE: `read1`, `write1`,
`end_cycle`, `idle_tick` and `adc` all survive codegen as out-of-line symbols.
The candidate moved `read1`'s DMC-abort and unified-DMA drains into a
`#[cold] #[inline(never)] read1_slow_path` behind a guard of the same two
(pure, `&self`) predicates, and hinted `read1` `#[inline]`. The outlining took
(`read1_slow_path` appears as its own symbol); `read1` itself stayed out of
line.

| run | `nestest` | `flowing_palette` | `nestest_fast` | `flowing_palette_fast` |
| --- | ---: | ---: | ---: | ---: |
| 1, candidate | −0.54% (p = 0.04) | +5.50% (p = 0.04) | +1.09% (p = 0.06) | −0.84% (p = 0.62) |
| 1, control | **+4.50%** | −0.51% | +0.42% | −1.23% |
| 2, candidate | −0.15% (p = 0.00) | −0.25% (p = 0.00) | −0.11% (p = 0.03) | +0.10% (p = 0.04) |
| 2, control | −0.18% | −0.06% | −0.17% | +0.07% |
| 3, candidate | −0.12% (p = 0.00) | −0.20% (p = 0.08) | +0.11% (p = 0.11) | −0.15% (p = 0.01) |
| 3, control | +0.03% | −0.09% | +0.10% | +0.06% |

Run 1 is void (a concurrent test suite from another session; control +4.5%).
Runs 2 and 3 are clean: every candidate-minus-control difference is within
0.21 points and the signs do not reproduce between them. **Zero.** The
common read path was already short enough that where the rare branches live
does not matter to the core that runs it.

**IMP-06's other two proposals.** The branchless palette mirror got its own
ceiling, because `palette_index` really is on the hot path (`emit_pixel` ->
`read_palette`, 61,440 times a frame): the probe deleted the mirroring outright.

| run | `nestest` | `flowing_palette` | `nestest_fast` | `flowing_palette_fast` |
| --- | ---: | ---: | ---: | ---: |
| 1, candidate | +0.01% (p = 0.87) | +0.04% (p = 0.41) | +0.34% (p = 0.00) | +0.32% (p = 0.00) |
| 1, control | −0.18% | +0.06% | +0.22% | +0.11% |
| 2, candidate | −1.24% (p = 0.02) | −0.97% (p = 0.33) | +0.12% (p = 0.01) | −0.02% (p = 0.66) |
| 2, control | −1.12% | −1.13% | −0.08% | +0.09% |

Ceiling zero on both runs — the candidate tracks its control (run 2 began under
load, which moved the exact-path workloads on both sides). The third proposal, folding the phase dispatch of
`tick_visible_render_fast` into one `match`, has no ceiling (it restructures
control flow rather than removing work) and was not pursued: the store elision
in the same function measured zero, and restructuring without an upper bound is
the shape the v2.3.1 campaign already spent ten items on.

**Result: one adopted (IMP-07's capacity change), the rest rejected.** Of the
twelve, ten were measured here, IMP-12 was measured in v2.3.1, and the phase
`match` was closed by reasoning. The core's per-frame cost is still the work the
accuracy model requires.

**MOB-06 (the mobile framebuffer copy) was not measured and is not changed.**
Its cost is Android / iOS allocation and garbage-collection pressure (245,760
bytes per frame, about 14.7 MB/s), which no desktop benchmark reproduces. The
natural fix — the host passes one reused buffer and the bridge fills it — needs
UniFFI's mutable borrowed bytes (`&mut [u8]`), which exist only on UniFFI's
unreleased `main`: the newest published release, 0.32.2, supports read-only
borrowed bytes only. Working around it with a raw framebuffer pointer across the
FFI would be new `unsafe` that nothing here can verify. It waits for that
UniFFI release.

<a id="v297--the-cost-of-reporting-the-hardware-a12-stream-an-accuracy-fix-measured-and-accepted"></a>

### v2.9.7 — the cost of reporting the hardware A12 stream (an accuracy fix, measured and accepted)

v2.9.7 made `Ppu::read_vram` report every read's A12 level, so A12 changes
about eight times as often per rendered line and the bus is called on each
change. That was a correctness fix: MC-ACC, mapper 91 and the J.Y. ASIC's A12
mode had run eight times slow. So this is a cost record, not an adoption
decision; the project does not trade accuracy for speed.

`scripts/perf/ab_check.sh --base 9c560520` (v2.9.6), two independent runs,
i9-10850K, load average below 1.5 at start:

| workload | run 1 | run 1 control | run 2 | run 2 control |
| --- | --- | --- | --- | --- |
| `nes_run_frame_nestest` | +1.94% (p = 0.00) | +0.11% (p = 0.40) | +4.35% (p = 0.00) | +2.75% (p = 0.00) |
| `nes_run_frame_nestest_fast` | +1.91% (p = 0.00) | +0.27% (p = 0.07) | +4.51% (p = 0.00) | +2.20% (p = 0.00) |
| `nes_run_frame_flowing_palette` | -1.72% (p = 0.00) | +0.16% (p = 0.23) | +0.28% (p = 0.57) | +2.50% (p = 0.00) |
| `nes_run_frame_flowing_palette_fast` | -3.68% (p = 0.00) | -1.31% (p = 0.00) | -0.02% (p = 0.96) | -0.10% (p = 0.58) |

**Reading.** The nestest workloads cost about **+1.9%**. Run 1 measured
+1.9% with a clean order-bias control on those two workloads. Run 2 measured
+4.4% on a control that drifted +2.2% to +2.7%, which leaves about +1.8%.
The palette workloads show nothing reproducible: run 1's apparent speed-up
does not reappear in run 2, and one of its own controls drifted -1.3%. A
speed-up from making the PPU report more has no mechanism either. The shipped
`_fast` nestest path is the one that pays. It stays well inside the frame
budget (about 4.0 ms against 16.6 ms).

<a id="v298--removing-the-nmi-edge-detector-measured"></a>

### v2.9.8 — removing the /NMI edge detector, measured

ADR 0042's removal (`63850aa7`: `sample_nmi_edge`, its two fields, `poll_nmi`
and the dead `tick_one_cpu_cycle` path) is code deletion, not an optimisation
candidate. It was decided on correctness grounds, because the detector had no
reader after v2.0.0. Its speed was measured anyway, in isolation: candidate
`63850aa7` against its parent `8f26671a`, with `scripts/perf/ab_check.sh --base
63850aa7^` in a scratch worktree at `63850aa7`. Each side was built in a fresh
target directory, pinned to `taskset -c 2-5`, and each run was started only
once the one-minute load was under 1.5 (it was 1.18 and 1.20). Two independent
runs on 2026-10-01:

| workload | run 1 | run 2 | order-bias control, run 2 |
| --- | --- | --- | --- |
| `nes_run_frame_nestest` (exact) | −1.37% | −1.47% | +1.00% |
| `nes_run_frame_flowing_palette` (exact) | −6.09% | −5.78% | +1.76% |
| `nes_run_frame_nestest_fast` (shipped) | −5.30% | −5.61% | +0.36% (p = 0.31) |
| `nes_run_frame_flowing_palette_fast` (shipped) | −4.90% | −5.16% | +1.50% |

Every candidate change is p = 0.00 and the same sign on all four workloads, in
both runs.

- **Run 2's control is the clean one.** It drifts +0.4% to +1.8%, smaller than
  every effect. Run 1's control drifted +0.5% to +16.5%, worst on
  `flowing_palette_fast`, so run 1 is read only as agreeing in direction.
- **Net of run 2's drift**, the shipped `_fast` paths gain about 3.7% to 5.3%.
  That agrees with v2.9.1's ceiling probe of the same call (−4.09% / −4.54%,
  row §3.1 C of the v2.9.1 table below) and with ADR 0042's "−4.1 to −4.7% on palette frames".
- **Output is unchanged:** AccuracyCoin 144/144, nestest 0-diff, and no golden
  or snapshot moved.

<a id="v298-campaign--the-leads-the-broken-tool-measured-re-measured"></a>

### v2.9.8 campaign — the leads the broken tool measured, re-measured

Plan items 1-3. Before v2.9.1, `ab_check.sh` built both sides into one target
directory, so G3, G4, G5, G6, G9, D1 and D3 were "measured" with the reference
binary on both sides. D2 and D4 had never been measured. G2 and the palette
mirror had ceilings but no correct candidate.

**Method.** Each candidate was rebuilt from its prose, against the post-break
tree (`02a956cb`, after ADR 0042's removals). It was then measured twice with
`scripts/perf/ab_check.sh --base HEAD`, in a dedicated worktree, each run
starting only when the one-minute load was under 1.5. Candidates are either
CORRECT (adoptable code) or a CEILING (deliberately incorrect, deleting the work
outright to bound what a correct version could save). The driver, `campaign.py`,
applies each by unique anchors and restores the files by copy afterwards. It is
in `salvaged/evidence/v2.9.8-perf-campaign/` (gitignored).

Change in mean frame time, run 1 / run 2. An asterisk means p >= 0.05. The
last column is the largest order-bias control drift across the two runs.

| candidate | kind | `nestest` | `palette` | `nestest_fast` | `palette_fast` | max control drift | verdict |
| --- | --- | --- | --- | --- | --- | --- | --- |
| **D3** gain-unity flag | correct | −3.9 / −3.9 | −4.0 / −4.3 | −3.5 / −3.1 | −4.3 / −4.5 | 1.1% | **adopted** |
| **G3** sink two per-dot lets | correct | −2.0 / −2.1 | −2.8 / −2.3 | −1.1 / −1.0 | −3.1 / −1.9 | 0.6% | **adopted** |
| **D1** read `bits_remaining()` once | correct | −2.5 / −3.0 | −1.1 / −1.7 | −0.0\* / −0.1\* | −1.2 / −1.2 | 1.1% | **adopted** (a shipped path moves) |
| palette read view | correct | −2.5 / +0.7\* / −1.6 | −5.9 / −3.5 / −3.7 | +0.2\* / −3.0 / **+1.0** | −4.9 / −8.3 / −4.6 | 3.4% (run 2) | **rejected**: mixed sign on shipped `nestest_fast` over three runs |
| G2 `#[repr(C)]` on `Ppu` | correct | +0.9 / −0.2\* | +0.5 / −0.7 | +1.9 / +0.6 | +1.3 / −0.8 | 3.8% (run 1) | **rejected**: mixed sign |
| G9 skip `bg_split_state` | ceiling | −4.0 / −5.7 | −4.1 / −4.4 | −3.6 / −3.6 | −6.1 / −4.7 | 1.8% | room of ~4-5% |
| D4 `Pulse::muted` costs nothing | ceiling | −3.0 / −4.0 | −5.6 / −6.3 | −2.5 / −2.3 | −5.6 / −5.1 | 1.0% | room of ~2-6% |
| D2 `FrameCounter::tick` reduced | ceiling | −3.5 / −2.3 | −6.9 / −6.8 | −2.9 / −2.6 | −6.5 / −7.2 | 0.8% | room of ~2-7% |
| G4 no index-framebuffer store | ceiling | −2.2 / **+8.9** | −1.9 / −0.3 | −5.6 / −0.8 | −0.6 / +0.1\* | 3.6% | not interpretable: the runs disagree in sign |
| G5 no open-bus decay loop | ceiling | — | — | — | — | +19.7% | not interpretable |
| G6 no BG-pattern A12 reports | ceiling | — | — | — | — | +20.3% | not interpretable |

Notes:

- **The three adopted candidates** are byte-identical by construction. D3
  caches a comparison of values that change only through the setter. G3 moves
  pure computations into their only use. D1 removes a duplicate pure read.
  - Applying D3 found a stale-cache bug before it shipped. The power-cycle
    carry added earlier in v2.9.8 copied `channel_gain` straight into the fresh
    APU, which would have left the cache saying "unity" and ignored a
    non-unity gain after every Power Cycle. It now goes through the setter.
    `a_power_cycle_keeps_a_non_unity_gain_audible` pins it, and reverting to
    the field copy fails it.
- **G3 reverses a recorded verdict.** v2.3.1 measured G3 as "no change", and a
  comment in `ppu.rs` forbade re-trying it. That run is one of the seven made
  with the defective tool. The comment now says so and cites this table.
- **D4's ceiling contradicts v2.7.6's "about 0.2%"**, which was also measured
  before the tool fix. The three ceilings with room (G9, D4, D2) are leads for
  v2.9.9 or later. Each needs a correct candidate.
- **G4, G5 and G6 are not interpretable.** G4's two runs disagree in sign.
  G5 and G6 each had one run with a control drifting by about 20%, so their
  candidate numbers are not reported, so that a reader does not take them as
  results. All three are worth re-measuring on a quieter host.
- **Combined:** the three adopted candidates are measured together below,
  against `02a956cb`.

**The three together** (`599d5ade` against its parent `02a956cb`, two runs,
loads 1.33 and 0.81):

| workload | run 1 | run 2 | control drift (max of the two runs) |
| --- | --- | --- | --- |
| `nes_run_frame_nestest` | −2.43% | −3.22% | 0.59% |
| `nes_run_frame_flowing_palette` | −3.48% | −3.16% | 0.43% |
| `nes_run_frame_nestest_fast` (shipped) | −1.81% | −2.99% | 0.73% |
| `nes_run_frame_flowing_palette_fast` (shipped) | −4.02% | −4.34% | 0.83% |

Every change is p = 0.00 and the same sign. The combined gain is smaller than
the sum of the three individual gains, which is expected for changes in the
same per-cycle and per-dot loops: they share the work the loop no longer does,
and each individual run carries its own noise.

**The release end to end** (`599d5ade` against v2.9.7, `e3debc9c`, two runs,
loads 1.38 and 0.96):

| workload | run 1 | run 2 | control drift (max of the two runs) |
| --- | --- | --- | --- |
| `nes_run_frame_nestest` | −3.14% | −0.84%* | 1.32% |
| `nes_run_frame_flowing_palette` | −4.75% | −0.95%* | 0.78% |
| `nes_run_frame_nestest_fast` (shipped) | −8.65% | −5.45% | 0.75% |
| `nes_run_frame_flowing_palette_fast` (shipped) | −5.44% | −0.53%* | 1.26% |

Only the shipped `nestest_fast` path is established: about 5% to 9% faster than
v2.9.7, in both runs. On the other three, run 1's gain does not reproduce: run
2 finds no significant change, and run 1's control drifted up to 1.3%.

That does not add up. Two steps inside the release each measured a clean gain
on every workload: the `/NMI` removal (about −5%) and the three campaign
changes (about −3%). So something else this release added roughly offsets them
on the palette and exact-`nestest` workloads. **Found, not investigated.** It
is a v2.9.9 lead: bisect the release with `ab_check.sh` on
`nes_run_frame_flowing_palette_fast`. The emphasis model (`508bc5fc`), the
hardware-option and power-cycle plumbing, and the Header and identity changes
are the candidates. No release-wide speed-up is claimed beyond the one
established path.

<a id="v320-apu--an-imported-47-regression-bisected-the-imports-apu-changes-adopted-without-it"></a>

### v3.2.0 APU — an imported 47% regression, bisected; the import's APU changes adopted without it

An AI-made remediation branch (`codex_sec`, imported in v3.2.0) reshaped the
APU's hot path in three places: `BlipBuf::add_sample_bounded`, a variant of
`add_sample` without the `is_finite` / `clamp` (called by the default-config
mix when the expansion sample is zero); the scatter's ring write, as one
full-length slice when the 32-tap window does not wrap and two runs only when
it does; and `FilterChain::process` calling each stage's high- or low-pass
directly instead of branching on `is_hpf`. Measured with `ab_check.sh
--package rustynes-apu --target apu_throughput` (the `--package` option was
added for this; the script could reach only `rustynes-core` benches before)
against the pre-import tree `c922ed40`:

| candidate | `silent_frame` | `active_frame` | `active_frame_with_external` | order-bias control (silent / active / external) |
| --- | --- | --- | --- | --- |
| the import as is | +9.86% | -4.16% | **+47.31%** | -0.67% / +3.12% / +0.53% |
| one scatter call site (hypothesis A) | -5.02% | -7.32% | **+46.53%** | -1.34% / -3.99% / -1.18% |
| A + the pre-import ring write, run 1 | +0.20% (p = 0.17) | -1.86% | -2.92% | +0.06% / +0.18% / +1.24% |
| A + the pre-import ring write, run 2 | -0.20% (p = 0.21) | -2.67% | -6.08% | -0.44% / -0.28% / -1.06% |

**Cause: the reshaped ring write.** The leading hypothesis -- two call sites
inlining the scatter body twice -- was refuted (row 2: still +46.5%). The
external workload feeds a sample that changes every cycle, so it scatters on
almost every cycle and the scatter's codegen dominates it; the one-slice
variant, though it looks simpler, made it nearly half again slower. Restoring
the two-run form recovered it entirely. Why that form compiles worse was not
investigated (no disassembly was taken); the site now records the measurement
so it is not reshaped again.

**Decision: ADOPTED, without the ring change.** Kept: `add_sample_bounded`, now
reached through one call site with `BlipBuf::sanitize` choosing the value (so
`add_sample(v)` is literally `add_sample_bounded(sanitize(v))`, byte-identical),
and the filter split. Rows 3 and 4 are two independent runs with the same sign
on both active workloads and drift below the effect: `active_frame` -1.9% / -2.7%,
`active_frame_with_external` -2.9% / -6.1%, `silent_frame` unchanged. Which of
the two kept changes earns which part was not separated. Byte identity: the
APU suite (174 tests) passes; the full suite is re-run at the cut (3,659 passed, 0
failed). Logs: gitignored `salvaged/evidence/v3.2.0-perf/ab-apu-*.log`.

<a id="v320-import--the-rest-of-the-branchs-speed-ups-measured-against-the-tree-it-joined"></a>

### v3.2.0 import — the rest of the branch's speed-ups, measured against the tree it joined

The imported branch's handoff claimed, against the **v3.1.0 tag**, mapper
reads 11-16% faster, MMC3 run-ahead 12.8% and the PPU 3.5%. A v3.1.0 baseline
credits the import with everything else v3.2.0 did, so each was re-measured
against **`c922ed40`, the tree immediately before the import**, with the
working tree at `00c355a2` as the candidate (its uncommitted changes were
documentation, scripts, the fuzz crate and version strings, none in a benched
crate's code).
`scripts/perf/ab_check.sh`, run through `scripts/perf/quiet_ab.sh` (each start
at a one-minute load under 1.5), two independent runs per target, taken
interleaved rather than back to back. Each cell is the candidate's change with
the order-bias control (the reference against itself) in parentheses.

| workload | run 1 | run 2 | verdict |
| --- | --- | --- | --- |
| `mapper_dispatch_cpu_read/MMC3 (4)` | -9.22% (-0.24) | -9.31% (-0.38) | **faster, reproduced** |
| `mapper_dispatch_cpu_read/MMC5 (5)` | +4.63% (-0.13) | +4.66% (-0.08) | **slower, reproduced** |
| `mapper_dispatch_cpu_read/FME-7 (69)` | +6.07% (-3.04) | +6.06% (+0.20) | **slower** (run 2 clean; run 1's control drifted) |
| `mapper_dispatch_cpu_read/NROM (0)` | -2.91% (+0.61) | +0.18%, p = 0.18 (+0.00) | no change (signs differ) |
| `mapper_dispatch_cpu_read/MMC1 (1)` | -3.59% (-0.65) | -0.39% (-0.31) | no change (run 2 within drift) |
| `mapper_dispatch_cpu_read/M34 (34)` | -0.01%, p = 0.93 | +0.01%, p = 0.93 | no change |
| `nes_runahead_budget_mmc3` | -6.67% (-1.19) | -6.03% (-0.74) | **faster, about 5% net, reproduced** |
| `nes_runahead_budget_flowing_palette` | -1.05% (-0.93) | -1.03% (-0.81) | no change (within drift) |
| `nes_run_frame_nestest` | -3.02% (-3.16) | -0.23%, p = 0.12 (-0.37) | no change (run 1 is drift) |
| `nes_run_frame_flowing_palette` | -0.42% (+0.18) | -0.83% (-0.29) | at most ~0.5%; too small to call |
| `nes_run_frame_nestest_fast` | -2.38% (-2.14) | +0.84% (-0.22) | no change (signs differ) |
| `nes_run_frame_flowing_palette_fast` | -0.75% (+0.04) | -0.20%, p = 0.12 (+0.23) | no change |
| `ppu_throughput` | -0.12%, p = 0.73 (-0.86) | +0.42%, p = 0.25 (-0.11) | no change |

**What holds.** The MMC3's cached bank offsets (`prg_offsets` / `chr_offsets`,
recomputed when a bank register or mode actually changes, and in
`load_state`) make its read about
9% faster, and carry through to run-ahead on an MMC3 game at about 5%. Nothing
else the branch claimed is measurable against this tree: the PPU, the frame
loop and the NROM and MMC1 reads do not move outside their controls. The
frame workloads are NROM, so the MMC3 gain is not visible there by
construction.

**What got slower, unexplained.** MMC5 and FME-7 reads are 4.7% and 6.1%
slower, reproduced, yet `git diff c922ed40 HEAD` shows neither
`Mmc5::cpu_read` nor `Fme7::cpu_read` changed: their diffs are an audio
helper and the new required `ppu_peek`. The bench file is unchanged too. Code
layout of the trait-object dispatch is a candidate and is **not shown**: no
disassembly or alignment experiment was run. Neither reaches the frame
benches (both are absent from them) and the effect on a real MMC5 or FME-7
frame was not measured. Recorded as `T-PERF-MAPPER-READ-DRIFT` rather than
reverted, because there is no change on the measured path to revert.

Logs: gitignored `salvaged/evidence/v3.2.0-perf/queue/logs/`.

<a id="v330--the-mapper-read-drift-is-code-placement-t-perf-mapper-read-drift-closed"></a>

### v3.3.0 — the mapper-read drift is code placement (`T-PERF-MAPPER-READ-DRIFT` closed)

The question the section above left open: why MMC5 and FME-7 reads moved
with neither read function changed. First, the instruction streams:
`Mmc5::cpu_read` and `Fme7::cpu_read` disassemble byte-identical at
`c922ed40` and at this tree, and each starts at the same offset within a
64-byte line, so the functions themselves are not the difference. Second,
the A/B: `c922ed40` against this tree (`feat/v3.3.0-backlog`), the
`mapper_dispatch_cpu_read` MMC3, MMC5 and FME-7 workloads, two plain runs,
then two runs built with every function aligned to 64 bytes and every
non-fallthrough block to 32
(`RUSTFLAGS="-C llvm-args=-align-all-functions=6 -C llvm-args=-align-all-nofallthru-blocks=5"`,
both sides). Each cell is the change with the order-bias control in
parentheses.

| workload | plain 1 | plain 2 | aligned 1 | aligned 2 |
| --- | --- | --- | --- | --- |
| MMC3 (4) | **+22.30%** (-0.74) | **+22.46%** (+3.06) | -0.25%, p = 0.10 (-0.02) | -0.05%, p = 0.80 (-0.41) |
| MMC5 (5) | **-4.29%** (-0.53) | **-3.81%** (+2.75) | -0.69% (-0.12) | -0.20%, p = 0.23 (-0.03) |
| FME-7 (69) | **+7.69%** (-0.81) | **+10.49%** (+3.69) | +0.12%, p = 0.38 (+0.92) | +0.08%, p = 0.56 (+0.59) |

Absolute candidate times, plain then aligned: MMC3 1.889 / 1.487 µs, MMC5
2.359 / 2.288 µs, FME-7 2.589 / 2.288 µs.

**Verdict: code placement, not code.** In plain builds the two trees differ by
-4% to +22%, reproduced, with signs that disagree across workloads; with
placement forced, every workload agrees to within 0.7%, which is inside the
controls. No read path regressed, so nothing is reverted, and the ticket is
closed. Plain run 2's control drifted about 3%, which does not explain a 22%
cell, but it is why run 1 carries the weight there.

**What this changes, and what it does not.** The "v3.2.0 import" measured the
MMC3 read 9% *faster*; the same plain-build comparison against the same base
now measures it 22% *slower*, and aligned it is unchanged. So the 9% was never
established as the cached offsets' doing either: it is the same placement
effect, with the sign it happened to have that day. The cached offsets stay
(byte-identical, and simpler to reason about than the masked arithmetic), but
no speed is credited to them. The CHANGELOG's v3.2.0 entry is corrected under
`[Unreleased]`. Its run-ahead figure (MMC3 about 5% faster) does survive
alignment; see the next paragraph.

**Run-ahead, aligned.** `c922ed40` against this tree, `snapshot_restore`'s
`nes_runahead_budget`, four aligned runs (run 2 void: its controls moved 6%
and 8.6%):

| workload | aligned 1 | aligned 3 | aligned 4 |
| --- | --- | --- | --- |
| MMC3 | -6.00% (-2.01) | -7.43% (-0.43, p = 0.20) | -6.20% (-1.05) |
| flowing palette (NROM) | +24.7%, interval +8.5 to +52.7 (-0.32, p = 0.30) | -1.21% (-0.41, p = 0.22) | -0.97% (-0.30, p = 0.30) |

MMC3 run-ahead is 6-7% faster, reproduced three times outside its controls,
so v3.2.0's figure stands; since the MMC3 read itself does not move when
aligned, the gain is not the read's. This compares whole trees, so it does not
say which change made it. The NROM rows are about 1% faster in the two clean
runs, which is too small to claim on two runs; run 1's +24.7% cell is a
disturbed interval, not a result.

**For the next mapper A/B:** a single plain build of
`mapper_dispatch_cpu_read` can move by more than 20% with no change on its
path, and two runs reproduce it, because both runs link the same layout. The
second independent run does not guard against this. Run the aligned build as
well before attributing a change to code.

Logs: gitignored `salvaged/evidence/v3.3.0-perf/drift/`.

<a id="v330--the-round-2-cpu-and-bus-candidates-core-r2-03-core-r2-05-rejected"></a>

### v3.3.0 — the Round 2 CPU and bus candidates (CORE-R2-03, CORE-R2-05: rejected)

The Round 2 audit left two byte-identical speed-ups untriaged (ledger:
`docs/audits/v3.2.0-round2-audit-disposition.md`). Each was built as one
commit on `537e9473` and measured against it with `scripts/perf/ab_check.sh`
on the four frame workloads, twice as plain builds and twice with the aligned
`RUSTFLAGS` from the section above, on the strength of that section's finding.
Each cell is the candidate's change with the order-bias control in
parentheses.

- **CORE-R2-03** stops `Cpu::step` calling `promote_post_step_interrupts`,
  whose `armed_*` / `pending_*` latches nothing in emulation reads any more.
- **CORE-R2-05** builds `run_ppu_to`'s `PpuBusAdapter` once per call instead
  of once per dot.

| run | nestest | palette | nestest_fast | palette_fast |
| --- | --- | --- | --- | --- |
| R2-05 plain 1 | -4.59 (-4.44) | -3.17 (-1.19) | -1.06 (-1.70) | -1.76 (-0.48) |
| R2-05 plain 2 | -1.24 (-0.65) | -2.38 (-0.84) | +1.29 (+0.77) | -1.26 (**+14.8**) |
| R2-05 aligned 1 | +1.38 (-0.27) | +3.14 (-0.62) | +1.45 (-0.55) | +1.61 (-0.34) |
| R2-05 aligned 2 | +0.78 (-1.28) | +3.64 (+0.26) | +1.17 (-0.30) | +1.64 (+0.06) |
| R2-03 plain 1 | **+29.3** (+0.20) | +8.6 (-0.23) | -0.51 (+1.02) | -0.93 (+0.32) |
| R2-03 plain 2 | +0.13 (-0.86) | -0.25 (+0.08) | -1.05 (-0.79) | -1.30 (-1.56) |
| R2-03 aligned 1 | -2.05 (-0.71) | -0.78 (-0.35) | -1.94 (-0.52) | +0.29 (-0.22) |
| R2-03 aligned 2 | -1.22 (**+4.33**) | +1.44 (+1.05) | -1.63 (+0.93) | +4.03 (-0.86) |

Bold marks a disturbed cell: R2-05 plain 2's palette_fast control and R2-03
aligned 2's nestest control, and R2-03 plain 1's two first cells, whose
intervals were wide.

**CORE-R2-05: rejected, it is slower.** Plain, it changes sign on
nestest_fast between runs. Aligned, both runs agree on every workload, and
they agree on a slowdown of 0.8% to 3.6%, outside every control. Why the
hoisted adapter is slower was not investigated: the adapter is three words,
and the result is reason enough not to take the change.

**CORE-R2-03: rejected, no gain established.** Aligned, nestest and
nestest_fast move about 1.2% to 2.1% faster in both runs, but palette changes
sign (-0.78 then +1.44) and the second run's controls reach 4.3%, so the
result is mixed-sign, which the adoption rule rejects. There is a second
reason not to take it as dead code: `snapshot.rs` serialises the latches it
stops updating, so save-state bytes would change though no frame does. A
cleanup that removes the latches belongs with a state-format change, not with
a speed-up.

Logs: gitignored `salvaged/evidence/v3.3.0-perf/candidates/`.

<a id="v299-campaign--the-leads-measured-one-adopted"></a>

### v2.9.9 campaign — the leads, measured (one adopted)

Every row is two `scripts/perf/ab_check.sh` runs on a quiet host. A run starts
only when both the one- and five-minute loads are under 1.5; the start loads
were 0.37-0.74, except the first two bisect steps (1.44 and 1.46). A run is
void if its order-bias control drifts more than 2%. One run (D2, run 1) was
voided and repeated. Each "correct" candidate first passed a byte-identity
gate of 20 harness suites (AccuracyCoin, nestest, the visual-regression and
snapshot-schema audits and 16 others): all five gates pass, and none moved a
golden. Figures are mid estimates, run 1 / run 2, with an asterisk where
p > 0.05.

| candidate | kind | `nestest` | `palette` | `nestest_fast` (shipped) | `palette_fast` (shipped) | decision |
| --- | --- | --- | --- | --- | --- | --- |
| **NL-15** decode flash restores in place | correct | | | | | **adopted**: −11.1% to −12.0% on all four restore workloads, both runs (below) |
| G9 skip `bg_split_state` when no board splits | correct | −1.5 / −0.7 | −2.5 / −2.5 | **+0.7 / +1.1** | −2.0 / −2.7 | rejected: mixed sign |
| D2 `FrameCounter::tick` skips quiet cycles | correct | **+1.6 / +1.3** | −2.0 / −1.9 | +0.8 / +0.0\* | −2.7 / −2.3 | rejected: mixed sign |
| D4 cache `Pulse::muted` | correct | +1.1 / +0.8 | +0.6 / −1.2 | +0.8 / +0.5 | +0.2\* / −0.7 | rejected: inconsistent across runs; run 2's control drifted −1.2% on `palette` |
| U1 one read for an unmapped address (the never-measured lead) | correct | −0.3 / −0.5 | −1.4 / −1.7 | **+0.7 / +0.4** | −1.8 / −0.5 | rejected: mixed sign |
| G4 no index-framebuffer store | ceiling | −1.0 / −1.0 | −0.4 / −0.6 | −0.8 / −1.2 | −2.0 / −1.0 | room of about 1% (the runs now agree) |
| G5 no open-bus decay loop | ceiling | −0.3\* / −0.1\* | +0.2\* / −0.1\* | −0.4 / +0.5 | +0.1\* / +1.1 | no room: nothing significant in a consistent direction |
| G6 no BG-pattern A12 reports | ceiling | −0.5 / −1.9 | +0.3 / +0.6 | −1.9 / −2.3 | −0.1\* / −0.7 | room of under 2%, and it is a ceiling: the reports are what the MMC3 counts |

**NL-15**, on `nes_restore_flash_*` and `nes_restore_quiet_flash_*` (GTROM
and UNROM 512): run 1 −11.7 / −11.7 / −11.7 / −11.1%, run 2 −11.4 / −11.7 /
−11.4 / −12.0%. Every control is within 0.4%, except one at −0.8%. The
restore used to decode the flash diff into a fresh buffer the size of the whole
flash (512 KiB on the largest board) and then copy it in; run-ahead does that
every frame. `decode_sector_diff` already checks the whole diff before its
first write and rebuilds the entire buffer from the original image plus the
flashed sectors, so decoding straight into the live flash gives the same bytes,
and a refused diff still leaves it untouched (pinned by
`sector_diff_length_is_exact_and_refusal_writes_nothing`). The commit point is
also unchanged: the old code copied into the flash at exactly the point where
the in-place decode now writes.

**What the three "room" ceilings bought.** v2.9.8's ceilings put G9, D2 and D4
at 2-7%. Their correct versions capture part of it on the palette workloads,
about 2-2.7%, but G9 and D2 each cost about 1% on one `nestest` workload, and
a mixed sign is a rejection, not an average. They stay leads; each would need
a version that does not tax the other path.

**The palette-workload offset, bisected** (v2.9.8's lead). Measured on the
v2.9.8 feature branch, `palette_fast`, run against an earlier commit:

| step | span (commits after v2.9.7) | `palette` / `palette_fast` | `nestest_fast` |
| --- | --- | --- | --- |
| `e3debc9c` → `ccd695db` | 0 → 20 (includes the emphasis model `508bc5fc`) | +1.6 / +1.7 | +0.8 |
| `e3debc9c` → `8f26671a` | 0 → 36 | +2.6 / +2.5 | +1.1 |
| `63850aa7` → `33ea0572` | 37 → 41 (after the /NMI removal) | +5.0 / +4.3 | +0.9 |
| `63850aa7` → `02a956cb` | 37 → 55 | +3.0 / +3.7 | +0.3 |

So the offset has two parts. About 2.5% arrives before the /NMI removal, and
about half of that before commit 20, which is where the emphasis model is.
About 4% arrives in the four commits after it. Of those, `41ab28f4` is a rename,
`5fe98006` changes only the save-state load path, and `8f449691` deletes tests.
That leaves **`33ea0572`** (movies and netplay carry every emulation option) as
the one step those four commits contain that can reach the per-frame path. It
is named as the suspect, not established: one more step, `8f449691` →
`33ea0572` alone, would settle it. **Found and localized; not fixed in
v2.9.9.** Nothing here is claimed as a speed-up beyond NL-15.

**That step, measured (v3.0.1 cycle, recorded v3.1.0).** `8f449691` →
`33ea0572` alone, `scripts/perf/ab_check.sh`, two independent runs on a quiet
host, A/B/A order-bias drift at most 0.95%:

| workload | run 1 | run 2 |
| --- | --- | --- |
| `nestest` | +1.5% | +1.8% |
| `palette` | +0.4% | +1.9% |
| `nestest_fast` | +0.5% | +1.1% |
| `palette_fast` | +1.4% | +0.5% |

Slower on all four workloads in both runs, so the direction is established
and `33ea0572` is confirmed as a contributor. It is **not** the 4-5% the
bisection step showed: its size is 0.4-1.9%, and the runs disagree about which
workload pays most. The commit adds a module and accessors but nothing to the
frame loop, which leaves code layout or inlining as the working explanation,
untested. No change is adopted; the lead is closed as measured. Logs:
`salvaged/perf-v3.0.1-palette-ab/` (gitignored).

<a id="v340--the-egui-036---037-move-no-pacing-or-frame-time-change-resolvable-on-a-contended-host"></a>

### v3.4.0 — the egui 0.36 -> 0.37 move: no pacing or frame-time change resolvable on a contended host

**Finding: nothing measured here attributes a change to egui 0.37, and the
host was too loaded for these numbers to rule a small one out.** The move
(egui / egui-wgpu / egui-winit 0.37.0, wgpu still 30, the vendored egui-winit
removed) changes only the frontend; the chip crates and `rustynes-core`'s
whole dependency graph are identical to v3.3.0 (zero diff under
`crates/rustynes-{core,cpu,ppu,apu,mappers}`, and `cargo tree -p rustynes-core`
lists the same 82 packages on both sides).

**Frame pacing, the v2.9.3 method, with two departures stated first.** Release
frontends from v3.3.0 (`86114215`, egui 0.36, built in a detached worktree) and
from the egui 0.37 commit, run alternately (old, new, old, new), 45 s each,
`RUSTYNES_PERF_LOG=1`, `tests/roms/assorted/flowing_palette.nes`, Mailbox, a
119.991 Hz KDE Wayland monitor. Departures: the one-minute load average was
**17-25 on 20 cores** throughout (other agents' builds; the method asks for
under 2), and the maintainer's config had **run-ahead 1** (v2.9.3 used 0); the
config was not edited. Values are the mean over the 35 per-second rows after
three warm-up rows; every capture passed `perf_log_check.py`.

| | old 1 | new 1 | old 2 | new 2 |
| --- | --- | --- | --- | --- |
| load (1 min) at start | 25.3 | 23.2 | 17.2 | 22.5 |
| presented mean (ms) | 9.14 | 8.39 | 9.06 | 8.94 |
| presented p50 | 9.50 | 8.48 | 9.40 | 9.01 |
| presented p95 | 16.61 | 13.35 | 18.29 | 16.94 |
| presented p99 | 23.03 | 16.18 | 23.40 | 22.36 |
| redraw wait (`rwait`) p95 | 7.71 | 8.18 | 7.27 | 7.31 |
| egui UI time (`rui`) p95 | 0.00 | 0.00 | 0.00 | 0.00 |
| produced p99 | 22.31 | 20.15 | 20.76 | 21.85 |
| cost p95 (emulation work) | 12.17 | 9.38 | 11.63 | 11.48 |

**Reading it.** The first pair favours the new build on every present column,
but its `cost p95` (the emulation work, which egui does not touch) is also 23%
lower, so that capture ran on a quieter machine, not on better code. The
second pair, whose `cost p95` agree within 1.3%, differs by at most 1.35 ms on
any present percentile (p95; the new build lower), inside what the first pair
shows contention alone can move. `rui` reads 0.00 in all four, so these
captures do not measure egui's own cost at all. (**Corrected below**: this
paragraph first said the egui pass was "too short to register at this column's
resolution". It was not recorded at all. `ui_cost` was set only on the locked
branch, and these captures ran on the overlay-hidden branch, where the egui
build happens inside the paint closure and its time lands in `rwait`. v3.4.0
times it there too.) Not measured: a quiet host, run-ahead 0, an open overlay,
Fifo, 60 Hz.

**The CI frame-time gate** (`bench_regression_check.sh`, then
`bench_relative_check.sh` with `BENCH_BASE_REF=86114215`), which benches
`rustynes-core`'s `full_frame` and therefore the identical code on both sides:

- Absolute ceiling: PASS, 6.618 / 2.934 / 3.906 / 2.650 ms/frame (nestest,
  flowing_palette, and their `_fast` variants) against 10 ms.
- Relative, run 1: **FAIL**, `nestest_fast` +66.06% (4.024 -> 6.682 ms,
  14.18% robust CV) and `flowing_palette_fast` +23.83% (44.29% CV).
- Relative, run 2, minutes later, same two commits: NO VERDICT,
  `nestest_fast` **-6.86%** and `flowing_palette_fast` **-24.48%**.

Identical code produced +66% and then -7%: the failure is the contended host,
the gate's "beyond 3x the measured noise" exception firing on a noise
estimate that was itself too low. It is recorded rather than re-run until it
passes. Raw pacing CSVs and both gate logs were kept in the session scratch
directory, not in the repository.

#### The release A/B against v3.3.0 (2026-10-18): no regression of that kind; `flowing_palette_fast` about 1.7% slower

The plan held the cut until `scripts/perf/ab_check.sh` ran twice against v3.3.0
(`86114215`). Four runs, candidate `e5a9dd59` (the release's code; later commits
are docs, screenshots and the version bump), through `scripts/perf/quiet_ab.sh`.
**Host conditions, stated because they bound the result:** another session's
QEMU held one core busy throughout, so the queue's quiet threshold was raised
from 1.5 to 3.0 (one-minute load 2.0-3.0 at each start); `ab_check.sh` pinned
its own cores. Two plain runs and, because plain builds can measure link layout
(`docs/agents/perf-and-panels.md`), two aligned runs
(`-align-all-functions=6 -align-all-nofallthru-blocks=5` on both sides):

| workload | aligned 1 | aligned 2 | plain 1 | plain 2 |
| --- | --- | --- | --- | --- |
| `nes_run_frame_nestest` | +0.27% | +0.06% (p 0.37) | -1.95% | -2.39% |
| `nes_run_frame_flowing_palette` | +1.31% | +1.09% | -1.49% | -0.73% |
| `nes_run_frame_nestest_fast` | -0.61% | -0.68% | +1.03% | +0.28% |
| `nes_run_frame_flowing_palette_fast` | +1.69% | +1.65% | +1.55% (p 0.33) | +0.29% |

Order-bias control (the reference against itself, last): up to -2.86% in the
plain runs and up to +0.74% in the aligned ones, so the plain columns carry
more drift than signal and only the aligned pair is read. Positive is slower.

**Reading.** Nothing resembles the +66% above, which was host contention as it
looked. The aligned runs agree with each other within 0.25 percentage points
on every workload, and the signs are mixed (one workload faster, three slower),
so by the adoption rule's standard there is no single effect to name. The one
movement on a shipped `_fast` path that both aligned runs reproduce above their
drift is `flowing_palette_fast`, about 1.7% slower than v3.3.0. It is recorded
here, not chased before the release: under 2%, mixed with a faster
`nestest_fast`, and not attributed. The CI frame-time gate on the release PR
passed. Logs are in the session's scratch (`ab/plain{1,2}.log`,
`ab/aligned{1,2}.log`), not the repository.

#### The egui cost itself, measured by instruction count: +10.2% per shell frame, about 3 µs

Neither measurement above reaches egui: the pacing captures never recorded it,
and the CI gate benches the core. So the shell was measured directly, with a
method that host load does not move. `ui_shell::tests::shell_frame_cost_probe`
(ignored by default) builds the always-on shell, menu bar and status bar, on a
bare `egui::Context` with the app's fonts and theme, tessellates each frame, and
reports per-frame build and tessellation time, shapes, vertices, indices and
texture-upload bytes. The same probe ran in a v3.3.0 worktree (egui 0.36.2) and
on the v3.4.0 branch (egui 0.37.0), release builds, under
`perf stat -e instructions:u`. The two repeats of each agree to within about
2,000 instructions in 240 million, so the count is the reliable number here; the
microsecond figures are wall time on the same loaded host.

| 1,200 frames | egui 0.36.2 | egui 0.37.0 | change |
| --- | ---: | ---: | ---: |
| instructions, idle | 220.24 M | 240.96 M | +9.4% |
| instructions, pointer sweeping the menu bar | 241.72 M | 264.26 M | +9.3% |
| instructions per frame (fixed cost of an 11-frame run removed) | 173,500 | 191,200 | **+10.2%** |
| build, per frame (wall) | ~19 µs | ~22 µs | |
| tessellation, per frame (wall) | ~3.8 µs | ~4.4 µs | |
| vertices / indices per frame, idle | 476 / 858 | 476 / 858 | same |
| texture upload after warm-up | 0 B | 0 B | same |

The fixed cost (process start, font loading) is 14.0 M against 13.6 M
instructions, the same on both versions. The extra cost is per frame and real.
In absolute terms it is about 3 µs a frame, under 0.02% of a 16.6 ms frame,
so it cannot explain a visible slowdown. Nor is there font-atlas churn: neither
version uploads texture data after the first frames.

**Where the extra instructions go** (`perf record -e instructions:u`, 6,000
frames each, symbols diffed). Several rows are only renames and inlining
changes that cancel (`run_ui_dyn` vs `run_pass_dyn`, `AtomLayout` vs
`ContainerAtom`, the galley cache moving modules). What remains:

- **Text tessellation, the largest share.** `Tessellator::tessellate_shape`,
  into which the text and rect paths inline, rises from 94.5 M to 132.8 M
  instructions (+40%), on an identical mesh. epaint 0.37's `tessellate_text` now
  checks, for each vertex of each text row, whether it belongs to a colour glyph
  (the colour-emoji support, egui #8490 and #8545). The shell draws no colour
  glyphs, so this is pure overhead for it, and it is inside epaint. Isolated
  with an egui-only reproduction (120 labels; a rects-only scene as the
  control), instructions per `Context::tessellate`: text 620,292 on 0.36.2,
  999,863 on 0.37.0 and on `main` (`86099aca`), **+61.2%**; rects +0.18%.
  Removing the colour-glyph code returns text to 627,024. Short-circuiting the
  check at its call site does not help (1,000,343), so the cost is the
  conditional write's presence in the per-vertex closure, not running it.
  Branching once per row, with the 0.36 loop body for rows without colour
  glyphs, gives 654,382 and passes epaint's tests. Reported upstream with the
  reproduction and that fix as
  [emilk/egui#8731](https://github.com/emilk/egui/issues/8731) (2026-10-17).
  The rect paths diff as equivalent between the versions.
- **Hovering draws more**: with the pointer sweeping the menu bar, 0.37 emits
  542.6 vertices and 1,151.9 indices a frame against 0.36's 513.0 and 1,018.8,
  a different hover highlight, not a cost of the idle shell.
- **egui 0.37's per-widget style resolution**, the new theme-provider layer
  (egui #8153): `AtomLayoutStyle::apply` and `DefaultStyle`'s `StyleProvider`,
  about 13 M over the run with no 0.36 counterpart, and a net of about 3 M
  more in font metrics lookups (`FontsImpl::family_metrics` / `family_key`,
  8.7 M, replacing 0.36's `Font::styled_metrics`, 6.1 M) from the restructured
  font fallback (`Family`, `FaceStore`).

None of this is RustyNES code, and nothing in the shell's own use of egui
changed cost. Not adopted: caching the shell's tessellated output across frames
when egui requests no repaint (the idle probe shows 2 repaint requests in 1,200
frames, so it would usually hit). It would save at most the ~26 µs of the whole
pass, less whenever a status-bar readout changes and forces a rebuild, against
the risk of showing a stale UI.

**`rui` is now recorded on the overlay-hidden path.** The redraw handler calls
`run_shell_ui` and `paint_shell` directly there (exactly what `render_shell`
does) and times the first. This `rui` sits inside `rwait`, not `rwork`, since
the egui pass runs in the paint closure after the wait clock restarts. One 20 s
capture on the same ROM and display, on a loaded host, reads `rui` p50
0.312 ms, mean 0.372, p99 1.638 (it read 0.000 before). That is about 14 times
the probe's ~22 µs build. The live pass also covers what the probe leaves out:
`take_egui_input` from winit, the extra closure's windows (save states, the
virtual pad, scripts), the debugger's hidden panels, and a contended host. The
gap is **not yet attributed**. It is the next thing to measure, with a quiet
host and the probe extended toward the live pass. (**Attributed below.**)

#### The live winit thread: a frame hash and per-frame stats were half its CPU; both fixed

**Finding: the live gap is cold execution, not extra egui work, and profiling
it found two real costs, neither of them egui. Fixing them halves the winit
thread's CPU time.** A 25 s call-graph profile of the live frontend's winit
thread (`perf record -g --call-graph fp`, a release build with line tables and
frame pointers in its own target directory, `flowing_palette.nes`, perf log
on, load 7-10):

| inclusive share of the winit thread | % |
| --- | ---: |
| `Gfx::render_with_overlay` (the present path) | 65.0 |
| of which `fnv1a64`, the frame-upload skip's hash | **29.0** |
| `run_shell_ui`, the egui pass | 14.8 |
| `SampleRing::stats`, the perf statistics | **11.6** |

**The egui pass is ordinary.** Folded beneath `run_shell_ui` it is the menu bar
36%, egui's pass machinery 22%, tessellation 21% and the status bar 14%, the
probe's composition. What differs is how warm it runs. The probe paced like
the live app (`RUSTYNES_SHELL_PROBE_SLEEP_MS=8`) builds in 55.0-63.7 µs
against 21.2-22.7 µs back to back, and with a 32 MiB cache sweep between
frames (`RUSTYNES_SHELL_PROBE_EVICT`) in 64.7-106.5 µs. Between redraws the
CPU drops clock and the caches go cold, so a pass that runs once per 8 ms costs
3-5 times its hot cost. The remainder is the live pass's extra work and the
loaded host. No egui defect sits in the gap.

**The frame-upload hash (v2.3.3 F4) cost about 30 times what it saved.** The
skip exists so that a duplicate present (the 120 Hz display shows each 60 fps
frame twice) does not re-upload 245,760 identical bytes. It decided that with
a byte-wise FNV-1a hash, documented as cheap and vectorisable. It is neither.
Each byte's multiply depends on the previous one, so nothing vectorises.
Measured in a standalone release build (frames alternating new and duplicate):

| frame-change check, per redraw | µs (two runs) |
| --- | ---: |
| byte-wise FNV-1a (v2.3.3 to v3.3.0) | 206.4 / 206.8 |
| netplay's multiply-rotate digest | 13.6 / 13.6 |
| exact compare against a copy, copy on change (v3.4.0) | **7.8 / 7.6** |
| a 245,760-byte memcpy, the CPU side of the upload it saves | 6.3 / 6.0 |

v3.4.0 keeps the skip and decides it by comparing against a copy of the last
uploaded frame (`remember_if_changed`). It is about 27 times faster, and an
exact compare cannot collide, where a hash could in principle have shown a
stale frame. The same code path runs in the browser build.

**The perf statistics were built for consumers that were not listening.**
Housekeeping built the full `PerfView` on every produced frame. That means
copying and sorting each 600-sample window, the emulator-side ones while
holding the emulator lock. Meanwhile the perf log keeps one view a second, a
closed Performance or Latency panel keeps none, and the fps readout sorted a
window only to take its mean. From v3.4.0 the view is built only when one of
those panels is open or the log is due a row (`PerfLogger::row_due`, the test
`record` already applies). The run-ahead throttle reads the one window it
needs every frame, and the fps readout uses an unsorted mean.

**Measured, live, before and after both fixes**: the two binaries built with
identical flags, alternated before / after / before / after, 20 s each, the
winit thread's CPU time (`perf stat -e task-clock -t`) over 15 s after a 5 s
warm-up, which host load moves far less than it moves wall time:

| capture | load | winit thread CPU (ms / 15 s) | fps | presented p95 (ms) |
| --- | ---: | ---: | ---: | ---: |
| before | 6.97 | 1,062.6 | 60.23 | 14.62 |
| after | 6.05 | **573.6** | 60.25 | 14.32 |
| before | 5.61 | 1,045.9 | 60.25 | 9.03 |
| after | 4.94 | **540.0** | 60.25 | 8.52 |

**-46% and -48%**, the same sign in both pairs: from about 7.0% of a core to
about 3.7%. The frame rate and the pacing are unchanged, as they should be on
a vsync-bound present. The saving is CPU and power, and a shorter emulator-lock
hold. The host load fell across the four captures, so a quiet-host repeat is
still worth taking. With load spread that wide, `rui` p50 reads 0.05-0.07 ms on
both builds; the earlier capture's 0.31 ms was at a higher load.

**The emulation thread, profiled the same way, held one more.** Every snapshot
restore rebuilt the APU's band-limiting buffer through `BlipBuf::new`, which
recomputes the windowed-sinc kernel: 8,192 `sin` / `cos` evaluations for a
table that never changes (`Kernel::new` takes no arguments). With run-ahead 1
that runs every frame, and rewind and netplay rollback restore too. It was 1.8%
of the emulation thread (`Kernel::new` 0.82%, `sinf32` 0.52%, `cosf32` 0.46%).
v3.4.0's `read_blip` copies the live buffer's kernel instead
(`BlipBuf::with_kernel`). The table is identical either way. The gates confirm
it: APU and core 431/0/3, the accuracy battery 508/0/4, the commercial-ROM
suite with its audio digests 759/0/9, and a new bit-for-bit restore test,
`a_restore_reproduces_the_sample_stream_bit_for_bit` (mutant caught: the
restored phase dropped). Emulation-thread instructions over 15 s, run-ahead 1,
alternated: 74.349 G -> 73.277 G and 74.352 G -> 73.215 G, **-1.44% and
-1.53%**. The CPU-time column from the same captures had mixed signs on a host
at load 4-7, so no timing gain is claimed. The instruction count is the
evidence, and byte identity is the reason it is safe to adopt.

Not adopted, measured as a candidate: reusing the previous frame's egui output
when nothing changed (no input, no repaint requested, an identical
`ShellFrame`). Live, it would save most of the ~0.05-0.3 ms pass on most
redraws, but its correctness depends on every input to the shell being in the
"unchanged" test, including config edits made by hotkeys outside egui. A missed
one shows a stale menu with no error, which is a worse failure than the cost.

<a id="v381-the-web-demo-in-the-browser-t-web-perf-decision-finding-no-code-change"></a>

### v3.8.1 — the web demo in the browser (T-WEB-PERF, decision: FINDING, no code change)

The maintainer reported the live demo, deployed from `7b3e35d6` (#814), as much
slower than before. Measured on 2026-12-21 with `scripts/perf/web_demo_bench.py`
(new in this release), on one Linux host with an RTX 3090. Google Chrome 159
ran headed, so WebGPU used the real GPU (adapter `nvidia|ampere`), and
Playwright's Firefox 148 ran headed too. The demo ROM was
`tests/roms/ghost/ghost_demo.nes` (CC0-1.0). Every run took 10 s after a 5 s
warm-up, and the variants were interleaved.

**Every number here was measured under heavy load.** The 1-minute load average
stood between 22 and 49 on 20 hardware threads, mostly from a long simulation
job on the same machine, and it never fell under 22. No idle-machine figure
exists; treat every wall-time column as "on a machine that is two-thirds busy".

**There is no working older version to regress from.** Chrome refused the
display shader of the pre-#814 deployment (`9d22eb72`) and of v3.8.0
(`97e09d90`) ("'textureSample' must only be called from uniform control flow").
Their canvas kept a 1x1 drawing buffer, so they drew nothing. The emulator
still ran behind the blank canvas, at the same speed:

| Build (Chrome, headed, 3 interleaved rounds, load 24-28) | Canvas | Presented Hz | Present p50 / p99 ms | Emulated Hz |
| --- | --- | --- | --- | --- |
| `9d22eb72` (deployed before #814) | 1x1, no picture | 39.3 / 47.7 / 54.7 | 17.0-20.0 / 44-69 | 55.7-58.9 |
| `97e09d90` (v3.8.0) | 1x1, no picture | 40.5 / 50.6 / 34.7 | 17.2-29.0 / 55-70 | 58.1-59.2 |
| `7b3e35d6` (main, #814) | 768x720, draws | 50.2 / 42.2 / 42.0 | 17.1-19.4 / 48-59 | 59.1-59.7 |

The resize-per-redraw that #814 added does not reconfigure the surface every
frame: no run logged a `GPUCanvasContext.configure` inside the measurement
window.

**Where the main thread goes.** A profiling build (wasm name section kept,
`data-keep-debug` plus wasm-opt `-g`) was sampled for 10 s at load 46, and
`scripts/perf/web_profile_breakdown.py` weighted each sample by its time delta,
as DevTools does. The main thread was 98.56% busy:

| Inclusive share of the busy time | |
| --- | --- |
| `EmuCore::produce_one_frame` | 82.57% |
| of which `Nes::run_frame` (the core) | 78.66% |
| egui (`Context::run_pass_dyn`) | 2.77% |
| audio (`wasm_audio::push_samples`, `postMessage`) | 2.05% |
| `Queue::write_texture` (the frame upload) | 0.81% |
| `PerfStats::view` (the sorted windows) | 0.30% |

The self time is the core's ordinary hot path: `run_ppu_to` 26.56%, `cpu_clock`
9.31%, `emit_pixel` 6.39%, `end_cycle` 5.03%, `tick_oam_bus` 4.74% and
`tick_sprite_eval_per_dot` 4.52%. The frontend is not where the time goes.

**CPU per frame, wasm against native, at the same load.** The browser's renderer
process spent 14.1-15.8 ms of CPU (user plus system) per emulated frame at load
42-49. That is CDP `SystemInfo.getProcessInfo` over 10 s, divided by the
frames the producer posted. The shipped v3.8.0 native binary, headless on the
same ROM (`rustynes test-rom --frames 3000`, which also hashes its output),
spent 9.1 ms of user CPU per frame at load 43-47. On an idle host the same
figure is about 4 ms, so the load roughly doubles the CPU a frame costs.

The whole renderer costs 1.55-1.74x the native binary (14.1 / 9.1 and
15.8 / 9.1). The renderer also runs egui, wgpu, the audio push and the browser's
own work. Scaled by the core's 78.66% share, the core alone comes to 11.1-12.4 ms
a frame, or about 1.22-1.37x native, which is normal for WebAssembly. The two
measures are not exact counterparts. The native figure is user time only, and
its binary does work the page does not. The renderer figure covers every
thread of the process (the AudioWorklet, compositor and GC threads too), while
the 78.66% share is the main thread's alone; that, and the system time it
includes, push the estimate up, while the native binary's extra work pulls it
down. So 1.22-1.37x is an estimate with errors in both directions, not a bound. On a quiet machine the demo should fit
its 16.64 ms frame. That prediction was not measured.

**Measured and not adopted:**

- **Run-ahead 0 instead of the default 1:** no difference (4 interleaved rounds,
  load 33-44: presented 21.4 Hz against 20.8 Hz, emulated 53.1 Hz against
  52.4 Hz). The run-ahead budget throttle (`RUNAHEAD_THROTTLE_ENGAGE`, 75% of the
  frame budget on the median produce cost, `emu.rs`) had already turned
  run-ahead off on this loaded host. On a quiet host run-ahead stays on and
  doubles the core's work per frame; that cost was not measured.
- **`-C target-feature=+simd128`** (the wasm rustflags; wasm-opt's
  `--enable-simd` only permits SIMD and does not create it): no difference (4
  rounds, load 29-45: presented 19.6 Hz against 20.3 Hz, emulated 49.8 Hz
  against 49.2 Hz). The wasm shrank from 4,908,000 to 4,846,144 bytes gzipped.
  The core's per-dot code does not vectorise, and the flag would drop browsers
  that lack WebAssembly SIMD.

**Firefox is the open item.** Playwright's Firefox emulated only about 10 frames
a second, with main and `9d22eb72` alike, on WebGPU (9.7 and 10.6 Hz) and with
WebGPU off on the WebGL2 path (9.5 Hz). So the cost is on the CPU side, not in
the GPU backend. Firefox hides its adapter details (`requestAdapter` returns one
with an empty `info`), so whether it used the GPU is not known. Whether a user's
Firefox behaves the same was not measured: Playwright drives its own Firefox
build. Ticket `T-WEB-FIREFOX-SLOW`, diagnosed in the
[next section](#v381-firefox-t-web-firefox-slow-decision-finding-the-slow-firefox-is-playwrights-build):
the slow Firefox is Playwright's build, which runs WebAssembly without the
optimising compiler, and three times slower than Mozilla's baseline-only figure
even so; Mozilla's Firefox emulates the demo at full speed.

**Headless Chromium is not a measurement of drawing.** On this host it has no
GPU: WebGPU falls back to SwiftShader (`google|swiftshader`), which runs every
GPU pass on the CPU. The earlier headless figures from #814 (p50 8.4 ms, p99
25 ms) were taken that way.

<a id="v381-firefox-t-web-firefox-slow-decision-finding-the-slow-firefox-is-playwrights-build"></a>

### v3.8.1 — Firefox (T-WEB-FIREFOX-SLOW, decision: FINDING, the slow Firefox is Playwright's build)

The section above measured about 10 emulated frames a second in Firefox. That
figure belongs to the Firefox build Playwright installs (148.0.2, Playwright's
patched build), not to Firefox. Mozilla's Firefox 162.0.1, as a Linux
distribution ships it, emulates the same page at the full 60 frames a second
on the same loaded host (how many pictures reach the screen on its WebGL2 path
is the open point below). Measured on 2026-12-22 between 04:03 and 04:31 UTC on the host of
the section above. **All of it was measured under load:** the 1-minute load
average was 14 to 28 throughout. The build was main's demo at `7b3e35d6`, plus
the profiling build of the section above for the profiles. The ROM was
`tests/roms/ghost/ghost_demo.nes`.

**Method.** `web_demo_bench.py` can only drive Playwright's Firefox. So a second
harness ran each Firefox with no automation attached (since committed as
`scripts/perf/web_demo_selfbench.py`). It served a copy of the
build with the bench's probes injected as the page's first script. It started
the browser binary with a fresh, throw-away profile (`-no-remote`, preferences in
`user.js`). The page loaded the ROM itself through the same `#rom-input` change
event, warmed up 5 s, counted 10 s and posted its counts back. The harness
measured Playwright's binary the same way, as a control. `user.js` set
`media.autoplay.default` 0 and `media.autoplay.blocking_policy` 0 (sound
starts without a click), `dom.webgpu.enabled` true only where noted, and,
to keep prompts off the screen, `browser.shell.checkDefaultBrowser`,
`browser.aboutwelcome.enabled`, `datareporting.policy.dataSubmissionEnabled`,
`datareporting.healthreport.uploadEnabled`,
`toolkit.telemetry.reportingpolicy.firstRun`,
`browser.sessionstore.resume_from_crash` and `browser.tabs.warnOnClose` false,
`app.update.disabledForTesting` true,
`browser.startup.homepage_override.mstone` `"ignore"`, and
`startup.homepage_welcome_url` and `startup.homepage_first_run_url`
`"about:blank"`. Nothing else differed from the defaults, except that the
profiled runs below also set `dom.allow_scripts_to_close_windows` true so the
page could end the run. Each configuration
ran twice, interleaved. The figures below are emulated frames a second, one
per round:

| Browser (unautomated, headed unless noted) | WebGL2 (the default on this host) | WebGPU (`dom.webgpu.enabled`) | Headless, WebGL2 | Baseline compiler only (headed, WebGL2) |
| --- | --- | --- | --- | --- |
| Mozilla Firefox 162.0.1 | 59.29 / 59.28 | 60.74 / 58.70 | 59.30 / 59.64 | 51.89 / 52.32 |
| Playwright's Firefox 148.0.2 | 17.22 / 19.46 | 24.82 / 15.87 | 17.69 / 20.18 | 17.33 / 19.31 |

Playwright's build gave about 10 in the section above at load 39-42 and 16 to 25
here at load 14-20: a build bound by its CPU follows the load.
Mozilla's Firefox kept 56 to 63 frames in every whole second from the first
second after the ROM loaded, so there is no slow start while the optimising
compiler catches up. Driven by Playwright (`web_demo_bench.py --browser firefox
--headed`, load 14 to 28), Playwright's build gave 22.32 and 16.62 by default
and 22.09 and 23.13 with the baseline compiler only. So automation is not what
makes it slow: the build is slow without it.

**The build has no optimising WebAssembly compiler.** With the baseline compiler
turned off (`javascript.options.wasm_baselinejit` false), which leaves only the
optimising one (Ion), Mozilla's Firefox ran the demo at 53.33 frames a second.
That was a single run, at load 18-19, and was not repeated, so its gap to
the default's 59.3 is not explained; compiling every function up front ends
before the warm-up, so it is not that, and load noise was not ruled out. Playwright's build failed to start it: `no WebAssembly compiler available`.
That happened driven by Playwright and unautomated alike. Turning the optimising
compiler off (`javascript.options.wasm_optimizingjit` false) changed nothing in
Playwright's build (the last column). In Mozilla's Firefox it cut the rate from
59.3 to 52.1, but that understates Ion's worth: at 59.3 the frame loop is paced
to the display and the main thread has time to spare, while at 52.1 it is
saturated (rAF fell to 19-21 a second). A saturated thread at 52.1 frames
spends about 19.2 ms a frame on everything (1,000 / 52.1), the browser's own
work and the load's contention included. The default spends about 14.4 ms a
frame on the main-thread items the profile below names: their union is 83.36%
of 10 s over 579 frames, less than the 85.25% their inclusive shares add up to
because the audio push runs inside `produce_one_frame`. The per-frame penalty
of losing Ion is therefore roughly a third, more than the 12% drop in the rate
shows.
It is a rough estimate from two different measures: the 19.2 ms includes work
the 14.4 ms leaves out, and the 14.4 ms comes from a profiled run of the
profiling build while the 52.1 comes from unprofiled runs of the release
build.

So Playwright's build runs the demo's WebAssembly without Ion. **That is only
part of its gap:** it also runs about three times slower than Mozilla's own
baseline-only figure, and why was not established (debug-mode code, the build
or the version; see below). Firefox compiles WebAssembly in a slower,
baseline-only debug mode while a debugger
observes it: the same `no WebAssembly compiler available` error then appears
with the baseline compiler off ([bug 1719615](https://bugzilla.mozilla.org/show_bug.cgi?id=1719615)
limited that mode to an open debugger). That is the likely reason, given that
Playwright's build carries its automation layer built in. It was not
confirmed, because the reason lies inside that build. A Mozilla release of
148 was not measured, so the version gap (148 against 162) is not separated
from the build. The missing compiler is not a version difference, though:
Firefox has had Ion for WebAssembly throughout. Since Firefox 140, Firefox
compiles every module with its baseline compiler first and moves hot functions
to Ion on helper threads ("lazy tiering",
[bug 1957504](https://bugzilla.mozilla.org/show_bug.cgi?id=1957504)). The
per-second counts above show that this happens within the first second for
this module.

**Where Firefox spends the main thread.** A Gecko profile (Firefox Profiler,
`MOZ_PROFILER_STARTUP`, 1 ms interval, `js,stackwalk,cpu`, written at a clean
exit through `MOZ_PROFILER_SHUTDOWN`) of the content process's main thread
over the last 10 s of measuring, with each sample weighted by its time delta
as `web_profile_breakdown.py` does for Chrome. The shares are of all samples,
busy and idle:

| Main thread, inclusive | Mozilla 162, 57.9 Hz, load 17.2 | Playwright 148, 15.1 Hz, load 16.8 |
| --- | --- | --- |
| `EmuCore::produce_one_frame` | 77.71% | 95.37% |
| of which `Nes::run_frame` (the core) | 74.23% | 94.39% |
| egui (`run_pass`) | 4.67% | 1.56% |
| audio (`wasm_audio::push_samples`) | 1.89% | 0.63% |
| `Queue::write_texture` | 0.45% | 0.06% |
| `PerfStats::view` | 0.53% | 0.18% |

The self time has the shape Chrome's has. In Mozilla's Firefox:
`run_ppu_to` 20.37%, `cpu_clock` 7.67%, `emit_pixel` 7.32%, `tick_oam_bus` 4.55%,
`Cpu::step` 4.40% and `end_cycle` 4.23%. In Playwright's build: `run_ppu_to`
28.53%, `cpu_clock` 14.22%, `emit_pixel` 9.96%. The core costs about
0.742 x 10 s / 579 frames = 12.8 ms a frame in Mozilla's Firefox, and about
0.944 x 10 s / 151 = 62.5 ms in Playwright's build. That is 4.9 times as much,
for the same code. The 12.8 ms is in line with the 11.1-12.4 ms that the
section above estimates for Chrome's core at a higher load (22-49), from a
different profiler and a different measure, so the two are in the same range
under heavy load; that is not a measured parity, and there is no idle-host
figure for either.

**Pacing is not the cause.** The 10 frames a second is not a timer or rAF
artifact. In Playwright's build the core holds the main thread 94% of the time,
so `requestAnimationFrame` fires only 5 to 8 times a second and the frame loop
emulates about 3 frames per callback to catch up. In Mozilla's Firefox,
headed and headless give the same emulated rate. Note one open point: on the
WebGL2 path, Mozilla's Firefox fired `requestAnimationFrame` only 31 to 44
times a second while it emulated 59, where on WebGPU it fired 60.3 to 64.1
times (and the app called `getCurrentTexture`, one per presented frame, 60.4
to 64.2 times; the WebGL2 path has no such count). The two are separate
probes counted over the same window, so one more of one than the other (0.1 a
second over 10 s) is a call at the window's edge, not a mismatch. The rAF
probe counts callbacks, not pictures, and was taken at load 14-20. Whether a
user sees fewer than 60 pictures a second on Firefox's WebGL2 path needs an
idle host. That point is outside this ticket.

**WebGPU in Firefox.** On this Linux host, Firefox 162 with default
preferences did not offer WebGPU (`navigator.gpu` was absent), so the demo took
the WebGL2 path. Whether that is Firefox's Linux default or a block for this
GPU and driver was not checked; either way a Linux user of Firefox may get the
WebGL2 path.
Mozilla shipped WebGPU on Windows first, in Firefox 141
([intent to ship](https://groups.google.com/a/mozilla.org/g/dev-platform/c/21W7YWSvYIM)),
and has since announced it for macOS on ARM64. With `dom.webgpu.enabled`
set, the demo ran on WebGPU at 58.7-60.7 emulated frames and 60.4-64.2
presented frames a second (`getCurrentTexture` calls, the bench's `present`
count, not the rAF probe).

**What this changes.** No emulator or frontend change: there is nothing in the
frontend or the build to fix for Firefox. The core is the cost there, as in
Chrome, and its
optimisation is the later core track. `web_demo_bench.py --browser firefox`
measures Playwright's build, whose WebAssembly runs without Ion, and now says
so on stderr. Use its Firefox figures for page behaviour (configure calls,
errors, canvas size) and not for speed. Measure Firefox's speed in Mozilla's
Firefox with no automation attached, with `scripts/perf/web_demo_selfbench.py`
(one run per invocation; interleave the variants yourself). It injects the
bench's `INIT_JS` and `web_demo_selfbench_driver.js` as the page's first script,
serves the build, starts `<firefox> -no-remote -new-instance -profile <fresh
dir> <url>` with the `user.js` above, and the page loads the ROM through
`#rom-input` (a `DataTransfer` and a `change` event), counts the probes over the
window and posts them back; every row carries the user agent and the load. For
a profile like the ones above, run it with `--close` (the page ends with
`window.close()`, setting `dom.allow_scripts_to_close_windows`, because the
profile is written only at a clean exit and a SIGTERM did not write one) and
`--env` for `MOZ_PROFILER_STARTUP=1`, `MOZ_PROFILER_SHUTDOWN=<file>`,
`MOZ_PROFILER_STARTUP_INTERVAL=1`, `MOZ_PROFILER_STARTUP_FEATURES=js,stackwalk,cpu`,
`MOZ_PROFILER_STARTUP_FILTERS=GeckoMain,Compositor,Renderer,AudioIPC` and
`MOZ_PROFILER_STARTUP_ENTRIES=20000000`. `web_demo_bench.py`'s rows now also
name the browser build they launched (`browser_name`, `browser_version`).

<a id="v381-the-cores-hot-paths-for-the-browser-build-t-core-hotpath-v381-decision-two-adopted-seven-rejected"></a>

### v3.8.1 — the core's hot paths, for the browser build (T-CORE-HOTPATH-V381, decision: two ADOPTED, seven REJECTED)

The maintainer put byte-identical core optimisation into v3.8.1 (2026-12-22),
aimed mainly at the WebAssembly demo, whose main thread is 79% the core
([T-WEB-PERF](#v381-the-web-demo-in-the-browser-t-web-perf-decision-finding-no-code-change)).
The rule was the project's: no frame, audio sample or bus cycle may move, and
a change is adopted only on a reproduced timing gain on an idle host.

**Adopted:**

- `Ppu::tick_general` (wasm32 only): the general per-dot body moved out of
  `Ppu::tick` unchanged, kept out of line on `wasm32`, so LLVM compiles the
  bus's catch-up loop with only the dot advance, the fast-path guard and the
  fast body inside. The core under V8 runs 2.3% to 4.6% faster for this
  step. Native code is unchanged (the attribute does not apply).
- `Apu::tick_with_external` calls `handle_frame_events` only on a quarter-
  or half-frame step, about one CPU cycle in 7,457. Natively, all four
  `full_frame` workloads ran 0.6% to 3.5% faster in all four `ab_check.sh`
  runs (two plain, two with `debug-hooks`).

`run.mjs` hashes 600 frames of each module before it times them and refuses to
time modules that differ. That check sees only what its ROM exercises: a core
with the frame counter's envelope clocks broken on purpose passes it on
`ghost_demo.nes`. The byte-identity claim rests on `hashlist.mjs` over the 361
tracked test ROMs (300 frames each, wasm32), where that same broken core differs
on 86 and this branch on none.

Together, against `7ee3bb2a`, the core alone under V8 takes 3.6% to 3.9%
less time a frame (both runs, with and without `debug-hooks`). The browser
benchmark did not resolve the change.

**The shipped configuration had never been measured.** The frontend builds
`rustynes-core` with `debug-hooks` on every target, the browser demo included
(`crates/rustynes-frontend/Cargo.toml`). `frame_probe`, the criterion benches
and every A/B in this file build it without. With `perf stat -e
instructions:u`, the disarmed hooks cost 4.2% (`ghost_demo`) and 4.7%
(`nestest`) of a frame's instructions natively, and 5.0% under V8. Split by
function on V8, the largest share was `Ppu::emit_pixel`: +1.69 M
instructions a frame, about 27 per visible pixel. `Cpu::read1` (+0.86 M)
and `Nes::run_frame` (+0.77 M) came next. `ab_check.sh` gained
`--both-features`, so the shipped configuration can now be A/B'd. Two
candidates that cut those instructions were then rejected on time (below).

**Method.**

- **Screen.** The host was loaded for the whole search (load 6-16), so
  candidates were screened on user-mode instruction counts, which do not
  depend on load:
  - native: `frame_probe`, 600 frames after 60;
  - wasm32: `scripts/perf/wasm_core_bench/` (new). It builds the core alone
    as a wasm32 module, runs `wasm-opt -O4` with the web build's flags and
    the binaryen version `Trunk.toml` pins, and times it under node 26 (V8,
    Chrome's engine). Its 1,500-frame count repeated to 0.03% at load 6-8.
  - Per-function attribution used V8's jitdump (`node --perf-prof`, then
    `perf inject --jit`) on a module whose name section `wasm-opt -g` kept.
- **Timing** waited for an idle host:
  - native: `ab_check.sh --base <parent>`, twice, plain and with
    `--both-features debug-hooks`;
  - wasm32: `wasm_core_bench/run.mjs`, the modules interleaved in 20 rounds
    of 300 frames, twice;
  - browser: `web_demo_bench.py --headed`, Chrome, the base against the
    final branch, 2 runs of 4 rounds.
  - Load was 0.7-2.2 at the start of every counted run and at most 3.2
    at its end. The first
    native run overlapped a review job on the host's runner and is void and
    repeated.
- **Byte identity**, for every candidate:
  - an FNV-1a 64 over every RGBA frame, every audio sample's bits and the
    final CPU cycle count, 600 frames of each of the 361 tracked `.nes`
    files under `tests/roms/`, natively with and without `debug-hooks`;
  - the frame-and-audio hash on wasm32, at 300 frames;
  - every hash equal to the base (`7ee3bb2a`) at every step;
  - the `test-roms` battery: 607 passed, 0 failed, 5 ignored.

**Native timing**, `ab_check.sh`. Each cell is the candidate's change with
the order-bias control in brackets; negative is faster; "dh" means with
`debug-hooks`.

| Candidate | Run | `nestest` | `flowing_palette` | `nestest_fast` | `flowing_palette_fast` | Verdict |
| --- | --- | ---: | ---: | ---: | ---: | --- |
| frame-event guard | 1 | -0.75% [-0.06] | -3.50% [-1.45] | -0.56% [+0.12] | -1.34% [+0.06] | **adopted** |
| | 2 | -1.61% [+0.09] | -2.09% [+1.21] | -1.43% [-0.71] | -1.43% [-0.18] | |
| frame-event guard, dh | 1 | -1.02% [+0.39] | -1.22% [+1.00] | -1.33% [+0.17] | -1.58% [+0.10] | |
| | 2 | -1.88% [-0.12] | -1.34% [+0.53] | -1.76% [+0.24] | -0.57% [+0.26] | |
| Game Genie test inlined | 1 | +0.33% [+0.65] | -1.52% [+1.57] | +0.39% [+0.68] | -1.92% [+0.11] | rejected: mixed sign |
| | 2 | +0.54% [-0.02] | -0.86%\* [-0.22] | -0.02%\* [-0.56] | -1.53% [+0.31] | |
| Game Genie, dh | 1 | -2.68% [+0.11] | -0.27% [+0.50] | -2.83% [-1.26] | -0.27% [-0.46] | |
| | 2 | -0.18%\* [+0.90] | +1.40% [+0.75] | -1.49% [+1.30] | +0.14%\* [-0.01] | |
| provenance record out of line, dh | 1 | +0.04%\* [+0.18] | +0.91% [+0.20] | -0.65% [+0.10] | +1.10% [+0.66] | rejected: mixed sign |
| | 2 | -0.87% [-0.52] | +1.35% [+0.48] | -0.85% [-0.28] | +0.02%\* [-0.42] | |
| debug taps tested together, dh | 1 | -0.68% [-0.67] | +0.40% [-0.45] | +0.97% [+0.15] | +0.58% [-0.29] | rejected: slower |
| | 2 | +0.24% [+1.05] | +0.78% [+0.05] | +1.13% [+0.40] | +1.39% [+0.17] | |

An asterisk marks p > 0.05. `tick_general` has no native row: the native
binary is the same instruction for instruction (counts within 0.001%).

**wasm32 timing**, `wasm_core_bench`, `ghost_demo`. Each figure is the step
one commit makes, from the median of 20 interleaved rounds:

| Step | dh, run 1 | dh, run 2 | without, run 1 | without, run 2 |
| --- | ---: | ---: | ---: | ---: |
| Game Genie test inlined | -0.19% | -1.55% | +0.65% | -1.74% |
| `tick_general` | -3.14% | -2.60% | -4.59% | -2.25% |
| frame-event guard | +0.67% | +0.18% | -0.33% | +0.13% |
| provenance record out of line | +0.17% | -0.60% | -0.21% | -0.33% |
| debug taps together | -1.22% | +0.06% | +0.40% | +0.53% |
| **final branch against `7ee3bb2a`** | **-3.71%** | **-3.76%** | **-3.55%** | **-3.86%** |

The step rows do not add up to the final row. They were measured one on top of
the other in the order shown, the three rejected steps included, and the final
branch holds only `tick_general` and the frame-event guard. The guard was not
timed on wasm32 directly on top of `tick_general`; it is kept for its native
result.

In the final row, all 20 base rounds took longer than all 20 branch rounds,
in each of the four columns: base 6.157-6.284 ms, branch 5.944-6.096 ms with
`debug-hooks`. Both produced the same frame-and-audio hash.

**Browser.** `web_demo_bench.py`, headed Chrome 159, RTX 3090 adapter,
`ghost_demo`, base against the final branch. Both builds presented at 119 Hz
and emulated at 60 Hz. The renderer process's CPU per emulated frame was:

- run 1: base 10.02 ms, branch 9.95 ms (the mean of 4 rounds each);
- run 2: base 9.96 ms, branch 9.95 ms;
- the spread within each build was 9.83-10.23 ms.

The core's 3.7% is about 2.9% of the page, roughly the size of that spread,
and the page ran at its cap either way. So the browser figure neither
confirms nor contradicts the core figure.

**Instruction counts of the adopted changes**, each against the commit
before:

| Change | Native | Native dh | wasm32 | wasm32 dh |
| --- | --- | --- | --- | --- |
| `tick_general` | within 0.001% | within 0.001% | -3.39% to -3.56% | -3.47% to -5.60% |
| frame-event guard | -0.35% to -0.40% | -0.33% to -0.38% | -0.13% to -0.20% | -0.21% |

`wasm-opt` inlines `tick_general` back into its single caller: the
optimised module has no function of that name. The gain survives that, and
before `wasm-opt` it is -4.8% on `ghost_demo` with `debug-hooks`. So the
gain is in LLVM's code for the smaller loop, not in a call left standing.
The same split without the `cfg` cost natively 2.0% more instructions on
`flowing_palette`, a ROM whose frames are mostly general dots, where each
dot pays a call. That is why it is wasm32-only.

**Rejected, with the instruction counts that put them on the list:**

- **Game Genie test inlined** (`apply_genie`'s no-codes test inline, the
  lookup moved to a `#[cold]` function). The screen gave natively -0.09%
  to -0.41% and wasm32 dh about -0.75%. On time it was mixed in sign
  natively and inconsistent on wasm32.
- **Provenance record out of line.** The pixel-provenance record was built
  in a `#[cold]` function and tested before the framebuffer stores. The
  screen gave natively with `debug-hooks` -0.77% to -1.04%. On time,
  `flowing_palette` was 0.9% and 1.35% slower natively.
- **Debug taps tested together.** The three CPU-access debug taps were
  tested at once and run out of line. The screen gave natively with
  `debug-hooks` -0.40%. On time, 7 of its 8 cells were slower.
- Rejected at the screen, not timed, each within about ±0.03% or worse:
  - the PPU and controller register windows kept out of line on wasm32;
  - the frame-counter clocks kept out of line on wasm32, beside the guard;
  - the debugger's gated mix split out of `tick_with_external`;
  - the exec-breakpoint scan and the trace record moved out of `run_frame`,
    which was +0.09% to +0.10% slower.

So three changes that cut the shipped build's instructions by 0.4% to 1.0%
each were slower natively, or no faster on V8. This is the record's usual
finding again: on this core an instruction count screens a change but does
not decide it.

**A lead, not adopted:** binaryen's `--one-caller-inline-max-function-size`
(`-ocimfs 300`) on top of `tick_general` cut the core module's instructions
by another 1.0% (88.51 G against 89.49 G, 1,500 frames, `ghost_demo` with
`debug-hooks`; 1000 and 2000 gave the same). It is a flag of the whole
page's build, egui and wgpu included, and was not timed then. Timed and rejected in
v3.8.2 (`T-WEB-WASM-OPT-INLINE`, [the release's figures](#v382-release-against-v381)).

**A trap.** Two `trunk build`s of two trees that shared one
`CARGO_TARGET_DIR` produced a byte-identical `.wasm`, with the same content
hash and size; the second build took 24 s against 141 s. It reused the first
tree's artifacts, the trap `ab_check.sh` fell into before v2.9.1
([v2.9.1](#v291--the-vs-dualsystem-serialize-adopted-and-ab_checksh-compared-the-reference-with-itself)).
Use one target directory per tree.

<a id="v381-web-run-ahead-1-against-0-on-an-idle-host-t-web-idle-baseline-decision-default-stays-1"></a>

### v3.8.1 — web Run-Ahead 1 against 0 on an idle host (T-WEB-IDLE-BASELINE, decision: the default stays 1)

`web_demo_bench.py --headed`, Chrome 159.0.8154.112, `ghost_demo`, load 1.4-3.0
at the start and end of every round. The two builds of `7b3e35d6` differ in
one byte, the web build's Run-Ahead default: one build of `7b3e35d6` with 1 and
one with 0. Two runs of 4 rounds each:

| Run | Run-Ahead | Emulated Hz | Presented Hz | Renderer CPU per frame, ms (4 rounds) |
| --- | --- | --- | --- | --- |
| 1 | 1 | 60.07-60.14 | 118.78-118.99 | 10.18, 10.50, 10.75, 11.05 (mean 10.62) |
| 1 | 0 | 60.08-60.12 | 119.09-119.16 | 10.00, 10.23, 10.38, 10.92 (mean 10.38) |
| 2 | 1 | 60.06-60.16 | 119.02-119.18 | 9.90, 9.93, 10.08, 10.02 (mean 9.98) |
| 2 | 0 | 60.08-60.12 | 118.76-119.32 | 10.13, 9.92, 10.00, 9.98 (mean 10.01) |

Every row emulated at 60 Hz and presented at 119 Hz. The CPU difference
changes sign between the runs, so there is none to report. A sampled profile
of the Run-Ahead 1 build (two 10 s runs) explains why. `Nes::run_frame`
is 77.2% of a main thread that is 54.0% busy, about 7.0 ms of core per
produced frame. That is one emulated frame per displayed frame, and the
profile has no state restore at all. At that cost the run-ahead budget
throttle (`RUNAHEAD_THROTTLE_ENGAGE`, 75% of the frame budget, `emu.rs`)
holds the effective depth at 0. **So on this host, Run-Ahead 1 in the
browser gives no latency benefit: the page runs at depth 0 either way.** By
the maintainer's rule the default stays 1, because the throttle is what
keeps it safe.

> **Correction, 2026-12-26 (v3.8.2, S4.12 and S4.13).** This compared a program with
> itself. Run-ahead is not compiled into the browser build: in `7b3e35d6` the produce
> path has `let ran_ahead = false` under `cfg(target_arch = "wasm32")`, and
> `effective_run_ahead` and the throttle are both left out. The byte that differed was a
> setting nothing read.
>
> - **Wrong:** the explanation. No throttle held the depth at 0; there was no depth to
>   hold. "One emulated frame per displayed frame" and "no state restore at all" in the
>   profile were the sign of that, read as proof of the opposite.
> - **Wrong:** the decision's reason, "the throttle is what keeps it safe".
> - **Still good:** the 60 Hz, 119 Hz and CPU figures, as eight rounds of one program.
>   They are not the idle-host baseline `T-WEB-IDLE-BASELINE` asks for, which wants a load
>   under 2: these ran at 1.4 to 3.0. Chrome and Firefox are both still owed.
> - **Never measured:** what run-ahead would cost in the browser. At about 7 ms a frame,
>   depth 1 needs about 14 of 16.6 ms, an estimate that is past the desktop throttle's
>   75%. That is why v3.8.2 takes the setting out of the browser and does not build it.

### v3.8.2 S1.1: the race in the performance log

The log (the **Logging** box of the Performance window, or `RUSTYNES_PERF_LOG=1`) writes a
line a second, and since v3.8.2 each line is in the file at once: until then the last
seconds stayed in a buffer, and a program that was stopped lost them. Columns for a race:

| Column | What it is |
| --- | --- |
| `race`, `race_frames` | `no`, `ready` (waiting for the ghost) or `racing`; the frames so far |
| `ghost` | `none`, `racing`, `unchecked`, `done` or `diverged` |
| `ghost_late_frames` | frames of this race on which the ghost was not there in time. Rising: this computer cannot make the ghost |
| `ghost_ahead_frames` | how far its console is ahead. Near 0 just before frames come late |
| `ghost_frame_mean_ms`, `_max_ms` | one ghost frame, on the ghost's own thread |
| `race_step_mean_ms`, `_max_ms` | the race's part of a frame on the emulation thread, under the lock |
| `history_mean_ms`, `_max_ms` | the History Viewer's part, there too, with or without a race |
| `race_ui_mean_ms`, `_max_ms` | one look at the race by the window's thread, its waits for the lock included |
| `race_panel_presents` | how often the race window has been drawn as a window of its own, since the start |

The costs are of the second before the line, by the clock (so a thread that was not
running counts as slow), and are measured only while a log is written, on the ghost's
thread too. Waits for the
emulator lock are in the older columns `wait_*` (emulation thread) and `rlock_*` (window).
What rewind saves each frame has no column: the core takes it, inside `cost_*`, and the
core has no clock. S3.8 below has its cost in instructions.

### v3.8.2 S1.2 — what a race costs: `race_bench.py`

Benchmarks compare what two commits both have. No commit before v3.8.2 has one of a
ghost race, so CI's speed check says nothing about races against v3.8.1, and the slow
race the repair is for was only ever seen in the program itself: its window, its sound
and its threads under a busy desktop. `scripts/perf/race_bench.py` therefore runs the
program.

```bash
python3 scripts/perf/race_bench.py --build-only   # both builds; ten minutes each or more
python3 scripts/perf/race_bench.py                # about nine minutes; leave the computer alone
```

- **What runs.** Each build records a run of the demo game in `tests/roms/ghost/`, then
  plays without a race, and races that run with the Ghost Race window closed, docked and
  popped out: each once on an idle machine and once with a busy process for every
  processor. Two runs of each build, in the order base, head, head, base.
- **What is compared** is each commit's own code, built as a release is. A driver file and
  the two lines that call it go into a throwaway checkout, and the script refuses a build
  in which anything else differs (`proof.diff` beside each build shows it). A kept build
  is used again only for the same commit, driver, compiler, flags and own cargo settings,
  and only if the program is still the one that was built (`built.json`). It is built in a
  folder under `~/.cache` (or `XDG_CACHE_HOME`): cargo merges the settings of every folder
  above a build, so inside this checkout both builds would have had this checkout's. Any
  other settings above the build are refused.
- **What it prints.** Emulated frames a second, time drops (the game skipped time because
  it was too far behind), gaps in the sound, percentiles of the time between frames, what
  a frame cost to make, and how much of the time a late ghost was hidden.
- **The verdict**, by this rule (the script has it above `verdict`; change both):
  1. A run is void if a phase was not what it is called (no race in it, another window, no
     sound, a window hardly drawn although the race was not slow), or the machine was not
     idle where it should have been. One void run voids the comparison.
  2. A race is only ever compared with the plain game of the *same run* and the same load.
     It lost there if it was worse in speed, time drops or gaps in the sound, or if its
     ghost was hidden for more than half the time. Half a frame a second, one drop and one
     gap are no difference, and neither is any speed of 99 % of the console's or more.
  3. The plain game, by which the races are measured, is compared with the base's. It lost
     if in one of those figures it was worse than in *every* run of the base. So a loss
     that all phases share is seen.
  4. Only then are the runs of a build put together, phase by phase: lost in all of them
     is lost, in none is kept, anything else is unclear.
  5. The first of these that holds is the verdict:

     | Verdict | When | Exit |
     | --- | --- | ---: |
     | void | a run is void | 3 |
     | unclear | a build has one run; its plain game was not the same in two runs, or the base's not sound without load; v3.8.1, as the base, lost no race under load; a phase of the newer build is unclear | 3 |
     | slower | a phase of the newer build is lost that the base did not lose | 4 |
     | still slow | a race is lost, and the base lost it too | 4 |
     | pass | nothing was lost | 0 |

  The tests hold three properties over generated runs: the order of the runs never matters,
  a worse race never makes a pass of something that was none, and a build is never slower
  than itself. The means and maxima in the table are there to be read; the verdict does
  not use them.
- **The exit status** is 0 for a pass and 4 for a race that lost. It is 2 when nothing was
  run and 3 for no verdict, whatever the reason, a crash of the script included. It is
  never 1, because that is what Python ends with when it fails by itself.
- **Your settings.** `--config FILE` takes the picture, sound, run-ahead, rewind and race
  settings that bear on speed, by a list of what is taken (`KEPT` in the script). A
  login, a path or a player's name is not on it, so none is copied, however the file is
  written. The copy is the owner's alone and is deleted when the run ends, by an error
  too.

It is a release gate from v3.8.2 on: run it for the release commit on a quiet machine, on
a real display.

**What it cannot show.** One small game, whose picture and sound are simpler than most;
one machine, one display and its refresh rate; the default settings, or some of one
player's (`--config`). The load is processor time only: no disk, memory or graphics load,
which a video player or another game would bring. The player walks to and fro, so no race
ends in it. It says that the game keeps its speed, not that the ghost is right (the race
tests do) or that input feels immediate. The Linux archive's extra profile-guided step is
left out. A driver that looks at the race five times a second takes the emulator lock that
often, in both builds alike.

<a id="v383-release-against-v382"></a>

### v3.8.3 release — against v3.8.2 on a quiet machine (races, frames, boards)

2026-12-30, on the reference desktop (i9-10850K, RTX 3090, Linux, a 120 Hz display), with
nothing else running: load at most 1.5 before each step. Everything was built beforehand, each
commit with the compiler it pins (Rust 1.100.1 and 1.101.0): the figures compare the releases as
they are built, and what the newer compiler did is in them and not told apart. The builds are `d26bd97e` (v3.8.2) and `98711456`, a branch commit that the
squash merges leave off `main`; the release differs from it in the last review round of #864
alone, which was not timed. Times are Criterion medians on four pinned processors, the
reference, the candidate and the reference again as the control; each set twice.

#### Ghost races in the real program: PASS

`race_bench.py`, four runs in the order v3.8.2, v3.8.3, v3.8.3, v3.8.2, half of each with 20
busy processes. Speed and cost are the mean of a build's two runs, drops and gaps its worse
run.

| Phase | Frames a second | Time drops | Sound gaps | Cost of a frame (ms) |
| --- | --- | --- | --- | --- |
| Plain play | 60.1 → 60.1 | 0 → 0 | 0 → 0 | 8.86 → 9.18 |
| Plain play, load | 59.9 → 60.1 | 0 → 0 | 2 → 0 | 8.09 → 8.03 |
| Race, window closed | 60.1 → 60.1 | 0 → 0 | 0 → 0 | 4.45 → 4.57 |
| Race, window closed, load | 59.8 → 60.3 | 0 → 0 | 1 → 0 | 8.18 → 8.06 |
| Race, window docked | 60.1 → 60.1 | 0 → 0 | 0 → 0 | 4.45 → 4.57 |
| Race, window docked, load | 60.2 → 60.1 | 0 → 0 | 0 → 0 | 8.12 → 8.08 |
| Race, window popped out | 60.1 → 60.1 | 0 → 0 | 0 → 0 | 4.46 → 4.57 |
| Race, window popped out, load | 60.2 → 60.1 | 0 → 0 | 0 → 0 | 8.74 → 8.43 |

Without load a frame costs 2.5 to 3.6% more in the program, of 16.6 ms that there are; under load
it costs 0.5 to 3.5% less. The ghost was never hidden for being late.

#### The desktop program's turns

`frontend` set, feature `full`.

| Row | v3.8.2 | v3.8.3 | Control |
| --- | --- | --- | --- |
| `turn_plain` | 4.47 and 4.49 ms | -1.0% and -1.6% | +1.0%, -0.3% |
| `turn_run_ahead_1` | 8.98 and 8.99 ms | -0.8% and -1.4% | +0.2%, -0.3% |
| `turn_race` | 4.50 and 4.50 ms | +0.3% and -1.1% | +0.2%, -0.2% |
| `race_ghost_block` | 125.6 and 125.9 ms | +0.1% and -1.3% | -0.1%, +0.2% |

These rows and the cost of a frame above do not agree in sign; both differences are small.

#### The core

`core` set, the default features: what the RetroArch core and the headless tools run.

| Row | v3.8.2 | v3.8.3 | Control |
| --- | --- | --- | --- |
| `nestest` | 4.71 and 4.70 ms | +0.2% and +0.6% | -0.2%, +0.0% |
| `flowing_palette` | 2.74 and 2.73 ms | +1.3% and +1.7% | +0.3%, +0.4% |
| `nestest_fast` | 4.07 and 4.07 ms | +0.0% and +0.5% | +0.5%, +0.2% |
| `flowing_palette_fast` | 2.72 and 2.72 ms | +1.0% and +1.4% | +0.6%, +0.2% |

**The `shipped` set is not a comparison this time.** Its rows read 10 to 19% less, and the
program did not become faster by that. Each build was timed by its own bench, and v3.8.2's had
the per-pixel record for HD packs on, which the programs switch off while nothing reads it;
since #858 the bench does the same (`T-BENCH-SHIPPED-TELEMETRY`).

#### Reading a board, and the PPU alone

`mapper_dispatch`, 1,024 reads a sample, and `ppu_throughput`, five seconds a row.

| Read | NROM | MMC1 | MMC3 | MMC5 | M34 | FME-7 |
| --- | --- | --- | --- | --- | --- | --- |
| Registers and PRG-RAM | +15.1%, +16.5% | +13.6%, +13.7% | +8.9%, +8.2% | +5.9%, +6.2% | +21.6%, +21.6% | -2.7%, -2.2% |
| PRG-ROM alone | +1.0%, +0.1% | +5.0%, +4.6% | **+37.1%, +36.3%** | +9.5%, +6.4% | -4.9%, -5.1% | +2.9%, +4.4% |

The largest, 1.30 to 1.78 microseconds for 1,024 reads, is half a nanosecond a read. No row that
draws whole frames shows it. The cause was not looked for. The PPU's three rows lie between -0.8%
and +0.5%.

#### What it does not show

- What came from the code and what from the compiler. The plan had meant to time that apart.
- No instructions were counted for the release, and the browser was not timed.
- What the Linux download gains from its profile ([the release run](#pgo-ci-gate)): these
  figures are the plain build's.
- One processor model.

<a id="v382-release-against-v381"></a>

### v3.8.2 release — against v3.8.1 on an idle machine (races, frames, instructions, the browser)

2026-12-27, on the reference desktop (i9-10850K, RTX 3090, Linux, a 120 Hz display), with
nothing else running: load 0.8 at the first step and at most 1.5 before each of the others.
Everything was built beforehand. The builds are `b88c1958` (v3.8.1) and `abbc4f33`, the head
of the release branch then; what followed it changes documents and `ab_check.sh`, no
program. Times are Criterion medians on four pinned processors, the reference, the candidate
and the reference again as the control; each set twice.

#### Ghost races in the real program: PASS

`race_bench.py`, four runs in the order v3.8.1, v3.8.2, v3.8.2, v3.8.1, half of each with 20
busy processes. Speed and cost are the mean of a build's two runs, drops and gaps its worse
run.

| Phase | Frames a second | Time drops | Sound gaps | Cost of a frame (ms) |
| --- | --- | --- | --- | --- |
| Plain play | 60.1 → 60.2 | 0 → 0 | 0 → 0 | 9.85 → 9.09 |
| Plain play, load | 59.3 → 59.6 | 8 → 0 | 3 → 2 | 8.73 → 8.22 |
| Race, window closed | 60.1 → 60.1 | 0 → 0 | 0 → 0 | 10.18 → 4.57 |
| Race, window closed, load | 54.4 → 60.1 | 48 → 0 | 17 → 1 | 18.06 → 8.24 |
| Race, window docked | 60.1 → 60.1 | 0 → 0 | 0 → 0 | 10.14 → 4.57 |
| Race, window docked, load | 54.3 → 60.1 | 47 → 0 | 17 → 0 | 18.06 → 8.24 |
| Race, window popped out | 60.1 → 60.1 | 0 → 0 | 0 → 0 | 10.27 → 4.58 |
| Race, window popped out, load | 53.6 → 60.1 | 48 → 0 | 18 → 0 | 18.06 → 8.24 |

A race costs the emulation thread half of what it did, because the ghost's console is on a
thread of its own (ADR 0056); the ghost was never hidden for being late. A race is cheaper
than plain play because run-ahead, on by default, is off in a race. **Under load the sound
still broke off two or three times in plain play, in both versions**, and once in a race in
v3.8.2. v3.8.2 kept to the display's own rhythm in some phases and fell back to the clock in
others; v3.8.1 fell back in all.

#### The desktop program's turns

`frontend` set, feature `full`. No v3.8.1 row exists, because the bench is younger. The
references are `63e1177c`, the commit of #835's branch that added it, and `7d9a1adc`, main
before #842, #845, #846 and #843.

| Row | `63e1177c` | v3.8.2 | Control | `7d9a1adc` | v3.8.2 | Control |
| --- | --- | --- | --- | --- | --- | --- |
| `turn_plain` | 4.60 and 4.59 ms | -1.7% and -1.5% | -0.2%, -0.0% | 4.57 and 4.59 ms | -0.9% and -1.4% | -0.1%, -0.2% |
| `turn_run_ahead_1` | 9.22 and 9.22 ms | -1.8% and -1.7% | -0.2%, -0.2% | 9.16 and 9.17 ms | -1.0% and -1.1% | -0.2%, +0.0% |
| `turn_race` | 4.64 and 4.63 ms | -2.3% and -2.0% | -0.2%, +0.1% | 4.60 and 4.60 ms | -1.2% and -1.5% | -0.3%, +0.5% |
| `race_ghost_block` | 139.5 and 139.7 ms | -9.5% and -9.5% | +0.1%, -0.2% | 128.9 and 128.4 ms | -1.7% and -1.5% | -0.0%, +0.5% |

The hosted runs of #843 and #845 had shown about 2 to 5% more on these rows. That does not
reproduce here.

#### The core

| Row | `core` set: v3.8.1 | v3.8.2 | Control | `shipped` set: v3.8.1 | v3.8.2 | Control |
| --- | --- | --- | --- | --- | --- | --- |
| `nestest` | 4.68 and 4.69 ms | +1.3% and +1.9% | +0.1%, +0.1% | 5.54 and 5.55 ms | +2.3% and +2.5% | -0.0%, -0.2% |
| `flowing_palette` | 2.72 and 2.74 ms | +2.4% and +1.7% | +0.2%, -0.5% | 3.42 and 3.42 ms | +7.2% and +7.9% | +0.6%, +0.5% |
| `nestest_fast` | 4.04 and 4.07 ms | +0.8% and +0.4% | -0.1%, -0.6% | 4.82 and 4.78 ms | +3.9% and +4.9% | -0.5%, +0.1% |
| `flowing_palette_fast` | 2.70 and 2.73 ms | +2.3% and +1.8% | +0.5%, -0.9% | 3.40 and 3.40 ms | +8.3% and +8.6% | +0.6%, +0.5% |

**The `core` set** is what the RetroArch core and the headless tools run. It takes 0.4 to
2.4% more time. Its instructions grow by 0.1 to 0.5%, and all of that came with the picture
and sound corrections of epoch 15 (#843): the commit before it counts the same as v3.8.1 to
within 0.01%.

**The `shipped` set is slower, and is not what the desktop program runs in an ordinary
game.** Its bench leaves the per-pixel record for HD packs on. Since #831 that record also
says which OAM entry drew the pixel, which costs more; and since the same change the
programs switch it off when nobody reads it, which the bench does not. Instructions a frame,
in millions:

| Build | `nestest` | `flowing_palette` | `nestest_fast` | `flowing_palette_fast` |
| --- | --- | --- | --- | --- |
| `core`, v3.8.1 | 49.98 | 37.45 | 42.20 | 37.37 |
| `core`, before #843 (`75b4552c`) | +0.00% | -0.00% | -0.00% | +0.00% |
| `core`, v3.8.2 | +0.42% | +0.48% | +0.13% | +0.45% |
| `shipped`, v3.8.1 | 57.81 | 45.01 | 50.04 | 44.94 |
| `shipped`, before #831 (`391fa196`) | +0.00% | -0.00% | +0.00% | +0.00% |
| `shipped`, #831, record on | +6.35% | +7.51% | +8.59% | +7.63% |
| `shipped`, v3.8.2, record on | +6.62% | +8.31% | +7.73% | +8.35% |
| `shipped`, v3.8.2, **record off** | **-7.01%** | **-8.69%** | **-8.02%** | **-8.68%** |

When the record is on, read from the code:

- **Desktop** (builds with `hd-pack`, the released programs among them): while an HD pack is
  loaded or the HD-Pack Builder records (`App::hd_in_use`, `EmuCore::set_hd_capture`). The
  ghost and the tools' consoles never have it (`hdpack_off::console`).
- **Android and iOS:** while an HD pack is loaded (`sync_hd_telemetry`).
- **The browser, the RetroArch core and a desktop build without `hd-pack`:** never; the code
  is not compiled in.

So an ordinary game in the desktop program costs the core 7 to 9% fewer instructions than in
v3.8.1, and a game with an HD pack 7 to 8% more, in the core. An HD pack costs more than the
core, and #841 made drawing its picture 70% cheaper; the two were not measured together, so
nothing is claimed for HD packs as a whole. `T-BENCH-SHIPPED-TELEMETRY` is to give the bench
both states.

**Twelve committed cartridge images**, two for each of six boards, fast dot path. Work is
instructions, counted as above; time is the best of five runs of 400 frames.

| Mapper | Image | `core`: work | time | `shipped`, record off: work | time |
| --- | --- | --- | --- | --- | --- |
| 0 | `AccuracyCoin-mirror.nes` | +0.13% | -0.70% | -7.96% | -8.58% |
| 0 | `advanced-sprite-eval-frozen-oam2-increment.nes` | +0.18% | -0.86% | -7.90% | -7.80% |
| 1 | `instr_misc.nes` | +0.33% | +1.09% | -8.27% | -8.95% |
| 1 | `all_instrs.nes` | +0.38% | +0.67% | -8.36% | -9.07% |
| 4 | `1.Clocking.nes` | +0.17% | +0.13% | -7.59% | -8.22% |
| 4 | `2.Details.nes` | +0.17% | +0.31% | -7.65% | -7.91% |
| 5 | `db_mmc5.nes` | +0.51% | +3.59% | -8.90% | -10.08% |
| 5 | `mapper_mmc5exram.nes` | +0.11% | +1.53% | -6.95% | -8.14% |
| 34 | `mapper_holymapperel_34_P128K_H.nes` | +0.26% | +1.95% | -7.63% | -8.42% |
| 34 | `M34_P128K_CR8K_H.nes` | +0.26% | +1.64% | -7.64% | -8.83% |
| 69 | `clip_5b.nes` | +0.90% | +4.69% | -8.53% | -9.15% |
| 69 | `db_5b.nes` | +0.90% | +4.30% | -8.53% | -8.72% |

Mapper 69 has the most, because its sound chip, the Sunsoft 5B, now runs its noise and
envelopes at the documented speed.

**How the instructions were counted, and how not.** A loop of a fixed number of frames was
counted with `perf stat -e instructions:u` for 360 and for 60 frames, and the difference
divided by 300, which leaves the start-up out. A first count put `perf stat` around the
Criterion bench. That includes its untimed set-up, which differs between the versions, and
gave +14% where the truth is about +8%.

**Two benches that cannot be compared across these versions.** `mapper_dispatch` (+18 to
+19% for MMC1, +12% for MMC3, -3 to +6% for the others) and `ppu_throughput`'s
`ppu_tick_one_frame` (+14 to +16%) were themselves changed between the two versions (S3.4),
so the rows time different things. The twelve images are the check on the boards.

#### The browser

| Browser | Graphics | Runs | Emulated Hz | Pictures a second | Load at the start |
| --- | --- | --- | --- | --- | --- |
| Chromium 159 | WebGPU | 4 | 60.1 | 118.8 to 119.3 | 1.4 to 1.6 |
| Mozilla's Firefox 162 | WebGL2 | 3 | 60.1 | 115.3 to 115.6 | 1.4 to 2.6 |
| Mozilla's Firefox 162 | WebGPU | 3 | 60.1 | 117.1 to 117.2 | 1.5 to 2.6 |
| Mozilla's Firefox 162 | WebGL2, once more, 30 s each | 5 | 60.1 | 114.7 to 117.0 | 1.4 to 2.4 |

- **`T-WEB-IDLE-BASELINE`: measured.** Chromium's renderer used 9.5 to 9.6 ms of processor
  time a frame, and the first surface stood after 0.27 to 0.29 s. The load passed 2 in some
  of the Firefox runs, by the runs themselves; their figures do not differ from the others.
- **`T-WEB-FIREFOX-WEBGL-CADENCE`: no fault.** The 31 to 44 callbacks a second seen in
  v3.8.1 were the busy machine.
- **`T-WEB-WASM-OPT-INLINE`: rejected.** With `-ocimfs 300` the core took -0.2, +0.5, -0.2
  and -0.2% of the time in four comparisons. In the page the renderer used 9.8 to 10.1 ms a
  frame against 9.6 to 9.7 without the flag, at the same 60 Hz and the same 119 pictures a
  second. The compressed page is 1.4% smaller, and its first surface came 10 to 39 ms sooner
  in each pair, which nobody would see.

**What this does not show.** One machine. No phone, no Windows or macOS. The race is one
small demo game with default settings, and nobody played it: a person's own race is still
to be run.

<a id="v382-s38-what-rewind-and-the-history-viewer-cost-instruction-counts"></a>

### v3.8.2 S3.8 — what rewind and the history viewer cost (instruction counts)

Both audits named two repeated costs. Counted with `perf stat -e instructions:u` over
300 frames or steps, the same program with neither subtracted; `nestest` (a state of
15,897 bytes without its picture) and `mapper_mmc5test_v2` (74,369):

| What | Before | After | Change |
| --- | ---: | ---: | ---: |
| one ring entry popped, `nestest` | 304 k | 157 k | -48% |
| one ring entry popped, MMC5 | 1,432 k | 738 k | -48% |
| one whole rewind step, `nestest` | 42.43 M | 42.29 M | -0.35% |
| one whole rewind step, MMC5 | 51.37 M | 50.67 M | -1.35% |
| one history anchor (once a second), `nestest` | 240 k | 7 k | -97% |
| one history anchor, MMC5 | 243 k | 9 k | -96% |

- **The keyframe was unpacked again for each step.** True, for 59 of 60. It is
  unpacked when the walk crosses it now, and a delta is applied in place. But a step
  runs a whole frame to draw its picture and restores the state twice, so the step
  gains 0.3 to 1.4%: correct and simple, and nothing a player will notice.
- **A full snapshot every 60 frames for a viewer nobody opened.** True as far as it
  goes, and it cannot wait for the window: **Export Last 30s** asks for time that has
  already passed. What nobody uses is the thumbnail, and a fresh allocation each time.
  Without them an anchor is a copy of the state into memory it already has, 61 KB
  smaller, so 60 of them hold about 3.7 MB less. The picture stays in: the first
  pixels of a frame are painted by the call before it, so a state without it is not
  exact (`netplay-session.md` §1.3). Instructions undercount copies, so the last two
  rows overstate the gain in time; at one a second neither figure matters to a frame.

<a id="v381-s414-v380-against-v376-ab_checksh-twice-on-an-idle-host-t-perf-wallclock-380-decision-one-reproduced-slowdown"></a>

### v3.8.1 S4.14 — v3.8.0 against v3.7.6, `ab_check.sh` twice on an idle host (T-PERF-WALLCLOCK-380, decision: one reproduced slowdown)

The wall-clock verdict that [the v3.8.0 release tree](#v380-release-tree--the-counters-repeat-the-release-cut-cycles-and-ab_checksh-give-no-verdict-the-host-never-got-quiet)
could not give. Candidate `97e09d90` (v3.8.0) against `c65a48c1` (v3.7.6),
`scripts/perf/ab_check.sh --base v3.7.6`, two independent runs, load 1.85-2.16
at the start and end of both. Each cell is the change with the order-bias
control in brackets; negative is faster:

| Run | `nestest` | `flowing_palette` | `nestest_fast` | `flowing_palette_fast` |
| --- | ---: | ---: | ---: | ---: |
| 1 | +0.91% [-0.06] | +1.79% [-0.37] | -0.48% [-0.50] | +1.83% [+0.09] |
| 2 | -0.40% [-1.12] | -0.40% (p = 0.22) [-2.01] | +1.16% [+0.71] | +1.70% [+0.57] |

- **`flowing_palette_fast`** (a shipped workload): **v3.8.0 is about 1.1% to
  1.8% slower than v3.7.6**, reproduced, with controls of +0.09% and +0.57%.
  It is in line with the instruction counts, which put v3.8.0 at +0.34% on
  this workload; the rest of the time difference is not attributed.
- **`nestest`, `flowing_palette` and `nestest_fast`: no result.** Each
  changes sign between the runs.
  - `nestest_fast`'s run-1 move equals its own control, so it is zero.
  - Run 2's controls drifted by -1.1% and -2.0% on the two exact-path
    workloads, more than those cells moved.

<a id="v380-release-tree--the-counters-repeat-the-release-cut-cycles-and-ab_checksh-give-no-verdict-the-host-never-got-quiet"></a>

### v3.8.0 release tree — the counters repeat the release cut; cycles and `ab_check.sh` give no verdict (the host never got quiet)

Measured on 2026-12-20 and 21 (23:48 to 01:49 UTC) on `release/v3.8.0` at
`4439531c`, against the v3.7.6 tag. That tree's `crates/` differ from `main` at
`1bb43fc2` only in the version number and the epoch fingerprint's comment, and
its emulation code is the code the [release cut](#v380-release-cut--counters-against-v376-and-ab_checksh-four-times-no-verdict-nothing-slower-than-about-2-reproduces)
below measured: from `8d3e82cb` to `1bb43fc2` the only crate changes are NSF
state checks and the #799 frontend change, and no workload here runs either.
This section repeats that one's method on the tree that ships.

Host: Intel Core i9-10850K (10 cores, 20 threads), Linux 7.3.9-1-cachyos,
`intel_pstate` with the `powersave` governor on all 20 CPUs and turbo on, rustc
and cargo 1.100.1, perf 7.3.9. The machine was in use the whole time (a MiSTer
simulation, documentation agents rendering figures, a local language model, a
file synchroniser). Its one-minute load average was 15 to 29 during the counter
runs and 2.5 to 10 during the timed runs, and its lowest reading in the whole
window was 2.11.

**Counters, which load does not move.** The release cut's driver
(`Nes::run_frame` in a loop, then `drain_audio`; fat LTO, one codegen unit,
`panic = "abort"`, `-C target-cpu=x86-64`), built against each tree's
`rustynes-core`, counted with
`perf stat -e instructions:u,branches:u,branch-misses:u,cycles:u` under
`taskset -c 7`. Each workload ran once with no frames and once with 600 (2,000
for snapshot and restore) after the same 60-frame warm-up; the difference is
divided by the frame count. Five repetitions, alternating which build ran first.

| Workload | Instructions per frame, v3.7.6 | v3.8.0 | Change | Branches | Spread over 5 reps | Final frame, v3.7.6 → v3.8.0 |
| --- | --- | --- | --- | --- | --- | --- |
| `nestest` | 49,377,531 | 49,532,681 | +0.31% | +1.07% | 0.000% | same (`fc4f9732…`) |
| `flowing_palette` | 37,351,919 | 37,464,515 | +0.30% | +0.83% | 0.000% | differs (`8774ba53…` → `8526f242…`) |
| `nestest_fast` | 41,561,975 | 41,886,082 | +0.78% | +1.22% | 0.000% | same (`fc4f9732…`) |
| `flowing_palette_fast` | 37,274,474 | 37,399,743 | +0.34% | +0.82% | 0.000% | differs, as the general path |
| snapshot and restore (`nestest`) | 260,389 | 260,775 | +0.15% | +0.13% | 0.005% | snapshot 323,113 → 323,114 bytes |
| EPSM notes ROM | 48,382,571 | 48,547,388 | +0.34% | +1.04% | 0.000% | same (`89ee4c47…`) |

- **The release cut's numbers repeat.** The v3.8.0 counts for `nestest` and
  `flowing_palette` equal that section's exactly; every other count is within 8
  instructions a frame of it, the driver's start-up jitter divided by 600. The
  tree that ships does the same work as the commits measured there, so that
  section's by-commit attribution stands (#784's four-screen check is most of
  the rise).
- **Each build is deterministic.** In every workload all five repetitions end on
  the same framebuffer hash and master-clock count, and in both builds the fast
  and general dot loops draw the same picture.
- **The two versions are not expected to draw the same picture.** v3.8.0 changed
  power-on frame parity, Reset per console and the Vs. System pages, so the last
  column records which pictures differ: the comparison is between the same
  workloads, not between identical output. `flowing_palette` ends on a different
  picture in v3.8.0 at the same master-clock count.
- **Ten single-board workloads** (600 warm-up and 600 measured frames, fast dot
  loop, five repetitions) moved +0.62% to +1.19% in instructions and +0.79% to
  +2.06% in branches, every repetition spreading 0.000%.

**One dump per board.** The same driver over one local dump for each mapper,
submapper, console type and four-screen flag (300 warm-up frames, 200 measured,
fast dot loop, one repetition). v3.7.6 runs 170 of the 212 keys; it refuses the
other 42, whose boards are new in v3.8.0. Three halt at once in both versions
(about 50 instructions a frame, where a percentage means nothing) and are left
out. The other 167 moved -0.61% to +1.20%, median +0.73%: the highest are MMC1
(+1.20%, +1.14%) and the Vs. and four-screen mapper 99 workloads (+1.07% to
+1.13%), the largest branch rise is a four-screen mapper 99 dump (+3.10%), and
the one fall is mapper 107 (-0.61%), whose picture also differs. 14 of the 167
end on a different picture, 153 on the same one. This is the release cut's sweep
again: 170 workloads, -0.61% to +1.20%.

<picture><source media="(prefers-color-scheme: dark)" srcset="images/performance/mapper-sweep-v380-dark.svg"><img src="images/performance/mapper-sweep-v380-light.svg" alt="Dot plot of the change in user-mode instructions per frame, v3.8.0 against v3.7.6, for 167 board workloads sorted by change: from -0.61% (mapper 107, whose final picture differs) to +1.20% (MMC1, mapper 1), median +0.73%; 153 end on the same final picture in both versions and 14 on a different one, spread across the range"></picture>

*Drawn by [`figures.py`](images/performance/figures.py) from
[`mapper-sweep-v380.csv`](images/performance/mapper-sweep-v380.csv); each dump
is named only by a SHA-1 prefix.*

**Cycles, which load does move: no result.** `cycles:u` was recorded with the
counts above; at load 15 to 29 its spread over five repetitions was 4.9% to 73%.
The v3.7.5 cut's shipped-settings comparison was then repeated: 2,000 frames,
plain and with the release workflow's alignment options
(`-C llvm-args=-align-all-functions=6 -C llvm-args=-align-all-nofallthru-blocks=5`,
which v3.7.6 and v3.8.0 both ship for Linux x86-64), rotating order,
`taskset -c 7`, ten runs per binary from 01:28 to 01:49 UTC:

| Workload | Instructions | Cycles, both plain | Cycles, both aligned (as shipped for Linux) | Spread within one binary | Load |
| --- | --- | --- | --- | --- | --- |
| `nestest` | +0.31% | -1.44% | -1.14% | 3.6% to 9.0% | 4.0 to 7.4 |
| `flowing_palette` | +0.30% | -1.20% | +1.02% | 7.6% to 17.8% | 4.3 to 7.2 |
| `nestest_fast` | +0.78% | +1.86% | +0.62% | 6.7% to 18.6% | 4.5 to 8.0 |
| `flowing_palette_fast` | +0.33% | -3.02% | +0.06% | 6.5% to 7.8% | 4.3 to 8.1 |

<picture><source media="(prefers-color-scheme: dark)" srcset="images/performance/cycles-runs-v380-dark.svg"><img src="images/performance/cycles-runs-v380-light.svg" alt="Strip plot of user-mode cycles for 2,000 frames, ten runs per build, for nestest, flowing_palette, nestest_fast and flowing_palette_fast, each plain and aligned: every run is placed against the v3.7.6 median of its pair; the v3.7.6 runs and the v3.8.0 runs each spread over several percent (one v3.8.0 flowing_palette aligned run at +13.9%), the v3.8.0 medians sit between -3.0% and +1.9%, and the load-free instruction change sits at +0.3% to +0.8%"></picture>

*Drawn by [`figures.py`](images/performance/figures.py) from
[`cycles-runs-v380.csv`](images/performance/cycles-runs-v380.csv), one row per
run.*

Within any one binary the runs spread several times wider than any change in the
table, so all it shows is that no median moved by more than about 3%. An earlier
five-run pass at load 8 to 23 spread 24% to 48% and is recorded only as void.
(The `flowing_palette_fast` row is from all ten runs; a summary written seconds
before the last run finished, with nine, read -3.01% and -0.51%.)

**`scripts/perf/quiet_ab.sh run … v3.7.6`** (it calls `ab_check.sh --base
v3.7.6`), **four runs, 00:52 to 01:27 UTC.** Each run started once both the one-
and five-minute load averages were below 6 and no counter sweep was running
(`QUIET_LOAD=6`; the script's own default, 1.5, was never reached). The host's
own cargo settings (`target-cpu=native`, mold) applied, the script pinned the
runs with `taskset -c 2-5`, and `TMPDIR` was on disk. Change of v3.8.0 against
v3.7.6, then the order-bias control (the reference against itself), for
`nestest` / `flowing_palette` / `nestest_fast` / `flowing_palette_fast`; load is
the one-minute average, sampled each minute during the run:

| Run | Load | v3.8.0 | Control | |
| --- | --- | --- | --- | --- |
| 1 | 3.6 to 5.4 | +3.3 / -0.4 n.s. / +0.4 n.s. / +2.2% | +1.7 / -0.8 n.s. / +1.0 / +0.5% n.s. | control drifted on both `nestest` workloads |
| 2 | 3.7 to 5.5 | +0.8 n.s. / +1.1 n.s. / +0.6 n.s. / +0.8% (p 0.02) | +1.1 n.s. / -0.2 n.s. / +2.2 / +5.7% | control drifted on both `_fast` workloads |
| 3 | 4.9 to 8.8 | +1.5 n.s. / +5.1 / -4.0 / +0.4% n.s. | -0.8 n.s. / +1.8 (p 0.01) / -0.8 n.s. / -0.9% n.s. | mixed signs |
| 4 | 5.9 to 9.8 | +1.3 n.s. / -1.1 n.s. / +1.5 n.s. / -5.0% n.s. | -3.1 / -6.4 / -2.9 / -5.1% n.s. | void: load rose to 9.8 |

v3.8.0's criterion midpoints over the four runs: `nestest` 4.84 to 5.11 ms a
frame, `flowing_palette` 2.86 to 3.06 ms, `nestest_fast` 4.10 to 4.39 ms,
`flowing_palette_fast` 2.86 to 2.92 ms (`target-cpu=native`, loaded host).

**No verdict, as at the release cut.** No run has a clean control on all four
workloads; run 3's signs are mixed, which the script's rule reads as no result;
no change outside the control's drift appears in two runs. The two largest
readings (+3.3% `nestest` in run 1, +5.1% `flowing_palette` in run 3) appear in
no other run, and the counters say the work rose by 0.3% to 0.8%. Accepted for
the release, far inside CI's 10% bench gate.

**What this does not show.**

- **No wall-clock verdict.** The host never got quiet: its load average never
  fell below 2.1 in the two hours measured, so every timing above is a reading
  of a loaded machine.
- **The shipped `x86-64` build was not timed by criterion.** Its cycles were
  counted, only as noisily as the table shows.
- **The per-crate criterion benches were not run** (`cargo bench -p
  rustynes-cpu`, `-p rustynes-ppu`, `-p rustynes-mappers`, `-p rustynes-core`):
  they need quiet time, and what there was went to `ab_check.sh`.
- **Windows, macOS, wasm and the libretro core were not measured.**
- **The #799 window-lock hand-over was not re-measured.** Its wait figures (the
  [#799 section](#v380--the-window-waits-for-the-emulator-lock-no-longer-799-decision-adopted))
  come from a test a session script appended to `emu_thread.rs` outside the
  tree, so there is no command in the tree to repeat them with.

**Commands.** The drivers are built with a small script per tree (`mk.sh`, and
`mk-align.sh` for the alignment flags), then `cnt.py 5` (16 workloads, five
repetitions), `allm.py` (the one-dump-per-key sweep), `aligncyc.py 10` (plain
and aligned cycles over 2,000 frames), and a waiter that starts
`QUIET_LOAD=6 scripts/perf/quiet_ab.sh run ab-v380-runN v3.7.6` in the release
worktree once the load allows, under a `nice -n 10`, memory-capped scope (which
changes nothing on an idle host and lets other work go first on this one). The
scripts, logs and per-step CSVs are kept outside the tree with the maintainer's
other release evidence; the two CSVs the figures are drawn from are beside them
in `images/performance/`.

<a id="v380-release-cut--counters-against-v376-and-ab_checksh-four-times-no-verdict-nothing-slower-than-about-2-reproduces"></a>

### v3.8.0 release cut — counters against v3.7.6, and `ab_check.sh` four times (no verdict; nothing slower than about 2% reproduces)

Measured on 2026-12-20, `main` at `8d3e82cb` (counters) and `a0e4f951` (the
A/B; it adds documentation and NSF state checks only) against the v3.7.6 tag.

**Counters first, because the host was busy.** One driver (`Nes::run_frame` in a
loop, then `drain_audio`), fat LTO, one codegen unit, `-C target-cpu=x86-64`,
built from each tree; `perf stat -e instructions:u,branches:u,branch-misses:u`,
pinned to one CPU. Each workload runs once with no frames and once with 600
after the same warm-up, and the difference is divided by 600, so start-up cost
drops out. User-mode instruction counts do not depend on load.

| workload | instructions per frame, v3.7.6 | v3.8.0 | change | branches |
| --- | --- | --- | --- | --- |
| `nestest` | 49,377,533 | 49,532,681 | +0.31% | +1.07% |
| `flowing_palette` | 37,351,918 | 37,464,515 | +0.30% | +0.83% |
| `nestest_fast` | 41,561,971 | 41,886,078 | +0.78% | +1.22% |
| `flowing_palette_fast` | 37,274,471 | 37,399,739 | +0.34% | +0.82% |
| snapshot and restore | 260,389 | 260,770 | +0.15% | +0.13% |
| EPSM notes ROM | 48,382,564 | 48,547,382 | +0.34% | +1.04% |

Over one local commercial dump for each mapper, submapper, console type and
four-screen flag that v3.7.6 also runs (170 workloads, 200 frames after 300 of
warm-up), instructions moved -0.61% to +1.20% in the 167 that run: the largest
are MMC1 (+1.20%, +1.14%) and a four-screen MMC3 board (branches +2.06%), and the
one fall is mapper 107, whose picture also differs between the versions. Three
dumps halt at once in both (about 50 instructions a frame, where a percentage
means nothing) and are left out.

**By commit** (each against its parent, same driver):

- #784, four-screen RAM (`00dc52f3`): +0.28% to +0.82% instructions and +0.78%
  to +1.80% branches on every workload, the bulk of the rise: the nametable path
  asks whether the board has four screens on every access;
- #781 (`65cc79ae`): +0.47% on MMC1 only (its variant checks);
- #789, VRC7 (`2ad11a7d`): +0.29% on mapper 85 only;
- `bd731871`, the Vs. RAM site in the bus: +0.12% to +0.18% on every workload;
  `97d7595b`: +0.19% on Vs. only;
- the power-on parity, Reset and RGB short frame (`6d80a40d`, `eca1fdcd`,
  `a8e49ae3`) and the rest of #785: 0.00%. No other commit moved more than 0.01%.

**`scripts/perf/ab_check.sh --base v3.7.6`, four runs** (18:45 to 19:10 UTC, the
host's own cargo settings, the script's `taskset -c 2-5`, `CARGO_BUILD_JOBS=6`,
`TMPDIR` on disk). Change of v3.8.0 against v3.7.6, then the order-bias control
(the reference against itself), for `nestest` / `flowing_palette` /
`nestest_fast` / `flowing_palette_fast`:

| run | v3.8.0 | control | |
| --- | --- | --- | --- |
| 1 | -6.7 / -8.2 / -9.5 / -10.1% | -9.7 / -8.4 / -2.2 n.s. / -11.2% | void: the reference's first pass ran slow |
| 2 | +3.6 / -48.0 / -40.1 / -6.1% | +0.1 n.s. / -48.2 / -40.4 / -1.5% | void: load 23 during the reference pass |
| 3 | +1.6 (p 0.04) / +3.7 / -0.2 n.s. / -4.7% | -1.0 n.s. / +1.4 n.s. / -0.1 n.s. / -3.2% (p 0.02) | first three clean |
| 4 | +1.2 (p 0.03) / -1.7 / -0.3 n.s. / -5.0% | -2.6 / -2.2 / -2.2 / -2.8%, all p 0.00 | control drifted |

**No verdict.** No run has a clean control on all four workloads and the signs
are mixed, which the script's rule reads as no result. Runs 3 and 4 agree that
`nestest` is 1.2% to 1.6% slower and `nestest_fast` unchanged;
`flowing_palette_fast` reads about 5% faster, with the control drifting the same
way. Nothing slower than about 2% reproduces, which is what the counters
predict. Accepted for the release, far inside CI's 10% bench gate. The shipped
`x86-64` build was not timed.

<a id="v380--the-window-waits-for-the-emulator-lock-no-longer-799-decision-adopted"></a>

### v3.8.0 — the window waits for the emulator lock no longer (#799, decision: ADOPTED)

From the commit of #799 (`1bb43fc2`, 2026-12-20). std's mutex is not fair: a
thread that unlocks and locks again at once nearly always wins against one that
has to be woken. The emulation thread does that whenever no pacing sleep comes
between two frames, in fast-forward and on a machine that is behind, and the
window takes the lock about six times for a redraw.

Measured on two threads with the loop's own frame functions, optimized, for six
seconds each, the longest wait for one lock:

| Case | Longest wait |
| --- | --- |
| v3.7.6, fast-forward | 20.1 s |
| before the change, fast-forward | 24.8 s |
| before the change, a race in fast-forward | 7.6 s |
| before the change, a machine that is behind | 1.0 to 1.6 s |
| with the hand-over | one to four turns |

`EmuHandle::lock` counts the threads that wait, and the emulation thread, at the
top of a turn and without the lock, sleeps 50 µs at a time while one does, for
5 ms at most. With nobody waiting it costs one load: 3.87 ms a turn before and
after. The test counts the turns that pass while a thread waits; without the
hand-over they ran into the thousands. (The chart's millisecond bar is one to
four of those 3.87 ms turns, worked out here, not measured.)

<picture><source media="(prefers-color-scheme: dark)" srcset="images/performance/lock-waits-799-dark.svg"><img src="images/performance/lock-waits-799-light.svg" alt="Horizontal bar chart on a log scale of the longest wait for one emulator lock: 20.1 s in v3.7.6 in fast-forward, 24.8 s before the change in fast-forward, 7.6 s for a race in fast-forward, 1.0 to 1.6 s on a machine that is behind, and 3.87 to 15.5 ms (one to four turns) with the hand-over"></picture>

<a id="v382-s39-hd-packs-one-picture-for-each-frame"></a>

### v3.8.2 S3.9 — HD packs: one picture for each frame, and a third of its cost

`HdCompositor::composite` drew the picture again for every redraw of the window, so twice
a frame at 120 Hz and all the while a game was paused. A redraw now keeps the last picture
until another frame is captured or the picture shown changes (`App::composite_hd_frame`,
`HdShown`, `HdSeen::taken`). Since v3.8.3 the capture holds the tile records and numbers too, one
copy more for each frame produced while a pack is on or the HD-Pack Builder records; with neither,
nothing is copied.

What a redraw reads for it, it reads under the emulator lock (`hd_snapshot_cost_probe` in
`app.rs`, per redraw):

| Under the lock | instructions | cycles |
| --- | --- | --- |
| v3.8.1: copy everything, 3.4 MB, every time | 0.001 M | 0.43 M |
| a new frame: the same copies | 0.001 M | 0.47 M |
| the same frame again | 0.033 M | 0.03 M |

**Rejected: comparing the inputs to find out whether they changed.** That was this row's
first form. A repeated redraw then read all 3.4 MB twice, 4.3 M instructions and 3 to 6 M
cycles, seven times or more what the copy costs and about what the composite it saved
does; the review of the pull request asked for the measurement. Counting the captures
costs nothing. The cycles are from a busy machine, so only their order counts.

The picture itself, in instructions (`perf stat -e instructions:u`, release build,
`composite_cost_probe` in `rustynes-hdpack`: 512 tiles over a whole screen at 1x, 200
pictures, the start-up subtracted):

| A picture | before | after | |
| --- | --- | --- | --- |
| no content condition | 31.3 M | 9.3 M | -70% |
| with a `tileNearby` content condition | 40.4 M | 10.6 M | -74% |

- Two map look-ups for every pixel became two for every run of pixels of one tile.
- A content condition hashed the 16 bytes of every pixel's tile, 983,040 reads a
  picture. Each of the 512 tile addresses is read once; a test counts them.

The output is the same but for one thing that was wrong: `frameRange` conditions counted
pictures drawn, so a pack's animation ran at twice its speed at 120 Hz and went on in a
paused game. They go by the game's frame number now. At a larger scale the copying of
texels, which is unchanged, is a larger share, so the percentage is smaller. Not timed on
a real pack or display.

<a id="v382-s310-the-epsm-reads-its-registers-when-they-change"></a>

### v3.8.2 S3.10 — the EPSM reads its registers when they change

Two things were worked out far more often than they change, in a game whose header names
the EPSM. Others are not touched: they never had the code.

- **The board's level**, summed from 15 voices on every CPU cycle. The chip makes a
  sample every 144 of its own cycles, one CPU cycle in about 32. The sum is kept until a
  sample, a write, a load or one of the host's two settings (`EpsmPort::level`).
- **What the registers say** of the 24 FM operators, read and decoded for every sample.
  It is kept until a register is written, a state is loaded or the vibrato moves a step
  (`Fm::voices`).

`epsm_cost_probe` in `epsm_register_path.rs`, release build, 600 frames
(`perf stat -e instructions:u`, the first 100 subtracted):

| ROM | before | the level kept | and the registers | |
| --- | --- | --- | --- | --- |
| `epsm_notes.nes` | 49.86 M a frame | 44.48 M | 40.57 M | -18.6% |
| `epsm_direct.nes` | 50.70 M | 45.32 M | 41.13 M | -18.9% |

The probe also hashes every sample of the sound and the last state: the same before and
after, for three ROMs at 100 and 700 frames.

**Rejected: saving the chip without copying it first.** `Ymf288::snapshot` clones the
chip to reuse the loader's code. With a state saved every frame, the whole save costs
12.5 k instructions, 0.03% of the frame.

<a id="v382-s311-the-browser-frame"></a>

### v3.8.2 S3.11 — the browser frame, without what the desktop stopped doing

Three things v3.4.0 took out of the desktop's frame were still in the browser's:

- The Performance panel's view was built for every frame, panel or no panel: six windows
  of 600 samples, copied and sorted. `view_cost_probe` in `perf.rs` puts one at 296 k
  instructions (native, release build, full windows, `perf stat -e instructions:u`). It
  is made now when a panel shows it, as on the desktop.
- The console's samples were drained into a new buffer each frame, and the resampler's
  kept buffer was cloned to be sent. Both buffers are kept now.

Against a frame of about 50 M instructions that is 0.6%, and no browser run could show it
here: three interleaved rounds of `web_demo_bench.py` in Chrome 159, headless, load 9 to
12, gave a renderer CPU per frame of 18.5, 14.8, 12.8 ms before and 13.6, 16.2, 14.5 ms
after. **No speed-up in a browser is claimed.** An earlier profile of the demo had the
view at 0.30% of Chrome's main thread and 0.53% of Firefox's, which agrees.

<a id="v382-s312-where-the-shipped-program-spends-its-frame"></a>

### v3.8.2 S3.12 — where the shipped program spends its frame

`perf record -e instructions:u` over the `frame_turn` bench (`--features full`: a turn of
the emulation thread with everything the program does in it) and over `epsm_cost_probe`
with one ROM for each board. Shares of instructions, on one machine, whose Cargo settings
build for its own processor. They say where the work is, not where the time goes.

| A turn | the bus and the APU in it | `emit_pixel` | sprites and OAM | CPU | the rest of the core | outside the core |
| --- | --- | --- | --- | --- | --- | --- |
| plain | 50% | 17% | 12% | 13% | 8% | 0.1% |
| run-ahead 1 | 50% | 18% | 12% | 12% | 9% | 0.1% |
| a race (both consoles) | 50% | 19% | 11% | 13% | 8% | 0.2% |

Boards, as a share of their game's frame: Namco 163 6.0%, Sunsoft 5B 3.8%, VRC7 3.6%,
MMC5 3.2%. The EPSM is S3.10. **Not profiled: the FDS**, whose BIOS is not in the
repository.

So the frontend has nothing left worth a change in an ordinary turn, and the core's loops
are the ones v2.3.1 to v3.8.1 went through. v3.8.1 found there that instruction counts do
not predict time, and this machine was too busy to take any, so **no change to those
loops is proposed here**. What was found beside them:

- **Adopted: the Namco 163's mix is kept until the sound RAM changes.** It was added up,
  with a division for each channel, on every CPU cycle; a channel steps on one in 15.
  `db_n163.nes`: 34.69 M to 33.81 M instructions a frame (-2.5%), and
  `test_n163_longwave.nes` the same. The sound and the final state hash the same at 100
  and 700 frames. The saving grows with the number of channels a game uses; no ROM with
  eight was measured.
- **Adopted: an HD pack's picture goes to the graphics card once.** Each redraw uploaded
  it again, 3.75 MiB at 4x, so twice a frame at 120 Hz and without end in a paused game.
  The texture remembers the number of the picture it holds.
- **Left: the Sunsoft 5B.** The same idea fits it, and another branch of v3.8.2 is
  changing that unit's timing.
- **Left, to be timed: the EPSM's clock.** `EpsmPort::cycle` divides two 64-bit numbers
  on every CPU cycle to get a quotient below 6. Subtracting instead costs more
  instructions and probably less time, which a count cannot show.

**The common path carries none of this.** The changes to the APU, bus and mapper crates
(S3.10 and this row) are in the EPSM port and the Namco 163 alone. Instructions a frame,
the parent `413a9271` against this branch, both built with the options of CI's speed job:

| Workload | before | after |
| --- | --- | --- |
| core, `nestest` / `_fast` | 49.9092 M / 42.1241 M | 49.9092 M / 42.1241 M |
| core, `flowing_palette` / `_fast` | 37.4305 M / 37.3554 M | 37.4305 M / 37.3554 M |
| shipped, `nestest` / `_fast` | 61.7497 M / 54.5682 M | 61.7497 M / 54.5682 M |
| shipped, `flowing_palette` / `_fast` | 48.6034 M / 48.5767 M | 48.6034 M / 48.5767 M |
| `turn_plain`, `turn_run_ahead_1` | 55.8229 M, 111.6854 M | 55.8229 M, 111.6853 M |
| `race_ghost_block` | 1,665.2 M | 1,665.2 M |

Thousands of frames in each row, 40 blocks in the last, start-up subtracted. A hosted
timing run at the same time read `flowing_palette_fast` 9.3% slower with 4.7% noise, and
`race_ghost_block` 5.2% slower: whatever that was, it was not more work.

### v3.8.2 S1.9 — the ghost's sound that nobody hears (decision: left as it is)

A ghost is a second console, and its sound is made and thrown away. The question was
whether to give the core a switch for the output stage alone: the mix and the band-limited
buffer, never a timer, an IRQ or the DMC, which the game can see.

Measured first, as user instructions (`perf stat -e instructions:u`, repeatable on a busy
machine) for each frame, over 1,200 frames after the first 60, of the release profile
with `debug-hooks`, headless, draining the sound as the ghost does. "Without" returns from
`Apu::tick_with_external` before the mix, so it is the most such a switch could save:

| program | with the output stage | without | share |
| --- | --- | --- | --- |
| `flowing_palette` | 39.84 M | 38.26 M | 4.0% |
| `nestest` | 45.54 M | 44.05 M | 3.3% |
| `db_vrc7` (expansion sound) | 37.36 M | 35.55 M | 4.8% |

That is 3% to 5% of a thread of its own, which has most of each frame to spare since
v3.8.2's S1 rows. Against it stands a test in the APU's per-cycle path that every player
would pay for, and the EPSM board's filter, whose state is part of a save state and
would have to run on. The switch was not built.

### v3.8.2: a speed gate that timed where the code lay (decision: both builds are aligned)

The relative frame-time gate failed #838 (`fd07ee19` against `f678860a`), and its repeat in
the same job did too. The same job, run again on the same two commits with the same options,
passed. The hosted runner was another kind of machine, about one and a half times slower:

| row, branch against base | attempt 1 (its repeat in the job) | attempt 2 |
| --- | --- | --- |
| base, a plain turn / a frame of `nestest` in the core | 2.953 / 2.084 ms | 4.487 / 3.316 ms |
| frontend, plain turn | +36.35% (+34.04%) | +2.25% |
| frontend, turn with run-ahead | +35.64% (+34.54%) | +1.97% |
| frontend, turn of a race | +35.87% (+34.53%) | +1.89% |
| frontend, first block of a ghost | +33.10% (+32.76%) | **+5.54%** |
| core, `nestest` / `flowing_palette` | +4.18 / +6.13% (+5.88 / +4.20%) | -2.61 / +1.56% |
| shipped, the same | -1.60 / -1.62% (+0.11 / -2.01%) | -1.68 / -2.94% |

The noise was 0.2 to 1.1% in both. The branch changes what happens to saves and removes
duplicate mapper functions; nothing in it runs per frame but `ppu_read`, which now calls
`ppu_peek`. That was the first suspect.

**The same work.** User instructions, base then branch, which do not depend on the load of
the machine or on where code lies (`perf stat -e instructions:u`, Intel i9-10850K, target
x86-64):

| what | base | branch |
| --- | --- | --- |
| frontend, first block of a ghost, built as the gate builds it (`full`, no LTO, 16 units) | 1,833.6 M | 1,833.6 M |
| the same build, a plain turn / a turn with run-ahead | 67.7 M / 139.2 M | 67.8 M / 139.1 M |
| first block of a ghost, release profile, without `full` | 1,542.4 M | 1,542.5 M |
| core, a frame of `nestest` / of `flowing_palette` | 49.383 M / 37.315 M | 49.383 M / 37.315 M |
| shipped, the same two | 61.913 M / 48.706 M | 61.913 M / 48.706 M |
| core, a frame on mapper 1 (`instr_misc`) | 47.940 M | 47.957 M (+0.03%) |

User cycles agreed too on this machine (842 M and 835 M for the ghost block, as the gate
builds it), as did branch misses. **The slowdown was not reproduced here.** On the runner it
belonged to the binary and not to the moment: in the repeat the base was fast again (3.0 ms
a plain turn) and the branch slow again (4.0 ms).

**The same code, elsewhere.** Every function with 0.4% or more of the samples has the same
machine code in both builds, addresses aside, but some start at another place within their
64-byte line. How many depends on the link: 21.7% of the samples in the gate's build as made
here, 88.7% without `full`, 89.3% with another linker and the native CPU. What the runner's
two binaries looked like is not known. `ppu_read` of the board
the bench runs is one of the unchanged ones. This is the effect recorded for v3.3.0 (+22%
on functions that disassembled the same). The repeat in the job cannot expose it: it times
the same two builds again.

**What is a conclusion and not a measurement.** The third depends on the machine. With
equal instructions and equal hot code that fits where the code lies, and it does not fit
extra work. What that first kind of processor does with the two layouts was not measured;
the job did not print its model. It prints the processor and the build options now, so that
two runs can be compared. The +5.54% on the first block of a ghost in attempt 2 is above
that attempt's noise and below the limit, and is not explained by its instructions either
(1,833.6 M on both sides). It is to be timed on a quiet machine before the release.

**Who was affected.** Players on Linux x86-64 were not: that release has been built with
every function on 64 bytes and every jump target on 32 since v3.7.5 (below). Built that way
with the `full` feature set, 385 of the 390 functions of the CPU, PPU, APU and core crates
are the same and none has moved; the other five write and read save states, describe the
mapper and apply a movie's extra input. In the RetroArch core 207 of 210 are the same, and
in the browser build the per-frame functions are. Those two, and the Windows and macOS
builds, are not aligned, so there the placement changes with every release, for better or
worse, as it always has.

**Which build a player gets, and which the job times.** "Release" is fat link-time
optimisation with one codegen unit.

| what | build | features of the core | aligned |
| --- | --- | --- | --- |
| job, rows `core` | release | none of the optional ones | since this change |
| job, rows `shipped` | release | `hd-pack`, `debug-hooks` | since this change |
| job, rows `frontend` | no LTO, 16 units | `hd-pack`, `debug-hooks`, `guest-profiler` | since this change |
| desktop, Linux x86-64 | release, profile-guided when that build is promoted | `hd-pack`, `debug-hooks`, `guest-profiler` | since v3.7.5 |
| desktop, Windows and macOS | release | the same | no |
| Android, iOS | release, panics unwind | `hd-pack`, `debug-hooks` | no |
| RetroArch core | release, panics unwind | none, not even `std` | no |
| browser | release, then `wasm-opt` | `debug-hooks` | not applicable |

So no row of the job is the desktop program. The `shipped` rows time the emulated machine as
the desktop builds it, but for the guest profiler, without the program around it: the
frame's turn, the sound queue, run-ahead and a race. Those are in the `frontend` rows only,
and in another build. For #838 the desktop program itself was compared as described above.

**The change.** `ci.yml` builds both commits of the gate with the release's alignment
options. With them no hot function moves between the two commits (0.0% of the samples in the bench
without `full`; none of 390 functions in the released desktop program), so
the gate times the code and not its address. `check-release-align.sh` holds the value equal
to the release's. The limits, the repeats and the set of benches are as they were.

**It still catches a slow-down.** Every pixel was given work it does not need
(a loop in `Ppu::emit_pixel`, in a scratch copy, never committed), and
`bench_relative_check.sh` ran the `frontend` set with the new options against the commit
before (Intel i9-10850K under load, all noise below the 3.33% limit):

| loop | first A/B, plain turn / run-ahead / race / ghost block | the repeat in the job | verdict |
| --- | --- | --- | --- |
| 14 rounds | +4.6 / +3.7 / +2.7 / +4.5% | not needed | passed: below the 10% limit |
| 22 rounds | +6.8 / +14.6 / +13.8 / +12.2% | +14.5 / +6.7 / +12.4 / +15.0% | failed |
| 44 rounds | +40.5 / +40.8 / +40.3 / +42.1% | +49.9 / +42.5 / +42.0 / +42.2% | failed |

<a id="v375-release-code-alignment--64-byte-functions-and-32-byte-jump-targets-in-the-linux-x86-64-release-binary-decision-adopted-release-workflow-only"></a>

### v3.7.5 release code alignment — 64-byte functions and 32-byte jump targets in the Linux x86-64 release binary (decision: ADOPTED, release workflow only)

The Linux x86-64 release binary (`x86_64-unknown-linux-gnu`) is built with
`-C llvm-args=-align-all-functions=6` and
`-C llvm-args=-align-all-nofallthru-blocks=5`: every function starts on a
64-byte boundary and every block reached only by a jump on a 32-byte one. The
flags live in the `Build release binary` step of `release.yml`, as
`CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUSTFLAGS`, and in `pgo.yml`'s `pgo`
job, so a promoted PGO binary is aligned too;
`.github/scripts/check-release-align.sh`, run by CI's `lint` job, fails if
the copies differ, if either workflow file mentions `RUSTFLAGS`,
`CARGO_ENCODED_RUSTFLAGS` or `CARGO_BUILD_RUSTFLAGS` outside a comment (a
YAML key, a shell assignment or a `GITHUB_ENV` line, any of which would
override them), if `pgo.yml` moves off the verified cargo-pgo 0.3.0, or if
the pinned rustc rejects them. It cannot see a variable an action or the
runner image sets. They are deliberately
**not** in `.cargo/config.toml`: local, CI-test, libretro, wasm and mobile
builds keep the default code generation (why: "At `target-cpu=native`"
below), and so does the Windows asset (why: "What is not known").

**All of this was measured on one CPU,** an Intel Core i9-10850K (Comet Lake,
a Skylake derivative), under Linux. AMD and newer Intel cores are
unmeasured; see "What is not known".

**The cause: code placement against the JCC erratum.** The question came
from two regressions with no matching change in work. At the shipped `x86-64`
target v3.7.4 measured +6.78% / +6.68% slower than v3.7.3 on
`flowing_palette` / `flowing_palette_fast` (the v3.7.4 cut below saw about 2-3%
at `native`), and no commit caused it. Front-end counters on bench binaries
built at `x86-64` from both tags (`perf stat`, user mode, pinned to one CPU,
three repetitions each, no event multiplexed) show where it went:

| `flowing_palette` | v3.7.3 | v3.7.4 | v3.7.4 aligned |
| --- | --- | --- | --- |
| micro-ops delivered from the micro-op cache (DSB) | 71.6-72.4% | 66.2-66.7% | 71.4-72.8% |
| DSB misses per 1,000 cycles, whole program | 50.0 | 57.8 | 39.8 |
| DSB misses per 1,000 cycles inside `run_ppu_to` | 14.5 | 24.6 | 14.1 |

`nestest` moves the same way (54.5% to 50.9% of micro-ops from the DSB,
56.0-56.1% aligned). Precise sampling of `frontend_retired.dsb_miss` puts 18.4%
of `run_ppu_to`'s misses in v3.7.4 on one address, the first instruction after
a macro-fused `test %bl,%bl; je` pair in the inlined `Ppu::tick` (the
`rendering_enabled()` test). `run_ppu_to` is the PPU catch-up loop, about a
third of all frame cycles, and accounts for about 40% of the added misses.
v3.7.4's PPU changes, inlined into it, made the function 41 bytes longer
(9,574 to 9,615); its start stayed at the same offset, so the pair moved from
bytes 16-19 of its 32-byte block to bytes 28-31, ending exactly on the
boundary. On Skylake-derived cores Intel's microcode fix for the
jump-conditional-code (JCC) erratum keeps any 32-byte block holding a jump, or
a fused pair, that crosses or ends on a 32-byte boundary out of the DSB, so
that block is decoded by the slower legacy decoder on every PPU dot. Aligning
jump targets to 32 bytes re-lays the function, and in this build no hot pair
ends there. That is an outcome, not a guarantee: a branch inside a longer or a
fall-through block can still end on a boundary.

**At the shipped CPU target** (`x86-64`, the release job's target and linker).
`main` (`4b4b9f64`) with and without the two options, criterion with a saved
baseline and a re-run of the baseline as the control, pinned to CPUs 2-5, four
runs on two days:

| run | `nestest` | `flowing_palette` | `nestest_fast` | `flowing_palette_fast` | control range |
| --- | --- | --- | --- | --- | --- |
| 1 | −3.77% | −4.85% | −3.08% | −4.17% | −0.59% to +0.23% |
| 2 | −3.32% | −4.82% | −3.02% | −4.17% | −0.59% to +0.23% |
| 3 | −3.48% | −4.45% | −0.91% | −4.59% | −0.41% to −0.21% (n.s.) |
| 4 | −3.22% | −4.70% | −3.05% | −4.51% | +0.06% to +1.15% |

With both sides aligned, the v3.7.4-against-v3.7.3 comparison reads −0.24% /
+0.41% on the two `flowing_palette` workloads: the regression was placement.

**The targeted mitigation is worse.** LLVM's
`-x86-branches-within-32B-boundaries` pads only the branches the erratum
affects (`.text` +3.2% against alignment's +25.6%, both on the `full_frame`
bench binary; the shipped binary's `.text` grows 17.4% aligned, below). Same
method, two runs, against plain `main`:

| target | `nestest` | `flowing_palette` | `nestest_fast` | `flowing_palette_fast` |
| --- | --- | --- | --- | --- |
| `x86-64` | +2.29% / +3.28% | +4.98% / +4.43% | +3.56% / +3.25% | +4.52% / +4.93% |
| `native` | +2.26% / +2.44% | +6.77% / +6.66% | +3.10% / +2.88% | +7.05% / +6.90% |

It raises the DSB share only from 66.9% to 68.2% on `flowing_palette` while
adding padding inside the hot loops. Rejected.

**At `target-cpu=native` the result depends on the linker, so it is not
adopted there.** Through the maintainer's user-level cargo config
(`target-cpu=native`, linked with mold), `scripts/perf/quiet_ab.sh` against
`origin/main` measured `nestest` −3.53% / −4.55% and `flowing_palette`
−1.23% / −1.52% (controls −1.02% to +0.07%). The same flags at `native` with
the default linker (`RUSTFLAGS` replaces that config, linker included)
measured `nestest` −3.45% / −3.40% but `flowing_palette` **+1.88% / +1.72%**
and `flowing_palette_fast` **+3.20% / +1.82%** (run 1's control flat; run 2's
drifted +1.59% on `flowing_palette`). The linker orders the function sections,
so this is the same placement effect one level up. A project-wide
`.cargo/config.toml` entry would have applied it to every native build. The
release job fixes the target (`x86-64`), but not the linker: it uses the
runner image's default, which can change with the image, so a release built
on a new image is a new measurement, not this one.

**The other suites** (native through the user config, two runs; recorded as
measured, not re-run under the release configuration):

| suite | run 1 | run 2 | reading |
| --- | --- | --- | --- |
| `mapper_dispatch_cpu_read` NROM / MMC1 / MMC3 | −0.28% / −0.76% / −0.37% | +0.66% / −0.68% / −0.73% | flat (controls within 0.35%) |
| `mapper_dispatch_cpu_read` MMC5 / M34 / FME-7 | −4.42% / −3.18% / −4.17% | −4.31% / −3.05% / −3.50% | **faster, reproduced** |
| `ppu_tick_one_frame` | −1.11% | −1.05% | faster, reproduced (controls −0.21%, −0.31%, n.s.) |
| `cpu_nop_step_x1000` | −0.05% (n.s.) | +0.05% (n.s.) | flat |
| `apu_tick_*` silent / active / with external | −1.37% / +0.56% / −0.95% | −0.75% / +0.34% (n.s.) / +0.84% | flat: inside the controls (up to −0.91%) and mixed |
| netplay `session_steady_state` | −1.12% | −1.34% | faster, reproduced (controls +0.01%, +0.32%) |
| netplay digests | −0.06% / +0.00% (n.s.) | +0.54% / +0.27% (n.s.) | flat |
| `snapshot_restore` (18 benches) | −3.7% to +2.8% | −4.2% to +4.3% | **unresolvable**: every bench that moved in run 1 moved the other way or not at all in run 2 (`nes_restore_quiet_flowing_palette` +2.31% then −2.72%, `vs_dual_serialize` −3.67% then +3.17%), and the suite's own control drifted −3.5% to +2.5%; no change reproduced in either direction |

**Binary size** (the release shape: `--features full`,
`--target x86_64-unknown-linux-gnu`, default linker, stripped as the release
job strips it):

| artifact | plain | aligned | change |
| --- | --- | --- | --- |
| `rustynes`, stripped (the shipped file) | 28,474,416 B | 31,550,512 B | +10.8% |
| `rustynes`, unstripped | 31,530,488 B | 34,606,584 B | +9.8% |
| `.text` | 17,649,520 B | 20,724,656 B | +17.4% |

The padding sits between functions and before blocks reached only by a jump,
so none of it executes; it costs file size and instruction-cache footprint,
which the timings include.

**Checked in the output.** In the aligned `full_frame` binary 5,158 of 5,165
function starts (99.9%) sit on a 64-byte boundary, against 1,179 (22.8%)
plain. cargo-pgo 0.3.0 keeps the per-triple flags next to both
`-Cprofile-generate` and `-Cprofile-use` (a marker value set only in the
environment variable reached rustc in both). Whether PGO plus alignment beats
PGO alone is not measured; `pgo.yml` compares aligned PGO against aligned
plain. From v3.7.4 (1.00%, below the 3% bar) to v3.8.2 no PGO build was promoted;
those builds had no profile for the emulator ([why](#pgo-ci-gate)), so they say nothing
about it. v3.8.3's was promoted.

**Output.** Alignment changes code addresses only. The test-ROM battery and
every golden passed byte-identical with the options on (4,626 passed, 0 failed,
19 ignored), and `pgo.yml`'s determinism oracle repeats the battery with the aligned PGO
profile on every release that runs the PGO job (all but a dispatched
re-build). It runs separately built test executables, so it is evidence about
the shipped binary, not proof.

**What is not known.** Intel documents the erratum for Skylake-derived cores
(press coverage at the time named Skylake through Cascade Lake); which later
Intel cores are free of it was not confirmed here, and AMD cores are a
different design. Where the erratum is absent the gain may be smaller, nil,
or slightly negative, and no published measurement of these two options on
such cores was found. The Windows asset links with link.exe, which was never
measured; because the linker alone flipped the `native` result above, it is
built plain until someone measures it. Re-measure on any other machine before
extending the flags or citing the 3-5% for it.

**The guard.** Both options are LLVM internals passed through the stable
`-C llvm-args`; rustc promises nothing about them. A toolchain bump can remove
them (rustc then rejects the flag and the release build fails, which is loud)
or change their effect (silent), so every bump re-measures them
(`docs/agents/build-and-frontend.md`) and all three env entries go (one each in
`release.yml`, `pgo.yml` and `ci.yml`) if the gain is gone. A rejected option fails
CI's `lint` job on the bump's own PR, through `check-release-align.sh`. A stable `-C min-function-alignment` was proposed upstream
(rust-lang/rust#142824); rustc 1.100.1 still rejects it as an unknown codegen
option. When it lands it replaces `-align-all-functions`; the block alignment
has no stable equivalent.

**Measurement traps found on the way.** (1) Cargo discovers
`.cargo/config.toml` from the *working directory*, not from
`--manifest-path`, so a comparison run from one tree against the other builds
both with the first tree's flags (it produced two identical 31,934,952-byte
binaries); `ab_check.sh` is unaffected because it builds the reference in a
throwaway worktree. (2) `RUSTFLAGS` replaces every config-file `rustflags`
entry, including a user's `-C link-arg=-fuse-ld=mold`, so an A/B set up through
`RUSTFLAGS` silently changes the linker as well as the flags under test.
(3) cargo-pgo 0.3.0 keeps per-triple rustflags: a marker value set only in
`CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUSTFLAGS` reached rustc next to
`-Cprofile-generate`, and again next to `-Cprofile-use`.

<a id="v375-d5--the-epsms-per-cycle-hook-and-what-code-placement-does-to-flowing_palette"></a>

### v3.7.5 D5 — the EPSM's per-cycle hook, and what code placement does to `flowing_palette`

The EPSM bus wiring (`T-EPSM-YM2608-RUST`, #761) adds work that a ROM without
the EPSM must not pay for. Measured on 2026-12-15/16 with `ab_check.sh`
against `main` (`4b4b9f64`), syncthing stopped (maintainer's OK) and runs
through `quiet_ab.sh`, plus `perf stat -e instructions:u` over 3,060 frames of
`frame_probe` (deterministic: 0.00% across three repeats). Figures are
criterion's middle estimate; "flat" means p > 0.05 or inside the order-bias
control's own drift.

| Design | instructions vs `main` (`flowing_palette` / `nestest`) | `flowing_palette_fast` | `flowing_palette` |
| --- | --- | --- | --- |
| hooks in the CPU's `read`/`write` wrappers, out-of-line slow path | +0.688% / +0.486% | +5.76%, +6.01% (noisy host) | +6.08%, +5.40% |
| the same, slow path `#[cold]` and inline fast path | not counted | +2.47%, +2.40% | +0.17% (n.s.), +1.36% |
| one per-cycle check at the top of `cpu_clock`, EPSM fields inline in `SystemBus` | +0.171% / +0.201% | +2.78%, +2.71% | +1.05%, +0.79% |
| the same, all EPSM state in one boxed `EpsmPort` (shipped) | not recounted | +3.57%, +2.91% | +1.92%, +2.12% |
| shipped design, its slow path marked `#[cold]` | not counted | **+5.98%, +5.97%** | +5.32%, +5.57% |
| shipped design with the `epsm_cycle()` call removed (diagnostic only) | n/a | +0.04% (flat) | −0.13% (flat), while `nestest` read −3.1% |

**Which compiler flags each row used.** The maintainer's user-level
`~/.cargo/config.toml` sets `target-cpu=native` for `x86_64-unknown-linux-gnu`,
and a `RUSTFLAGS` environment variable replaces that rather than adding to it
(`.cargo/config.toml`, the paragraph on the `full-*` aliases). So the table's
rows ran at `target-cpu=native`; every row below that names `RUSTFLAGS` ran
without it. Released binaries are built without `native`.

**Reading.** The instruction cost of the shipped design is about two
instructions per CPU cycle (one inlined `is_some` and its branch), 0.17%, yet
its timing moved between +2.7% and +6.0% with changes that alter no work (an
attribute, a struct layout), and removing the call made an unrelated workload
3% faster. That is code placement, not cost.

**The same comparisons at the shipped CPU target** (`RUSTFLAGS="-C
target-cpu=x86-64"` on both sides, one run each, controls within 1.1%):

| A/B | `nestest` | `flowing_palette` | `nestest_fast` | `flowing_palette_fast` |
| --- | --- | --- | --- | --- |
| shipped design vs `main` | +1.56% | +1.28% | +1.40% | +2.41% |
| v3.7.4 vs v3.7.3 | +2.34% | **+6.78%** | +1.34% | **+6.68%** |

**With function and block alignment** (`RUSTFLAGS="-C llvm-args=-align-all-functions=6
-C llvm-args=-align-all-nofallthru-blocks=5"`, which left `target-cpu` at the
`x86-64` default, on both sides):

| A/B | `nestest` | `flowing_palette` | `nestest_fast` | `flowing_palette_fast` |
| --- | --- | --- | --- | --- |
| shipped design vs `main`, run 1 | −1.45% (control −2.06%) | +1.06% | +0.44% | −0.57% (control −1.16%) |
| shipped design vs `main`, run 2 | +0.43% | +0.60% | +0.02% (flat) | −0.37% (flat) |
| v3.7.4 vs v3.7.3 | +1.55% | −0.24% | +0.73% | +0.41% (flat) |

So with alignment the EPSM wiring is flat on the path users run and under 1%
on the general path, and v3.7.4's `flowing_palette` loss, which at the shipped
CPU target is about 6.7% on both variants (worse than the +2.2% to +3.1% the
release cut below recorded at `native`), disappears. No commit caused it; it is
where the code landed, so the bisect that was started was stopped.

**Alignment's own effect at the shipped CPU target.** `main` at `-C
target-cpu=x86-64` with and without the two alignment flags, by criterion
baselines pinned to CPUs 2-5, twice, each with a plain-against-plain control:
aligned was faster on every workload, `nestest` −3.77% and −3.32%,
`flowing_palette` −4.85% and −4.82%, `nestest_fast` −3.08% and −3.02%,
`flowing_palette_fast` −4.17% and −4.17%, against controls of −0.59% to +0.23%.
(An earlier aligned-versus-plain pair compared `native` against `x86-64`
without meaning to, and is superseded by this one.) The flags are LLVM
internal options passed through `-C llvm-args`, with no stability promise
across toolchains. #762 adopts them for the two x86-64 release assets only (the
release workflow, not `.cargo/config.toml`), with binary size and a re-check on
every toolchain bump; its section, "v3.7.5 release code alignment", explains
the mechanism.

**Re-measured at the release configuration, with counters (2026-12-16).** The
shipped design against `main`, both built at `-C target-cpu=x86-64` with the
default linker, criterion with a saved baseline and a re-run of it as the
control, pinned to CPUs 2-5, two runs per flag set (controls within ±1.2%):

| flags | `nestest` | `flowing_palette` | `nestest_fast` | `flowing_palette_fast` |
| --- | --- | --- | --- | --- |
| plain | +1.47%, +1.24% | +0.27% (n.s.), +0.62% | +1.30%, −0.28% (n.s.) | +0.45%, +0.50% |
| aligned | +1.65%, +0.88% | +0.72%, +0.89% | +0.03% (n.s.), +0.46% | −0.09% (n.s.), +0.82% |

Front-end counters on the same binaries (`perf stat`, user mode, three reps)
show no placement change: the micro-op-cache share of `flowing_palette` is
66.87-66.97% on `main` and 66.92-66.95% with the hook (aligned 72.93-73.02%
and 72.04-72.13%), while IPC drops 0.0% to 1.0%. So at the configuration
users get, the hook costs up to 1.7%, mostly 0.5% to 1.5%, with four of the
sixteen readings flat (one load and branch on the hottest per-cycle path costs
more time than its 0.17% instruction share), and
the +2.7% to +6.0% swings in the first table, measured at `native` through a
config that also links with mold, did not recur. Those swings stay
unexplained; reproducing them needs that exact native+mold build.

<a id="v375-d1--the-epsms-fm-unit-no-added-work-for-ordinary-games"></a>

### v3.7.5 D1 — the EPSM's FM unit: no added work for ordinary games

Commit `10376dfc` against `3941493f`, one driver built twice with the release
profile, 200 frames, two runs each, `perf stat` in user mode.

| Workload | Instructions, `main` | Instructions, D1 | Cycles |
| --- | --- | --- | --- |
| `flowing_palette`, fast path | 7,349,149,997 | 7,349,148,854 | +2.7% |
| `nestest`, fast path | 8,337,527,096 | 8,337,527,881 | -0.1% |
| `flowing_palette`, exact path | 7,357,085,144 | 7,357,084,832 | +2.2% |

The instruction counts agree to about one part in six million, so a game
without the EPSM does no extra work. The extra cycles on `flowing_palette` are
probably code placement, the measured cause in D5 above: the same instructions
at other addresses. That was not isolated here, and the aligned Linux release
build was not measured for this commit.

`ab_check.sh` ran twice and both runs are **void**: the order-bias control
moved by up to 5% in either direction on a busy desktop.

Attaching the EPSM, with the FM unit running, costs about 0.85 ms a frame (3.16
against 2.32 ms for the same test ROM with and without the EPSM header, means
of three runs, not a quiet host).

<a id="v375-d6--mixing-the-epsm-where-the-check-goes"></a>

### v3.7.5 D6 — mixing the EPSM: where the check goes

Against `a48c7f19`, same driver and method as D1. Asking "is there an EPSM?" in
`apu_advance_one` cost games without one 0.25% more instructions (about 3 a CPU
cycle). `epsm_cycle` already asks at the start of every cycle, so the level is
set there instead: 0.01% more (7.3443 against 7.3435 G on `flowing_palette`,
8.3382 against 8.3375 G on `nestest`), the one check per host sample that
remains. Cycles were 1 to 4% lower in these short runs, which is within what
code placement moves them.

<a id="v375-release-cut--the-whole-release-against-v374-gate-g6"></a>

### v3.7.5 release cut — the whole release against v3.7.4 (gate G6)

Measured on 2026-12-18 on the i9-10850K, at the gates branch (#769; its later
commits changed tests, tools and the debugger panel only). The host was a desktop in use (a
local language model and a file synchroniser were running), so the timings
are read through their own spread and controls.

**`ab_check.sh --base v3.7.4`, twice: nothing that its control does not also
show.** This script builds at `target-cpu=native` with mold here. The candidate
against v3.7.4, then the order-bias control (v3.7.4 against itself, last):

| workload | run 1 | run 1 control | run 2 | run 2 control |
| --- | --- | --- | --- | --- |
| `nes_run_frame_nestest` | -2.26% | -3.93% | -1.56% | -0.71% |
| `nes_run_frame_flowing_palette` | -2.05% | -2.42% | -1.72% | -1.71% |
| `nes_run_frame_nestest_fast` | -1.86% | -1.95% | +0.27% (n.s.) | +0.25% (n.s.) |
| `nes_run_frame_flowing_palette_fast` | -2.42% | -0.63% | -0.74% | -2.00% |

By the script's own rule the drifting control voids these runs as a measure of
small changes; they show only that nothing moved by more than about 2%.

**At the shipped settings, with counters.** One driver (`Nes::run_frame` in a
loop, fat LTO, one codegen unit) built from each tree at
`-C target-cpu=x86-64`, plain and with the release workflow's alignment
options; 2,000 frames, ten runs each in rotating order, pinned to one CPU,
`perf stat` in user mode. Median cycles, v3.7.5 against v3.7.4 (within any one
binary the runs spread 0.1% to 1.4%):

| workload | instructions | **as shipped for Linux** (v3.7.5 aligned, v3.7.4 plain) | both plain | both aligned |
| --- | --- | --- | --- | --- |
| `nestest` | +0.19% | **-2.19%** | +2.63% | +0.15% |
| `flowing_palette` | +0.17% | **-0.37%** | +0.78% | +2.06% |
| `nestest_fast` | +0.22% | **-2.26%** | +0.28% | +0.36% |
| `flowing_palette_fast` | +0.17% | **-0.01%** | +0.27% | +2.81% |

- **The work grew by about 0.2%**, the check for an EPSM at each cycle (D5 and
  D6, below). That part repeats exactly from run to run.
- **The Linux release binary is 0% to 2.3% faster than v3.7.4's.** The
  alignment gave 3% to 5% on the same code (the section above); the rest of
  that gain is spent here.
- **Cycles move by more than the work does**, by up to 2.8% at a fixed setting,
  and which workload moves depends on the setting. That is what code placement
  does; it was not traced to an address this time. Accepted: far inside CI's
  10% bench gate, and the one shipped binary measured is not slower.
  The Windows and macOS binaries are not aligned and were not measured; "both
  plain" is the nearest column for Windows.

**What the EPSM costs a game that uses it** (recorded, not gated): the G3 note
ROM with and without its EPSM header, 1,600 frames, the aligned build, three
runs: 3.38 ms a frame against 2.20, so **about 1.2 ms a frame**, and 43% more
instructions. A frame lasts 16.6 ms.

<a id="v374-release-cut--ab_checksh-against-v373-twice-one-reproduced-2-3-regression-on-flowing_palette-general-path-accepted"></a>

### v3.7.4 release cut — `ab_check.sh` against v3.7.3, twice (one reproduced ~2-3% regression on `flowing_palette`, general path; accepted)

The gate wave 3D deferred (below) and the plan's "Gates on the cut tree" row:
the whole v3.7.4 release against v3.7.3, measured on 2026-12-14.

- **Setup.** `scripts/perf/ab_check.sh --base v3.7.3` (reference
  `f2843b7481be`) on a detached worktree at the release branch's `8b63ed24`
  (#750; not on `main` after the squash merge, so fetch it with
  `git fetch origin pull/750/head`; every later commit, through the squash
  merge `a2b6cf65` that is the v3.7.4 tag, changed Markdown only), `TMPDIR`
  on disk,
  `CARGO_BUILD_JOBS=6`, the script's own `taskset -c 2-5` pin (the host has
  20 CPUs). Run 1 12:50:02-12:55:43 UTC (load average 2.15 to 3.95), run 2
  12:55:43-13:01:32 UTC (3.95 to 2.86). The host was not idle, and this
  entry does not call it quiet: the script's quiet-host precondition is read
  through its own order-bias control, as the script says to. Run 2's control
  reported no change on all four workloads. Run 1's control drifted on
  `flowing_palette_fast` (+2.15%, p = 0.00), so run 1 is void for that
  workload and its result there rests on run 2 alone (flat); it shifted
  +0.56% (p = 0.00) on `flowing_palette`, so run 1's figure there is read
  net of the control (about +2.5%). Logs: the release scratch's
  `ab-run1.log` and `ab-run2.log` (not committed).
- **Results**, criterion's `change: [lo mid hi]` and p, candidate against
  v3.7.3, then the order-bias control (the reference re-benched against
  itself, last):

| workload | run 1 candidate | run 1 control | run 2 candidate | run 2 control | reading |
| --- | --- | --- | --- | --- | --- |
| `nes_run_frame_nestest` | [-0.27% +0.41% +1.31%] p = 0.34 | [-0.53% -0.01% +0.49%] p = 0.97 | [-1.71% -0.06% +1.42%] p = 0.94 | [-2.69% -1.21% +0.08%] p = 0.09 | flat |
| `nes_run_frame_flowing_palette` | [+2.71% +3.09% +3.45%] p = 0.00 | [+0.22% +0.56% +0.88%] p = 0.00 | [+0.72% +2.17% +3.48%] p = 0.00 | [-1.20% +0.09% +1.31%] p = 0.89 | **regression, reproduced**: about +2.5% net of run 1's control, +2.2% in run 2 |
| `nes_run_frame_nestest_fast` | [-1.66% -1.24% -0.77%] p = 0.00 | [-0.83% -0.33% +0.33%] p = 0.26 | [-2.86% -1.47% +0.07%] p = 0.04 | [-1.28% -0.13% +1.04%] p = 0.84 | small gain, about -1.2% to -1.5% |
| `nes_run_frame_flowing_palette_fast` | [+1.52% +1.97% +2.50%] p = 0.00 | [+1.58% +2.15% +2.88%] p = 0.00 | [-0.71% +0.58% +1.79%] p = 0.38 | [-0.85% +0.64% +2.23%] p = 0.44 | run 1 void (its control drifted as far); run 2 flat |

- **Reading (coordinator, 2026-12-14).** One reproduced regression of about
  2-3% on the general-path `flowing_palette` frame (rendering off, every dot
  on the general path), the workload where wave 3D's instruction counts
  (below) put the AO-6 refresh hook's ~1.7%. That attribution is
  **consistent, not measured**: no bisection was run, so the regression is
  not assigned to a commit. The other workloads are flat or slightly faster.
  It is far inside CI's 10% bench gate and is **accepted for v3.7.4 as a
  cost of this release's accuracy work, not a release blocker**. The
  signs are mixed across workloads, so by the script's own rule nothing here
  is an adoptable gain either.

<a id="v374-wave-3d--the-pal-oam-refresh-hook-the-c4-nmi-poll-and-the-open-bus-option-instruction-counts-ab_checksh-deferred-to-the-cut"></a>

### v3.7.4 wave 3D — the PAL OAM refresh hook, the C4 NMI poll and the open-bus option (instruction counts; `ab_check.sh` deferred to the cut)

Wave 3D (#715) touched `Ppu::tick` (the AO-6 2C07 forced-refresh step) and
`Cpu::branch` (the page-crossing NMI poll), so its rule required an
`ab_check.sh` A/B. Six runs were made against `117b8d3e` on a host shared with
other v3.7.4 agents (load average 6 to 26). **All six are void** by the
script's own rule: the order-bias control (the reference re-benched against
itself, last) must report no drift, and it drifted as far as the candidate
deltas did. Point estimates, candidate / control, per workload (`nestest`,
`flowing_palette`, `nestest_fast`, `flowing_palette_fast`):

| run | tree | candidate | control (reference vs itself) |
| --- | --- | --- | --- |
| 1 | `11c9f15c`, inline hook | +1.7 / +7.8 / +40.7 / +27.9% | -1.6 / +1.2 / -4.8 / +0.0% |
| 2 | `11c9f15c`, inline hook | +4.0 / +9.3 / +3.7 / +6.3% | -1.5 / +1.5 / +3.6 / +11.7% |
| 3 | scanline-first inline test | +20.2 / -24.1 / -11.1 / -13.7% | +22.5 / -15.7 / -15.2 / -4.3% |
| 4 | scanline-first inline test | -9.7 / -0.7 / -30.1 / +3.1% | -12.2 / +11.0 / -4.2 / -35.7% |
| 5 | `1336d129` | -38.1 / -46.9 / -39.4 / -40.8% | -43.7 / -48.7 / -38.9 / -43.7% |
| 6 | `1336d129` | +1.6 / +113.0 / +79.8 / +86.3% | +99.3 / +103.7 / +99.0 / +82.7% |

The cost was measured instead with a load-independent instrument:
`perf stat -e instructions:u -r 3` over 600 frames of a throwaway `--release`
driver (`Nes::from_rom` + `run_frame`, fast dot path on or off), built from
`117b8d3e` and from the branch:

| workload | inline hook (`11c9f15c`) | `1336d129` |
| --- | --- | --- |
| nestest, fast dot path | +0.54% | +0.23% |
| nestest, general path | +1.45% | +0.40% |
| flowing_palette, fast dot path | +1.87% | +1.68% |
| flowing_palette, general path | +1.96% | +1.70% |

Building the hook out (`if false && ...`) reproduced the base counts exactly,
and so did the head with the open-bus default set back to 1,000,000: the whole
delta is the AO-6 hook, and neither the C4 NMI poll nor the open-bus option
adds an instruction. `1336d129` caches the refresh-line test once per scanline
and moves the step into the `else` of the existing `if render_line` branch as
a `#[cold] #[inline(never)]` helper (an inlined helper measured +0.70% /
+1.24% and was not taken). The remaining ~1.7% on `flowing_palette` (rendering
off, every dot on the general path) is codegen around the hook, not the
predicate.

Wall time, alternating base and branch on one core (`taskset -c 3`), six runs
each of 600 frames, medians of user time: `flowing_palette` fast 1.62 / 1.60 s
(-1.2%), general 1.635 / 1.625 s (-0.6%); `nestest` fast 2.42 / 2.41 s
(-0.4%), general 2.80 / 2.835 s (+1.3%). Within noise in both directions: no
measurable regression.

**Decision (coordinator, 2026-12-11):** merged on this evidence. The
`ab_check.sh` A/B is **deferred to the v3.7.4 release cut on a quiet host**,
where it covers the whole release (`to-dos/archive/plans/v3.7.x/v3.7.4-plan.md`, "Gates on
the cut tree"). **Run at the cut (2026-12-14):** twice against v3.7.3; see "v3.7.4
release cut" above, which found one reproduced ~2-3% regression on the
general-path `flowing_palette` frame, accepted.

<a id="v298--pacing-coverage-60-hz-fifo-and-run-ahead-the-configurations-v293-left-unmeasured"></a>

### v2.9.8 — pacing coverage: 60 Hz, Fifo, and run-ahead (the configurations v2.9.3 left unmeasured)

**Finding: presents are even in every configuration measured; run-ahead
doubles the emulation cost and lengthens the worst produce interval.** v2.9.3
measured one configuration (Mailbox, 120 Hz, run-ahead 0) and named the three it
did not. This covers them.

**Method.** One release frontend (`29fc5a39`, default features), 45 s
captures with `scripts/perf/perf_capture.sh` on its default CC0 ROM
(`flowing_palette.nes`), two per configuration. Present mode and run-ahead were
set in the config file for each capture, and the file was restored byte for
byte afterwards. The display was switched to 59.97 Hz with
`kscreen-doctor output.DP-2.mode.1` for the 60 Hz captures and restored to
119.99 Hz afterwards (maintainer-approved). Every capture passed
`perf_log_check.py` with `present_discarded=0`. Each started with the
one-minute load under 2 (1.6-2.0): the off-die co-simulation ladder held one
core throughout, on a 20-thread host. Values are means over the 30 per-second
rows after the first nine; `produced max` is the maximum.

| | 60 Hz Mailbox | 60 Hz Fifo | 120 Hz Fifo | 120 Hz Mailbox, run-ahead 1 |
| --- | --- | --- | --- | --- |
| fps | 59.90-59.91 | 59.85-59.90 | 60.10-60.11 | 60.10-60.11 |
| presented mean (ms) | 16.69 | 16.69-16.71 | 8.34 | 8.34 |
| presented p50 | 16.69 | 16.69 | 8.35 | 8.33-8.34 |
| presented p95 | 17.92-18.04 | 17.81-17.92 | 9.31-9.58 | **8.88-11.92** |
| presented p99 | 18.65-18.66 | 18.63-18.78 | 10.45-10.72 | **9.50-13.53** |
| redraw wait p95 | 14.62-14.65 | 14.39-14.60 | 8.57-8.61 | 8.56-8.63 |
| produced p99 | 17.97 | 17.90-17.92 | 17.90-17.92 | 17.85-18.06 |
| produced max | 19.01 | 19.00-19.18 | 19.23-19.27 | **21.86-24.41** |
| cost p95 | 3.10-3.22 | 3.14 | 3.09-3.18 | **6.22-6.24** |

**Reading it.** At 60 Hz each NES frame is presented once, one vblank apart,
and Mailbox and Fifo are indistinguishable. At 120 Hz Fifo is as even as
v2.9.3's Mailbox result (p95 10.35-11.38 ms there, 9.31-9.58 here), so the
present mode is not what makes pacing even on this host. Run-ahead 1 emulates
two frames per frame shown, which doubles `cost` (3.1 to 6.2 ms) and lengthens
the worst produce interval by 3-5 ms. Its present tail is NOT established: the
two runs disagree (p95 11.92 against 8.88 ms).

**An observation, not investigated.** At 59.97 Hz the frontend produced 59.9
fps, about 0.3% under NTSC's 60.10, while at 119.99 Hz it produced the full
60.10. Both captures report `pacing_active = wallclock`. A slower produce rate
at a 60 Hz display would be the shape of display-locked pacing, which the
header does not claim.

**What it does not show.** One host, one ROM, one compositor (KDE Wayland), a
background load of about one core, and two captures per configuration.

<a id="v293--frame-pacing-after-the-wgpu-29---30-move-570-presents-are-now-even"></a>

### v2.9.3 — frame pacing after the wgpu 29 -> 30 move (#570): presents are now even

**Finding: the move to wgpu 30 made present intervals regular on this host.
No code was changed for it.** #570 changed the present call
(`Queue::present` instead of `SurfaceTexture::present`) and made the surface
colour space explicit (`Auto`). The p99 capture owed since then was taken as
an A/B, not as a single number.

**Method.** Two release frontends on one host: v2.9.2 (`4bbc3b31`, wgpu 29)
from a worktree, and `9dd64f2e` (wgpu 30). They ran alternately (old, new,
old, new), 45 s each, with `RUSTYNES_PERF_LOG=1` on the CC0
`tests/roms/assorted/flowing_palette.nes`, which is `perf_capture.sh`'s
default. Captures started once the one-minute load average was under 2.
Configuration, identical for both and read from each CSV header and the
config file: run-ahead 0, rewind on, present mode Mailbox, a 119.991 Hz
Wayland monitor. Every capture passed `perf_log_check.py` with
`present_discarded=0`, so the window was on screen throughout. Values are the
mean over the 36 per-second rows after warm-up.

| | old 1 | new 1 | old 2 | new 2 |
| --- | --- | --- | --- | --- |
| presented mean (ms) | 8.38 | 8.37 | 8.38 | 8.37 |
| presented p50 | 5.45 | **8.36** | 5.70 | **8.35** |
| presented p95 | 15.63 | **11.38** | 15.67 | **10.35** |
| presented p99 | 16.93 | **11.97** | 16.94 | **11.70** |
| redraw wait (`rwait`) p95 | 14.68 | **8.48** | 14.47 | **8.45** |
| produced p99 (checker) | 17.96 | 17.69 | 18.18 | 17.76 |
| produced max (checker) | 27.0 | 19.0 | 26.9 | 19.0 |
| cost p95 (checker) | 2.99 | 2.95 | 2.98 | 2.94 |

**Reading it.** Both builds present at the monitor's rate (a mean of 8.37 ms
is one 120 Hz vblank), so each NES frame is shown twice. The difference is
how evenly those presents are spaced. Under wgpu 29 they came in bunches: a
median of 5.5 ms but a p95 of 15.6 ms, meaning a short gap, then a long one.
Under wgpu 30 they land one vblank apart (median 8.36 ms, p95 10.4-11.4 ms),
and the redraw handler's wait shrinks to one vblank. The emulator's own
produce cadence changed little: produced p99 is about 0.3 ms lower, and its
worst interval dropped from 27 to 19 ms. Emulation cost is unchanged. Both
pairs agree in direction and roughly in size.

**What it does not show.** One host, one ROM, one configuration (Mailbox, 120
Hz, Wayland). It is not measured under Fifo, at 60 Hz, with run-ahead, or on
another GPU or compositor. It is a measurement of present timing, not of what
reached the eye. It is also not attributed to a specific wgpu change: the
present-path move and the colour-space field landed together. The four raw
CSVs are kept outside the repository, in the maintainer's git-ignored
`salvaged/evidence/v2.9.3/pacing/` (`1-OLD.csv` .. `4-NEW.csv`);
`python3 scripts/perf/perf_log_check.py <csv>` re-derives the checker rows
and prints `present_discarded=0` for each.

<a id="v291--the-vs-dualsystem-serialize-adopted-and-ab_checksh-compared-the-reference-with-itself"></a>

### v2.9.1 — the Vs. `DualSystem` serialize, adopted; and `ab_check.sh` compared the reference with itself

**Decision: `VsDualSystem::snapshot_into` ADOPTED (serialize −88.9% and
−88.5%); a pooled restore backup REJECTED (no change beyond drift).** This is
the change the v2.9.0 section below handed to the core.

**The change.** `VsDualSystem::snapshot_into(&mut self, out)` writes the same
`RVSD` container as `snapshot`, but each console block is a
`snapshot_core_into` blob (no `THM` thumbnail section), passed through one scratch
buffer pooled on the cabinet (a console's encoder clears the buffer it is
given, so blocks cannot be encoded in place), into the caller's reused buffer.
The libretro core's `retro_serialize` and its `serialize_size` use it;
`snapshot` keeps its thumbnails for the desktop's slot picker. Pinned by
`snapshot_into_round_trips_into_a_fresh_cabinet` (fresh-cabinet restore,
byte-identical re-serialize, 30 frames cycle- and framebuffer-identical) and
`a_valid_restore_after_a_rejected_one_still_lands`; writing the two consoles in
the wrong order is caught.

**The tooling it needed.** `ab_check.sh` gained `--target <bench>`, and
`benches/snapshot_restore.rs` gained `vs_dual_serialize` / `vs_dual_restore`,
named for the job so the reference (commit `1430961b`, the old
`snapshot`/`restore`) and the candidate compare the same work.

**Then the first A/B said "no change", and it was the tool.** Both sides
measured ~380 µs. The bench binary in `target/` still carried the deleted
reference worktree's `CARGO_MANIFEST_DIR`, and a working-tree `cargo bench`
"finished in 0.11s" compiling nothing. Both sides shared one
`CARGO_TARGET_DIR`; cargo names a workspace member's artifacts by a hash of
its path relative to the workspace root, so the two trees collide, and
freshness is by mtime, so a working tree edited before the run looked newer
than nothing and the candidate ran the reference's binary. Fixed: the
reference builds into its own target directory, and `CRITERION_HOME` is pinned
so the baseline is still found.

**Proven, not inferred.** The old script (as of `1430961b`) was run against a
candidate whose serialize bench deliberately did the work TWICE: it reported
"No change in performance detected", 46.0 µs on both sides. The fixed script,
on the same candidate, reported **+146% (p = 0.00)**. The fix needed a second
step to get there: the candidate side, still building into `target/`, then ran
a stale binary the old script had left there. Both sides now build into fresh
directories of their own on every run.

**Consequence for the record: every earlier code-mode (`--base`) result in this
file is UNVERIFIED** until re-measured. **The ones most at risk are the
REJECTIONS**, because a self-comparison reports exactly "no change": the v2.7.5
probe table and the v2.7.6 deletion probes above ("zero" each) were code-mode
`ab_check.sh` runs. Feature-flag A/Bs (`--features`, same tree) were not
affected, and neither were manual A/B/A runs made within one tree -- v2.7.5's
adopted IMP-07 (−0.89%) was one of those. The rejected proposals are
re-measured with the fixed tool in the next section.

**The A/B, fixed tool, two independent runs** (i9-10850K, CPUs 2-5 pinned;
another session was running tests, load 5-11):

| run | serialize candidate | serialize control | restore candidate | restore control |
| --- | ---: | ---: | ---: | ---: |
| 1 | **45.2 µs, −88.9%** (p = 0.00) | −7.1% | 302 µs, −12.2% | −11.1% |
| 2 | **44.0 µs, −88.5%** (p = 0.00) | −4.2% | 291 µs, −10.6% | −10.9% |

The controls drift negative: the reference is measured straight after its own
compile, the bias `docs/agents/perf-and-panels.md` already records. Serialize
clears that drift by an order of magnitude in both runs; restore moves by
exactly its control both times, so the pooled backup buffer (one ~250 KB
allocation per restore) is not where a cabinet restore's time goes. Two full
console restores are. It was reverted.

<a id="v291--the-code-mode-rejections-re-measured-with-the-fixed-tool"></a>

### v2.9.1 — the code-mode rejections, re-measured with the fixed tool

**Decision: three verdicts overturned, none adopted in v2.9.1.** The dead NMI
edge detector's per-dot call is a real 4-5% on palette-heavy frames and goes
at v3.0.0 with ADR 0042 (maintainer decision). Two ceilings recorded as "zero"
are not zero. Everything else rejected before is still rejected, now on
evidence. Correct candidates were then built under both ceilings; all three
are rejected (below).

**Method.** Every earlier rejection whose candidate could be rebuilt was
re-run with the fixed `ab_check.sh` (both sides in fresh target directories),
two independent runs each, `AB_MEASUREMENT_TIME=25`, CPUs 2-5 pinned, each run
started only once the one-minute load average was below 1.5 (the recorded load
is in the table). Patches: v2.7.6's `individual/probe.py` search-and-replace
strings verbatim (A, B, C, S36), v2.7.5's salvaged diffs (IMP04, PAL, IMP05),
and four rebuilt from this file's prose because no code survived (G7, G8, G2,
D6). IMP06 is now only the `bg_reload_render` store: v2.7.6 deleted the other
three as redundant. The raw logs and scripts are kept locally under the
gitignored `salvaged/`.

Each cell is the candidate's change, with the order-bias control (the
reference re-benched against itself, last) in brackets. Negative is faster.

| item | run | load | `nestest` | `flowing_palette` | `nestest_fast` | `flowing_palette_fast` |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| §3.1 A (divider constant) | 1 | 0.95 | −0.51% [+0.26%] | +3.10% [−0.66%] | +4.18% [−0.14%] | +2.77% [−0.31%] |
| | 2 | 0.64 | −1.33% [−0.49%] | −0.39% [−0.63%] | −0.82% [−0.40%] | −1.04% [−0.24%] |
| §3.1 B (`take_dma_mc_consumed` fold) | 1 | 1.46 | +1.18% [−0.58%] | −0.74% [−0.61%] | +1.41% [−0.23%] | +0.10% [+0.02%] |
| | 2 | 0.68 | +1.74% [−0.33%] | +0.15% [−0.22%] | +1.45% [−0.64%] | −0.66% [−0.20%] |
| **§3.1 C (NMI detector call)** | 1 | 1.17 | −1.02% [−0.64%] | **−4.54%** [−0.13%] | −1.11% [−0.94%] | **−4.09%** [+0.80%] |
| | 2 | 1.22 | −1.30% [−0.54%] | **−4.73%** [−0.47%] | −0.73% [+0.05%] | **−4.61%** [−0.34%] |
| IMP-06 (`bg_reload_render` store) | 1 | 0.69 | +2.14% [−0.17%] | +0.02% [−0.51%] | +1.38% [−0.94%] | −0.15% [−0.57%] |
| | 2 | 1.32 | +2.63% [+0.03%] | −0.02% [−0.24%] | +1.16% [−0.32%] | −0.32% [−0.24%] |
| **§3.6 (unmapped-read check, ceiling)** | 1 | 1.34 | **−2.68%** [−0.14%] | −0.82% [−0.65%] | **−2.48%** [−0.35%] | −0.27% [+0.64%] |
| | 2 | 1.35 | **−2.21%** [−0.37%] | −0.61% [−0.15%] | **−1.52%** [−0.23%] | −0.88% [−0.68%] |
| IMP-04 (branchless `set_nz`) | 1 | 1.35 | +0.37% [−0.31%] | −1.03% [+0.91%] | +1.05% [+2.37%] | −2.90% [+2.60%] |
| | 2 | 1.09 | +0.31% [−0.49%] | −2.27% [−0.53%] | +1.02% [−0.45%] | −1.47% [+0.35%] |
| **IMP-06 palette (mirror deleted, ceiling)** | 1 | 1.28 | −0.62% [−0.54%] | **−4.77%** [−0.22%] | +0.14% [+0.00%] | **−4.41%** [+0.80%] |
| | 2 | 0.72 | −1.02% [−0.23%] | **−4.09%** [+0.26%] | +0.30% [−0.23%] | **−4.40%** [−0.31%] |
| IMP-05 (`#[cold]` DMA path) | 1 | 0.71 | +0.97% [−0.73%] | −0.63% [+0.17%] | +1.45% [−0.27%] | −0.39% [+0.29%] |
| | 2 | 1.24 | +1.77% [+0.00%] | −1.17% [−0.23%] | +1.33% [−0.53%] | −0.06% [+0.65%] |
| G7 (`#[inline]` on two bus fns) | 1 | 1.40 | −0.35% [−0.11%] | +0.12% [−0.36%] | +1.94% [+0.55%] | +0.77% [+0.87%] |
| | 2 | 0.65 | +1.83% [−0.45%] | +3.03% [−0.49%] | +4.09% [+0.13%] | +0.42% [+0.34%] |
| G8 (`oam`/`ciram` as arrays) | 1 | 0.70 | −0.48% [+0.22%] | −0.29% [−0.21%] | +5.79% [−0.26%] | −0.24% [−0.37%] |
| | 2 | 0.77 | −0.98% [−0.76%] | −0.23% [−0.80%] | +6.10% [−0.31%] | −0.40% [−0.95%] |
| G2 (`#[repr(C)]` on `Ppu`) | 1 | 0.75 | −2.43% [−0.37%] | −1.07% [+0.38%] | +0.41% [+0.31%] | −1.22% [−0.42%] |
| | 2 | 1.47 | −2.32% [−0.71%] | −1.92% [−0.74%] | +0.03% [+0.05%] | −1.53% [−0.06%] |
| D6 (compare before store) | 1 | 1.45 | −0.23% [+0.04%] | +1.69% [−0.23%] | +0.83% [+0.19%] | +1.57% [−0.28%] |
| | 2 | 1.04 | +0.33% [−0.26%] | +1.46% [−0.78%] | +1.07% [−0.19%] | +2.25% [−0.13%] |

**Reading it against the rule** (reproduced, one sign across workloads, the
shipped `_fast` variants move, the control small beside the effect):

- **§3.1 C is real**: −4.1% to −4.7% on both palette workloads in both runs,
  against controls within ±0.8%, and −0.7% to −1.3% on `nestest`. The call runs
  on every PPU dot and feeds only the deprecated `poll_nmi`. v2.7.6 measured it
  as "zero" with the defective tool. It is not adopted here: removing the call
  changes what the deprecated `poll_nmi` reports and what two `.rns` fields
  hold, in a MINOR release, and ADR 0042 already removes the detector, its
  fields and `poll_nmi` together at v3.0.0 (maintainer decision, 2026-09-27).
  **v2.9.8 removed it** (ADR 0042's 2026-10-01 amendment moved the removal
  forward): `sample_nmi_edge`, its two fields and `poll_nmi` are gone, and
  `run_ppu_to` no longer samples /NMI per dot. Measured with `ab_check.sh` in
  "v2.9.8: removing the /NMI edge detector, measured" below: −4.9% to −6.1%
  on three workloads, −1.4% on exact-path `nestest`.
- **Two ceilings are not zero.** Deleting the palette mirror outright is
  −4.1% to −4.8% on the palette workloads. Skipping the unmapped-read check is
  −1.5% to −2.7% on the `nestest` pair. Both probes are INCORRECT code, so
  neither is adoptable, but each says a correct candidate under it has room.
  v2.7.5 closed both on "the ceiling is zero".
- **G2 (`#[repr(C)]`) is not adopted.** The exact-path `nestest` gain
  reproduces (−2.4%, −2.3%), but of the two shipped `_fast` workloads only
  `flowing_palette_fast` moves (−1.2%, −1.5%) while `nestest_fast` stays at its
  control. It also freezes `Ppu`'s field order as a performance input, a cost
  this rule does not weigh. Recorded as a lead, not a result.
- **Rejected again, now on evidence**: A and IMP-04 change sign between
  workloads; B, IMP-06's store, IMP-05, G7, G8 and D6 are SLOWER on at least one
  workload in both runs (G8's `nestest_fast` +5.8% and +6.1%, reproducibly).

**The correct candidates under the two ceilings** (same method; built for
v2.9.1, maintainer request for §3.6). Each is byte-identical by construction:

- **CAP** (§3.6): a defaulted `Mapper::prg_window_can_float()` capability,
  `false` on every board, cached by the bus beside `mapper_caps`; while it is
  `false` the bus answers `$8000-$FFFF` without the virtual
  `cpu_read_unmapped` call. An audit of all 32 overrides found none that
  reports a `$8000-$FFFF` hole, and a sweep test over every mapper number plus
  FDS and NSF (with MMC1, FDS and bus-helper mutants each caught) enforced it.
- **PALTAB**: `palette_index` as a 32-entry `const` fold table.
- **PALARITH**: the same fold without a branch,
  `idx & !((((idx & 0x13) == 0x10) as usize) << 4)`.

| candidate | run | load | `nestest` | `flowing_palette` | `nestest_fast` | `flowing_palette_fast` |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| CAP | 1 | 1.13 | −1.78% [−1.63%] | +0.36% [−0.71%] | +0.63% [−0.03%] | +1.13% [+0.08%] |
| | 2 | 1.21 | −1.20% [−0.97%] | +0.32% [−0.21%] | +0.58% [−0.05%] | −0.01% [−0.50%] |
| PALTAB | 1 | 0.72 | −0.37% [−0.28%] | −0.82% [−0.31%] | +0.67% [+0.17%] | −1.10% [−0.37%] |
| | 2 | 0.76 | +0.17% [+0.67%] | −0.31% [−0.12%] | +0.74% [+0.06%] | −0.91% [−0.13%] |
| PALARITH | 1 | 0.81 | −1.28% [−1.69%] | −1.60% [−0.38%] | +1.09% [−0.34%] | −1.60% [−0.49%] |
| | 2 | 1.43 | −0.18% [+0.03%] | −1.39% [−0.35%] | +0.23% [−0.29%] | −1.06% [+0.12%] |

**All three REJECTED, for the same reason: `nestest_fast`, the shipped path,
is slower in both runs** (net of its control +0.6% for CAP, +0.5% to +0.7%
for PALTAB, +0.5% to +1.4% for PALARITH), while the palette workloads gain at
most about 1.2%. A mixed sign is a rejection, not an average. CAP run 1 began
as other applications were being closed and the MARM service was stopped
mid-run; its `nestest` control moved −1.63%, which is where its −1.78% came
from, and run 2 agrees with it net of the control, so no third run was needed.

**What the gap says.** The ceilings deleted work outright (−2.2% to −2.7% on
`nestest` for §3.6, −4.1% to −4.8% on the palette workloads for the mirror);
the correct candidates keep a test in the same place and recover little of it.
For §3.6 the ceiling removed the whole unmapped branch, including the
`$4020-$7FFF` path, so the read could be simplified around it; the capability
keeps that branch and adds one on the cached flag. The candidates are kept,
with their tests, in the gitignored `salvaged/` evidence for whoever next
takes a lead from this table.

**Not re-measured, and so still unverified.** v2.3.1's G3, G4, G5, G6 and G9,
and v2.3.6's D1 and D3, survive only as prose too loose to rebuild the exact
candidate (D1's guard reads every DMC field its skipped blocks branch on; D3's cache has a setter).
Their rejections were code-mode `ab_check.sh` runs and stand as UNVERIFIED.

<a id="v290--the-vs-dualsystem-serialize-libretro-re-audit-nl-09-decision-not-changed-measured-handed-to-the-core"></a>

### v2.9.0 — the Vs. `DualSystem` serialize (libretro re-audit NL-09; decision: NOT CHANGED, measured, handed to the core)

The re-audit found that a cabinet's `retro_serialize` builds its state with
`VsDualSystem::snapshot`, which takes the full `Nes::snapshot` of both
consoles **including the THM thumbnail** and returns a fresh ~645 KB `Vec`
on every call, where a single console uses `snapshot_core_into` (no
thumbnail) into a pooled buffer. It measured a serialize + unserialize pair
at 740 µs against 159 µs, one run.

**The probe** (session scratchpad, not committed): a release binary against
`rustynes-core` that builds the synthetic cabinet (nestest with NES 2.0 byte
13 = `0x50`, which reaches the `DualSystem` path without a commercial dump,
contrary to the v2.8.1 note below), runs 60 frames, then times, in six
interleaved rounds of 400 calls: the current `dual.snapshot()`; a candidate
that writes both consoles' `snapshot_core_into` into pooled buffers and
assembles the container into a pooled `Vec` (its latch byte is a
placeholder: it measures the cost of the shape, it is not a restorable
blob); and one single-console `snapshot_core_into`. Serialize only: the
restore side is being changed for NL-01 and was left alone. The host was
loaded by other sessions (load average 9 to 15 in `uptime`), so the absolute
numbers are high and noisy; the ratio is the finding.

| Run | `dual.snapshot()` per call | candidate per call | single `snapshot_core_into` |
| --- | --- | --- | --- |
| 1 (six rounds) | 428 µs to 1,630 µs (645,529 B) | 54 µs to 78 µs (522,615 B) | 18 µs to 24 µs (261,300 B) |
| 2 (six rounds) | 314 µs to 465 µs | 46 µs to 50 µs | 15 µs to 17 µs |

Every round of both runs has the same sign, by a factor of 6 to 20: the
thumbnails and the fresh allocation are most of a cabinet's serialize, and
the candidate is about three single-console snapshots, as expected for two
consoles plus one extra copy.

**Why no code changed.** The adoption rule in `scripts/perf/ab_check.sh`
adjudicates the `full_frame` workloads only; a serialize-only change does not
move them, so the rule cannot be applied as written, and nothing here claims
it was met. The change also belongs in `rustynes-core` (a
`VsDualSystem::snapshot_into` that writes both consoles without the THM
section into a caller's buffer), on the same type whose `restore` the NL-01
fix is making all-or-nothing; it should be made there, with a restore
round-trip test, and with a serialize workload added to the A/B tooling so
the rule can judge it. It affects the four `DualSystem` titles only.

**The documentation half of NL-09** was true and is corrected:
`docs/libretro/architecture.md` said the buffers are "sized once so the frame
loop does not allocate", while the cabinet serialize allocates on every call.

<a id="v281--the-libretro-audits-three-performance-proposals-decision-all-rejected-one-premise-refuted"></a>

### v2.8.1 — the libretro audit's three performance proposals (decision: all REJECTED; one premise refuted)

The libretro audit (§2.3, §2.6, §2.7) proposed three changes to the core's
per-frame and per-serialize work. Each was measured alone against the same
baseline, with the output hashed to prove it byte-identical before any
number was read.

**The probe.** A temporary `#[ignore]` test in the C-ABI harness
(`crates/rustynes-libretro/src/abi_tests.rs`, removed after measuring) loads
`nestest.nes` and drives 3,000 frames through the exported `retro_*`
functions, optionally serializing after each. The fake frontend FNV-hashes
every video frame and audio batch it is handed. Release build with
`CARGO_PROFILE_RELEASE_PANIC=unwind`, as the core ships. `perf stat -e
instructions:u` is load-insensitive and repeats to within a few hundred
instructions in 126.8 G; `cycles:u` was taken as interleaved A/B pairs
because instruction counts hide `memcpy` (a `rep movsb` is one instruction),
which is exactly what two of the proposals touch. Load average 3 to 10 during
the runs, from other sessions.

**§2.3, the serialize allocation — premise REFUTED, ceiling bounded.** The
audit said the ~250 KB PPU snapshot buffer allocated per `retro_serialize`
caused "119 MB/sec" of allocator churn and mmap traffic. Measured: 3,000
serializes add **185 page faults** in total (611 → 796), because glibc raises
its mmap threshold after the first large free and reuses the block, and
**~6,600 user instructions per call**. The real cost is copying: timed alone,
a hot-cache serialize takes **~19 µs** (19,146 / 18,947 / 19,619 ns over three
runs of 20,000 calls). That is ~0.5% of a 3.95 ms frame for one-frame
run-ahead **even if serialize cost nothing**, and removing the redundant copy
would recover only part of it at the price of changing the save-state writer
in the core crates. Not pursued.

**§2.6, the two-pass blit — REJECTED, two candidates.** The current path is
`extend_from_slice` (a `memcpy`) then an in-place R/B swap. Both candidates
were byte-identical (frame hash `5b40a334fa3cbcd9` on every run):

| Candidate | `instructions:u` | `cycles:u`, interleaved with the base |
| --- | --- | --- |
| base | 126,806,379,594 | 59.56 / 59.59 / 59.58 / 59.68 G |
| one pass, mask-and-shift per `u32` | 126,644,978,850 (-0.127%) | 61.13 / 60.49 / 60.14 / 60.10 G (**+1.0% to +2.6%**) |
| one pass, `swap_bytes().rotate_right(8)` | 126,086,259,413 (-0.57%) | +0.36% / +1.09% / -0.29% (mixed sign) |

Fewer instructions, more or unchanged cycles: the `memcpy` plus a
vectorised swap is already faster than a per-pixel loop that must also read.
The `compose_dual` zero-fill was left too: the probe cannot reach the Vs.
`DualSystem` path without a commercial dump, and nothing is adopted unmeasured.

**§2.7, the scalar audio `push` — REJECTED.** `extend` over a `flat_map`
instead of two `push`es per sample: byte-identical (audio hash
`0d86ff7dfb0f17d1`), -35 M instructions (-0.028%), and cycles
-0.04% / +0.35% / +0.29% / +1.14% across four interleaved pairs. No gain.

**What v2.8.1 did change in this path** is correctness, not speed: the audio
scale (`sample_to_i16`, full scale at `1.0` instead of `0.5`, because expansion
audio clipped), which costs nothing measurable.

<a id="v280--the-libretro-core-built-with-panic--unwind-decision-adopted-the-cost-is-01-of-instructions"></a>

### v2.8.0 — the libretro core built with `panic = "unwind"` (decision: ADOPTED; the cost is ~0.1% of instructions)

The libretro core must unwind for its panic containment to exist (libretro
audit L-1.1): under the workspace's release `panic = "abort"`, `catch_unwind`
never sees a panic and RetroArch aborts. The plan required measuring what
unwinding costs on the frame path before shipping it, and recording the result
either way.

**Timing was the wrong instrument on this machine that day.** Another session
was compiling other projects in bursts (load average 22), so a manual A/B/A on
`nes_run_frame_*_fast` (25 s per measurement, pinned to cores 2-5) produced one
usable run and one void one:

| run | `nestest_fast` abort / unwind | `flowing_palette_fast` abort / unwind |
| --- | ---: | ---: |
| 1 (reference measured while load was falling: void; the two later measurements compare directly) | 3.9089 / 3.9087 ms | 2.6606 / 2.6339 ms |
| 2 (control +27% to +35% under a new load spike) | void | void |

**So the decision rests on retired instructions, which contention does not
move.** A temporary runner (600 frames, fast dot path, built twice into
separate target directories with `CARGO_PROFILE_RELEASE_PANIC` set each way),
`perf stat -r 5 -e instructions:u,cycles:u`:

| ROM | instructions, abort → unwind | cycles, abort → unwind |
| --- | ---: | ---: |
| `nestest` | 24,549,968,015 → 24,573,787,779 (**+0.097%**, ±0.00%) | 11,323 M → 11,239 M (−0.75%) |
| `flowing_palette` | 21,751,381,216 → 21,774,795,433 (**+0.108%**, ±0.00%) | 7,504 M → 7,549 M (+0.60%) |

Both builds produce the same frames (the runner's output checksum is identical
per ROM). Unwinding adds about 0.1% of instructions, the unwind-table and
landing-pad bookkeeping; the cycle deltas have opposite signs on the two ROMs
and sit inside the load's noise, and the one usable timing run shows nothing.
The runner binary is 4.4% larger (1,729,512 → 1,805,904 bytes); the shipped
artifact, the libretro core itself (`librustynes.so`, Linux x86_64, release,
fat LTO), is **5.15% larger** (1,871,632 → 1,968,072 bytes), measured by
building it both ways (review on #556 caught the runner figure being quoted as
the core's). This
is a correctness change, not an optimisation, so the adoption rule for
optimisations does not apply; a tenth of a percent is the recorded price of
RetroArch surviving a panic. Desktop, web and mobile builds are unchanged.

<a id="v276--the-six-v275-deletions-measured-one-at-a-time-decision-all-rejected-as-performance-imp-06-kept-as-an-assertion"></a>

### v2.7.6 — the six v2.7.5 deletions measured one at a time (decision: all REJECTED as performance; IMP-06 kept as an assertion)

The combined ceiling above bounds the SUM of seven changes, and six of them
were never measured alone: §3.1 A, B and C, the IMP-06 stores, §3.5b and §3.6.
The v2.7.5 argument for trusting the sum was that a deletion cannot make the
core slower except through code layout. That is reasoning, not a measurement,
and it has two holes: layout effects are the same size as the gains being
looked for, so one item's gain could hide behind another's layout loss; and a
benchmark can fail to reach the code at all, which is exactly how IMP-07 sat
inside the combined zero. So each was re-run alone (maintainer request,
2026-09-24).

**Method.** Each probe applied by itself to `main` (`0eb48bc`), exactly as in
the combined tree; `scripts/perf/ab_check.sh`, `AB_MEASUREMENT_TIME=25`, two
independent runs each, i9-10850K, load average 1.5–3.0 (another session and
Syncthing were running; every run carries its A/B/A control). **Reach:** five
probes remove work on a path the stock benches execute on every CPU cycle, every
PPU dot or every `$4020+` read (§3.6's check, counted: 24,832 calls a frame on
`nestest`, 3,968 on `flowing_palette`); IMP-06's stores are on the fast dot path,
which `nestest_fast` reaches and `flowing_palette` (rendering disabled) does not.
**§3.5b is the exception, and the table's §3.5b rows measure nothing**: see below.
**Output:** each probe was hashed over 180 frames of framebuffer, audio and the
final cycle count on both bench ROMs, on both dot paths, against the unprobed
build: **all six are byte-identical** on these workloads.

Each cell is the candidate's change against the reference, with the A/B/A
control in brackets:

| item | run | `nestest` | `flowing_palette` | `nestest_fast` | `flowing_palette_fast` |
| --- | ---: | ---: | ---: | ---: | ---: |
| §3.1 A | 1 | −0.12% (−0.09%) | −0.05% (+0.17%) | +0.00% (−0.13%) | −0.26% (−0.01%) |
| §3.1 A | 2 | +0.26% (+1.89%) | +0.04% (+2.04%) | +0.41% (−0.22%) | +1.93% (+0.10%) |
| §3.1 B | 1 | −0.23% (−0.27%) | −0.17% (−0.06%) | −0.14% (−0.26%) | +0.24% (+0.06%) |
| §3.1 B | 2 | +5.46% (+0.64%) | +0.04% (−0.07%) | +0.39% (−0.20%) | −0.32% (−1.19%) |
| §3.1 C | 1 | +0.13% (−0.12%) | −0.05% (+0.09%) | +0.27% (−0.21%) | −0.20% (−0.03%) |
| §3.1 C | 2 | +1.49% (−0.23%) | +1.81% (+0.54%) | +0.56% (−0.60%) | −2.18% (−2.43%) |
| IMP-06 stores | 1 | −0.01% (−0.22%) | +0.97% (+0.52%) | +0.51% (+0.84%) | +0.02% (−0.03%) |
| IMP-06 stores | 2 | −0.49% (−0.39%) | +0.99% (+0.30%) | +0.40% (+1.06%) | +0.25% (+1.97%) |
| §3.5b | 1 | −0.18% (−0.27%) | +0.07% (+0.02%) | −0.16% (−0.41%) | +0.05% (−0.22%) |
| §3.5b | 2 | −0.12% (−0.20%) | +0.26% (−0.06%) | +0.36% (−0.05%) | +0.47% (+0.03%) |
| §3.6 | 1 | −0.07% (−0.18%) | −0.11% (+0.23%) | −0.29% (−0.09%) | −0.04% (+0.12%) |
| §3.6 | 2 | −0.01% (+0.06%) | +0.08% (−0.03%) | −0.05% (−0.04%) | +0.28% (+0.21%) |

Nothing reproduces. No workload is faster than its control by a consistent
margin in both runs; where a cell stands out it is SLOWER, and in the other run
it is not (A's `flowing_palette_fast` −0.26% in run 1, +1.93% in run 2; B's
`nestest` −0.23%, then +5.46%; C's two exact-path workloads flat, then +1.5% and
+1.8%).
Those are the layout and background-load effects the method exists to catch,
and none of them points toward a gain. **Five are zero, individually** --
meaning zero within what this method can resolve, which is worth stating as a
number rather than leaving "zero" to read as "none". On this loaded desktop the
order-bias controls moved by under 0.6% on most workloads and by up to 2.4% on
a few (A run 2, C run 2, IMP-06), which is why each candidate is read against
its own control and never alone. Read that way, a real effect below roughly
half a percent on these workloads cannot be excluded from these runs. The
method's sensitivity at that scale is demonstrated rather than assumed:
the same A/B/A procedure, pointed at a path the workload does execute (§3.5b on
`spritecans.nes`, below), resolved a 0.10% and a 0.14% ceiling at p <= 0.02
against flat controls. The five deletions produced nothing of that kind on paths
the benches demonstrably execute (§3.6's counted, the rest per cycle or per
dot).

**§3.5b was never reached, here or in v2.7.5.** `Pulse::output` tests
`length.count == 0` first and short-circuits, and both bench ROMs are silent:
counted, `muted()` ran **0 times per frame** on each. So the combined v2.7.5
probe and the rows above deleted code that never executed. CodeRabbit's review
of #555 asked for the §3.5b conclusion to be qualified; checking what the probe
reached is what showed it had measured nothing. A scan of the committed ROMs for
a workload that does reach it found several at 59,561 calls a frame (both
pulses, every CPU cycle); `spritecans.nes` (music plus sprites) was used, in a
temporary `run_frame` bench on the fast dot path, as a manual A/B/A pinned to
cores 2-5, 25 s per measurement:

| run | ceiling (check deleted) | control |
| --- | ---: | ---: |
| 1 | −0.10% (p = 0.02) | +0.05% (p = 0.11) |
| 2 | −0.14% (p = 0.01) | +0.08% (p = 0.17) |

A real ceiling, reproduced, of about 0.2% against the controls. The ceiling
deletes correct behaviour, so the question is whether a correct change takes
it. The cheapest byte-identical one tests the duty step before the sweep check
(the three predicates are pure, so their order cannot change the result, and a
low duty step is 50-87.5% of samples):

| run | candidate (duty step first) | control |
| --- | ---: | ---: |
| 1 | +0.67% (p = 0.02) | −1.25% |
| 2 | +0.67% (p = 0.00) | +0.47% |

**Slower in both runs.** The remaining option, caching the sweep target, would
add a field kept in step with four register paths and the save state, for at
most the 0.2% the ceiling allows. **§3.5b: REJECTED**, now on a measurement that
reaches it.

What the per-item look found beyond the timing:

- **§3.1 C's work is dead, not merely cheap.** Deleting `sample_nmi_edge` from
  all three PPU catch-up loops disables the edge detector, and the output did
  not move. The detector fills `nmi_edge_latch`, and the only reader of that
  latch is `poll_nmi`, one of the bus methods deprecated in v2.7.5 with no
  caller since v2.0.0: the live CPU detects the NMI edge itself from
  `nmi_level()`. §3.1 B is the same kind of thing (a check on an accumulator
  that only a unit-test path feeds). Both belong to the pre-v2.0.0 machinery
  whose removal, with the deprecated trait methods that read it, is decided at
  v2.9.0 (ADR 0041); removing the internals alone would leave `poll_nmi`
  answering wrongly. Both went together at v2.9.8 (ADR 0042), with §3.1 B's
  accumulator (`dma_mc_consumed` and `take_dma_mc_consumed`).
- **IMP-06's stores are no-ops, and are now an assertion.** The fast render
  path re-wrote three rendering-history fields to `true` that the guard in
  `tick` already requires to be `true`. The writes are replaced by a
  `debug_assert!` of that invariant, which is byte-identical in release and
  checked in every debug and test build. No ROM in the corpus reaches the
  violating state (deleting every history term from the guard left
  `fast_dotloop_diff` green, because `mask_write_delay == 0` alone keeps such
  dots off the fast path), so the assertion is pinned by a unit test that enters
  the fast body with a lagging history and requires the panic; restoring the
  old stores turns that test red.
- **§3.6's probe deletes correct behaviour**, and is byte-identical here only
  because these workloads never read an unmapped address. It is a ceiling, not a
  candidate; its cost, the call, is paid on every cartridge read either way, and
  the ceiling on that is zero. (This bullet first said the same of §3.5b. That
  was wrong: §3.5b's check is not paid at all when a pulse is silent, which is
  why the bench never reached it; see above.)

<a id="v231-g7g8g9g10--inline-hints-typed-indices-capability-gate-adapter-hoist-decision-all-rejected"></a>

### v2.3.1 G7/G8/G9/G10 — inline hints, typed indices, capability gate, adapter hoist (decision: all REJECTED)

The last four campaign items. With G1–G6 the score is **ten measured, ten
rejected**, which is itself the release's finding — see the summary below.

**G7 (plan item 1) — `#[inline]` on `bus.rs`.** The plan called this "the highest
expected value in the plan" because `bus.rs` carries **zero** `#[inline]` hints
across 5,349 lines. True, but only **three** of its functions survive codegen as
symbols: `cpu_clock` (18.32%), `raw_cpu_read` (2.45%), `apply_genie` (0.12%). The
specifically-named `run_ppu_to`, `apu_advance_one`, and the twelve
`PpuBusAdapter` forwarders emit **no symbol at all** — fat LTO already inlines
every one, so hinting them instructs the compiler to do what it has done.

Hinting the two that genuinely are not inlined, measured separately because they
are opposite bets:

| candidate | `nestest` | control | verdict |
| --- | ---: | ---: | --- |
| `#[inline]` on both | **+0.60%** (p = 0.02) | −0.10% (p = 0.72) | **regression** |
| `#[inline]` on `raw_cpu_read` only | −0.98% (p = 0.00) | −0.76% (p = 0.01) | drift |

Hinting the large function *hurts* — `cpu_clock` contains the entire inlined APU,
and duplicating it at every call site costs more in I-cache than the call saved,
the same mechanism that made v2.2.3 P3 slower. Hinting the small one does
nothing. All non-`nestest` workloads flat throughout.

**This weakens, without disproving, G3's hypothesis** that v2.3.0 P1's −5.13%
came from its `#[inline]` rather than its code motion. P1's hint was on a small
per-dot *PPU* function, structurally unlike either function here, so the
hypothesis is untested rather than refuted — but two attempts to find an
inline-hint win on this core have now failed, and it should not be repeated as
though it were established.

**G8 (plan item 10) — `oam` / `ciram` as fixed arrays.** Both are `Box<[u8]>`
indexed with `& 0xFF` / `& 0x07FF`, so the bounds check is provably dead but the
type does not say so; `[u8; 0x100]` / `[u8; 0x800]` encode the length statically
and elide it with no `unsafe`. The swap is four lines — surrounding code coerces
arrays to slices transparently. Result: `nestest` −0.61% (p = 0.05) against a
control of **−0.78% (p = 0.01)**, everything else flat. The checks really were
removed; removing them bought nothing. Matches v2.2.3 P3 on the same shape.

**G9 (plan item 3) — capability-gate `bg_split_state`.** Ceiling probe skipped the
per-fetch mapper dispatch outright. Three workloads flat;
`flowing_palette_fast` moved +0.54% (p = 0.03) with a **control of +0.81%
(p = 0.00)** on that same workload. Ceiling zero, consistent with the 0.09% the
symbol carries in the profile.

**G10 (plan item 4) — hoist `PpuBusAdapter` out of the dot loop. Not implementable
under this campaign's constraints, and pointless if it were.** The plan reads the
per-dot construction as an oversight defeating vtable hoisting. It is forced: the
adapter holds `mapper: self.mapper.as_mut()`, and `self.sample_nmi_edge()` runs
in the same loop taking `&mut self`. Hoisting would hold a mutable borrow of
`self.mapper` across a call needing all of `self` — rejected by the borrow
checker. With **no `unsafe` in the chip stack** (the standing constraint), it
cannot be done without restructuring `sample_nmi_edge` onto disjoint fields. And
the profile says there is nothing to win: no `PpuBusAdapter` symbol survives
codegen, its three field moves already inlined into callers measured at zero.
(v2.9.8 removed `sample_nmi_edge`, so the borrow obstacle is gone; the
nothing-to-win argument is unchanged and was not re-measured.)

---

#### Core-hot-path campaign summary: why ten of ten were rejected

Ten items, ten rejections, via **six distinct mechanisms** — the diversity is the
point, because it means this is not one bad assumption repeated:

| mechanism | items |
| --- | --- |
| LLVM already performs the transformation | G3 (sink dead derivations) |
| the premise is factually false | G2 (`repr(Rust)` ignores source order), G7 (already inlined) |
| the work is real but free — absorbed off the critical path | G4 (store buffer), G5 (predicted branches), G6 (recompute) |
| the elision is real but buys nothing | G8 (bounds checks) |
| the target is too small to matter | G9 (0.09%) |
| forbidden by the ownership model | G10 (borrow checker) |

The unifying finding: **the per-dot loop has no incidental overhead left to
reclaim.** Its ~3.78 ms is spent on work the accuracy model requires, and the
core is issue-limited on that work rather than on the bookkeeping the campaign
targeted. This corroborates the existing record rather than contradicting it —
`emit_pixel` bounds-check elision measured *slower* (P3), the SIMD blitter
measured *slower* (v2.1.8 A2), and the APU mixer lever capped at ≤1.9% (P4).

Two methodological results outlast the items themselves:

1. **The A/B/A order-bias control** (added in G2) fired on essentially every
   subsequent run and is the only reason G6 was not adopted on a −0.51%
   (p = 0.00) reading of a *shipped* configuration that measured +0.01%
   (p = 0.96) on re-run.
2. **Ceiling probes** — delete the work, knowingly breaking correctness, and
   measure the upper bound before building anything. G4, G5, G6 and G9 were each
   settled by one benchmark run instead of a day of engineering; G4 alone would
   have meant threading an opt-in flag through four consumers for a zero gain.

The remaining levers are structural, not micro-architectural: v2.3.3's frontend
copy chain (three full 720 KiB memcpys per displayed frame) and snapshot slimming
(~250 KB per run-ahead frame) are whole-buffer costs, not instruction-level ones.

<a id="v231-g4g5g6--three-obvious-waste-items-all-ceiling-zero-decision-rejected"></a>

### v2.3.1 G4/G5/G6 — three "obvious waste" items, all ceiling-zero (decision: REJECTED)

Measured by **ceiling probe**: rather than engineer each optimization and then
discover it was worthless, delete the work outright — knowingly breaking
correctness — and measure the upper bound any real implementation could reach.
Where the ceiling is zero, the engineering is moot and no correctness hazard is
ever introduced. This turned three multi-hour items into three benchmark runs.

| item | what the ceiling probe deleted | per-frame volume | ceiling |
| --- | --- | ---: | ---: |
| **G4** (plan item 8) | the `index_framebuffer` store in `emit_pixel` | 61,440 `u16` stores | **zero** |
| **G5** (plan item 6) | the whole open-bus decay loop in `on_cpu_cycle` | ~29,780 calls | **zero** |
| **G6** (plan item 2) | the ALE/read fetch-address recomputation | ~30,720 recomputes | **zero** |

In every case the shipped `_fast` workloads were flat and the apparent movement
on `nestest` was matched or exceeded by the run's own A/B/A control:

| item | candidate `nestest` | control `nestest` |
| --- | ---: | ---: |
| G4 | −0.82% (p = 0.01) | −0.88% (p = 0.01) |
| G5 | −0.49% (p = 0.06) | −0.51% (p = 0.05) |
| G6 run 1 | −0.89% (p = 0.00) | −0.16% (p = 0.37) |
| G6 run 2 | −0.96% (p = 0.00) | **−1.17% (p = 0.00)** |

G6 is the instructive one. Run 1 looked like the campaign's first genuine win —
**−0.51% at p = 0.00 on `nestest_fast`, a shipped configuration, with a clean
control on that workload**. Run 2 measured the same probe at **+0.01%
(p = 0.96)**, and its `nestest` control drifted −1.17%, larger than the
candidate's own −0.96%. Under the relaxed sub-3% adoption bar, run 1 alone would
have been adopted. The mandatory second run is what stopped it.

Note also that `nestest` is the FIRST workload criterion benches, so it absorbs
the most warm-up, and it is where drift shows up most consistently across every
run in this campaign. Treat a `nestest`-only result with particular suspicion.

**Why there is nothing to reclaim.** Three different mechanisms, one conclusion:

- **G4** — a line's profile share is not its marginal cost. `perf` attributes
  ~0.78% to that store, but it is a sequential `u16` write the store buffer
  absorbs off the critical path; deleting it frees nothing and the samples simply
  redistribute onto neighbours.
- **G5** — ~29,780 calls/frame sounds expensive but is three perfectly predicted
  compare-and-decrement steps on L1-resident data, which an out-of-order core
  hides entirely under other latency.
- **G6** — the recomputation is real, but it is not on the critical path either.

**G6 was also not adoptable at any speed**, which the ceiling result makes moot
but is worth recording. The read half re-derives the fetch address for
`observe_a12_addr`; `ale_splice` takes the read address's high bits from
`address_bus` (latched at the ALE dot) and its low bits from `octal_latch`, so
the recomputed value exists *specifically* to drive A12. On hardware only A7–A0
pass through the 74LS373, so the PPU drives the current full address during the
read cycle and A12 follows it. Caching would freeze A12 to the ALE dot, shifting
MMC3 IRQ timing whenever a `$2000`/`$2005`/`$2006` write lands between the two
dots. The plan item read two identical-looking expressions and inferred
redundancy; they are identical only in the common case and are *meant* to be able
to differ.

<a id="v233-f1--dropped-frames-traced-to-presentation-not-emulation-decision-root-cause-found-snapshot-slimming-rejected-on-frame-time-grounds"></a>

### v2.3.3 F1 — dropped frames traced to presentation, not emulation (decision: root cause found; snapshot slimming REJECTED on frame-time grounds)

Investigation opened by a maintainer report of residual stutter and dropped
frames on a 20-thread i9-10850K + RTX 3090 — a host that should never drop a
frame emulating a 1.79 MHz console. The working hypothesis on entry was that
the emulation core had an underlying cost problem and that **snapshot slimming**
(dropping the 245,760-byte framebuffer from the per-frame snapshot) was the
headline fix. Measurement rejected both halves of that premise.

**The instrument was wrong first.** The three `emu_thread` produce paths started
their timer *before* `emu.lock()`:

```rust
let t0 = Instant::now();
let mut guard = emu.lock();   // blocking billed to the emulator
```

so every millisecond the winit thread held the mutex was recorded as emulation
cost. That is why the `cost` tail pinned to almost exactly one display refresh
(16.81 / 16.92 / 17.04 / 17.35 / 17.49 ms across configurations) — the signature
of blocking, not of work. Fixed by starting the work clock after the acquire and
recording the blocking separately as `produce_wait` (new `wait_*` CSV columns).
With the split in place the measured wait is **0.00 ms at every percentile**:
there is no emulator-mutex contention at all, and the v2.3.0 lock-split holds.

**Emulation is comfortably inside budget.** With the metric corrected:

| run_ahead | rewind | work mean | work p95 | work p99 |
|---|---|---|---|---|
| 0 | off | 4.09 | 4.73 | 16.51 |
| 0 | on | 4.39 | 6.22 | 17.64 |
| 1 | off | 5.93 | 6.14 | 6.32 |
| 1 | on | 6.11 | 6.31 | 6.63 |

4.09 ms against the 16.639 ms NTSC budget is 24.6% — the design point
`docs/performance.md` already records as knowingly accepted. `produced_mean`
measured **16.64 ms in every capture taken** (nine of them): the producer hits
NTSC frame timing exactly and never misses.

**The drops are presentation-side.** `presented_mean` sits at 17.13-17.94 ms
against that perfect 16.64 ms produce, and the excess is the drop rate:
17.5 / 16.64 = 5.2% excess vs 135 dropped of ~2400 frames = 5.6%. Steady state
shows drops *and* duplicates simultaneously (~7/s and ~4/s), which is a phase
beat between two unsynchronized clocks, not a rate deficit. Confirmed
independent of the present path — `presented_mean` is 17.4 ms in all five of
Mailbox/mfl=1, Mailbox/mfl=2, Mailbox/mfl=3, Fifo/mfl=2, Immediate/mfl=2 — and
independent of the GPU, which sits at 0-1% utilization at P0 1905 MHz. A
`perf record` profile puts 94.3% of cycles in the emulation thread and 5.5% in
the render thread; the render thread is cheap, not starved, and a cycles profile
cannot see the blocking that actually matters here.

**Root cause.** Display-sync pacing never engages, so the producer free-runs on
a wallclock timer that is not phase-locked to the compositor's frame callbacks.
Two independent reasons, either of which alone is sufficient:

1. `resolve_pacing` requires the monitor refresh to be within
   `DISPLAY_SYNC_MAX_SKEW` (0.5%) of the console rate, because display-sync
   implements **one emulated frame per refresh** with no integer-divisor path.
   A 120 Hz or 144 Hz panel therefore *always* falls back to wallclock — i.e.
   most modern displays are excluded by construction.
2. Refresh detection goes solely through winit's `current_monitor()` →
   `refresh_rate_millihertz()`. On the reporting host (KDE Wayland) the
   compositor advertises **no `wl_output` global at all** (65 globals, none an
   output), so that returns `None` and the log records
   `monitor_refresh_hz = unknown`. The `wp_presentation` protocol — which
   reports exact presentation timestamps and refresh period — *is* advertised
   and is not used.

**Snapshot slimming: measured, and rejected as a frame-time fix.** The premise
was that the 245,760-byte framebuffer carried through the run-ahead
snapshot/restore was a major cost. Criterion says otherwise:

| op | cost |
|---|---|
| `snapshot_core_into` | 14.8 µs |
| `restore_quiet` | 122 µs |
| full `snapshot` (with thumbnail) | 36.4 µs |

Run-ahead at `run_ahead = 2` costs ~6.2 ms per displayed frame, of which
snapshot + restore is **~137 µs — 2.2%**. The remainder is the extra `run_frame`
calls, which are inherent to run-ahead and not removable. Removing the
framebuffer entirely would save roughly 110 µs/frame, or **0.66% of the frame
budget** — far below this project's standing >3%-same-runner adoption bar, and
it would not move the drop rate at all, because drops are not caused by
emulation cost. Slimming retains a real but *different* justification —
rewind-ring memory, where the framebuffer is ~94% of every per-frame snapshot —
and had to be argued on memory rather than on frame time.

**It was, and it shipped on that basis** (see F3 below): the rewind ring now
uses `snapshot_core_into_slim`, regenerating the image with a one-frame
re-render on restore. The frame-time rejection recorded here is unaffected and
stands — run-ahead still carries the full snapshot, because for *that* path the
0.66% never cleared the bar.

**Also found, not yet fixed:** `pacing_mode = "vrr"` on a display that is not
actually variable-refresh degrades to `presented_mean` 49.74 ms (~20 fps) with
1170 dropped frames in 40 s, and has no sustained-miss fallback of the kind
display-sync carries.

**Adopted from this investigation:** the `cost`/`wait` metric split, and the
pacing rework it made legible — see **v2.3.3 F2** below.

<a id="v233-f3--the-judder-is-a-produce-interval-tail-and-rewind-causes-it-root-cause-found"></a>

### v2.3.3 F3 — the judder is a produce-interval tail, and rewind causes it (root cause found)

F1 and F2 fixed the pacing, and the gates went green — exact console rate,
~0 dropped frames — while the picture was still visibly uneven. This entry is
why, and it starts with a correction: **"the emulator paces perfectly" was a
conclusion drawn from the mean.**

`produced_mean` is a textbook 16.64 ms in every capture ever taken here. The
distribution is not:

| MMC3 (Bad Dudes) | p50 | p95 | p99 | max |
| --- | --- | --- | --- | --- |
| PRODUCED interval | 17.12 | 28.19 | 47.05 | 52.38 |
| WORK (`cost`) | 7.25 | 17.42 | 29.52 | 32.35 |

Individual frames are produced 30-57 ms apart while the average is exactly
right. Average-correct but delivery-uneven is precisely what is perceived as
stutter, and it is invisible to every gate that watches a mean — including the
console-rate gate F2 added, which would pass this run.

**The render loop is not the cause.** v2.3.3 added `RenderPerf` (the first
instrumentation this path has ever had: `rui_*` egui build, `rgpu_*` GPU
encode+present, `rtot_*` whole redraw handler). Across NROM / MMC1 / MMC3 /
MMC5 the GPU phase is **0.10-0.13 ms** and the egui build **0.00 ms** on the
common hidden-overlay path. `rtot` p95 of ~16.4 ms is almost entirely the Fifo
swapchain acquire blocking to vblank — the pacing mechanism working, not cost.

**Rewind is the cause.** One ROM, one host, varying only two settings:

| | WORK p99 | PRODUCED p95 | PRODUCED p99 |
| --- | --- | --- | --- |
| `run_ahead` 2, rewind **on** | 34.92 | **31.17** | 49.26 |
| `run_ahead` 2, rewind **off** | 22.83 | **17.12** | 29.06 |
| `run_ahead` 0, rewind **on** | 24.15 | **28.46** | 30.39 |
| `run_ahead` 0, rewind **off** | 22.94 | **17.14** | 29.11 |

Rewind — **on by default** — roughly doubles the produce-interval p95,
independently of run-ahead. With it off the produce interval is near-perfect
(17.1 ms against a 16.64 ms target).

The mechanism is `RewindRing::push`, which runs inside the frame budget. Every
frame it XORs the whole ~250 KB snapshot against a cached keyframe,
LZ4-compresses the delta, and boxes the result; every 60 frames it additionally
compresses and copies the full snapshot. **The framebuffer is 245,760 of those
~250 KB — 94% of the work — and is the worst possible payload for the scheme**,
because it changes every frame, so the XOR does not zero out and the delta does
not compress.

**This reframes snapshot slimming without overturning F1.** F1 measured it as a
run-ahead frame-time optimisation and rejected it correctly: ~0.66% of the frame
budget, under the project's >3% bar. That verdict stands. What F1 did not
examine is the rewind ring, where the same change removes 94% of a *per-frame*
XOR + compress that demonstrably drives the tail. The lever is the same; the
justification is a different code path.

**Implemented, and shipped in this release.** Excluding the framebuffer changes
what a restored frame can display — rewind steps backwards and needs an image
for each — so it needed a design rather than a quick edit. The design chosen is
the first of the two sketched above: **regenerate the image by running one
frame after restore**.

Shipped shape:

| aspect | behaviour |
|---|---|
| writer | `Nes::snapshot_core_into_slim`, used by `rewind_capture` only |
| what is omitted | the 245,760-byte PPU framebuffer; every other field is written |
| restore | `rewind_step_back` runs one frame, which regenerates the image |
| user-facing save states | UNCHANGED — `.rns` still carries the full framebuffer |
| size | ~4 KiB of PPU section instead of ~250 KB |

**Compatibility contract.** A slim blob is self-describing: the marker is the
**high bit of the PPU snapshot version byte**, so the reader distinguishes slim
from full without out-of-band knowledge and no container version bump was
needed. A full blob restores the framebuffer as before; a slim one restores
every other field and leaves the framebuffer untouched, which is why the
one-frame re-render is part of the restore path and not optional. The rewind
ring is in-memory and per-session, so no on-disk format changed and no
cross-version compatibility question arises — the reason this could ship
without the `.rns` epoch handling a save-state change would have required.

**Method note, for the third time in this campaign:** the gate that would have
caught this does not exist. `produced_mean` passes, `produced_dropped` passes,
`cost_p95` passes. What fails is `produced_p95` against the frame period, which
nothing watches. A mean is not a cadence.

<a id="v233-f2--display-synchronised-pacing-generalised-decision-adopted"></a>

### v2.3.3 F2 — display-synchronised pacing, generalised (decision: ADOPTED)

The fix for F1's root cause. Three changes, each addressing one of the reasons
display-sync could never engage.

**1. Integer divisors.** Display-sync produced exactly one emulated frame per
refresh, so `resolve_pacing` demanded a panel within 0.5% of the console rate
and every 120/144 Hz host fell back to wall-clock *by construction*.
`refresh_probe::best_divisor` now finds the integer `N` with `refresh / N`
closest to the console rate: 120 Hz locks at `N = 2`, 240 Hz at `N = 4`, and
144 Hz / 75 Hz still correctly return `None` (no integer relationship exists, so
wall-clock with its small evenly-spread beat remains the better answer).

**2. Measured refresh.** Detection went solely through winit's
`current_monitor()`. Two failures showed up on the reporting host: the KDE
Wayland session advertised no `wl_output` global at all, *and* `resolve_pacing`
ran once at startup before the monitor was known and never revisited the
decision. `RefreshProbe` measures the cadence directly (median of 80 redraw
intervals under Fifo, with a stability quorum that refuses an unsteady
cadence), and completing a probe re-resolves the regime. On this host the probe
itself reports "not steady enough to trust" — but the re-resolve it triggers
picks up the now-available declared 119.991 Hz, which is the outcome that
matters.

> **Superseded — see v2.3.3 F4.** The `RefreshProbe` described here was removed.
> It held on `flowing_palette` and Super Mario Bros but failed on Bad Dudes,
> for a structural reason: a redraw interval measures the *application*, not the
> display, and the two diverge precisely when the measurement matters. The
> compositor's own `wp_presentation` report replaced it. Changes 1 and 3 of this
> entry, and everything downstream of them, are unaffected.

**3. The display governs phase; the wall clock governs rate.** The obvious
implementation — produce on every `N`th refresh — was implemented, measured,
and rejected. It makes console speed a function of render-loop reliability:
presents landed at 116-119 Hz rather than the panel's 119.991, and because
production was tied 1:2 to presents the console inherited the shortfall exactly
(`produced/presented` measured 1.996). Result: a console running **1.4-3.4%
slow** with audio underruns, outside the 0.5% skew band the regime promises.
The wall-clock schedule is therefore the rate authority (accumulated, never
rebased, so there is no drift) and the display only decides *when* within that
schedule a frame is produced. A missed present no longer slows the console.

Two bugs were found while measuring this, both worth recording because both
were self-inflicted and caught only by measurement:

- Consulting the schedule through the emulator mutex on every refresh (120+/s)
  introduced the first real lock contention in the frontend — `cost` p95 36 ms,
  console at 35 Hz. The schedule is now winit-thread-local and the hot path is
  lock-free (`wait` p99 measured 0.10-0.12 ms).
- Scaling the sustained-miss health check by the divisor made its threshold
  12.5 ms, which ordinary refresh jitter under `/2` exceeds every run; the
  regime downgraded itself in 4 of 4 captures. It gained a 600-present grace
  window so the startup transient (window mapping, shader compilation, the
  measured ~7 s GPU clock ramp from P8 to P0) cannot permanently downgrade a
  session — and then the check itself had to change, see below.

**The health check was measuring the wrong thing entirely.** Restoring the
console frame period as the threshold was still not right: on a *real* workload
it fired while display-sync was winning. On Super Mario Bros — a materially
heavier ROM than `flowing_palette`, 13.1 ms of work at `run_ahead = 2` against
9.2 ms — presented p95 sat at 25.3-27.2 ms against a 24.96 ms limit, so the
regime downgraded on run-to-run variance, stickily, for the whole session. What
it downgraded *to* was measurably worse:

| SMB, 45 s | display-sync | wall-clock fallback |
| --- | --- | --- |
| `run_ahead = 1` | 4-15 drops | 61-147 drops |
| `run_ahead = 2` | 1-5 drops | 35-71 drops |

Present jitter is the wrong instrument for display-sync, for exactly the reason
the p99 and `cost_p95` gates were wrong: it reports the host's compositor, not
whether the regime is working. Under display-sync every produced frame is
presented, so irregular presents cost evenness but never speed — the wall-clock
rate authority guarantees that. The check now tests the **console rate**
(`produced.mean_ms` against the frame period, 2% band as a structural safety
net rather than a tuning knob). VRR keeps the present-based test, because there
the failure is the opposite shape: the emulator produces correctly at 16.64 ms
while the display shows ~20 fps, which only the present series can see.

**Measured outcome** (`flowing_palette`, 45 s, `run_ahead = 2`, rewind on):

| | before | after |
|---|---|---|
| regime | wallclock (always) | display-sync /2 (held 6/6) |
| dropped frames | 135-254 | **1, 2, 1, 9, 4, 5** |
| audio underruns | 0-19 | **0** |
| console rate error | — | +0.03% to +0.12% |
| mutex wait p99 | — | 0.10-0.12 ms |

And on Super Mario Bros, after the health-check correction (4/4 held):

| SMB | `run_ahead = 1` | `run_ahead = 2` |
| --- | --- | --- |
| dropped / 45 s | 4, 8 | **1, 5** |
| console rate error | -0.10%, +0.05% | +0.21%, -0.02% |
| work mean | 9.5-10.3 ms | 13.5-13.7 ms |
| presented p95 | 18.4-19.5 ms | 26.7-27.2 ms |

The `run_ahead = 2` column is the point: a presented p95 of 27 ms would have
tripped the old threshold every time, while the regime was in fact delivering
the best drop count measured on that ROM.

**Also fixed:** `pacing_mode = "vrr"` had no sustained-miss fallback, so on a
display that is not actually variable-refresh it collapsed to 49.74 ms
presented (~20 fps) with 1170 dropped frames in 40 s and stayed there. It now
shares display-sync's health check and its sticky fallback.

**Gate corrections.** Two thresholds in `scripts/perf/perf_log_check.py` were
derived from the contaminated `cost_*` numbers and are now *reported* rather
than enforced: `cost_p95` scales with `run_ahead` by design (the shipped
`run_ahead = 2` measures 13.9-21.9 ms and is healthy), and `produced_dropped`
is a property of the display (1-9 per 45 s under display-sync, 35-131 under the
wall-clock fallback, same build and host). Gating either reports the user's
hardware as a regression — the same error the p99 gate made. What replaces them
is a **console-rate gate**: `|produced_mean - target_ms|` against a 0.5% band,
which is the emulator's own responsibility, independent of display and
`run_ahead`. Verified to fail the 3.3%-slow build from change 3 above (exit 1)
and pass every healthy capture.

<a id="v233-f4--sourcing-the-refresh-from-the-compositor-decision-redraw-interval-measurement-rejected-and-removed-wp_presentation-adopted"></a>

### v2.3.3 F4 — sourcing the refresh from the compositor (decision: redraw-interval measurement REJECTED and removed; `wp_presentation` ADOPTED)

F2 shipped, and on `flowing_palette` and Super Mario Bros it held. On **Bad
Dudes** (MMC3) it did not: the session stayed on wall-clock pacing and the
judder with it. F2's second change — the empirical `RefreshProbe` — is why, and
the reason it fails is structural rather than a tuning problem.

**A redraw interval measures the application, not the display.** The probe
timed intervals between `RedrawRequested` under Fifo, on the assumption that
Fifo makes those the display's own tick. It does — *while the application is
keeping up*. Bad Dudes at `run_ahead = 2` takes ~14 ms/frame, and during the
startup window the GPU has not yet left its idle clock, so redraws arrive at
the rate the app can produce them. The probe reported **20.032 Hz on a
119.991 Hz panel**, which `best_divisor` then correctly refused, leaving the
session on wall-clock. The measurement is trustworthy exactly on the ROMs that
never needed it, and wrong on the ones that do.

Three attempts to rescue it were built and discarded: a retry schedule, a
deferred re-resolve on the declared refresh, and a re-resolve on winit's
surface-available event. None address the defect — no amount of re-sampling
fixes a signal that is measuring the wrong quantity — and the last two also
depend on `current_monitor()` eventually answering, which on this host it never
does. **The sampling half of `refresh_probe` is removed rather than left
disabled**, so nothing can feed a wrong number into pacing again.

**What replaced it.** `wp_presentation` is a *stable* Wayland protocol and was
being advertised by this compositor throughout the investigation, unused. Its
`presented` event carries a `refresh` argument: the compositor's own prediction,
in nanoseconds, of the next output refresh. That is the period stated by the
authority that owns it — not inferred from the client's frame cadence, and not
dependent on the `wl_output` global whose absence started all of this.
`crates/rustynes-frontend/src/wayland_presentation.rs` binds it against winit's
existing connection (`Backend::from_foreign_display` + `ObjectId::from_ptr`, the
documented libwayland-interop path and the only `unsafe` involved) and collects
24 reports on its own event queue, dispatched non-blocking so it can never stall
winit's loop.

The estimator was **not** the flawed half and is unchanged: the same median,
stability quorum and plausibility window now run over compositor-reported
periods instead of self-timed ones (`refresh_probe::estimate_hz_from_intervals`,
shared, with its tests). `best_divisor`, `effective_period`, the
phase/rate split and the console-rate fallback are all untouched by this
change — F4 replaces one input, nothing else.

The perf-log header gains **`refresh_source`** (`declared` | `presentation` |
`none`). Two captures with the same refresh but different sources are not the
same experiment, which the header previously could not express.

Cost is nil: one request per present, and both the request and the poll become
early-returns once an estimate settles. `poll` answers **once per session** by
construction — the regime cannot oscillate, which is what made the retry-based
attempt worse than doing nothing.

**Measured outcome** (16 captures, 45 s each, four ROMs, `run_ahead = 2`,
rewind on — every header asserted against the config):

| ROM | regime held | drops / 45 s | underruns | console rate |
| --- | --- | --- | --- | --- |
| Bad Dudes (MMC3) | display-sync /2, 40/40 rows, 4/4 runs | 1, 3, 1, 6 | 0 | −0.02 … −0.16% |
| Super Mario Bros | display-sync /2, 39/39, 4/4 | 7, 1, 1, 4 | 0 | ±0.05% |
| Bandit Kings (MMC5) | display-sync /2, 39-40/40, 4/4 | 1, 7, 7, 1 | 0 | ±0.04% |
| `flowing_palette` | display-sync /2, 40/40, 4/4 | 4, 3, 1, 3 | 0 | ±0.06% |

Against wall-clock baselines taken on the same host earlier the same day, Bad
Dudes at identical settings dropped **114, 141, 154, 117, 186** frames per 45 s
and never left wall-clock. It is now **1-6**. This is the ROM F2 could not fix,
and Bandit Kings is an MMC5 case that had never been captured at all.

**One criterion is NOT met, and the cause is not established.** The
`produced` interval p95 is **27-33 ms** — roughly twice the frame period — on
every ROM, and *higher* than the wall-clock baseline's 17.1-23.0 ms. A
`run_ahead = 0` control was run to test whether this is work cost hitting the
16.639 ms budget (`cost_p95` sits at 14-16 ms at `run_ahead = 2`), and **the
control is confounded and settles nothing**: its four captures ran last, after
~20 minutes of sustained back-to-back capture, and their own `cost_p95` spans
8.93-25.99 ms — a 3x spread `run_ahead` cannot produce. It reports `run_ahead
= 0` as *more* expensive than `run_ahead = 2`, which is impossible on the
merits, so run order is aliased with the variable. Resolving this needs the
A/B/A order-bias design from v2.3.1 G-series, not another one-directional
sweep.

Two things are worth separating from that open question:

- Under `/2`, `presented_mean` is 8.55-11.05 ms with 1435-2342 duplicate
  presents per capture. That is **correct**: a 60 Hz console on a 120 Hz panel
  must show each frame twice. It also means `presented_*` percentiles and
  `presented_dups` no longer measure the same quantity they did under a 1:1
  regime, so thresholds inherited from that regime do not transfer.
- At `run_ahead = 0` the console-rate error grew to −0.26…−0.59%, breaching the
  0.5% gate in one of four captures. At the shipped `run_ahead = 2` the worst
  of sixteen captures was −0.16%. Also confounded by the ordering above, and
  also worth re-measuring properly.

<a id="v233-f6--refresh-counted-produce-phase--run-ahead-hysteresis-decision-partial-the-reported-symptom-is-not-fixed"></a>

### v2.3.3 F6 — refresh-counted produce phase + run-ahead hysteresis (decision: PARTIAL; the reported symptom is NOT fixed)

Two defects found while chasing F4's open `produced` p95 question. Both are
real and both changes are kept; neither resolves the maintainer-reported
"left-to-right shudder" in Super Mario Bros, and that is stated plainly here
rather than inferred away.

**1. The produce phase was a marginal wall-clock decision.**
`display_produce_due` re-tested `now + slack >= next` on every refresh with
`slack` at half a *refresh* (4.167 ms) against an 8.334 ms grid, so ordinary
`RedrawRequested` jitter flipped the decision between adjacent refreshes.
The phase source is now a refresh **count** (`refreshes_since_produce >=
divisor`), with the wall clock retained as two guards — `too_early` (else a
fast refresh grid runs the console fast) and `overdue` (else a render loop
that drops refreshes runs it slow, which is the 1.4-3.4% error that got plain
"every Nth refresh" rejected in F2).

**2. The run-ahead throttle could not release without re-engaging.** It
engaged on cost *with* run-ahead (>85% of budget) but released on cost
*without* it (<40%) — two different quantities, with the band sitting between
them rather than spanning them. At depth 2 any ROM whose base cost lands
between ~28% and 40% of budget oscillates at the median window (~2 s), and
each toggle shifts the displayed frame by the run-ahead depth. Measured at
three toggles per 45 s on Bad Dudes. Release now predicts the re-enabled cost
(`p50 * (depth + 1) < 70%`).

**Measured, same A/B/A instrument before and after** (SMB, six captures per
build, `run_ahead` 0/2 alternating so drift differences out):

| | `produced` p95 median | range |
| --- | --- | --- |
| before, `run_ahead = 2` | 30.36 ms | 30.2-30.4 |
| after, `run_ahead = 2` | **27.21 ms** | 24.9-28.5 |
| before, `run_ahead = 0` | 27.27 ms | 24.0-36.5 |
| after, `run_ahead = 0` | 31.40 ms | 24.9-35.9 |

A ~10% improvement at the shipped depth, and **still ~1.6x the frame period**
against a ≤17 ms target. Two things this did not fix at all:

- The `run_ahead = 0` console-rate error is unchanged (+0.18/+0.48/+0.66%
  after, versus +0.22/+0.34/+0.60% before, one capture breaching the 0.5% gate
  in each build). The `too_early` guard is therefore **not** doing what it was
  added to do, and the fast-running cause is still unidentified.
- The throttle fix is unverified against the symptom: SMB logs **zero** toggles
  in all twelve captures across both builds, because it sits at ~81% of budget
  and never trips. It only fires on heavier ROMs.

**Conclusion: the shudder's cause remains unknown.** The p95 tail is real,
partially reduced, and not yet traced to a mechanism; the leading remaining
suspect is that `presented_mean` measures 8.55-11.05 ms rather than a clean
8.334 ms, i.e. redraws are not arriving on the refresh grid in the first place,
which no amount of produce-side scheduling can correct.

<a id="v233-f7--the-display-sync-occlusion-watchdog-was-unreachable-decision-fixed"></a>

### v2.3.3 F7 — the display-sync occlusion watchdog was unreachable (decision: FIXED)

`about_to_wait` early-returns with `ControlFlow::Wait` whenever
`emu_thread_drives()` is true — the default `emu-thread` feature with netplay
off, i.e. essentially every shipped build — and that return sat **above** the
`ActivePacing::Display` branch. So under display-sync the watchdog never ran.

This matters because display-sync is self-driving: the only thing re-arming the
redraw is `display_sync_after_present`, on the success path of a present. If a
compositor stops delivering frame callbacks (window minimised or fully
occluded) there is no present, so nothing re-arms, and with a bare `Wait` there
was nothing scheduled to wake the loop either. Emulation and audio stop with
it. The watchdog exists precisely to keep them running and to re-kick the
redraw, and it could not fire.

Display-sync now falls through to its own branch, which sets a bounded
`WaitUntil` and re-arms. The stall path additionally had to be guarded: it was
written for the synchronous path and calls `produce_due_frames` on the winit
thread, which under `emu_thread_drives()` would advance the console *in
addition to* the emulation thread. It now produces only when the winit thread
actually owns production; otherwise it just restarts the redraw loop and lets
the emulation thread's own pacer do the work.

Found while investigating F6's residual, not by any test — no suite covers
"compositor stops sending frame callbacks".

<a id="v233-f8--splitting-render-work-from-vblank-wait-decision-adopted-instrument-only"></a>

### v2.3.3 F8 — splitting render WORK from vblank WAIT (decision: ADOPTED, instrument only)

`RenderPerf::total` spans the whole `RedrawRequested` handler **including the
blocking present**, so a 16 ms p95 reads identically whether the loop stalled
or simply waited for vblank — which under Fifo is correct behaviour. That
ambiguity produced a wrong conclusion in this campaign: the ~16 ms `rtot` p95
was reported as a stall and a fix was built for it before the distribution was
understood.

A `wait` series now brackets the GPU submission and present, logged as
`rwait_*`; render **work** is `rtot - rwait`, logged as `rwork_*`.

> **The first version of this instrument was wrong in two independent ways, and
> the conclusion drawn from it below has been corrected.** Both defects were
> found in the PR #357 review, not by any measurement of mine.
>
> 1. **The clock started in the wrong place.** `t_present` was taken before the
>    branch selection, so `rwait` spanned the framebuffer copy, the HD composite
>    and the whole phase-1 egui build (which holds the emulator lock) in
>    addition to the present. `rtot - rwait` therefore reduced to the produce
>    hook and the pumps — near zero by construction — and `rwait` read as a
>    stall whenever the egui pass was slow. The instrument reported almost the
>    opposite of what it was built to separate.
> 2. **The arithmetic was invalid.** `work p95` was computed as
>    `rtot p95 - rwait p95`. A difference of two percentiles is not the
>    percentile of the difference. This announced itself in the published
>    table: `work p95` sat *below* `work p50`, and percentiles cannot decrease.
>    That impossibility was in the document and went unremarked.
>
> The retracted table is kept here because deleting a wrong measurement hides
> that it was published and acted on:
>
> | `run_ahead` | work p50 | work p95 | ← RETRACTED, do not cite |
> | --- | --- | --- |
> | 0 | 0.36-0.87 ms | 0.05-0.08 ms |
> | 2 | 0.06-0.27 ms | 0.01-0.07 ms |

Both defects are fixed: the wait clock is restarted immediately before the GPU
call in each render branch (left uninitialised so the compiler proves every
path sets it), and work is now recorded **per sample** as its own ring, so its
percentiles are real.

Re-measured on SMB, six 30 s captures, A/B/A over `run_ahead` to control for
order and thermal drift — medians across each capture's per-second rows:

| `run_ahead` | work p50 | work p95 | **work p99** | wait p50 | wait p95 |
| --- | --- | --- | --- | --- | --- |
| 0 | 0.013-0.015 ms | 2.2-4.5 ms | **16.0-22.4 ms** | 1.29-2.03 ms | 16.32-16.33 ms |
| 2 | 0.011-0.012 ms | 0.04-0.06 ms | **13.1-13.5 ms** | 0.91-0.94 ms | 16.13-16.32 ms |

Percentiles now increase, as they must.

**The wait half of the original conclusion survives.** The distribution is
ordinary **triple-buffered Fifo**: p50 ~1 ms (presents returning immediately
from spare swapchain images) and p95 ~16 ms (one blocking a full refresh pair).
A p95 at twice the refresh period is the expected shape, not a defect.

**The work half does not survive, and it reverses a claim made in this
campaign.** "The render loop is healthy — 0.01-0.08 ms at p95" was an artefact
of both defects above. The loop is healthy *typically* — a 0.013 ms median is
genuinely negligible — but it has a **real tail**: at `run_ahead = 0` the p95
alone reaches 4.5 ms, and at p99 render work reaches **13-22 ms**, more than a
full frame period, in every one of the six captures. At 120 Hz a p99 is roughly
one redraw per second.

That tail was invisible to the broken instrument, which is precisely how the
render loop came to be eliminated as a suspect. **It is now an open lead, not a
diagnosis** — this campaign has already advanced and falsified five mechanisms
for the reported shudder, and a sixth is not being claimed on one measurement.
What can be said is narrow and factual: something in the redraw handler outside
the present occasionally takes longer than a frame, the previous instrument
could not have shown it, and it has not been characterised.

**Method note, and the sharper version of the earlier one.** The instrument did
earn its place — it produced a result in one measurement where five
theory-first attempts each cost a build-and-measure cycle. But the first
version of it was *wrong*, and it was wrong in a way that flattered the
conclusion being reached. Instrumenting before theorising is necessary and not
sufficient: the instrument itself needs a check, and the cheapest one available
here — do the percentiles increase? — was sitting in the published table the
whole time.

<a id="v233-f9--re-arm-the-redraw-before-the-present-decision-rejected-reverted"></a>

### v2.3.3 F9 — re-arm the redraw before the present (decision: REJECTED, reverted)

Hypothesis: render work is ~0.1 ms yet 5% of presents block ~16 ms, and a loop
doing 0.1 ms of work cannot miss a vblank on cost — only on ordering.

> **The "~0.1 ms" premise came from the broken F8 instrument** (see the
> retraction above); corrected, work is 0.013 ms at p50 but 13-22 ms at p99, so
> a loop that *sometimes* misses a vblank on cost is no longer excluded. **The
> REJECTION below still stands on its own evidence** — the change was measured
> at zero effect across the full A/B/A, which is a result about the change
> itself and does not depend on the premise that motivated it. The premise is
> flagged rather than the verdict revisited. Since
`display_sync_after_present` re-arms only once `present()` returns, the
sequence is present-blocks → returns just after vblank N → request redraw →
winit dispatch → render → present; if that dispatch lands past vblank N+1's
commit deadline the next present waits until N+2. Requesting the redraw before
the present should leave it already queued when the present returns.

Measured with the same A/B/A instrument, six captures per build:

| | `presented_mean` | `rwait` p95 | `produced` p95 |
| --- | --- | --- | --- |
| before, `run_ahead = 2` | 8.79 ms | 16.00 ms | 24.88 ms |
| after, `run_ahead = 2` | 8.71 ms | 16.08 ms | 24.85 ms |
| before, `run_ahead = 0` | 8.66 ms | 16.23 ms | 26.30 ms |
| after, `run_ahead = 0` | 8.65 ms | 16.30 ms | 25.38 ms |

The prediction was `rwait` p95 falling toward 8 ms. **Nothing moved** — every
figure is inside run-to-run variance. Reverted per the standing >3%
same-runner bar. The premise was wrong twice over: the 16 ms p95 is normal
triple buffering (F8), so there was no missed vblank to explain.

**Standing open question.** After F2, F4, F6, F7 and this rejection, the
maintainer-reported "left-to-right shudder" in Super Mario Bros is **not
explained**. `produced` p95 sits at ~25 ms against a perfect 16.64 ms mean,
with render work at 0.05 ms and no emulator-mutex contention. Five mechanisms
were proposed and falsified: run-ahead throttle oscillation (zero toggles on
SMB), an undriven redraw loop (it is driven, from the present success path),
16 ms render stalls (vblank wait), marginal produce-phase decisions (~10%, not
the cause), and redraw ordering (zero effect). The one approach that produced a
result was instrumenting first and theorising second.

<a id="v233-f10--two-named-suspects-both-refuted-a-ragged-present-cadence-found-instead-decision-measurement-no-fix-proposed"></a>

### v2.3.3 F10 — two named suspects, both refuted; a ragged present cadence found instead (decision: MEASUREMENT; no fix proposed)

F8's correction left a 13-22 ms p99 render-work tail unexplained and the shudder
unattributed. Two suspects were named up front, instrumented, and tested. **Both
are refuted.** Naming them before measuring is what made the refutation cheap —
and is the discipline this campaign adopted after five theory-first attempts
each cost a build-and-measure cycle.

#### New instrumentation

| series / counter | what it answers |
| --- | --- |
| `tick_ok` / `tick_timeout` / `tick_dropped` | which arm of the display-regime `recv_timeout` drove each frame, and how many present ticks were dropped on the depth-1 channel |
| `rlock_*` | emulator-mutex blocking **on the winit thread** — the mirror of `wait_*`, which only ever covered the producer |
| `trace-<rom>-<utc>.csv` | one row per produce and per present: interval, and `since_present` at each present. Env-gated (`RUSTYNES_FRAME_TRACE=1`), default off |
| `scripts/perf/trace_shape.py` | lag-1 autocorrelation, consecutive-pair-sum cancellation, and refreshes-per-frame run lengths |
| `rcpu` | the winit thread's own `CLOCK_THREAD_CPUTIME_ID` across the `rwork` span, so `rwork - rcpu` is time spent **off-CPU** rather than computing |

`rwork` is now `rtot - rwait - rlock`, so it finally means work alone.

`trace_shape.py` discards the first **8 s** of every trace by default — window
mapping, shader compilation and the GPU's own P8→P0 clock ramp all produce
present hiccups that say nothing about steady-state pacing. That figure is a
heuristic tuned to the reporting host, not a constant: `--warmup-s N` overrides
it, and a host that settles sooner should lower it rather than discard valid
steady-state rows. Raising it past the capture length is reported as too-few-events,
not silently as an empty result.

#### Suspect A — the 25 ms tick watchdog: REFUTED

`DISPLAY_TICK_TIMEOUT` is 25 ms and the `produced` p95 was 25-36 ms, so the
watchdog was a candidate frame driver. Measured on SMB, six 45 s captures:

| `run_ahead` | `tick_ok` | `tick_timeout` | `tick_dropped` |
| --- | --- | --- | --- |
| 2 | 1851-1855 | **0, 0, 0** | 0 |
| 0 | 1856-1857 | 2-7 (0.1-0.4%) | 0-1 |

At the shipped default the watchdog **never fires**, and ticks are essentially
never dropped. The numeric coincidence between the timeout and the p95 was
exactly that — a coincidence. Recorded because it was compelling enough to act
on, and testing it cost one capture round.

#### Suspect B — winit-thread lock blocking: REFUTED at the shipped default

| `run_ahead` | `rlock` p95 | `rlock` p99 | `rlock` max |
| --- | --- | --- | --- |
| 2 | 0.000 ms | **0.000 ms** | 12.7-13.3 ms |
| 0 | 0.000 ms | 6.9-8.6 ms | 9.3-25.7 ms |

At `run_ahead = 2` the winit thread does not block: p99 is zero, with a handful
of isolated outliers. So the 13 ms `rwork` p99 at that setting is **not** lock
blocking — and it is not the egui build (`rui` p99 = 0.00) and not the GPU
(`rgpu` p99 = 0.15 ms) either. It remains unattributed.

At `run_ahead = 0` the winit thread *does* block, p99 6.9-8.6 ms. That is a real
finding and the reverse of the intuition (the cheaper produce blocks the
consumer more), but it is not the shipped default and not the reported symptom.

#### What the trace actually shows

Six 45 s SMB traces, post-warmup:

- **`produce` intervals are NOT alternating.** Lag-1 autocorrelation is −0.07 to
  −0.12 (independent) and consecutive pairs do not cancel (pair/single stdev
  ≈ 1.34). The produce tail is **isolated excursions**, not the alternating
  cadence a shudder implies. This rules out a whole family of explanations.
- **`present` intervals are strongly alternating** (lag-1 −0.60 to −0.68) — but
  that is *expected* at divisor 2, where presents alternate between carrying a
  new frame and repeating one. On its own it means nothing.
- **The refreshes-per-frame cadence is ragged.** At divisor 2 the healthy
  `since_present` sequence is a clean `0,1,0,1,…`, i.e. every run has length 1.
  Measured:

| capture | ragged runs (len ≥ 2) | total runs | % | longest run |
| --- | --- | --- | --- | --- |
| 1 | 193 | 3510 | 5.5% | 13 |
| 2 | 124 | 4011 | 3.1% | 5 |
| 3 | 135 | 3653 | 3.7% | 15 |
| 4 | 214 | 3849 | 5.6% | 5 |
| 5 | 169 | 3617 | 4.7% | 15 |
| 6 | 151 | 3932 | 3.8% | 6 |

**3.1-5.6% of runs are ragged, in every capture, with individual runs up to 15.**
A run of 15 means fifteen consecutive presents where the alternation broke — a
frame held across many refreshes, or the producer briefly tracking the present
rate. Roughly four such events per second.

#### The raggedness is measured in the WRONG UNIT — corrected

Pushed further, the above does **not** establish uneven delivery, and the
correction matters more than the original observation.

Per-frame **hold times** (how many presents each produced frame occupied) look
alarming — aggregated over the six captures, `{1: 1634, 2: 11087, 3: 190,
4: 3}`, i.e. **11.5% of frames occupy a single present instead of two**, with
zero produced frames ever dropped. But the mean hold is 1.83-1.95, and a correct
cadence on this panel requires exactly `16.6393 / 8.3340 = 1.9966`. The
arithmetic does not close, which is what forced a look at the present intervals
themselves:

| present interval | share |
| --- | --- |
| < 1 ms | **31.8%** |
| 1-2 ms | 9.2% |
| 2-7.5 ms | 7.6% |
| **7.5-9.5 ms (≈ one refresh)** | **1.9%** |
| 9.5-12 ms | 4.8% |
| **12-16.7 ms** | **38.9%** |
| > 16.7 ms | 5.8% |

Presents are **not quantised to the refresh grid at all**: barely 2% land near
one refresh period, while a third arrive under a millisecond apart and another
third after roughly two. Verified as the Fifo steady state, not a startup
artefact — `Mailbox` appears only in row 0 of every capture and `Fifo` from 1 s
onward, well before the 8 s warmup the analysis discards.

**That bimodal shape is the expected signature of triple-buffered Fifo, and F8
already documented it**: two presents return immediately from spare swapchain
images, the third blocks a full refresh pair. Which means `record_presented`
timestamps the moment an image is **queued**, not the moment it is **scanned
out**. Under this present mode those are different clocks, and submission
bursts while scanout stays regular.

So the hold-time metric counts **queue slots, not refreshes on screen**. It
cannot answer what the eye sees, and the "3.1-5.6% ragged runs" figure above is
a statement about submission timing, not about display cadence. It is retained
rather than deleted because it was published in this document and acted on.

#### What is actually established

- Suspect A (the 25 ms watchdog) is **refuted**: 0 fires in ~1855 ticks at the
  shipped default.
- Suspect B (winit-thread lock blocking) read as **refuted at the shipped
  default** on `rlock` p99 = 0.000 ms — but **that series was incomplete when
  the figure was taken**, and the refutation should be treated as provisional
  until re-measured. The accumulator started just before the render branches,
  while `display_sync_produce`, `pump_scripts` and `pump_watchpoints` all run
  earlier in the same measured window and each acquire the mutex: four untimed
  sites. Fixed (the accumulator now starts at the top of the window and is
  threaded through all three), found in the PR #357 review body rather than by
  any measurement here. A p99 of zero over part of a window does not establish
  a p99 of zero over the whole of it.
- The `produce` interval tail is **isolated excursions, not alternation**
  (lag-1 −0.07..−0.12) — this one is a genuine result about the producer and
  does not depend on the present clock.
- No produced frame is ever dropped (`drops = 0` in all six captures).
- The 13 ms `rwork` p99 at `run_ahead = 2` is neither lock, nor UI, nor GPU, and
  remains unattributed.

The shudder is **still unexplained**, and this round did not get closer to it —
it removed two candidates and disqualified a third line of evidence as
mis-measured.

#### The next instrument is already 90% built

Answering "what did the display actually show" needs real scanout timestamps.
`wp_presentation`'s `presented` event carries them — `tv_sec_hi`, `tv_sec_lo`,
`tv_nsec` — and `wayland_presentation.rs` already binds the protocol, receives
that event, and **destructures only `refresh`, discarding the timestamps**.
Recording them would give the true per-frame scanout cadence directly from the
compositor, in the one unit that answers the question. That is the obvious next
step and it is a small one.

<a id="v233-f11--the-display-misses-46-of-refreshes-decision-measured-in-the-right-unit-at-last"></a>

### v2.3.3 F11 — the display misses 4.6% of refreshes (decision: MEASURED, in the right unit at last)

F10's raggedness was measured in queue-submission time and disqualified. This
records the same question asked of the compositor.

`wp_presentation`'s `presented` event now yields its full payload — the
`tv_sec_hi` / `tv_sec_lo` / `tv_nsec` scanout instant, the compositor's own
refresh estimate, the presentation sequence counter, and the flags — buffered
in `wayland_presentation.rs` and written to the trace as `scanout` rows. Two
structural changes were needed and are worth noting, because either omission
would have produced a feature that silently recorded nothing:

- `request_feedback` stopped issuing once the refresh estimate settled, and
  `poll` early-returned on the same flag, so **the event queue was never
  dispatched again**. Settling now terminates the *estimate*, not the event
  pump.
- Feedback is requested for every present only while tracing; the shipped path
  keeps the original stop-after-settling behaviour.

**Measured, SMB, one 25 s capture (16.1 s post-warmup, 1847 scanouts):**

| scanout interval | share |
| --- | --- |
| **1 refresh (8.334 ms)** | **96.80%** |
| 2 refreshes | 1.90% |
| 3 refreshes | 1.03% |
| 4-5 refreshes | 0.27% |

`flags = 7` on every report — `VSYNC | HW_CLOCK | HW_COMPLETION` — so these are
hardware-timed completions, not compositor estimates. (`seq` reads 0: this
compositor supplies no presentation counter, so missed refreshes are inferred
from the timestamps rather than stated.)

**The result: 89 missed refreshes out of ~1935, or 4.60%** — the display
repeated the previous image because no new one arrived in time. That is **59
cadence breaks in 16.1 s, 3.66 per second.**

Two things follow. First, the render loop delivers on 96.8% of refreshes, so
this is not a broken pacer — it is a tail. Second, at divisor 2 a missed refresh
does not merely repeat a frame, it *shifts the phase*: the frame on screen is
held for a third refresh and the following one is shown for one. A ~3.7 Hz train
of those is a plausible read of "content stepping forward and back".

**This does not close the investigation.** The scanout series records *when* the
display updated, not *what changed on it* — correlating scanouts against
produced frames is the next step and has not been done. What is now established,
in the compositor's own clock, is that the display misses 4.6% of its refreshes
under display-sync, at a rate that independently agrees with the ~4/second
figure F10 arrived at through the wrong unit. F10's number was right by
accident; this one is right by measurement.

<a id="v233-f12--the-mechanism-found-winit-thread-lock-contention-decision-root-cause-identified-fix-deferred-to-its-own-change"></a>

### v2.3.3 F12 — the mechanism, found: winit-thread lock contention (decision: ROOT CAUSE IDENTIFIED; fix deferred to its own change)

F11 established that the display misses 4.6% of refreshes but could not say what
changed on screen. Two measurements close that, and the first of them overturns
an earlier conclusion in this document.

#### `rlock` was incomplete, and completing it moved the whole 13 ms tail

F10 reported `rlock` p99 = 0.000 ms and concluded the winit thread does not
block. That series covered only part of the redraw window: `display_sync_produce`,
`pump_scripts` and `pump_watchpoints` all run inside it and each acquire the
emulator mutex, untimed. With all four sites instrumented, same host, same ROM:

| series | F10 (incomplete) | complete |
| --- | --- | --- |
| `rlock` p95 | 0.000 ms | **8.707 ms** |
| `rlock` p99 | 0.000 ms | **9.008 ms** |
| `rlock` max | — | 33.194 ms |
| `rwork` p99 | **13.0 ms** | **0.109 ms** |

The unattributed 13 ms render-work tail **was lock waiting all along**, and it
moved in full once the measurement covered the window. `rwork` p99 is now 0.109
ms: the render loop genuinely does almost no work. **Suspect B is revived and
confirmed** — it was refuted on a measurement that could not see it.

Note the magnitude: `rlock` p95 of 8.707 ms against a refresh period of 8.334 ms.
The winit thread spends more than a full refresh blocked, at the 95th percentile.

#### What the display actually showed — RETRACTED, see F14

> **This subsection was wrong and its numbers must not be quoted.** The metric
> below counts refreshes between consecutive *produce* timestamps, so it is
> dominated by producer-side jitter and is **not** a measure of display
> duration. On the same captures the correct display-side metric reads **5.41%**
> of frames shown for the wrong duration where this one reads **32.96%** — a
> factor of six. The retraction, the correct numbers, and how the error was
> made are in **F14** below. The table is kept for the record.

With the trace's produce/present rows and its compositor `scanout` rows joined
through the new `anchor_mono_ns` header, this asked **how many scanouts did each
produced frame get?** At divisor 2 the answer should be exactly 2, every time.
Measured over 1817 produced frames and 3480 scanouts:

| scanouts per produced frame | share |
| --- | --- |
| 0 | 3.19% |
| 1 | 18.28% |
| 2 | 65.31% |
| 3 | 10.57% |
| 4-5 | 2.65% |

It was read at the time as "34.69% of produced frames are displayed for the
wrong length of time". It is not that. It is: 34.69% of produce *intervals*
spanned a number of refreshes other than two — a statement about when the
emulator thread ran, not about what the panel showed.

#### The chain

1. The winit thread blocks on the emulator mutex — p95 8.7 ms, more than one
   refresh period.
2. The redraw and its present therefore land late.
3. The frame misses its refresh slot: some frames get one scanout, some three,
   some none.
4. The display shows 34.7% of frames for the wrong duration and repeats 4.6% of
   refreshes.

The producer holds the mutex for the whole produce — ~9.7 ms per frame at the
shipped `run_ahead = 2` — while the winit thread needs it inside every redraw at
120 Hz. Contention is structural, not incidental.

#### Where the contention is, and why the fix is deferred

`display_sync_produce` returns *before* its acquisition on the threaded path, so
it is not the source on the default build. `pump_watchpoints` is: it takes the
lock on **every redraw**, unconditionally, before establishing whether anything
needs it — and it does real per-frame work on `nes` (heatmap refresh, call-stack
and access-counter replay, watch pump), so the lock is genuine whenever those
features are live. In the common case — overlay hidden, no watchpoints, no
logging — it is pure contention.

The fix is a cheap pre-lock predicate ("does anything here need the emulator
this frame?"), and **v2.3.0 already applied exactly this pattern one layer
over**: `EmuControl::has_rom()` exists as a lock-free atomic precisely because
`pace_frames` was blocking up to a full produce per iteration for a fact it
could read without the mutex. The same shape, unfixed one call deeper.

It is deferred to its own change rather than added here because it touches
debugger internals this campaign has not read, it belongs with its own A/B
measurement, and the instrument that would judge it is the one being landed.
`rlock` and the scanouts-per-frame histogram are now the two numbers to move.

<a id="v233-f13--the-redraw-path-lock-acquisition-removed-decision-adopted-on-its-own-merits-the-shudder-outcome-is-unresolved"></a>

### v2.3.3 F13 — the redraw-path lock acquisition, removed (decision: ADOPTED on its own merits; the shudder outcome is UNRESOLVED)

F12 named `pump_watchpoints` as the contention source: it took the emulator
mutex on **every redraw**, unconditionally, before establishing whether anything
needed it. Two changes:

- **A pre-lock predicate.** `DebuggerOverlay::wants_emu_pump` answers "does the
  per-frame pump actually need `&mut Nes`?" from debugger-side flags alone —
  watchpoints, breakpoints, trace, heatmap, access/exec/interrupt log
  consumers, pending step. Deliberately conservative: a false positive costs one
  lock, a false negative would silently disable a debugger feature. A
  `logs_armed` latch makes it safe to skip the pump's *disarming* pass, which
  is the non-obvious half — "nothing wants a log" is not sufficient, because
  the core could be left logging forever.
- **The call moved off the redraw path** into `post_produce_housekeeping`, inside
  the lock that path already holds. That removes the acquisition entirely rather
  than merely making it conditional — and it fixes a second defect: at divisor 2
  there are two redraws per produced frame, so the old placement **replayed each
  frame's logs twice**. Once per produced frame is the correct cadence for
  per-frame telemetry.

#### The targeted metric collapses

| | before | after |
| --- | --- | --- |
| `rlock` p95 | 8.707 ms | **0.000 ms** |
| `rlock` p99 | 9.008 ms | **0.000 ms** |
| `rlock` max | 33.194 ms | 8.943 ms |

The winit thread no longer blocks on the emulator mutex during a redraw. This is
a floor, not a small delta, and is not in doubt.

#### The outcome metric, settled by a proper A/B (decision: CONFIRMED IMPROVEMENT)

The first attempt at this comparison said the change made things **worse** —
65.31% "exactly 2" before, 51.76% after. That was one capture per side, taken in
different sessions, and it was wrong. Four consecutive captures of the fixed
build alone spanned 51.76-62.59%, a 10.83-point spread, so a single before/after
could not resolve the question in either direction.

Redone properly: both binaries rebuilt from the two adjacent commits that differ
only by this change (the fix and its parent), run **alternately** A/B/A/B rather
than in blocks — so any thermal or host-contention drift over the run is shared
equally instead of loading onto whichever configuration ran second — four
captures each, identical config, 40 s.

| | capture 1 | 2 | 3 | 4 | mean |
| --- | --- | --- | --- | --- | --- |
| **A** — before the fix | 66.05% | 66.51% | 69.36% | 69.08% | **67.75%** |
| **B** — after the fix | 74.52% | 71.33% | 76.12% | 73.10% | **73.77%** |

**+6.02 percentage points, and the ranges do not overlap** — A's best capture
(69.36%) is below B's worst (71.33%). Every B beats every A.

> **The metric in this table is the wrong one — see F14.** "Exactly 2" counts
> refreshes between consecutive *produce* instants, i.e. producer-side jitter,
> not display duration. F14 re-runs this same A/B on the display-side metric:
> the fix still leads, by a smaller margin, with one of the four pairs reversed
> and a paired **p = 0.125**. The statistical discussion immediately below is
> correct as far as it goes, and was itself a correction — but it corrected the
> test while leaving the measurand wrong.

**The statistics were first reported wrongly here, and the correction matters.**
An unpaired permutation test over all 70 possible 4/4 splits gives
p = 1/70 = 0.0143, and that is what this section originally quoted. It is the
wrong test for this design. **Strict alternation is not randomisation**: every B
ran immediately after an A, so run-order drift stays confounded with the change
and the two groups are not exchangeable — which is precisely what the unpaired
test assumes. The correct analysis is paired on adjacent A→B pairs:

| pair | 1 | 2 | 3 | 4 |
| --- | --- | --- | --- | --- |
| B − A | +8.47 | +4.82 | +6.76 | +4.02 |

All four differences are positive, mean +6.02; the exact sign-permutation test
over all 2⁴ arrangements gives **p = 1/16 = 0.0625** — again the smallest value
attainable, but at four pairs that is not conventional significance.

The honest statement is therefore weaker than the first one: the effect is
consistent in sign, consistent in magnitude, and **suggestive rather than
established**. Settling it needs counterbalanced A→B and B→A blocks (or
randomised order) with an order-bias control, which has not been run. Raised in
review on PR #361. The `rlock` collapse and the double-replay fix are
independent of this and stand on their own.

Missed refreshes are ~0.2% in both arms of this session, against 4.60% measured
in the earlier one — the host state differs enormously between sessions, which
is precisely why the blocked, cross-session comparison failed and the alternating
design was necessary. **That is the lesson worth keeping**: the ordering of the
runs was doing more work than the change being measured.

So the change is *probably* an improvement of about six points of
**produce-interval regularity** — consistent across four pairs but short of
conventional significance, pending a counterbalanced design. What it does to
the *display* is F14's subject, and the answer there is smaller and weaker.

#### The `rwork` p99 jump: leading candidate eliminated, not yet attributed

Removing the pump from the redraw handler should have *lowered* `rtot`, yet
across the fixed-build captures `rwork` p99 reads 9.1 / 9.8 / 20.5 / 27.3 /
32.4 ms, where the pre-fix builds read 0.085 / 0.109 / 7.0 ms. `rtot` p99 rose
with it (16.5 → 17-33 ms), so this is not lock time merely relabelled.

**The obvious candidate is eliminated.** The egui shell build on the
overlay-hidden path is genuinely untimed — `ui_cost` is set only on the locked
branch, so `rui` p99 reads 0.000 in every capture — which makes it the first
thing to suspect. But `render_shell` is invoked from **inside the `overlay`
closure** that `gfx.render_with_overlay` calls, i.e. after the `t_present`
restart, so it lands in `rwait` and cannot be this tail.

What remains inside the `rwork` span (redraw signal → GPU dispatch, minus lock
wait) is the framebuffer staging copy and HD-composite prep. A 240 KiB copy is
microseconds; 28-33 ms of it is not credible.

**Leading hypothesis, untested: it is not work at all — it is the winit thread
being descheduled.** `rwork` is wall time, so an OS deschedule inside the span
is indistinguishable from computation, and the variance (9-32 ms across five
captures of one build) has the shape of scheduler noise rather than of a code
path. Note this is the *same* ambiguity `rtot` carried before F8 split `rwait`
out of it — one level further down.

The instrument that would settle it is a third split: compare
`CLOCK_THREAD_CPUTIME_ID` against wall time across the span. Wall ≫ CPU means
descheduled; wall ≈ CPU means real work.

#### The deschedule probe — and the tail that was the measurement, not the program

That instrument was built: `rcpu`, the winit thread's own CPU clock differenced
across exactly the `rwork` span, so `rwork − rcpu` is time the thread was not
running. Two 40 s captures of the same binary:

| condition | `rwork` p99 | `rcpu` p99 | off-CPU |
| --- | ---: | ---: | ---: |
| idle host | 0.066 ms | 0.066 ms | ~0 |
| 20 spinning threads | 0.069 ms | 0.061 ms | 0.008 ms |

The idle row is also the instrument's own sanity check: on an unloaded host the
two clocks should agree exactly, and they do to the reported precision. Under
deliberate contention the gap opens — by 8 microseconds, three orders of
magnitude short of the tail being chased.

**Because the tail did not reproduce at all.** Neither condition showed anything
near 9–32 ms. Going back to when the tail-bearing captures were taken, each of
them ran while a `cargo build` was compiling on the same host. **The tail was an
artefact of the measurement environment, not a property of the frontend** — the
hypothesis under test (descheduling) turned out to be the right *class* of
explanation while being wrong about the cause, since the deschedules were ones
this campaign inflicted on itself.

So the F8-corrected `rwork` p99 of 13.1–22.4 ms quoted earlier in this document,
and the 9–32 ms figures above, should be read as contaminated. `rcpu` stays in
the tree: it is cheap, and it is the check that distinguishes the two the next
time a wall-clock tail appears. The operational rule it earns: **do not capture
frontend pacing telemetry while a build is running**, and treat any wall-clock
tail without a matching `rcpu` tail as environmental until proven otherwise.

The genuine, uncontaminated finding of this section is unchanged and stands on
its own instrument: `rlock` p95 8.707 ms → 0.000 ms.

#### Standing

Confirmed on the metric it targets — `rlock` goes to zero — and *suggestive* on
the one that describes what the user sees (+6.02 points, consistent in sign
across four pairs, paired p = 0.0625, design not counterbalanced). It also removes a per-redraw mutex acquisition from the
hot path and eliminates a double replay of every frame's debug logs, either of
which would justify it independently.

The **first** version of this section claimed the opposite — that the change
looked like a regression — on one capture per side. That claim was retracted
here rather than quietly edited away, because the mistake is instructive: the
comparison was confounded by run ORDER, not by the change, and the fix was to
control the order rather than to gather more data in the same broken shape.

<a id="v233-f14--the-display-metric-was-measuring-the-producer-f12-and-f13-corrected"></a>

### v2.3.3 F14 — the display metric was measuring the producer (F12 and F13 corrected)

F12 and F13 both quantified "frames shown for the wrong duration" with the same
statistic: **scanouts falling between consecutive produce timestamps**, which
should be exactly 2 at divisor 2. It is not a display metric. Both ends of that
interval are producer-side instants, so a produce that fires 3 ms early followed
by one 3 ms late scores `(1, 3)` **even when the panel showed both frames for
exactly two refreshes each**. It measures how regularly the emulator thread ran.

The display-side metric was already in the trace and was not used for this.
`since_present` is recorded *on the present*, and counts frames produced since
the previous present; at divisor D the healthy pattern is D-1 presents carrying
nothing then one carrying a frame, so the **gap between successive
frame-carrying presents is exactly D, every time**. A gap of D+1 is a frame held
a refresh too long; D-1, one too short. Value and instant both come from the
present, so nothing about producer timing can leak in.

Both, pooled over the seventeen captures on which both are computable:

| metric | wrong |
| --- | ---: |
| refreshes between consecutive produce instants (F12/F13 quoted this) | 32.96% |
| gaps between frame-carrying presents (the display-side one) | **5.41%** |

**A factor of six.** The display was ~94.6% correct while this document said
65-74%.

> **This table was itself wrong once.** The first version of this section
> reported 1.6% and "a factor of twenty", because it divided by the number of
> *presents* rather than the number of *displayed frames* — at divisor 2 that is
> a denominator twice too large. It also tested run-lengths against 1, which is
> the right test only at divisor 2 (at divisor 3 the healthy sequence
> `0,0,1,0,0,1` has runs `2,1,2,1`, so a perfectly-paced 180 Hz panel would have
> scored ~50% wrong). Both were caught in review on PR #362, and the divisor is
> now *inferred* as the modal gap rather than assumed.

#### Re-running the F13 A/B on the correct metric

Same eight captures, same pairing, display-side metric — percentage of frames
shown for the wrong duration, so **lower is better**:

| | pair 1 | 2 | 3 | 4 | mean |
| --- | --- | --- | --- | --- | --- |
| **A** — before the fix | 3.08% | 2.76% | 1.59% | 1.38% | **2.20%** |
| **B** — after the fix | 0.69% | 3.07% | 0.85% | 1.65% | **1.57%** |
| B − A | −2.39 | **+0.30** | −0.74 | **+0.26** | −0.64 |

**Two of four pairs go the wrong way.** Exact paired sign-permutation:
**p = 4/16 = 0.25** — the least significant result attainable short of a
majority reversal. On the producer-side metric the same eight captures looked
like 4/4 with p = 0.0625.

So F13's display-side claim does not survive at all: **the fix's effect on what
the panel shows is not distinguishable from noise in these captures.** The two metrics
agree on *direction* — they rank the eight captures near-identically — and
disagree on magnitude and on whether anything has been shown at all. **The
metric that produced the cleaner-looking answer was the wrong metric**, which is
the specific way this is worth remembering: it did not look like an error,
it looked like a result.

#### What this does and does not overturn

- **Overturned:** every "N% of frames are shown for the wrong duration" figure in
  F12 and F13. The real figure is 5.41% pooled, 0.69-3.08% in the A/B session and
  8.6-18.9% in the earlier ones (host state differs enormously between sessions,
  as F13 already recorded).
- **Overturned:** F13's display-side conclusion. At p = 0.25 with two of four
  pairs reversed, the fix cannot be said to have moved what the panel shows.
- **Left open, in both directions:** whether display cadence is the shudder's
  main remaining cause. F12 and F13 asserted it on numbers that were wrong; the
  corrected numbers do not settle it either way, because the sessions disagree
  by an order of magnitude (0.69-3.08% against 8.6-18.9%). Neither "it is the
  cause" nor "it is not" is supported.
- **Not overturned:** `rlock` p95 8.707 -> 0.000 ms, and the removal of a double
  debug-log replay. Both are direct measurements of what the change removes.
- **Not overturned:** the F12 chain up to and including the lock contention. Only
  its final display-side quantification was wrong.

#### Hypotheses tested and refuted on the way

Three candidate mechanisms were measured against the sixteen captures and none
survived. Recorded because a refuted mechanism is a result:

- **Presentation-path flipping.** `flags` is a constant `7`
  (`VSYNC | HW_CLOCK | HW_COMPLETION`) in every scanout of every capture — never
  `ZERO_COPY`. Constant, so it cannot be a source of *variance*. (That the
  compositor never zero-copies is a fixed extra stage, not a jitter source.)
- **Compositor sequence numbers as ground truth.** `seq` is `0` in every scanout;
  the parse was verified correct against the protocol, so this compositor simply
  does not report a presentation counter. Missed refreshes therefore remain
  *inferred* from intervals, and the analysis now says so in its output.
- **Produce margin.** If frames were landing late against the refresh deadline,
  the error rate should climb with produce phase. It does not: P(wrong) is
  24-47% across all ten phase deciles with no cliff, and the produce-to-next-
  scanout margin is 4.36 ms p50 against an 8.33 ms interval.

#### Instrument changes

- `trace_shape.py` reports `[display cadence]` as the primary result and renames
  the old statistic `refreshes between consecutive PRODUCE instants (producer
  jitter, NOT display duration)`. It also refuses to rate fewer than 100 runs,
  rather than printing `1/4 = 25.00%` beside a 3724-sample measurement.
- **The clock join is now verified, not assumed.** This module's docstring always
  said an unjoinable trace must be reported as such; that was never enforced,
  because `clock_id` was `unknown` in *every trace ever written*. The cause:
  `set_trace_anchor` runs when tracing is armed, and `PresentationClock::new`
  deliberately performs no Wayland roundtrip, so the registry — and the
  `clock_id` event that follows the bind — has not arrived yet. Fixed by
  emitting the id as a comment row once it is known (`note_clock_id`), and by
  checking the join **empirically**: shifted scanouts must span substantially
  the same interval as the produce rows. The empirical check is the load-bearing
  one — it works on the traces already on disk, which carry no id at all, and it
  would also catch a compositor that names `CLOCK_MONOTONIC` and stamps
  something else. Verified in both directions: a 60 s corrupted anchor is
  refused, an intact one reports a 13 ms skew over 39 s.

#### Where this leaves the campaign — UNRESOLVED

The honest position is that **nothing here is settled**, and it is worth being
explicit about what the corrected numbers do and do not license.

They do **not** establish that the fix improved the display: p = 0.25 with two of
four pairs reversed is a null result, not a small positive one.

They also do **not** establish that display cadence is fine and the cause lies
elsewhere. A null A/B says the *configuration difference* was not resolved by
these captures; it says nothing about the absolute level. And the absolute level
is not uniformly small — it is 0.69-3.08% in the A/B session but **8.6-18.9% in
the earlier ones, on the same binary pair**. At 18.9% roughly one frame in five
is shown for the wrong duration, which is not a residual.

That between-session spread is the largest unexplained quantity in this
document, and it dwarfs everything the A/B was trying to resolve: a
configuration difference that cannot beat p = 0.25 sits inside a session-to-
session difference of an order of magnitude. Until it is explained, "display
cadence is not the problem" and "display cadence is the problem" are both
unsupported — the sessions disagree, and no measurement here says why.

The next instrument should therefore ask **what differs between sessions**, not
push further on the A/B, which is underpowered against a source of variance this
large.

<a id="v233-f16--a-silent-wall-clock-fallback-and-a-counter-nobody-read"></a>

### v2.3.3 F16 — a silent wall-clock fallback, and a counter nobody read

Found while trying to VERIFY F15's instrument, which is the only reason it was
found at all: five of six launches produced all-zero readings, and the reason
turned out to be more interesting than the instrument.

**Display-sync never engaged in those sessions.** `pacing` stayed `wallclock`,
`present_mode` stayed `Mailbox`, `refresh_source` stayed `none` — for the whole
run, every run. The stakes are already on record earlier in this document: the
wall-clock pacer dropped **61-147 frames per 45 s** where display-sync dropped
**6-15**.

#### The mechanism, measured

`wp_presentation` bound correctly and its `clock_id = 1` event arrived, so the
protocol was live. But **zero `presented` reports ever came back**. The refresh
estimator needs `PRESENTATION_SAMPLES` = 24 of them before it can answer.

**State the chain precisely — the first version of this section did not.**
Discards block the *measured* refresh, and nothing else. `resolve_pacing` has a
second source it actually *prefers*: a **declared** refresh from
`current_monitor()`. Where one exists, display-sync can engage perfectly well
with discards ongoing. What happened here is the **conjunction**: this compositor
advertises no `wl_output`, so `current_monitor()` is `None` too, and with both
sources absent `refresh_hz` is `None` and display-sync cannot engage.

That distinction matters for anyone reading the counter on another system: a
rising `present_discarded` says **this surface is not being scanned out**. Whether
it also costs display-sync depends on whether a declared refresh is available.
Raised in review on PR #363, in four places at once, by both reviewers.

What arrives instead is `discarded`: composited, never scanned out. Measured on a
backgrounded window, `present_discarded` climbs by ~61 per second — **every
frame** — for the whole session.

#### The counter existed and was read by nobody

`PresentationClock::discarded()` has been there since scanout tracing landed, with
a doc comment, cumulative and correct. Nothing called it. So the entire failure
was invisible: a user whose display-sync silently never engages had no number
anywhere that said why, and neither did this campaign until it tripped over it.

It is now surfaced as `PerfView::present_discarded` and a `present_discarded`
column in the perf log. **A diagnostic that is never surfaced is not a
diagnostic** — that is the whole content of this entry, and it cost five wasted
verification captures to notice.

Two properties to read it correctly. It is **cumulative** over the life of the
presentation clock, so successive rows must be differenced for a rate. And
**zero is not proof of health**: the field reads zero both when nothing was
discarded and when there is no presentation clock at all (non-Wayland, or the
global never bound), because the call site is a `map_or(0, ...)`. Pair it with
`refresh_source` to tell those apart.

#### What this does NOT establish

Two corrections to the hypothesis this started from, both against my own first
reading:

- **It is not "sticky".** The first framing was that display-sync degrades and
  never recovers. `settled` is set **only on success**, so `request_feedback` and
  `poll` keep issuing indefinitely and the regime should engage as soon as 24
  `presented` reports accumulate. Recovery after an occlusion ends is therefore
  expected by construction — **but it has not been tested**, and "expected by
  construction" is exactly the kind of claim this campaign has had to retract
  three times already.
- **It is probably not the maintainer's shudder.** An occluded window is not a
  use case. This matters if a session *starts* occluded, or if a real transient
  occlusion during play leaves the regime wrong for longer than it should. Absent
  evidence of either, it should not be promoted to a cause.

The value delivered is narrower than a fix and worth having anyway: a failure
that was completely silent now reports itself.

#### The capture-validity gate

`perf_log_check.py` now **fails closed** on `present_discarded > 0`, alongside its
existing config-mismatch assertion. An occluded capture does not look broken —
that is the whole problem with it. It produces plausible, well-formed, entirely
misleading numbers, and this campaign spent five verification captures in that
state without noticing.

Three states, deliberately, because two would have been dishonest: `> 0` fails;
`0` with the column present passes as verified; and a capture written **before**
the column existed passes but is reported as *"validity UNKNOWN, not verified"* —
it cannot be proven valid, and saying "window was on screen" of a log that never
measured it would be a small version of exactly the error F14 is about.

A fourth state since v3.0.1. Until then, `0` with the column present was reported
as *"capture VALID — window was on screen throughout"* even when the run had **no
presentation clock** — and the section above says zero cannot carry that claim,
because the counter is written through a `map_or(0, ...)` on the clock. The
checker now reads the header's `measured_refresh_hz`, which is set only from that
clock's answer: when it is `none`, a zero count is reported as *"validity
UNVERIFIED (no presentation clock)"*. The header is written when logging starts,
so a clock that answered later is also reported unverified — an understatement,
never an overclaim. This changes the report line only; pass and fail are as before.

Every pacing conclusion in this document that predates the column therefore
carries an unverifiable assumption: that the window was actually on screen. The
sixteen scanout-bearing captures almost certainly were — they *have* `presented`
reports, which an occluded window cannot produce — but that is an inference, not
a check.

<a id="v233-f17--the-between-session-spread-is-emulation-budget-margin"></a>

### v2.3.3 F17 — the between-session spread is emulation budget margin

F14 left one quantity unexplained and named it the largest open question in this
document: display cadence error varied **0.69-3.08%** in one session and
**8.6-18.9%** in others, *on the same binary pair*, dwarfing anything the A/B was
trying to resolve. This is the answer, and it is not a pacing defect.

#### The result

Across **27 captures** with at least 10 s of steady state, plotting cadence error
against **what fraction of the NTSC frame budget the emulator consumes at p95**
(`cost_p95` / 16.639 ms) separates them completely:

| budget utilisation at p95 | n | cadence error |
| --- | ---: | --- |
| **< 60%** | 17 | 0.00-8.59% |
| **>= 60%** | 10 | 9.02-18.93% |

**Perfect separation — no overlap.** Pearson **r = +0.836**. The good captures
are not merely better, they are *tightly clustered*: `cost_p95` spans
8.955-9.122 ms across sixteen of them, a 0.167 ms band.

`cost` is emulation work measured **after** the mutex is in hand (the v2.3.3 F1
split), so this is not lock contention relabelled. It is the emulator taking
longer to do the same work, against a fixed deadline.

#### Two independent routes to a thin margin

| run-ahead | n | `cost_p50` | = % of budget | tail p95/p50 | cadence error |
| ---: | ---: | ---: | ---: | --- | --- |
| 0 | 3 | 5.652 ms | 34.0% | 2.39-2.97 | 9.02-15.28% |
| 1 | 21 | 8.736 ms | 52.5% | 1.03-1.88 | 0.00-17.66% |
| 2 | 3 | 12.943 ms | 77.8% | 1.04-1.05 | 14.77-18.93% |

- **BASELINE.** Run-ahead multiplies emulation work per produced frame, by
  design. On this host that is 34% of the frame budget at depth 0, 52% at 1, and
  **78% at 2**.
- **TAIL.** Host contention adds a p95 tail on top. The `ra = 0` row shows it
  most clearly: a 34% baseline with a 2.4-3.0x tail still lands over 80%.

Either route reaches the same place, and the cadence error follows the *total*,
not the cause.

#### Why this is causal and not merely correlated

Cost and cadence could in principle share a common cause — a loaded host makes
the emulator slow *and* independently disturbs presentation. **The `ra = 2`
captures separate the two, and they are the decisive evidence in this section.**

Their tail ratio is **1.04-1.05**. That is *evidence against* a large contention
tail, not proof of its absence — a uniform slowdown raises p50 and p95 together
and leaves the ratio flat, so the ratio bounds the *spread* of contention, not
its level. What it does establish is that their elevated cost is **structural**:
three emulated frames per produced frame, by design, not a spike inflicted by the
host. And they still show **14.77-18.93%** cadence error:

| capture | `cost_p50` | % of budget | tail | cadence error |
| --- | ---: | ---: | ---: | ---: |
| `023514` | 12.943 ms | 78% | 1.044 | 18.93% |
| `023655` | 12.928 ms | 78% | 1.054 | 14.77% |
| `023836` | 12.948 ms | 78% | 1.040 | 15.38% |

A *deliberate*, structural cost increase reproduces the full error. That is the
manipulation the observational captures could not provide, and it is why this
section claims causation where F13 could not.

**Scoped precisely:** it shows emulation cost is *sufficient* to produce cadence
error of this size. It does **not** show cost is the only contributor, nor that
pacing contributes nothing — these captures cannot separate a pacing component
riding along with the cost, and no measurement here attempts to.

#### What this means

**The between-session spread was never a property of the pacing code.** It is how
much frame budget was left over, and it moved for two reasons this campaign was
not tracking: which run-ahead depth the capture used, and how loaded the host was
at the time. That also explains why the F13 A/B could not resolve a configuration
difference — it was measuring a ~0.4-point effect inside a source of variance
worth ten points.

**Run-ahead 2 is structurally marginal on this host**: ~12.94 ms of a 16.639 ms
budget, leaving ~3.7 ms for everything else. That is not a bug — run-ahead buys
input latency with CPU time, and this is the price — but it is a real cost that
was not written down, and it is directly relevant to a shudder reported *at
run-ahead 1 and 2*.

#### Limits, stated plainly

- **`ra = 2` is n = 3, from one session.** The mechanism is clear and the tail
  ratios rule out contention, but three captures is three captures.
- This does **not** identify the maintainer's shudder. It explains the spread
  between *these* captures. Whether their host has the same margin is unmeasured.
- The 60% figure is a **separator observed in this data**, not a derived
  threshold. The mechanism (deadline pressure) is continuous; do not read 60% as
  a limit with physical meaning.
- Pre-F16 captures cannot be proven to have had an on-screen window (see F16), so
  each carries that unverifiable assumption.

#### What to do with it

Report budget utilisation where run-ahead is chosen, and treat `cost_p95`
approaching the frame period as the leading indicator it evidently is. The
existing perf gate already tracks `cost_p95`; what it lacked was the comparison
against 16.639 ms that turns it into a margin.

<a id="v233-f19--slim-restore-for-run-ahead-decision-rejected-not-implemented"></a>

### v2.3.3 F19 — slim restore for run-ahead (decision: REJECTED, not implemented)

The proposal: run-ahead, netplay rollback and TAS seek all re-simulate frames
immediately after restoring, so the 245,760-byte framebuffer they restore is
overwritten before anyone sees it. `PPU_SNAPSHOT_SLIM_FLAG` and
`Nes::snapshot_core_into_slim` already omit it — built in F3/F4 for the rewind
ring — and nothing else uses them. Free win, apparently.

**Projected ~110 µs per restore. Measured 6.9 µs.**

| bench | full | slim | saving |
| --- | ---: | ---: | ---: |
| `nes_restore_quiet_flowing_palette` | 122.8 µs | 115.9 µs | **6.9 µs** |
| `nes_restore_quiet_mmc3` | 123.7 µs | 116.2 µs | **7.5 µs** |

Against the 2.802 ms `nes_runahead_budget` increment that is **0.25%** — an
order of magnitude under the project's >3% bar. **Rejected before
implementation.**

*Corrected at v3.0.1:* the `nes_restore_quiet_mmc3` saving was first printed
as 7.4 µs, but the rounded columns subtract to 7.5 µs and the unrounded
criterion means were not recorded (commit `697495c3` gives the same rounded
figures), so the table now shows the difference of what it prints. The 0.25%
conclusion is unchanged either way.

> The first version of this table read 8.4 µs, from a **confounded** probe: it
> booted a fresh `Nes` and ran one frame, while every other bench here uses
> `warmed_nes` (60 frames, rendering enabled, OAM and palette populated). That
> is different serialized content on the two sides of the comparison. Raised in
> review on PR #365, corrected here — the delta *shrank*, so the rejection holds
> and is slightly stronger than first reported.

#### Why the estimate was wrong, which is the part worth keeping

It came from the project's own (correct) statement that the framebuffer is **94%
of the snapshot BYTES**, and that was carried silently into a claim about
**TIME**. 245,760 bytes is ~12-25 µs of memcpy at an ordinary ~10-20 GB/s
(245,760 B / 20 GB/s = 12.3 µs; / 10 GB/s = 24.6 µs), so it could
never have been 94% of a 122 µs restore. The measured share is ~7%. The estimate
was off by 13x.

> **Bytes are not time.** Convert one to the other with a bandwidth figure before
> quoting a projected win.

Cost of getting this wrong, had it not been measured first: a change with a
save-state correctness hazard (after a slim `finish`, the framebuffer holds the
*visible* frame while the state is the *persistent* one, and `Nes::snapshot`
serializes the framebuffer) across three call sites, two of which needed contract
renegotiation — netplay's `gameplay_digest_parts` hashes the framebuffer as a
**desync classifier**, and TAS seek has a test asserting its framebuffer equals
linear replay's. All of that for 0.30%.

#### What it did establish

**Restore costs ~114 µs with no framebuffer at all.** So the 8.3x asymmetry
against `snapshot_core_into` (14.7 µs) is not the big payload — it is per-section
deserialization of the small structures, and the v2.8.0 fast path that halved
snapshot did nothing for it. That is a better-aimed question than the one this
section asked, and it matters on the netplay-rollback and TAS-seek paths where
restore runs many times per second. It does **not** matter for run-ahead: F18
settled that 95% of run-ahead's cost is `run_frame` itself.

The `nes_restore_quiet_slim_*` probe stays in the bench as the evidence.

<a id="v233-f15--the-trigger-is-late-not-the-emulator"></a>

### v2.3.3 F15 — the trigger is late, not the emulator

The produce interval's standard deviation tracks missed presents at **r = 0.937**
(F17's data), so the interval's variance is where the display cadence error comes
from. It has exactly three terms: how regularly the trigger is **sent**, how long
it takes to **arrive**, and how long the frame takes to **make**. Only the third
was measured.

`tick_iv` and `tick_lat` measure the first two, as two independently-ranked
series — never one derived by subtracting the other, per F8. The display tick's
channel payload changed from `()` to a `CLOCK_MONOTONIC` timestamp, which is what
makes a cross-thread hop measurable at all.

**First verified capture** (SMB, `run_ahead = 1`, display-sync /2, window on
screen and confirmed valid by F16's gate, 18 post-warmup rows):

| series | p50 | p95 | p99 |
| --- | ---: | ---: | ---: |
| `tick_lat` — winit→emu hop | **0.033 ms** | **0.043 ms** | **0.050 ms** |
| `tick_iv` — between tick *sends* | 16.289 ms | **24.578 ms** | 28.637 ms |
| `produced` — resulting interval | 16.269 ms | **24.635 ms** | — |

> Correction (v3.0.1): `tick_iv` is differenced on the receiver, between the
> send stamps of successive *delivered* ticks. A tick dropped on the full depth-1
> channel is never seen, so the next interval spans two sends. It equals the
> interval between sends only while `tick_dropped` is 0. Drops were measured at
> 0 (`run_ahead` 2) and 0-1 (`run_ahead` 0) per 45 s capture under "Suspect A",
> so the conclusion below is not affected in practice; the row label is.

#### The result

**The cross-thread hop is 33-50 microseconds.** It is not a contributor, and the
last completely unmeasured step in the produce chain is now measured and
eliminated. One 13.155 ms outlier appears in `tick_lat_max` across 1494 ticks —
a single scheduler hiccup, not a systematic cost.

**`produced` p95 (24.635 ms) matches `tick_iv` p95 (24.578 ms) to within 0.06
ms.** The produce tail is inherited wholesale from the trigger interval. Combined
with `rlock` = 0.000, `tick_timeout` = 0 of 1494, and `cost_p95` = 9.198 ms (55%
of budget, F17's healthy band):

> **The emulator is not late. It is asked late.**

That is the first *positive location* this campaign has produced rather than an
elimination. The remaining defect is in **when the winit thread decides to send
the tick** — `display_produce_due` and the present cadence feeding it — and every
other candidate in the chain is now measured and ruled out.

#### Why it took a working capture to say this

The instrument was written, gated, and mutation-checked hours before it produced
a single real sample: five verification attempts all read 0.000 because the
window was occluded and display-sync never engaged, which is what F16 exists to
detect. Its plumbing was pinned by tests (zero-payload guard, first-tick
suppression, take-clears) that were themselves mutation-checked — but plumbing
tests cannot verify an instrument, only that it lies in none of the ways
anticipated. The numbers above are the verification.

<a id="v233-f18--run-aheads-cost-is-the-frames-and-depth-3-throttles-itself"></a>

### v2.3.3 F18 — run-ahead's cost is the frames, and depth 3 throttles itself

F17 measured run-ahead 2 at ~78% of the frame budget and asked whether that cost
is reducible. It is not: it is emulation work, linear in depth, and the state
handling around it is noise.

**Design.** Sixteen captures, four at each depth, in a **Latin square** — each
depth appears in each round-position exactly once, so run-order drift cannot load
onto any one depth. That is the correction F13 earned: strict alternation
balances the *direction* of a monotone drift but does not buy exchangeability,
and a Latin square does. Every capture was validity-gated first (F16); **16/16
passed**, window on screen, `display-sync /2`, discard rate ≤ 1%.

| requested `ra` | n | `cost_p50` | % budget | `cost_p95` | % budget | throttled |
| ---: | ---: | ---: | ---: | ---: | ---: | --- |
| 0 | 4 | 4.180 ms | 25.1% | 4.404 ms | 26.5% | no |
| 1 | 4 | 8.671 ms | 52.1% | 9.060 ms | 54.5% | no |
| 2 | 4 | 12.884 ms | **77.4%** | 13.385 ms | **80.4%** | no |
| 3 | 4 | 4.276 ms | 25.7% | 4.516 ms | 27.1% | **yes** |

#### The cost is linear in depth, at the core's own frame cost

Per-depth increments: **+4.491 ms** and **+4.213 ms** — equal within 6%, i.e. one
extra `run_frame` each, at the ~4.3 ms the core costs per frame. Together with
F19's measurement that snapshot + restore is ~136 µs, **run-ahead's cost is the
emulated frames and essentially nothing else.** It is the price of the feature,
not overhead around it, and the only way to reduce it is to make the core faster.

This also settles a loose end F18 was explicitly told not to build on. The
earlier increments — read off captures taken in *different sessions* — were
+3.09 ms and +4.20 ms, a 1.1 ms asymmetry that would have been an interesting
finding about run-ahead's cost structure. Controlled, they are +4.49 and +4.21.
**The asymmetry was session artefact**, exactly as suspected, and quoting it
would have sent someone hunting a structure that does not exist.

#### Depth 3 throttles itself — correct behaviour, and it looks like a bug

`ra = 3` measures identically to `ra = 0`. It is not being ignored:
`run_ahead_throttled` reads `true` in every one of its captures while
`run_ahead` still reports the requested 3. `EmuCore::update_runahead_throttle`
engages at **85% of the frame budget** and releases below 40% (hysteresis, so it
cannot oscillate when the cost drops as the extra frames stop). Depth 3 would
cost ~17.2 ms against a 16.639 ms period, so the throttle correctly refuses it
and the frames are not run.

Worth recording because the raw table reads as a defect — a requested depth with
no effect — and it is the opposite: the budget guard doing exactly its job. The
`run_ahead_throttled` column is what distinguishes the two, and any future reader
of a depth sweep needs it.

#### F15 replicates across all four depths

| `ra` | `tick_iv` p95 | `produced` p95 | `tick_lat` p95 |
| ---: | ---: | ---: | ---: |
| 0 | 17.562 ms | 17.572 ms | 0.048 ms |
| 1 | 23.814 ms | 23.782 ms | 0.044 ms |
| 2 | 25.970 ms | 26.063 ms | 0.045 ms |
| 3 | 17.586 ms | 17.581 ms | 0.046 ms |

The produce interval **is** the trigger interval at every depth, and the
cross-thread hop stays at 44-48 µs throughout. F15's conclusion — the emulator is
not late, it is asked late — is a four-condition replication, not a single
capture.

<a id="v233-f21--the-run-ahead-throttle-lower-and-one-step-at-a-time-adopted"></a>

### v2.3.3 F21 — the run-ahead throttle: lower, and one step at a time (ADOPTED)

F18 measured `run_ahead = 2` at 77.4% of the frame budget with **10.7%** of
frames held for the wrong number of refreshes, while the throttle's 0.85 gate had
not fired. That band — harmful but unthrottled — is the defect. Two changes, each
A/B'd, and the first one's result is what produced the second.

#### Threshold 0.85 -> 0.75

Chosen to sit between the two MEASURED points (52.1% healthy / 77.4% harmful),
deliberately not tuned finer since the sweep has no conditions between them.
Four captures per arm at `run_ahead = 2`:

| | captures (% frames wrong) | mean | `cost_p50` |
| --- | --- | ---: | ---: |
| A — 0.85 | 7.87, 8.61, 5.88, 11.94 | 8.57% | 12.7 ms |
| B — 0.75 | 0.69, 0.61, 0.92, 0.69 | **0.73%** | 4.24 ms |

All four pairs favour B, mean −7.85 points, paired **p = 1/16**. **But look at
`cost_p50` = 4.24 ms: that is depth-0 cost.** B did not make depth 2 smoother, it
disabled run-ahead. The user asked for depth 2 and got depth 0 — two frames of
input latency traded for the cadence.

#### Step down, do not zero

The sweep says that trade was unnecessary: depth 1 costs 52.1% of budget and
shows 1.7% wrong. So the throttle now carries `runahead_throttle_steps` — how
many depths it has removed — instead of a bare "is it off" bool. Engage subtracts
**one** step and re-measures on the next median window, so a host that genuinely
cannot afford any depth still converges to 0, without the cliff. Release predicts
the cost of giving back one step using F18's per-frame-linear model
(+4.49 / +4.21 ms per depth, equal within 6%).

Three arms, Latin square so no arm owns a round-position, three captures each:

| arm | % frames wrong | mean | `cost_p50` | depth reached |
| --- | --- | ---: | ---: | ---: |
| A — 0.85 | 9.21, 6.53, 3.56 | 6.43% | 12.707 ms | 2 |
| B — 0.75 all-or-nothing | 1.15, 0.84, 0.61 | 0.87% | 4.258 ms | **0** |
| **C — 0.75 step-down** | 0.76, 0.91, 0.84 | **0.84%** | 8.556 ms | **1** |

**C matches B's cadence and keeps a frame of latency.** The per-pair differences
between C and B are +0.07, +0.23 and −0.39 points — no difference, which is the
point: C's win over B is not cadence, it is that B discarded a depth it did not
need to. `cost_p50` 8.556 ms also matches F18's independently-measured depth-1
cost of 8.671 ms, so C is demonstrably *running* at depth 1 rather than landing
near it by coincidence.

Against the unthrottled default, **6.43% -> 0.84%** of frames held for the wrong
duration.

#### What this is and is not

It is a **budget guard doing its job earlier and more gently**. It is not a fix
for the shudder: `display_produce_due` was measured before any of this and
delivers 98.3% correct holds at the shipped `run_ahead = 1` (F18's sweep), so
there was no pacing-logic defect to fix. What there was is a host that cannot
afford depth 2, and a guard that noticed too late and then over-corrected.

The thresholds are measured on ONE host. 0.75 is a separator between two observed
points, not a derived constant, and a machine with a faster core will sit
differently against it — which is the argument for keeping the guard adaptive
rather than encoding a depth limit.

<a id="v233-f27--the-throttle-was-pacing-itself-against-a-fifth-of-a-window-adopted"></a>

### v2.3.3 F27 — the throttle was pacing itself against a fifth of a window (ADOPTED)

**Decision: ADOPTED.** The run-ahead throttle's oscillation — the one artefact in
this campaign that matches the reported "picture jumps forward and back" — is
fixed, and the mechanism is a stale statistic rather than a bad threshold.

#### The defect

F24 gated the throttle to one depth change per median window. The reasoning was
right; the constant was wrong. It used **120** frames because 120 is the number
of samples the produce-cost ring must hold before it reports a median at all,
and mistook that *minimum-to-report* for the ring's *capacity*. The ring holds
`perf::WINDOW` = **600**.

A p50 sits at index 300 of 600 samples, so 120 frames of turnover cannot move it
— not approximately, not partially. **The gate waited a fifth of a window and
called it one.** That is why F24 measured as no improvement, and why it read as a
refutation of the stale-median theory when it was an under-strength test of it.
Two later theories (a sustained-release requirement, a wider band) died against
the same under-strength gate.

#### The evidence

The per-evaluation log (F26) settled it. Transitions arrive in immediate pairs
sharing a median to three decimal places:

```text
THR check depth=2 steps=0 cost=12.958 engage_band=12.479 engage=true
THR check depth=1 steps=1 cost=12.958 engage_band=12.479 engage=true

THR eval depth=0 steps=2 cost=4.994 per_frame=4.994 pred=9.988 release=true
THR eval depth=1 steps=1 cost=4.994 per_frame=2.497 pred=7.491 release=true
```

The second line of each pair is decided on a measurement of the depth the first
line just left. In the release pair the arithmetic goes visibly wrong in the same
breath: an unchanged 4.994 ms is divided by a depth that has already changed, so
the per-frame cost *halves* without any frame having become cheaper, and each
release makes the next one look safer. That is a mechanism, not a correlation.

#### The fix, and what it measures

The gate is now expressed in terms of the ring it reads, so the two cannot drift
apart again. Three captures, SMB, `run_ahead = 2`, window verified on screen:

| | transitions | engages | releases | % frames wrong |
| --- | ---: | ---: | ---: | ---: |
| before (F22, 3 captures) | 6-7 / 24 s | 3-4 | 2 | — |
| **after (F27, 3 captures)** | **1** | **1** | **0** | **1.31%** |

The single remaining transition is the correct one: the engage at 12.65 ms, over
the 12.48 ms band, after which the state is stable for the rest of the run.

The predicate was never wrong — its input was. At depth 1 the honest median now
reads **8.670 ms**, matching F18's independently measured depth-1 cost of 8.671
ms, predicts 13.005 ms one depth up, and correctly declines to release. Before
F27 the same evaluation read 4.994 ms, a depth-0 measurement, and released.

Display-side, a `run_ahead = 2` configuration now delivers **1.31%** of frames
held for the wrong duration, against F18's measured **10.7%** at depth 2 and
**1.7%** at depth 1 — the throttle is delivering depth-1 display quality from a
depth-2 request, which is what a budget guard is for. `cost_p95` 9.04 ms (54% of
budget) puts it squarely in F17's healthy band.

#### What this does not claim

It fixes the throttle oscillation on this host. It is **not** confirmation that
the maintainer's shudder is gone — that is a subjective report on a different
machine, and the standing rule from F6 applies: the drop counters said "fixed"
once already and were wrong. What can be said is that the one measured artefact
whose signature matches the report no longer occurs.

The 600-frame window is 10 s at NTSC, so an unaffordable host takes one window
per step to converge. The counter is pre-seeded to one full window so the *first*
decision is gated only by the ring having enough samples — there is nothing stale
to wait out at power-on.

<a id="v233-f28--the-engage-arm-computes-instead-of-waiting-adopted-one-arm-rejected"></a>

### v2.3.3 F28 — the engage arm computes instead of waiting (ADOPTED; one arm REJECTED)

**Decision: ADOPTED** for the predictive cascade; **REJECTED** for ring-reset.

F27's window is correct and it introduced a cost: `run_ahead = 3` reaches a
sustainable depth but spends ~12 s over budget getting there, because every step
waits a full 10 s for the median to turn over.

#### Why the obvious asymmetry is wrong

"Engage faster than you release" is the right instinct and the wrong mechanism.
At depth 3 the measured cost is ~17.2 ms, which exceeds the 12.48 ms engage band
at **every** depth — so a gate that merely engaged on less evidence would walk
3 → 2 → 1 → 0 and discard the whole feature. Engaging is only safe on *less
waiting* if it is done on *more information*.

The fix is to stop waiting for the ring and compute the next depth's cost
instead, using the per-frame-linear model F18 measured (+4.491 and +4.213 ms per
depth, equal within 6%) — the same model the release arm has always used. Within
one evaluation, the cascade steps while the PREDICTED cost at the reduced depth
is still over the band: 17.2/4 = 4.3 ms per frame, so depth 2 predicts 12.9
(over) and depth 1 predicts 8.6 (under). It stops at 1. Releasing still demands
a full window and a real measurement, because releasing on a stale median is the
direction that produced the F27 oscillation.

#### The A/B

Three arms, one binary (an env switch, since an earlier A/B in this campaign
compared two binaries that turned out byte-identical), `run_ahead = 3`, Latin
square. Five paired rounds for the two live arms:

| arm | converge | frames wrong | underruns |
|---|---:|---:|---:|
| window — shipped | 12.12 s | 4.82% | 0.60 |
| **predict — adopted** | **2.80 s** | **2.24%** | **0.20** |
| reset — rejected | 4.00 s | 2.02% | **1.00 (3 of 3)** |

**5/5 paired rounds favour `predict` on both convergence and cadence, exact
one-sided sign p = 1/32 = 0.03125** — at the floor for n = 5, which is why five rounds
were run rather than three (three floors at 0.125 and could not have reached
significance whatever it showed).

**`reset`** — clearing the produce-cost ring on every depth change, so the median
is never stale and the gate collapses to the 2 s minimum — converged faster than
the shipped arm and matched `predict` on cadence, but produced **an audio
underrun in every one of its three captures**, against 0.20 and 0.60 for the
other two. Rejected on that alone; the mechanism was not chased further.

#### Verification of the promoted default

The A/B measured `predict` through an env switch; the shipped default must
reproduce it. Two fresh captures at `run_ahead = 3`: converge **3.0 s**, final
depth **1**, two transitions, 1.33% and 0.81% of frames wrong.

At `run_ahead = 1` the change is inert by construction — the diff is **purely
additive (65 insertions, 0 deletions) inside `if engage {`**, and the shipped
default fires **zero** transitions, so the added code never executes. An
interleaved same-session A/B against `main`'s binary was run anyway and could not
resolve anything: `main` itself measured **2.93%** where it had measured 1.35%
earlier the same day, and unchanged code spanned 2.4-6.9% across captures. That
drift is consistent with F17 — cadence error tracks how much frame budget is
left, and the host had been building and capturing continuously for hours. The
no-regression claim therefore rests on the code path not executing, which is
checkable, and not on that measurement, which is not.

<a id="v231-g3--sink-dead-per-dot-derivations-to-their-use-site-decision-rejected-reverted"></a>

### v2.3.1 G3 — sink dead per-dot derivations to their use site (decision: REJECTED, reverted)

The campaign's highest-ranked *code* item, and the same transformation shape as
the adopted v2.3.0 P1. Two sites compute values they then discard:

- `tick_sprite_eval_per_dot` derives `next_line` and `sprite_height` on entry,
  but the `match self.dot` consumes them only in the `65..=256` arm — dead on
  dots 0, 1..=64 and 257..=340, i.e. **149 of 341 dots**.
- `tick_oam_bus` derives `sprite_height` and `scan` above the `cycle < 65`
  secondary-OAM-clear path that discards both — dead across a quarter of every
  visible line. (v2.3.0 P1 had already moved the `cycle == 0` return above them.)

Both were sunk to their single point of use — in the sprite-eval case, inside the
`if !self.sprite_eval_done` guard, tighter than the match arm. All inputs are
pure reads of `scanline` / `region` / `ctrl`, so byte-identical by construction.

**Correctness verified before measuring:** AccuracyCoin **100.00% over 141
assigned tests**, `visual_regression` 9/9 (golden framebuffers — the direct
byte-identity evidence), full `--features test-roms` workspace suite green,
clippy clean at `-D warnings`.

**Two independent A/B runs, and the order-bias control is the story:**

| workload | run 1 candidate | run 2 candidate |
| --- | ---: | ---: |
| `nestest` | −0.56% (p = 0.00) | −0.05% (p = 0.84) |
| `flowing_palette` | +0.20% (p = 0.33) | −0.17% (p = 0.17) |
| `nestest_fast` *(shipped)* | −0.03% (p = 0.91) | −0.14% (p = 0.48) |
| `flowing_palette_fast` *(shipped)* | −0.01% (p = 0.95) | +0.01% (p = 0.96) |

Run 1's `nestest` −0.56% at p = 0.00 looks like a small real win. It is not, and
the A/B/A control proves it directly rather than by argument: **run 2's control —
the reference benched against itself, with no code difference whatsoever —
reported `nestest` at −0.59%, p = 0.00.** The drift and the "effect" are the same
size, on the same workload, at the same significance. Run 1's control had already
flagged a −0.39% (p = 0.03) drift on `nestest_fast`.

**Rejected and reverted.** Both shipped `_fast` variants are flat across both
runs (p ≥ 0.48, intervals straddling zero).

**Why it does nothing — the generalizable finding.** LLVM already sinks pure,
side-effect-free computations past branches that do not use them. At
`opt-level = 3` with fat LTO, writing the sink by hand tells codegen nothing it
had not already worked out. The source change made explicit what the optimizer
was doing anyway.

This reframes **v2.3.0 P1**, which bundled an `#[inline]` with a hoist of exactly
this shape and measured −5.13%. The two were never separated. G3 is evidence that
the hoist half contributes ~nothing, which points at the `#[inline]` — a change
to the *inliner's cost model*, something LLVM cannot infer — as the actual source
of that win. Recorded as a hypothesis, not a conclusion: it was not re-measured
in isolation.

Both sites keep a comment marking the attempt so it is not re-tried.

<a id="v231-g2--ppu-field-layout-decision-rejected--and-it-exposed-a-harness-bug"></a>

### v2.3.1 G2 — `Ppu` field layout (decision: REJECTED — and it exposed a harness bug)

The campaign item asked to reorder `Ppu`'s 114 fields by access frequency,
noting the ~15 hot ones are "scattered, with a 2 KiB `rgba_lut` sitting between
the palette state and the framebuffer pointer", and called it "pure reordering —
byte-identical by construction".

**The premise is void.** `Ppu` is `#[repr(Rust)]`, so declaration order does not
determine memory layout; rustc is free to reorder and does. Probed offsets:

```text
 488  rgba_lut (2048 B)  … ends 2536
2570  v      2574  dot    2576  scanline   2578  bg_shift_lo
2580  bg_shift_hi        2582  at_shift_lo 2584  at_shift_hi
2586  flags_cached_scanline          <- 17 bytes, one cache line
2828  x
```

rustc sorts by alignment, which packs every hot `u16`/`i16` scalar contiguously
into a single cache line and puts the 2 KiB LUT *before* the whole hot cluster —
the opposite of what the item describes. Source reordering cannot move any of it.

Measured anyway, in the only form that can change layout — `#[repr(C)]`, which
forces declaration order — plus a variant moving the 256-byte `oam_decay_cycles`
(dead unless OAM decay is enabled, default-off) out from between the scroll
registers and the per-dot render state:

| run | candidate | result |
| --- | --- | --- |
| 1 | `repr(C)` | −1.84% … −2.75%, **p = 0.00 on all four** |
| 2 | `repr(C)` + cold field moved to end | no change on 3 of 4 (p ≥ 0.31) |
| 3 | `repr(C)` again | **no change on all four** (p ≥ 0.11) |

**Run 1 was wrong, and run 3 is why.** The same candidate that produced a
textbook −2% at p = 0.00 on every workload produced nothing on re-measurement.
Nothing about the code changed between them.

**Root cause — a systematic bias in `ab_check.sh`, now fixed.** The reference was
always benched FIRST and the candidate SECOND. Anything that makes the host
monotonically faster over the life of a run — page-cache warming, governor
ramping, a background job finishing, boost/thermal settling — is therefore
indistinguishable from "the candidate is faster". Run 1 followed a period of
heavy local activity (test runs, `perf record`, worktree builds); the machine was
still settling while the reference was measured and had settled by the candidate.

The fix is an **A/B/A order-bias control**: the reference is now re-benched a
third time, last, against its own first run. Whatever that reports is pure
position-in-the-run drift and is the noise floor the candidate must be read
against. The script also now states that a single run is not a result and that
anything under ~5% needs an independent second run — with this experiment as the
cautionary example.

**Item rejected.** No reproducible effect from any layout change tried. That is
also the physically sensible answer: `Ppu` is ~2,856 bytes and stays L1-resident
across a frame, so field layout has little left to buy. Layout is not where this
emulator's remaining time is.

<a id="v231-g1--idle-line-fast-path-re-measured-decision-rejected-again-stays-default-off"></a>

### v2.3.1 G1 — idle-line fast path, re-measured (decision: REJECTED again, stays default-OFF)

The v2.3.x campaign predicted the default-OFF `ppu-idle-line-fast` path
(§P2, max −1.55%, below the bar) "becomes worthwhile if per-dot dispatch gets
cheaper", and v2.3.0 P1 made per-dot dispatch cheaper by −5.13%. Re-measured on
that basis. Criterion change analysis, host CPU-pinned (`taskset -c 2-5`),
2 s warm-up / 10 s measurement, feature-OFF baseline vs feature-ON:

| bench | change | p | verdict |
| --- | ---: | ---: | --- |
| `nes_run_frame_nestest` | −0.94% | 0.00 | small win |
| `nes_run_frame_flowing_palette` | **+0.98%** | 0.02 | small **regression** |
| `nes_run_frame_nestest_fast` | −0.36% | 0.29 | no change |
| `nes_run_frame_flowing_palette_fast` | +0.84% | 0.06 | no change |

**Rejected.** Nothing approaches the >3% bar, the two workloads disagree in
sign, and — decisively — **both `_fast` variants report no change, and those are
the shipped configuration** (`fast_dotloop` became the default in v2.2.3). The
feature stays implemented and default-OFF on exactly the terms §P2 set.

Worth recording that this re-measurement **disagrees in sign with §P2** on
`flowing_palette` (−1.31% then, +0.98% now). Neither is wrong so much as both are
inside the noise for an effect this size. The consistent finding across two
independent sessions is that the idle-line path moves the shipped configuration
by less than ±1.5%, with an unstable sign — which is what "does not clear the
bar" means in practice.

**Method note, which cost a wrong intermediate conclusion.** The first pass
adjudicated this from point-estimate ratios plus the v2.3.1 contention heuristic
(host contended when `3 × robustCV` exceeds the effect being tested). That
heuristic is correct for the CI *regression* gate, where the question is whether
one delta could be noise — but it is the wrong statistic for an adoption
decision taken from 100-sample means, where the relevant quantity is the
confidence interval and the standard error falls as `CV / √n` (≈0.2% here, not
2%). Applied to an adoption decision it demanded a quiet host that no desktop
provides and would have refused every verdict in this campaign.

**Adoption decisions are adjudicated by criterion's `--baseline` change analysis
(change interval + p-value), as §P2/§P3/§P4 already did.** The v2.3.1 gate keeps
its 3×CV rule for the job it was built for. Two different questions, two
different statistics; conflating them is what produced the wrong first read.

<a id="v230-p1--per-dot-sprite-eval--oam-bus-call-cost-decision-adopted"></a>

### v2.3.0 P1 — per-dot sprite-eval / OAM-bus call cost (decision: ADOPTED)

The v2.3.0 frontend-stutter investigation re-profiled the core on a quiet machine
(2% outliers, vs 39% on the first noisy attempt — a reminder that a contended
machine invalidates the baseline before it invalidates the conclusion). Excluding
~17% of samples belonging to criterion's own harness (rayon plumbing, `libm exp`,
its sorts), self-time split **PPU ~53% / CPU+bus ~39%**, with two per-dot helpers
outside every previously-examined lever: `tick_sprite_eval_per_dot` **4.45%** and
`tick_oam_bus` **3.22%**.

`perf annotate` (the same instrument that redirected P4) found the actual cost was
not the state machines themselves:

- In `tick_sprite_eval_per_dot` the two hottest instructions in the whole body were
  its own `push %rax` (5.35%) and `ret` (5.41%) — **pure call overhead**. It is
  invoked once per *eligible* dot from the fast dot path — visible dots 1..=256
  with rendering enabled, up to 61,440/frame (not all 89,342: idle lines and
  rendering-disabled paths bypass it) — and LLVM had
  declined to inline it.
- `tick_oam_bus` derived `sprite_height` (a `PpuCtrl` test) and the y-test
  reference `scan` **before** its dot-0 early-out, computing and discarding both.

Two byte-identical changes: add `#[inline]` to `tick_sprite_eval_per_dot`, and
hoist the `cycle == 0` early-out above the two derivations in `tick_oam_bus`.

| Workload | before | after | change (95% CI, p) |
|---|---|---|---|
| `nes_run_frame_nestest_fast` | 3.8987 ms | **3.7830 ms** | **−5.13%** (−5.60…−4.60, p = 0.00) |
| `nes_run_frame_flowing_palette_fast` | 2.7314 ms | **2.6354 ms** | **−3.51%** (−3.93…−3.10, p = 0.00) |

Both clear the **>3%** adoption bar on both workloads. Byte-identity verified:
AccuracyCoin **141/141** (the exact-count gate), nestest golden **0-diff**, and
`rustynes-ppu` unit tests 91/91. **Adopted.**

Note what this does *not* change: the core is still ~3.8 ms, not the aspirational
≤ 2 ms (see §Targets). The remaining bulk is work the accuracy model requires, and
the levers below were already measured and rejected.

<a id="v223-p4--every-cycle-bus-cost-cpu_clock-decision-no-change-adopted"></a>

### v2.2.3 P4 — every-cycle bus cost `cpu_clock` (decision: no change adopted)

`<LockstepBus as Bus>::cpu_clock` is the second-hottest function at **22.43%**
of frame self-time. The v2.0.0 substrate calls it once per CPU cycle and it
unconditionally runs `drain_dma(None)`, `ppu.on_cpu_cycle()`, and
`apu_advance_one()`; only `mapper.notify_cpu_cycle()` is capability-gated.
The plan proposed an idle/capability early-out mirroring that gate.

**`perf annotate` redirected the whole investigation.** The hot instructions
inside `cpu_clock` are not bus bookkeeping — they are *floating point*:

```text
6.57%  vaddss  %xmm0,%xmm3,%xmm0
4.97%  vaddss  0x4144(%rbx,%rax,4),%xmm2,%xmm0
3.63%  vsubss  0x407c(%rbx),%xmm1,%xmm0
3.37%  vmulss  0x4494(%rbx),%xmm0,%xmm0
3.27%  vminss  %xmm0,%xmm1,%xmm1
```

That is the APU, inlined through `apu_advance_one`: the non-linear mixer's two
table lookups, then `Blip::add_sample`'s finite-check / clamp / delta, then the
phase advance. The DMA and PPU hooks the plan suspected are not the cost.

**Both textbook optimizations are already implemented.** The per-channel UI gain
already short-circuits at unity (`if g == 1.0 { v }` in `scale`), so the default
build performs no gain arithmetic; and the FIR scatter is already guarded by
`if delta != 0.0`, so a cycle whose mixed output is unchanged already skips the
32-tap band-limited scatter. What remains per cycle is genuinely structural: you
cannot know the delta is zero without computing the sample, and the phase
advance **is** the output-sample clock, which must run on every CPU cycle.

**A confounded probe, recorded because the trap is reusable.** The first attempt
stubbed `mixed` to a constant and measured a 6.9-7.9% saving — apparently a huge
win. It was an artifact: with `mixed` constant, LLVM proves `delta == 0.0` and
deletes the entire FIR scatter, so the probe measured *band-limited synthesis*,
not the mixer. Any probe that alters the value flowing into `add_sample` is
measuring the synthesis path, whatever it looks like it is measuring. (Same
class of error as the P2 contaminated A/B.)

**The clean measurement.** Add a SECOND, `black_box`ed mixer evaluation whose
result is discarded, leaving the value into `add_sample` — and therefore the FIR
— completely untouched. The delta is then exactly one mixer evaluation plus its
five `output()` reads:

| build | wall clock (900 frames, 3 runs) | delta |
|---|---|---|
| baseline | 20.35 / 19.21 / 19.16 s | — |
| + one discarded mixer call | 19.58 / 19.54 / 19.59 s | **+1.9%** |

So the mixer and its channel reads cost **≤1.9%** of frame time. That is the
hard ceiling on the one remaining lever — caching the mixed sample across cycles
whose channel outputs are unchanged — and it would be realised only by a cache
that never misses, before paying for the change-detection compare itself. It
also needs new per-instance state, which under the v2.2.3 schema audit
(`snapshot_schema_audit.rs`) is a save-state schema decision rather than a local
optimization.

**Below the 3% bar. No change adopted, nothing reverted** (the probes were
throwaway). `cpu_clock` stays 22.43% because that 22.43% is the APU doing the
work the accuracy model requires.

<a id="v223-p3--emit_pixel-bounds-check-elision-decision-rejected-reverted"></a>

### v2.2.3 P3 — `emit_pixel` bounds-check elision (decision: REJECTED, reverted)

`Ppu::emit_pixel` is the third-hottest function in the emulator: **9.38% of
frame self-time** in a fresh `perf record --call-graph=dwarf -F 999` over the
committed 7-ROM PGO training corpus (`tick` 29.85%, `cpu_clock` 22.43%). It had
never appeared in this document's hot-path table.

**The hypothesis, from `perf annotate` rather than from reading the source.**
The hottest instructions were not the pixel math. They clustered at the *stores*:

```text
5.37%  mov  %esi,(%rdx,%rax,1)      <- the framebuffer store
5.33%  mov  0x1e8(%rdi,%rcx,4),%esi <- the rgba_lut load
3.13%  mov  0x40(%rdi),%rdx         <- reload the buffer base pointer
2.70%  lea  (%rsi,%r8,4),%rax       }
2.15%  mov  0x38(%rdi),%rdx         } bounds-check machinery
2.09%  cmp  %rdx,%rsi               }
```

`framebuffer: Box<[u8]>` and `index_framebuffer: Box<[u16]>` carry a **runtime**
length, so the optimiser cannot prove either index in range and emits a bounds
check plus a panic path for **every pixel** — 61,440 pixels per frame, twice
each. The BG-shifter block by contrast was already auto-vectorised
(`vpbroadcastw` / `vpand` / `vpcmpeqw` / `vmovmskps`) and is not the problem.

**The candidate.** Change both fields to fixed-size boxed arrays
(`Box<[u8; FRAMEBUFFER_LEN]>`, `Box<[u16; FRAMEBUFFER_PIXELS]>`) so the length
becomes a compile-time constant, and clamp the pixel index once with a
branchless `.min(FRAMEBUFFER_PIXELS - 1)` so the optimiser can discharge both
checks. The clamp can never bind — `emit_pixel` is only reached for a visible
dot (1..=256) on a visible scanline (0..=239) — so it is byte-identical, with a
`debug_assert!` pinning the invariant. Public surface unchanged (`framebuffer()`
still returns `&[u8]`).

**Measured: it makes the shipped default SLOWER.** Same-runner Criterion A/B, a
`git worktree` at HEAD benched against the working tree through one shared
target dir:

| workload | change | p | verdict |
|---|---|---|---|
| `nes_run_frame_nestest` (exact path) | −3.10% | 0.09 | no change — CI spans zero |
| `nes_run_frame_flowing_palette` (exact) | +0.06% | 0.83 | no change |
| **`nes_run_frame_nestest_fast`** | **+4.32%** | **0.00** | **regressed** |
| **`nes_run_frame_flowing_palette_fast`** | **+3.35%** | **0.02** | **regressed** |

The two `_fast` rows are the ones that matter: P1 promoted the fast dot path to
the **default**, so those are the shipped configuration. Both regressed
significantly. The only favourable number, −3.10% on the now-non-default exact
path, is not statistically significant.

**Reverted in full.** Two lessons worth keeping. First, `perf`'s self-time
*percentage* is not a verdict: after the change `emit_pixel` measured **10.26%**,
*higher* than the 9.38% before — a share, not a duration, and the program around
it had changed. Only the wall-clock A/B settles it. Second, removing a bounds
check is not free: the check was almost perfectly predicted, whereas the `cmov`
that replaces it sits on the store's address dependency chain, and narrowing
`Box<[T]>` to `Box<[T; N]>` shrinks `Ppu` and perturbs inlining and layout
decisions across the whole hot loop. The theoretically-cheaper code lost.

**What is left on the table.** The store cluster is real and still unaddressed;
what has been ruled out is *this* way of attacking it. A structural change —
making the framebuffer per-pixel (`[[u8; 4]]`) so the RGBA write and the
index write share one index and one check — is the untried option, but it
changes a public type consumed by the frontend, libretro, mobile and the tests,
so it is a deliberate API decision rather than a micro-optimization.

<a id="v223-p2--specialized-idle-line-dot-path-decision-implemented-gated-off"></a>

### v2.2.3 P2 — specialized idle-line dot path (decision: implemented, gated OFF)

A1 covers visible dots `1..=256` — 61,440 of the 89,342 NTSC dots (68.8%). The
other **27,902 (31.2%)** still walk the full general per-dot body, and the four
parts sum exactly: the non-`1..=256` dots of the 240 visible lines — dot 0 plus
257..=340, so 85 × 240 = **20,400**; post-render line 240 — **341**; vblank
lines 241..=260 — 20 × 341 = **6,820**; and pre-render line 261 — **341**.
(20,400 + 341 + 6,820 + 341 = 27,902 = 89,342 − 61,440.) P2
attacked the cheapest slice to prove correct: the **idle line** — post-render
line 240 plus every vblank line except the VBL-set line 241, 20 of 262 lines.

**Why it looked promising.** On an idle line the general body provably reduces
to three assignments; every other branch is gated on `render_line`, `visible`,
`pre_render`, `scanline == vblank_start_line()`, or a disturbance countdown.
So ~30 predicates were being evaluated to perform three stores.

**Implementation.** `Ppu::tick_idle_line_fast` behind a guard requiring a warm
classification cache (new derived `cached_idle_line` flag), plus all three
sub-dot countdowns idle. Byte-identical by construction on A1's terms, and
pinned by `fast_dotloop_diff` — extended here with
`idle_line_fast_path_matches_exact_under_vblank_io`, which drives a
purpose-built NROM that hammers `$2000`/`$2001`/`$2006`/`$2007` for the length
of vblank so the guard's fall-through arms are *exercised* rather than assumed
(vblank is when real software does its PPU I/O, so this is the case that
matters).

**Measured — same-session Criterion A/B, feature-off vs feature-on**, noise
floor ±0.7% (established by re-running an identical configuration against its
own baseline: all four workloads `p > 0.05`):

| Workload | Δ | |
|---|---|---|
| `nes_run_frame_nestest` | +0.16% | p = 0.23, no change |
| `nes_run_frame_nestest_fast` | +0.41% | p = 0.01, marginally worse |
| `nes_run_frame_flowing_palette` | **−1.31%** | small win |
| `nes_run_frame_flowing_palette_fast` | **−1.55%** | small win |

A ~1.5% win only on **rendering-disabled** content, neutral-to-slightly-negative
on the rendering-heavy case that dominates real play. The guard runs on every dot
A1's guard does not already claim — ~28k per frame, and all 89k when rendering is
off, which is exactly why the rendering-disabled demo is where it pays — to save
work on 6,820 idle dots whose general path was already short-circuiting on a
cached bool. The two roughly cancel.

**Decision: implemented, byte-identity proven, shipped OFF behind the
`ppu-idle-line-fast` cargo feature.** It does not clear the >3% bar, so it does
not displace the default — the same outcome the A2 SIMD blitter got, for the same
reason. It is **compile-time** rather than a runtime knob precisely because the
cost *is* the per-dot guard: a runtime flag would still pay it when disabled. With
the feature off the field, the guard, and the handler are all absent, so the
default build is unchanged.

> **Methodology trap — worth not repeating.** The first A/B reported P2 as a
> **+2% to +7.3% regression** and nearly got it deleted. That measurement was
> contaminated: the "off" baseline was produced by short-circuiting the guard with
> `if false && …` while leaving the new `cached_idle_line` field in the struct. The
> field changed `Ppu`'s layout, and the layout — not the guard — moved
> `flowing_palette` by ~3%. Only a genuine feature-off build (field absent)
> compares like with like. **When A/B-ing a change that adds a struct field, the
> baseline must not carry the field**; a `cfg` gate is the honest scaffold, an
> `if false` is not.
>
> **Also learned:** the three assignments in `tick_idle_line_fast` are, given the
> guard, provably redundant — deleting any one leaves the entire differential
> suite green (verified). They are kept anyway: "same assignments, same order" is
> checkable by reading twenty lines, whereas "these stores are dead" is a
> reachability argument that must be re-derived whenever the guard moves. Note the
> corollary for anyone extending this — a negative control that deletes a *dead*
> store proves nothing. The control that actually discriminates is one that breaks
> the *classification* (treating line 241 as idle makes all four differential
> tests fail, including the new torture case).

<a id="v140-workstream-f--measure-first-micro-opt-pass-core"></a>

### v1.4.0 Workstream F — measure-first micro-opt pass (core)

All changes are zero-behavior / zero-synthesis: bit-identical framebuffer +
audio, AccuracyCoin 100% (139/139) held, the visual `visual_regression` golden
and the APU oracle (`apu_mixer` / `apu_test`) stayed byte-identical with no
snapshot re-baseline. Baseline captured with
`cargo bench -p rustynes-core --bench full_frame -- --save-baseline v1.4.0-pre`
on the `nestest` (near-idle menu) + `flowing_palette` (rendering-heavy,
full-BG-every-frame) inputs; the headline number is the rendering path.

- **F1 — PPU scanline-stable flag cache + hot-helper inlining**
  (`crates/rustynes-ppu/src/ppu.rs`). The `visible` / `pre_render` /
  `render_line` classifications are pure functions of `self.scanline` +
  `self.region`, yet the per-dot `tick` recomputed them (last-visible-line +
  prerender-line compares, ~7 branches) on all 89,342 dots/frame. They are now
  computed once when the scanline changes — detected via a
  `flags_cached_scanline` sentinel — and read from `cached_visible` /
  `cached_pre_render` / `cached_render_line` on every other dot. The cache is
  pure derived state (NOT part of the PPU save-state snapshot) and self-heals on
  reset / restore (the sentinel starts at `i16::MIN`, forcing a recompute on the
  first tick). The mid-scanline-mutable `$2001` rendering gates
  (`rendering` / `rendering_gate` / `bg_reload_render`) are deliberately NOT
  cached — they can change mid-scanline, so caching them would be observable.
  The six hot pixel-fetch / shift-register helpers (`fetch_nt` / `fetch_at` /
  `fetch_bg_lo` / `fetch_bg_hi` / `reload_bg_shift_regs` /
  `prefetch_shift_bg_regs`) are marked `#[inline]`. The v2.8.0 BLEP delta-ring
  loop (`crates/rustynes-apu/src/blip.rs`) was re-verified as still split into
  two contiguous SAXPY runs (auto-vectorizes; no change needed).
- **F2 — MMC5 `cpu_read` hot-path short-circuit**
  (`crates/rustynes-mappers/src/m005_mmc5.rs`). PRG-ROM/RAM fetches at
  `$8000-$FFFF` dominate `cpu_read` (every opcode + operand fetch on an MMC5
  cart), while the register / ExRAM arms only fire on explicit `$5xxx`
  accesses. An early `if addr >= 0x8000 { return self.read_prg_window(addr); }`
  short-circuits the common case before the `$5xxx` range match —
  byte-identical to the `0x8000..=0xFFFF` arm it bypasses.

Measured `full_frame` deltas vs. `v1.4.0-pre` (criterion, two runs):
**`flowing_palette` −7.6% to −8.7%** (2.354 ms → ~2.16 ms), the rendering-heavy
path these opts target; **`nestest` within the noise threshold** (the near-idle
menu barely exercises the BG-fetch pipeline, so there is little to gain and the
result floats inside criterion's noise band). Net: the rendering path is
meaningfully faster and the idle path is neutral.

Dropped (kept out — no clear neutral win / determinism risk): the F2 BLEP
phase-row index cache (the row index genuinely depends on the per-sample phase,
so there is no cast to elide without reordering the `f64`→`f32`→`i32`
quantization, risking byte-identity); the F3 `parse()` mapper-id reorder (the
arms are already ascending 0/1/2/3/4-first and an integer `match` compiles to a
jump table regardless of source order); the F3 bus controller-strobe gate +
`mapper_caps.cpu_cycle_hook` (both already gated behind active flags); the F3
DMA get/put enum unification (a larger refactor with no clear neutral win).

<a id="v170-forge-workstream-h7--tier-1-perf-measure-first-no-change-adopted"></a>

### v1.7.0 "Forge" Workstream H7 — tier-1 perf (measure-first): no change adopted

H7 named two candidate micro-opts from `to-dos/archive/plans/research/v1.7.0-detail-performance.md`
(T1.2 / T1.3). The contract is the standing one: adopt only on a **>3% Criterion-stable +
byte-identical** bar. Both were measured against fresh baselines (`full_frame` on
`nestest` + `flowing_palette`; `spectral` on `blip_square_wave` + `blip_silence`) and
**neither cleared the bar — nothing was adopted.** Findings:

- **T1.2 — unified-DMA cycle fast-path.** The research premise (that
  `unified_dma_cycle` "runs unconditionally every CPU cycle") does not hold for this
  codebase: the per-cycle dispatch already sits behind a `while bus.unified_dma_pending()`
  floor in `Cpu::read1` / `idle_tick`, and `unified_dma_pending()` itself leads with the
  `pending_dmc_dma` bool short-circuit, so a no-DMA cycle already costs only three
  bool-field reads and the heavy `unified_dma_cycle_impl` is out-of-line (cold). The
  release profile is `lto = "fat"` + `codegen-units = 1`, so the gate is already inlined
  across the crate boundary at the LTO stage. An explicit `#[inline]` on
  `unified_dma_pending` measured **"no change in performance detected"** on both
  `full_frame` benches (point estimates straddling zero, p > 0.05), as fat-LTO predicts.
  **REJECTED** — not byte-identity (the change was byte-identical) but the >3% bar.
- **T1.3 — BLEP phase-row cache.** This is the same optimization the v1.4.0 F2 pass
  already evaluated and dropped (see above). It cannot win here for two compounding
  reasons: (a) `Kernel::row()` is only called on signal **edges** (`if delta != 0.0`), not
  per sample — the `blip_silence` bench (zero edges) is within noise of `blip_square_wave`,
  so the row lookup is not the hot cost; the per-sample cost is the `phase += step`
  accumulate + the integrate/emit/`filter.process` loop, which a phase-row cache does not
  touch. (b) The kernel uses `PHASES = 256` and the NTSC step is
  `44100 / 1_789_773 ≈ 0.0246`, so the quantized phase bucket advances **~6.3 rows per
  sample** — consecutive `row()` calls essentially never share a bucket, giving a
  cache hit-rate near zero. A guarded `(bucket -> row_index)` cache (byte-identical by
  construction — same bucket maps to the same index maps to the same coeffs, and the APU
  determinism test passed) showed no stable win; under measurement it only added a branch.
  **REJECTED** — byte-identical, but < 3% (and structurally a non-win).

Measurement note for any follow-up: the bench host (20 logical cores, `powersave`
governor, turbo on) carries a large run-to-run variance — even pinned (`taskset`) the
`full_frame` benches floated ±~4% same-binary, i.e. the noise floor sits at the adoption
bar, so a sub-4% win is not Criterion-stably provable on this hardware. The PGO/BOLT gate
(`pgo.yml`) remains the project's authoritative >3%-Criterion + byte-identical promotion
path; H7 leaves it unexercised because there was no candidate to promote.

<a id="v150-lens-workstream-h--frontend-pacing--audio-sync-pass"></a>

### v1.5.0 "Lens" Workstream H — frontend pacing & audio-sync pass

Source data: a real high-refresh capture
(`perf-logs/perf-Super_Mario_Bros_nes-20260616-231215.csv`; 143.975 Hz display,
`auto`→`wallclock` pacing, Mailbox, run-ahead = 1, rewind on). The baseline is
reassuring — raw frame `cost_mean ≈ 8.5 ms` / `p99 ≈ 9.2 ms` / `max ≈ 10.2 ms`
vs. the 16.639 ms NTSC budget (~51%), so the v1.4.0 core perf pass holds and the
**core synthesis is not the bottleneck**. Every measured problem was in the
**frontend pacing/present/audio layer** (determinism-safe — pacing lives in the
frontend by contract): recurring 50–128 ms produce stalls (`produced_max`) with
climbing `catchup_bursts` (9→62) + `snap_forwards` (3→12) while cost stayed flat
(⇒ blocking/scheduling, not compute); audio `underruns` 3→12 with
`audio_queued_ms` oscillating 68–91 ms around the 60 ms target; and a blind
`gpu_ms`. This pass is measure-first and keeps the determinism contract
(AccuracyCoin 100% (139/139) + visual golden + APU oracle byte-identical after
the changes).

- **H1 — decoupled triple-buffer framebuffer handoff** (`present_buffer.rs`).
  The present (winit) thread formerly copied the 240 KiB framebuffer out of
  `EmuCore::present_fb` **under the emu mutex**, serializing the present against
  the dedicated emu thread's whole `produce_one_frame` (~8.5 ms) — so on a 144 Hz
  panel the present could block up to a full produce (the flat-cost /
  spiky-`produced_max` signature). The copy moved onto a triple buffer guarded by
  a small dedicated mutex held only for the brief copy: the emu thread publishes
  each produced frame while it already holds the emu lock; the common present path
  (no NTSC composite-rt index buffer, no HD-pack) takes the freshest frame without
  ever blocking on produce. Native + `emu-thread` only; the synchronous
  (`--no-default-features`) and wasm single-threaded paths keep the prior locked
  copy. Pure presentation-path change — the bytes published are exactly
  `nes.framebuffer()`; a concurrent producer/consumer unit test guards against
  torn frames.
- **H2 — pacer stall phase-break.** The hybrid sleep-then-spin wall-clock pacer
  (`block_until_native`: sleep to within `SPIN_MARGIN`, then busy-spin) and the
  `MAX_CATCHUP_FRAMES = 3` cap + snap-forward already existed; the 50–128 ms
  spikes were individual OS deschedules (the code already cites 10–40 ms
  descheduling and elevates the emu thread's priority to mitigate it), not runaway
  catch-up. So H2 keeps the interval rings honest rather than re-paving the pacer:
  when the gap since the last scheduled frame already exceeds the catch-up window,
  the produced/presented interval phase is broken **before** the gap is recorded,
  so one transient stall no longer dominates `produced_max` / reads as sustained
  judder. Perf-ring bookkeeping only — no pacing-behavior or determinism change.
- **H3 — reuse the rewind keyframe-cache allocation** (see the
  Performance-pass section's H3 entry above; `rustynes-core`, bit-identical).
- **H4 — audio DRC + buffer tuning.** Widened `MAX_DRC_DELTA` from the ±0.5%
  Near/RetroArch default to **±1%** (~17 cents, far below audibility): the narrow
  band could not drain a catch-up-burst over-fill (a 30 ms excess took ~10 s to
  drain at ±0.5%, so the servo perpetually lagged and eventually underran), and
  ±1% roughly doubles the drain rate so the queue tracks the target. Plus a
  one-time **+20 ms latency-target bump on high-refresh panels** (> 75 Hz, capped
  by the 250 ms clamp, never below the user's configured floor) for ring headroom
  against the larger bursts. The resampler stage changes audio *timing* only — the
  core's emitted samples (the determinism + audio-oracle contract) are untouched.
- **H5 — GPU pass timing on by default.** The `gpu-timing` feature (the
  `TIMESTAMP_QUERY`-bracketed encoder timer with async 3-deep readback) is now in
  the default native feature set, so the shipped Performance panel + perf log
  report a real `gpu_ms` instead of a blank `-`. Timestamp queries are a pure side
  channel (requested only when the adapter offers the feature; degrading to `None`
  otherwise), so the presented image is byte-identical with the feature on/off and
  the wasm builds (gated out) are unchanged. The panel's pacer-anomaly readout also
  surfaces the worst recent present gap (`presented.max_ms`).
- **H6 — high-refresh present-aligned cadence — DROPPED (measure-first).** A
  present-aligned-to-production cadence under Mailbox to smooth the 60-on-144 beat
  carries documented pacing-regression risk (`docs/frontend.md`: the deeper beat
  mitigation "needs on-device validation across real refresh rates") and has **no
  headless measurement path**, so it can't be validated under the measure-first
  rule in this environment. H1 already removes the present-blocking that amplified
  the beat, and the `presented_dups` / `produced_dropped` beat counters remain the
  diagnostic for whether the work is later warranted. Not implemented.
- **H7 — perf-log regression gate.** `scripts/perf/perf_capture.sh` drives a
  bounded windowed capture with perf logging auto-enabled (the new
  `RUSTYNES_PERF_LOG` env hook), and `scripts/perf/perf_log_check.py` parses the
  CSV and asserts `underruns` / `produced_max` / `catchup_bursts` / `snap_forwards`
  stay within bounds — turning them into a tracked, repeatable signal. Pacing /
  audio behavior only exists with the real winit present loop + cpal stream (no
  headless path — the same reason the v1.2.0 F1/F3 items are maintainer-manual), so
  the capture skips cleanly on a headless host (exit 0) and is run locally /
  on-display by the maintainer, mirroring the bench ceiling's deliberately
  non-flaky philosophy. The checker looks columns up by name, so it tracks
  `perf_log.rs::columns()` as it grows (the H8 parity guarantee). It parses the
  2026-06-16 baseline and correctly flags its 12 underruns / 128.9 ms
  `produced_max` / 62 `catchup_bursts`.
- **H8 — perf-log ↔ panel parity** (`perf_log.rs`). The exporter had drifted
  behind the panel: `gpu_ms` empty (H5), and `present_mode_fell_back` /
  `target_ms` / the DRC servo + run-ahead/rewind state unlogged. The CSV header +
  every data row are now built from one ordered `columns()` list, and a
  `csv_columns_cover_panel_metrics` test asserts every panel-surfaced
  `PerfView` metric has a column (+ no duplicate columns, + row field count ==
  header), so the exporter and the live panel can't silently drift again.

### Profile-guided optimization (PGO) — recipe

`scripts/pgo/run.sh` adapts Mesen2's `buildPGO.sh` flow to cargo-pgo:
instrumented build → headless training sweep (`pgo_trainer` runs the
committed ROM corpus + any user dumps in `tests/roms/external/PGOGames/`
uncapped with scripted Start-button input, ~3600 frames each) →
`cargo pgo optimize build` of the frontend **and** the training program, with the same
selection of packages, features **and programs** in every step. Prereqs: `cargo install
cargo-pgo` + `rustup component add llvm-tools-preview`. The training corpus is
seven committed test ROMs (`nestest`, `flowing_palette`, `oam_stress`,
`db_apu`, `AccuracyCoin`, the MMC1/MMC3 `holy_mapperel` boards) — see the
`COMMITTED` list in `crates/rustynes-test-harness/src/bin/pgo_trainer.rs`, and
[`tests/roms/LICENSES.md`](../tests/roms/LICENSES.md) for the licence of each: some state none.

<a id="pgo-ci-gate"></a>

#### CI promotion gate — `.github/workflows/pgo.yml`

The recipe is gated into a **manual-/release-only** workflow (`PGO`), NOT the
per-PR pipeline: an instrument + train + optimized-rebuild cycle compiles the
workspace twice plus a multi-ROM sweep, far too slow for the PR gate (that's the
fast absolute-ceiling `bench` job in `ci.yml`). The `PGO` workflow triggers on
**`workflow_dispatch`** (Actions tab → *Run workflow*; optional `frames`
input) and via **`workflow_call` from `release.yml`** on a version
tag.

> **v2.2.3 — the promoted binary now actually ships.** Until this release the
> workflow also triggered directly on a `v*` tag push "so a release can consider
> shipping the PGO binary" — but nothing ever consumed the result: the gate ran,
> promoted an artifact, and the release attached the plain build regardless. The
> measured win never reached a single user. `release.yml` now *calls* this
> workflow and replaces the `x86_64-unknown-linux-gnu` asset with the promoted
> binary. The standalone tag trigger was removed at the same time, so a
> hand-pushed tag no longer starts two 90-minute PGO runs.
>
> **Scope: linux-x86_64 only.** PGO training must *run* the instrumented binary,
> so every additional target needs its own native runner doing a full train
> cycle (~90 min each). macOS-aarch64 and Windows keep shipping plain release
> builds; extending PGO to them is a separate decision with a real cost, not a
> freebie.

Its stages:

1. **Builds** (`scripts/pgo/run.sh`): the shipped `rustynes` and the training program,
   each time both: plain, instrumented, and after the training with the profile. `gate.py profile` then looks up the emulator's symbols of the shipped
   program in the profile and stops the run if they are not there.
2. **The same output** (`scripts/pgo/gate.py same`): the plain and the optimized
   training program run each committed ROM for 120 frames with the scripted buttons and
   print one 64-bit FNV-1a hash of its pictures, samples and cycle counts, and the two
   lists must be equal. Both lists must hold every ROM that git tracks, once, with a hash (361
   today; since v3.8.4 the gate asks git and not the program, whose omissions both lists share). That is a statement about those frames of the training program,
   which holds the same emulator crates as `rustynes`, built in the same command. It is
   not one about the output of `rustynes` itself, which the gate does not run.
3. **Faster** (`gate.py speed`): both time the same frames in turn, each round on fresh
   copies of the files.
4. **Upload** — the PGO binary becomes an artifact **only when promotable**.

> **Until v3.8.3 the profile never reached the emulator.** LLVM applies a profile by
> symbol name. Rust's symbol names hold a hash in which cargo counts the features a
> whole build selects, and how a crate takes part in LTO. The training program was built alone, with other features than
> the program that ships, so no function of the emulator had the name under which the
> training had recorded it. The build went through without a word, because rustc warns
> of a missing profile only when asked. The bench and the test-ROM run of the gate were
> built in ways of their own again, so neither judged the program that would ship. A
> trial on the real programs shows it: of the 8,171 emulator functions in the shipped one,
> 0 were in a profile made the old way and 6,960 in one made with the shared selection,
> without LTO. The release has fat LTO, and there both **programs** have to be asked for
> as well: the frontend's library is a shared library too, so its dependencies are
> compiled in another form than for the training program alone (`rustynes_cpu`: metadata
> `75280fd9` alone, `988dddd0` with the frontend). The first hosted run of v3.8.3 found
> that, with 0 of 3,157; with both programs in every step it is 3,825 of 3,873, in the
> release's own profile.
>
> **Measured** (hosted run 52493278878, 2026-12-29, commit `e1a7d2b4`, GitHub's
> `ubuntu-26.04` x86-64 machine; the log does not name its processor, and the job prints it
> from now on): `nestest` +21.76% faster by the medians of seven copies and +23.38% by the
> fastest ones, `flowing_palette` +16.21% and +16.15%, and the 361 committed ROMs gave the
> same hashes. These are times of the same crates in the training program, not of the
> shipped binary. A second trial (run 52510966885) gave
> +21.7% and +16.3% by the medians.
>
> **The release v3.8.3** (run 52781493537, 2026-12-30, an AMD EPYC 7763): `nestest` +19.99% by the
> medians and +20.56% by the fastest copies, `flowing_palette` +9.75% and +10.15%, all three
> conditions met. The build was promoted, and the release's Linux download is this one.
>
> Whatever this workflow measured from v2.2.3 to v3.8.2 was no
> measurement of PGO on the emulator, the 1.00% of v3.7.4 included.

**Promotion gate — all three conditions (AND):**

- **Faster** — on `nestest`, which renders as a game does, the optimized program must
  beat the plain one by **more than 3.0%** (`PGO_MIN_SPEEDUP_PCT`), and
  `flowing_palette`, which does not render, may not lose more than 1%. This is a
  *relative* A/B on one runner, by the medians and by the fastest copies, whichever says
  less; when the median copy of either lies more than 10% behind its fastest, nothing is
  decided — distinct from the `ci.yml` bench job's *absolute*
  10 ms ceiling, which does not apply here.
- **The same hashes** — stage 2 must find no difference. PGO changes inlining + code layout, not FP semantics (Rust emits
  no fast-math), and the gate checks that on the frames it runs rather than assuming it:
  any difference of a hash fails the stage and blocks promotion.
- **The full build** — the `rustynes` that is kept must carry the mark of the build with
  every feature.

A failed gate is informational — it never blocks a release. `gate.py` answers 0 for
yes, 1 for no and 3 for a machine too busy to say, and each of them ends the step well, so
a divergence produces a `promotable=false` verdict rather than a dead job, and the asset-replacement
job (gated on `needs.pgo.outputs.promotable == 'true'`) is simply skipped,
leaving the plain-release asset that `build` already attached exactly where it
is.

Note that `continue-on-error` **cannot** be applied to the caller job: GitHub
does not allow it on a reusable-workflow `uses:` job (only `name`, `uses`,
`with`, `secrets`, `needs`, `if`, `permissions`), and `actionlint` flags it as a
syntax error. The tolerance therefore has to live inside the called workflow.
An *infrastructure* failure (runner died, `cargo-pgo` unavailable, and since v3.8.4
a training program that crashes or prints no result: `gate.py` answers 2) marks
the run red — deliberately, since a broken PGO pipeline should be visible — but
the release assets are correct either way.

**Sequencing.** `build` attaches the plain Linux archive in ~10 minutes; the PGO
job takes up to 90. For that window the release carries the plain binary and is
then upgraded in place via `gh release upload --clobber` under the *same* asset
name (so download links do not change shape). The alternative — withholding the
whole release until PGO finishes — was rejected: a complete, downloadable
release an hour sooner is worth more than avoiding an in-place swap.

#### BOLT (Linux post-link) — evaluated, never measured, removed (v2.3.1, v3.8.4)

**Status: the job is gone since v3.8.4 (`T-CI-BOLT-PROFILE`); what BOLT would bring is
UNMEASURED.** Its last state was wrong once more: between `cargo pgo bolt build` and
`cargo pgo bolt optimize` it ran `scripts/pgo/run.sh`, which builds over the
instrumented program and runs another one, so BOLT optimized without a profile, and
nothing said so. It was off by default, no release used its result, and both of its
gates were disabled. The rest of this section is the record of v2.3.1, in the present
tense of that time.

A second Linux-only `bolt` job runs after the PGO stage has promoted
(`needs.pgo.outputs.promotable == 'true'`), and **only** on an explicit
`workflow_dispatch` with `run_bolt: true`. (Before v2.2.3 its condition admitted
any non-dispatch event, which — once `release.yml` began calling this workflow —
would have fired BOLT on every release for an artifact nothing consumes.) It
still chains `cargo pgo bolt build` → re-train → `cargo pgo bolt optimize` and
uploads the resulting binary for manual evaluation. What it no longer does is
claim a speedup.

##### Three defects, each hiding the next

Getting BOLT to run at all took three dispatches, and each fix revealed the next
problem — the earlier failure had been masking it.

1. **The probe trusted a package manager.** It ran
   `apt-get install -y bolt` and set `have_bolt=true` on exit 0. On Ubuntu the
   package named `bolt` is the **Thunderbolt 3 device manager** — an unrelated
   project that owns the name. apt installed it, exited 0, and the stage then
   died on `Cannot find llvm-bolt`. A job whose entire contract is *skip cleanly
   when the tool is missing* failed the run instead. Fixed by locating the
   binary rather than inferring it.
2. **The probe checked the binary but not the runtime.** With the tool found,
   the stage ran the whole analysis — 12,816 functions, 356,056 instrumentation
   counters — and then died on
   `BOLT-ERROR: library not found: /usr/lib/libbolt_rt_instr.a`.
   `llvm-bolt --instrument` links a runtime archive it resolves relative to its
   own prefix, which Ubuntu's packaging does not put there. This is the same
   mistake one level down: verifying one necessary condition and treating it as
   sufficient. Fixed by verifying the runtime too and linking it into place.
3. **The gate measured a binary BOLT had never touched — and reported success.**
   With 1 and 2 fixed, BOLT genuinely instrumented and optimized for the first
   time, which finally exposed this. `cargo pgo bolt optimize` accepts **no
   cargo subcommand** (its usage is `[OPTIONS] [-- <CARGO_ARGS>...]`), unlike
   `cargo pgo optimize` on the PGO side which accepts `bench`/`test`. Both BOLT
   steps had been written by analogy with the PGO stage, so both were rejected:
   `unexpected argument 'bench' found` and `unexpected argument 'test' found`.

   The determinism step failed loudly. **The bench step did not:** it swallowed
   the error with `|| cargo bench …`, fell back to a plain non-BOLT build,
   computed a ratio against the plain baseline, and wrote it to the job summary
   as *"BOLT speedup vs plain release"*. It compared plain against plain and
   reported **success**. Had that ratio happened to land above 3%, the gate
   would have promoted a BOLT binary on a measurement containing no BOLT.

##### Why fixing the CLI would not have been enough

BOLT optimizes the **`rustynes` frontend binary**. The gate benches
`rustynes-core`'s `full_frame` criterion bench — a *separate* binary BOLT never
touches. Even spelled correctly, the step would measure something unrelated to
its subject. Measuring BOLT honestly requires a harness that runs **inside** the
optimized artifact (`frame_probe` built as part of it, emitting framebuffer
hashes for the determinism half), which is a design change rather than a fix.

Both steps are therefore **disabled** (`if: false`) with this reasoning inline in
the workflow, rather than patched. A gate that cannot measure its subject is
worse than no gate, and defect 3 shows this one could actively mislead.

##### Why it is deferred rather than rebuilt

- **PGO already captures the win: measured 6.43% faster and byte-identical on
  run 31067782333, promoted, and shipping as the Linux release asset.** That is
  the profile-driven layout benefit, taken at compile time.
- **BOLT's mechanism targets a bottleneck this workload does not have.** Its
  gains come from instruction-cache and iTLB pressure in large-code-footprint
  programs — compilers, databases, browsers. RustyNES's hot path is `Ppu::tick`,
  `cpu_clock`, `emit_pixel` and a few fetch helpers: comfortably L1i-resident.
  The v2.3.1 campaign established the loop is **issue-limited on work the
  accuracy model requires**, not front-end-limited.
- **The cost is several ~90-minute CI iterations plus new harness code**, for a
  speculative marginal gain on top of PGO, in BOLT's weakest case.

If it is ever revisited, start with the cheap half: BOLT-optimize `pgo_trainer`, which
trains, times and hashes itself since v3.8.3, let `scripts/pgo/gate.py` compare it with the
PGO build, and fail when `target/bolt-profiles` holds no profile. For the program that ships,
`rustynes test-rom` runs the instrumented frontend without a window.

#### How to trigger

```bash
# Manual (from a checkout with the gh CLI):
gh workflow run PGO.yml                     # default 3600 frames/ROM
gh workflow run PGO.yml -f frames=7200
# Or push a release tag — `release.yml` calls PGO and ships the promoted
# binary as the linux-x86_64 asset when the gate passes:
git tag v2.2.3 && git push origin v2.2.3
```

<a id="v235-c0--the-apu-had-no-throughput-instrument-built"></a>

### v2.3.5 C0 — the APU had no throughput instrument (BUILT)

v2.3.1's per-source-file attribution recovered the **APU at 18.7% of frame time**
(`apu.rs` 8.4%, `frame_counter.rs` 2.1%, `blip.rs` 2.1%) — the largest core cost
never examined, invisible in a symbol profile because fat LTO inlines the whole
APU into `cpu_clock`. That invisibility is exactly why the ten-candidate v2.3.1
hot-path sweep never touched it.

Nothing about that cost could be adjudicated, because the instrument did not
exist. `rustynes-cpu` and `rustynes-ppu` each had a `*_throughput` bench; the APU
had only `spectral.rs`, which measures blip **quality**, not per-cycle cost.
`benches/apu_throughput.rs` fills the gap: the APU is ticked one CPU cycle at a
time, exactly as the bus drives it, 29,780 cycles to the NTSC frame so the number
is directly comparable against `full_frame`.

The baseline immediately produced the finding that motivated C1:

| workload | time | |
| --- | ---: | --- |
| `apu_tick_silent_frame` | **443.02 µs** | every channel disabled |
| `apu_tick_active_frame` | **547.40 µs** | all five channels running |
| `apu_tick_active_frame_with_external` | 635.31 µs | the expansion-audio path |

**81% of the active cost is paid with every channel disabled.** The per-cycle
overhead is very largely unconditional, which is what C1 went after.

*(These are the **corrected** figures. The first version of this bench called
only `Apu::tick`, where `LockstepBus::cpu_clock` actually runs
`set_canonical_cycle` then `tick_with_external` then `dmc_tick_end` then
`promote_dmc_pending_next` on every cycle. Both PR review bots caught that
independently, and it mattered: the missing end-of-cycle pair is ~23% of the
per-cycle cost, and correcting it changed C1's measured saving -- see below. The
instrument built to adjudicate C1 was itself wrong first, which is the same
lesson F14 recorded when the display metric measured the producer.)*

*(The third row is not a clean measurement: the bench varies the external sample
inside the timed loop, so it includes that arithmetic. It is reported for shape,
not for adoption arithmetic.)*

<a id="v235-c1--the-default-configuration-apu-mix-decision-adopted-with-an-unexplained-magnitude"></a>

### v2.3.5 C1 — the default-configuration APU mix (decision: ADOPTED, with an unexplained magnitude)

**The change.** `tick_with_external` evaluated, every CPU cycle at 1.789 MHz, a
`gate(bit, v)` closure per channel branching on `channel_mask`, a `scale(bit, v,
max)` closure per channel branching on `channel_gain[bit] == 1.0`, a 6-wide `f32`
array copy, and a sixth mask test for the external sum — to produce a result
identical to the ungated mix. The determinism contract says the oracle and test
ROMs never clear a mask bit or change a gain, so at the shipped default every one
of those is the identity.

C1 hoists the is-this-the-default question out of the per-cycle body and takes a
branch with none of the machinery, the same shape as the PPU fast dot path. It is
a strict specialization: `mix()` receives exactly the same five arguments, so the
output is byte-identical **by construction**. `apu_default_mix_matches_the_gated_path`
pins it anyway across 2,048 **selected** level combinations with `to_bits()`
equality, and `a_non_default_mask_or_gain_still_takes_the_gated_path` pins that
the overlay still works once the configuration stops being default.

**Measured, two full replicates, both arms rebuilt each time** (`--save-baseline`
/ `--baseline`, not criterion's implicit last-run comparison):

| workload | replicate 1 | replicate 2 | clears >3%? |
| --- | ---: | ---: | --- |
| `nes_run_frame_nestest` | **−3.65%** | **−3.30%** | yes |
| `nes_run_frame_nestest_fast` | **−4.15%** | **−3.30%** | yes |
| `nes_run_frame_flowing_palette` | −0.53% | −0.66% | no |
| `nes_run_frame_flowing_palette_fast` | −0.62% (no change) | −1.14% | no |

APU-local, same change, re-measured on the corrected bench (both arms rebuilt
back-to-back on a quiet host, load average 0.7):

| workload | baseline | C1 | delta | absolute |
| --- | ---: | ---: | ---: | ---: |
| `apu_tick_silent_frame` | 443.02 µs | 401.43 µs | **−9.39%** | −41.6 µs |
| `apu_tick_active_frame` | 547.40 µs | 507.74 µs | **−7.24%** | −39.7 µs |
| `apu_tick_active_frame_with_external` | 635.31 µs | 597.33 µs | −5.98% | −38.0 µs |

The relative win is smaller than the −15.0% / −14.3% first reported, and that
is expected: the corrected bench's denominator now includes the end-of-cycle DMC
pair, which C1 does not touch. The absolute saving also moved (~61 µs to
~40 µs) -- same source change, so the difference is the loop's own inlining
and register pressure shifting once two more calls per cycle are present.

**What does not add up, stated rather than smoothed over.** The APU does
identical work in both `full_frame` workloads — a frame is 29,780 CPU cycles
whether or not rendering is enabled — so the *absolute* saving should match. It
does not:

| workload | absolute saving |
| --- | ---: |
| `nestest` | **~124 µs** |
| `flowing_palette` | **~16 µs** |

An 8× difference from a component doing identical work, and the nestest saving is
**roughly three times the ~40 µs** the corrected standalone APU bench
attributes to the change. Correcting the bench made this gap *wider*, not
narrower: the first version of this section reported a 2× gap against a
~61 µs standalone saving, and the honest correction moves the number the
wrong way for the explanation. It is recorded that way rather than quietly
re-fitted. An
optimization cannot save more than the component it touches costs. So the win is
**not purely the closure removal**; the likely mechanism is an LTO / register-
allocation knock-on in `cpu_clock` for nestest's instruction mix — which is the
same inlining behaviour that hid the APU from the symbol profile to begin with.

Adopted because it clears the bar on the headline workload, reproduces across two
replicates (the second with arm B under *higher* load, which biases against it),
and is byte-identical. **Not** adopted on the claim that removing five closures
buys 3.3%: that story is contradicted by the project's own numbers, and the
honest position is that the mechanism is only partly understood.

Prediction recorded and wrong, for the record: this campaign expected the
shorter, rendering-heavy `flowing_palette` frame to show the *larger* relative
win, since the APU should be a bigger fraction of it. It showed essentially none.

<a id="workstream-d-the-apu-at-187-of-frame-time--closed-v236"></a>

### Workstream D (the APU at 18.7% of frame time) — CLOSED, v2.3.6

**Status: closed. Do not reopen as a per-cycle-gating campaign.** The 18.7%
figure stands — it is a real, correctly-measured subsystem attribution from
v2.3.1, recovered only because fat LTO inlines the APU into `cpu_clock` and hides
it from a symbol profile. What is settled is that the figure is **not recoverable
by gating per-cycle bookkeeping**, which is the only strategy this workstream
ever tried.

| lever | target | outcome |
|---|---|---|
| C1 | default-configuration mix specialization | **ADOPTED** v2.3.5, −3.3% to −4.2% |
| D1 | DMC end-of-cycle tick, ~23% of per-cycle cost | REJECTED — no measurable effect |
| D3 | cached C1 gain predicate | REJECTED — sign flipped between runs |
| D6 | four unconditional `length.reload()` stores | REJECTED — no measurable effect |
| D5 | `add_sample` finite-check hoist | DECLINED on inspection — swaps one per-cycle branch for another |
| D2 | `FrameCounter::tick` countdown | not measured; ceiling ~2.1% of frame |
| D4 | `Pulse::muted()` caching | not measured; would add derived state to `Pulse` |

**The generalisation, which is the reason to close rather than continue.** Three
levers — D1, D3 and D6 — were measured and all three produced nothing, for one
shared mechanical reason (C1 was also measured, and is the one that paid).
Under `lto = "fat"` with `codegen-units = 1`, the code these levers guard is
already inlined into `cpu_clock`, common-subexpression elimination has
already merged its repeated loads, and the branches being elided are
always-not-taken and therefore perfectly predicted. Replacing predictable
not-taken branches with an equivalent count of
loads and a predicate is arithmetically a wash. **"This work is inert on almost
every cycle" predicts a win only if the work is actually executed** — and under
fat LTO with perfect prediction it largely is not.

D2 and D4 are the same shape as D1, D3 and D6, so the prior for them is now a
null, not an unknown. Measuring them would cost two more quiet-host A/B pairs to
confirm what three data points already indicate, and D4 additionally carries a
`snapshot_schema_audit` registration and a recompute-on-restore obligation. They
are left unmeasured deliberately, not overlooked.

**What would justify reopening**, none of which is a variation on the above:

- A **structural** change to how the APU is clocked or how its output is
  synthesized, rather than gating around the existing per-cycle body. C1 is the
  only lever that ever paid, and it worked by specializing a whole code path, not
  by skipping bookkeeping.
- A profile taken on **different hardware or a different codegen configuration**,
  where the fat-LTO / perfect-prediction premise does not hold.
- A measurement instrument with better than the ±1-2% resolution this host
  provides, which is the floor that made three of these calls "not demonstrated"
  rather than "demonstrably zero".

<a id="v236-d1--d6--dmc-idle-fast-path-and-length-reload-early-out-decision-rejected-reverted"></a>

### v2.3.6 D1 + D6 — DMC-idle fast path and length-reload early-out (decision: REJECTED, reverted)

**The changes.** D1 and D6 were measured together as one adoption unit, because
each alone was expected to be sub-threshold and both target the same per-cycle
bookkeeping.

**D1** — `Apu::dmc_tick_end` runs on every CPU cycle at 1.789 MHz and was the
largest untouched component of the APU's 18.7% of frame time, at roughly 23% of
per-cycle cost. Reading it against what each block requires, exactly two things
in it are unconditional hardware: the byte-timer clock and the get/put parity
flip. Everything else — the implicit-abort kill, the consume-edge transfer, the
load-delay countdown, the re-enable period block, the edge-arm suppression, the
reload arm, the `cannot_run` decrement, the delayed-`$4015` countdown — is DMA
corner-case bookkeeping gated on some piece of DMC state being non-idle, and on a
cartridge not running a DMC sample, all of it is inert on every cycle. D1 added an
idle guard between the byte-timer clock and the rest, plus a dedupe of two
identical `bits_remaining()` reads.

Deliberately **not** the maintained summary flag the v2.3.4 workstream note
proposed. A cached flag would need updating at each of the ~30 mutation sites in
`apu.rs` and `dmc.rs`, and one missed site is a silent accuracy regression in the
least testable corner of the emulator. The guard instead reads the same fields
the skipped blocks branch on, each term the negation of the condition that makes
one block act, so byte-identity is a structural property rather than a claim.

**D6** — `LengthCounter::reload` is called four times per CPU cycle. With nothing
pending it reduced to one predictable not-taken branch plus an *unconditional
store* of `new_halt` over an already-identical `halt`: four redundant stores per
cycle, each writing a byte back onto itself in a different channel's cache line.
D6 replaced that store with a compare.

**Adjudicated with `scripts/perf/ab_check.sh --base origin/main`, two independent
runs.** Host qualified first: the self-hosted PR-review runner idle, load 2.06
across 20 cores, no cargo or rustc running.

| workload | run 1 candidate | run 1 control | run 2 candidate | run 2 control |
|---|---:|---:|---:|---:|
| `nes_run_frame_nestest` | −0.24% (p = 0.50) | **−4.27%** | +0.99% | +1.37% |
| `nes_run_frame_flowing_palette` | −2.39% | **−3.37%** | +1.12% | +0.53% |
| `nes_run_frame_nestest_fast` (shipped default) | −2.91% | **−3.72%** | +1.26% | +1.13% |
| `nes_run_frame_flowing_palette_fast` (shipped default) | −3.81% | **−3.73%** | +0.58% | +0.91% |

All entries p = 0.00 unless noted. **Run 1's order-bias control failed on every
workload** at −3.4% to −4.3%, so its candidate column is not interpretable — the
apparent −3.81% on `flowing_palette_fast` is entirely accounted for by a −3.73%
drift measured with the reference benched against *itself*.

The mechanism is visible in the run-1 log and is worth recording, because it will
recur: the reference is benchmarked **immediately after a 44.9 s fat-LTO compile
across all cores**, so it measures on a hot, frequency-throttled machine while
the candidate runs once thermals have settled. Run 2 removed the confound — the
reference build was cached, and `AB_MEASUREMENT_TIME=25` widened the window —
which took the control's drift from ~4% to ~1%.

**Rejected**, on grounds that are independent of each other:

1. **The sign flips between independent runs**, negative throughout run 1 and
   positive throughout run 2. Mixed signs across runs mean the effect is not
   reproducible at all.
2. **Neither order-bias control was clean**, and run 1's failed outright.
3. **In the well-conditioned run the candidate tracks the drift.** Run 2's
   candidate and control agree to within a few tenths of a percent on every
   workload; subtract the drift and the effect is indistinguishable from zero.

**Why a null is the expected result here, in hindsight.** Release builds use
`lto = "fat"` with `codegen-units = 1`, so `dmc_tick_end` is already inlined into
`cpu_clock` and LLVM can apply common-subexpression elimination to the field
loads across the blocks the guard skips. The branches D1 elides were
always-not-taken and therefore perfectly predicted, so trading ~9 predictable
not-taken branches for 9 loads, an OR-reduction and one branch is arithmetically
a wash. D6 is the same shape at
smaller scale: a not-taken branch plus a store-to-same-value, against a load and
a compare. **"Inert on almost every cycle" predicts a large win only if the work
is actually executed; under fat LTO with perfect prediction it largely is not.**
That reasoning applies equally to D2, D4 and D5 and should temper their
expectations rather than being rediscovered three more times.

**Reverted rather than kept as a simplification.** D1 adds a 40-line guard
predicate whose correctness argument is a nine-term case analysis, sited in the
DMA timing that the `$500`/`$520`/`$540` implicit-abort battery exists to pin.
Carrying that in the least testable part of the emulator for an effect
indistinguishable from zero is a bad trade — the same call v2.2.3 P3 and v2.3.6
D3 made.

**What this does not say.** "Not measurable here" is not "no difference". This
host resolves roughly ±1-2%, so a sub-1% effect is invisible to it. The honest
claim is that D1 and D6 have no *demonstrated* benefit. Byte-identity separately
**was** established and is not in question: `dmc_dma` 1/1, `dma_timing_pin` 11/11,
the APU unit suite 143/143, AccuracyCoin 141/141 on the authoritative RAM decoder,
nestest 0-diff, and a full `--features test-roms` sweep across 127 test binaries.

**Remaining from the v2.3.4 Workstream C list.** **D5 was declined without
measurement**, on inspection rather than on a benchmark: `add_sample` cannot know
whether expansion audio is live, so keying the finite-check on the caller's
`external` argument replaces one per-cycle branch with another — a check-for-check
trade, not an elimination. **D2** (`FrameCounter::tick` as a countdown rather than
a 6-arm match) and **D4** (`Pulse::muted()` caching) remain unmeasured; note D4
would add derived state to `Pulse`, incurring the same `snapshot_schema_audit`
registration and recompute-on-restore obligations that counted against D3.

<a id="v236-d3--caching-the-c1-fast-path-gain-predicate-decision-rejected-reverted"></a>

### v2.3.6 D3 — caching the C1 fast-path gain predicate (decision: REJECTED, reverted)

**The change.** v2.3.5's C1 fast path tests
`mask == CHANNEL_MASK_ALL && channel_gain == CHANNEL_GAIN_UNITY` once per CPU
cycle. The second half is a 6-wide `f32` array comparison evaluated **1.789
million times a second** to answer a question that can only change when a user
drags a mixer slider. D3 cached it in a `gain_is_unity: bool`, reducing the
per-cycle test to a `u8` compare plus a `bool` load. Byte-identical by
construction: same predicate over the same array, same branch taken.

**Adjudicated with `scripts/perf/ab_check.sh --base <D3^> --bench nes_run_frame_nestest`,
two independent runs, quiet host.**

| workload | run 1 | run 2 |
|---|---:|---:|
| `nes_run_frame_nestest` | **+1.72%** (p = 0.00) | **−0.91%** (p = 0.01) |
| `nes_run_frame_nestest_fast` (shipped default) | −0.45% (p = 0.31) | −0.70% (p = 0.05) |
| order-bias control, `_fast` | **−2.53% (p = 0.00) — FAILED** | clean |

**Rejected**, on three independent grounds, any one of which suffices:

1. **The sign flips between independent runs** on `nes_run_frame_nestest`:
   +1.72% then −0.91%, both nominally significant. Mixed signs are a rejection,
   never something to average — and mixed signs *across runs* mean the effect is
   not reproducible at all.
2. **Run 1's order-bias control failed** (`_fast` drifted −2.53% from position in
   the run alone), so run 1's candidate numbers carry at least that much
   systematic error and its small result is not interpretable.
3. **The shipped `_fast` variant never moved significantly** (p = 0.31, then
   p = 0.05). `fast_dotloop` has been default-on since v2.2.3, so a change that
   does not move `_fast` moves nothing a user runs.

This is the shape v2.3.1 G2 recorded: a textbook single-run result that
evaporates on re-run. A third run was not pursued — even the most favourable
reading is under 1%, and the change is not free: the cache is derived state that
must be kept in sync with `channel_gain`, which cost a dedicated desync test and
an entry in `snapshot_schema_audit`. Two standing obligations for an effect
indistinguishable from zero is a bad trade, so the code was reverted rather than
kept as a simplification.

**What this does not say.** "Not measurable here" is not "no difference". The
instrument's resolution on this host is roughly ±1-2%, so a sub-1% effect is
invisible to it. The honest claim is that D3 has no *demonstrated* benefit, and
the project does not carry core state on undemonstrated benefit.

**Still open from the v2.3.4 Workstream C list** at the time D3 was written: D1,
D2, D4, D5, D6. **Superseded** — D1 and D6 were subsequently measured and
rejected, and D5 declined on inspection; see the §D1 + D6 section above for the
numbers and for why a null was the expected result under fat LTO. D2 and D4
remain unmeasured.

<a id="v237-c2--the-cost-a-default-off-feature-charged-the-default-path-three-findings-all-rejected-then-fixed"></a>

### v2.3.7 C2 — the cost a default-OFF feature charged the default path (three findings, all REJECTED-then-fixed)

Audio provenance (`docs/audio-provenance.md`) is output-only and runtime-default-off.
It still made the shipped APU slower, twice, by two different mechanisms — and the
second diagnosis was wrong before the third one was right. This section records
all three because the sequence is the lesson.

**The configuration under test throughout is feature-compiled-in, arm-off.** That
is what every user runs: `crates/rustynes-frontend/Cargo.toml` declares
`rustynes-core = { workspace = true, features = ["debug-hooks"] }` with no
condition, so "default-off" describes the runtime arm, not the code. A feature
that is off can only be free if the compiled-in-but-unarmed path is free, and
that is a property to measure, not to assume.

Method: `apu_throughput` built twice (with and without `debug-hooks`), both
binaries copied aside **before** any measurement so no run is contaminated by its
own compile (the `ab_check.sh` hazard `AGENTS.md` records), then executed on a
host held below 1.00 load, A → B → A, with the trailing A as the order-bias
control.

| finding | mechanism | measured | disposition |
|---|---|---|---|
| C2a | `MixRecord` built *before* the arm test, so a disarmed build recomputed five channel outputs per CPU cycle | **+14% to +23%** | fixed — arm check hoisted |
| C2b | four new inline `Apu` fields suspected of disturbing hot-member layout | **+9.2% / −2.0% / +9.7%**, then **+7.98% / +2.88% / +11.03%** after consolidating them | **diagnosis REJECTED** — consolidation kept as the better shape, but it fixed nothing |
| C2c | `record_mix` still **inlined** into `tick_with_external`; the branch skipped the work, not the code | **+33 µs / +15 µs / +65 µs** absolute | fixed — outlined behind `#[cold] #[inline(never)]` |

**What broke C2b open** was the absolute column, not the percentages. +33 µs,
+15 µs and +65 µs on three workloads is not a per-cycle cost: a branch executed
once per CPU cycle costs a constant number of cycles, so it must appear as a
constant number of microseconds, not one that varies four-fold. That single
observation is what redirected the investigation from data layout to code layout
— after the layout fix had already been written, built, and measured.

Final state, disarmed, against an order-bias control that drifted −0.8% to −1.4%
over the same interval:

| workload | outlined vs baseline | control | net |
|---|---|---|---|
| `apu_tick_silent_frame` | −0.63% | −1.41% | +0.8% — within drift |
| `apu_tick_active_frame` | −5.60% | −0.80% | −4.8% |
| `apu_tick_active_frame_with_external` | +0.00% (p = 0.99) | −0.29% | +0.3% — within drift |

**Decision: the disarmed regression is closed; the −4.8% is NOT adopted as a
win.** It is code-layout luck in the favourable direction, the same phenomenon
that produced +11% in the unfavourable one, and it will not survive an unrelated
change to the same function. Claiming it would mean adopting noise, and the
project's own bar — >3% same-runner **and** byte-identical **and** attributable to
the change — is not met by an effect nobody can point at a mechanism for.

Two rules this adds to the Workstream D findings above:

- **A branch that skips the work does not skip the code.** An early return leaves
  the whole body inlined in the caller, where it costs registers and I-cache even
  though it never executes. `#[cold]` + `#[inline(never)]` is how a debug hook
  stays free; an early return is not.
- **Non-uniform absolute deltas rule out a per-cycle mechanism.** Read the
  microseconds before the percentages when deciding *what kind* of cost you are
  looking at.

The armed path is deliberately pessimized by `#[cold]`. Armed is an interactive
debugging mode; disarmed is every user.

## Things explicitly *not* in scope for v1.0

- **JIT recompilation** of CPU code. NES games are small enough that interpretation suffices; JIT complicates everything. (Higan/ares don't JIT either.)
- **GPU-side CPU emulation.** Out of scope.
- **Multi-threading.** The frame fits in about 4 ms single-threaded ("Current figures"); threading the core would add overhead and put the determinism contract at risk. The frontend runs the core on its own thread, apart from the window.
- **SIMD CPU emulation.** No vectorizable inner loop in the CPU; SIMD belongs in framebuffer post-processing if anywhere.

## Profiling tools

- `perf` + `perf report` (Linux) — primary profiler.
- `cargo-flamegraph` — visualization wrapper.
- `samply` — sampling profiler with Firefox Profiler UI; cross-platform.
- `tracing` + `tracing-tracy` — structured timing for the run loop, useful when chasing per-frame variance.

## Memory

- Core working set: < 256 KB (WRAM 2 KB, VRAM 2 KB, OAM 256 B, PPU shift regs ~ 100 B, framebuffer 240 KB, mapper state ~ 1 KB, save-state buffer 64 KB).
- Rewind ring buffer: 60 s × 60 fps × ~64 KB = ~225 MB worst case; with delta compression and only saving every Nth frame, target ≤ 32 MB.

## Open questions

- **Per-platform sample rates.** Answered: the core is built at the output device's rate (`Nes::from_rom_with_sample_rate`; the browser asks its `AudioContext`).
- **VSync vs. fixed-rate.** Answered: `[graphics] present_mode` defaults to `Mailbox` and falls back to `Fifo` where the surface lacks it; the v2.9.3 and v2.9.8 sections measure pacing under both.
- **Frameskip under load.** Not done: every frame is rendered for accuracy (a script's frameskip request is ignored with that message). Run-ahead throttles itself instead (v2.3.3 F21, F27).
