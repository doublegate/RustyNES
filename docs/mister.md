# MiSTer FPGA and SuperStation One - the co-simulation boundary

**Spec, not history.** Update this file in the same change as any behaviour
change to `crates/rustynes-cosim` or the golden formats it emits. It describes
the boundary as it stands at v3.8.3 "Straightedge". How each part of it was built,
release by release from v2.4.1 to v3.0.x, is in the frozen
[`archive/mister-history-v2.5-to-v3.0.md`](archive/mister-history-v2.5-to-v3.0.md);
per-release detail after that is in `CHANGELOG.md` and the release notes.

> **No hardware has run any bitstream.** Every `.rbf` attached to a release is a
> **release candidate, not hardware-verified**
> ([ADR 0043](adr/0043-v3-is-the-api-major-and-a-release-candidate-core.md)).
> Timing closure and a reproducible bitstream are claimed. A booting core, a
> synced display, audible audio and a working controller are not.

**Decision records:**
[ADR 0037](adr/0037-mister-fpga-core-independent-hdl-implementation.md) (the
programme and the HDL firewall) ·
[ADR 0038](adr/0038-cosim-interrupt-injection-api.md) (the interrupt-injection
API) · [ADR 0039](adr/0039-sdram-clock-domain.md) (the SDRAM clock domain) ·
[ADR 0040](adr/0040-public-release-metadata-is-outside-the-reference-firewall.md)
(what may be said about a black-boxed core) ·
[ADR 0041](adr/0041-hardware-release-is-v3.0.0.md) as amended by ADR 0043 (v3.0.0
is the API major with a release-candidate core).
**Hardware verification:** planned for a later v3.x release,
[`to-dos/plans/v3.x-hardware-verification-plan.md`](../to-dos/plans/v3.x-hardware-verification-plan.md).
**Execution tracking:** [`to-dos/mister/`](../to-dos/mister/).
**Device-under-test:** <https://github.com/doublegate/RustyNES_MiSTer> (private).
**Agent notes:** [`agents/mister-cosim.md`](agents/mister-cosim.md) (measured
findings and traps, read on demand).

## What this is, and what it is not

RustyNES is **not** being ported to FPGA. A MiSTer core is SystemVerilog compiled
by Quartus 17.0.2 into a Cyclone V bitstream; Rust does not become a bitstream.

What the "Fabric" line builds is a **new NES implementation in SystemVerilog,
written from public hardware documentation**, in a sibling repository
([`doublegate/RustyNES_MiSTer`](https://github.com/doublegate/RustyNES_MiSTer),
private), with **RustyNES as its verification oracle**. This document specifies
the boundary between the two - the one part that lives in this repository.

<!-- Diagram source: images/mister/golden-flow.mmd (both versions: python3 docs/images/render_mermaid.py) -->
<picture><source media="(prefers-color-scheme: dark)" srcset="images/mister/golden-flow-dark.svg"><img src="images/mister/golden-flow-light.svg" alt="The co-simulation flow: tb/ORACLE_COMMIT and tb/golden-recipes.tsv drive fetch-goldens.sh, which clones the pinned oracle and exports each row with nes_golden_export (crates/rustynes-cosim) into goldens/ (.ckpt .obs .fetch .apu .ext_audio .index_fb .ram). The rtl/ SystemVerilog runs in the Verilator testbench (tb/); the ladder, tb/regress.sh, compares the expected goldens with the DUT&#x27;s traces and gives every stem pass, fail, expected failure or skip, which become the release&#x27;s ladder figures; a disagreement goes to the ledger: the DUT, the oracle or the documentation? Mutation tables (tb/*_mutations.json, run_mutants.py) edit the RTL one change at a time, and the ladder must fail each"></picture>

*The co-simulation loop. The golden exporter is the one part in this
repository; the rest is the sibling. The sibling names the oracle commit and the
recipes, the exporter writes the goldens from that commit, the ladder compares
the simulated RTL's traces with them stem by stem, and every mutant of the RTL
must make some gate fail. A disagreement is recorded before anything is changed
("The oracle can be wrong", below).*

![A dark-blue engineering blueprint of the MiSTer core in three panels and a
title block. Panel A shows the two builds from one RTL tree: RustyNES, off the
die, with cartridge memory in the SDRAM add-on, all 37 mapper numbers, the Disk
System, the Vs. System's board, six expansion-sound chips including the VRC7's
FM, seed 8 at +0.240 ns setup and +0.101 ns hold, 29,245 ALMs, 197 M10K and 52
DSP; and RustyNES_Lite, on the die, with cartridge memory in M10K, 28 mapper
numbers, the Sunsoft 5B, seed 3 at +0.400 and +0.108 ns, 24,730 ALMs, 476 M10K
and 37 DSP. Panel B shows the co-simulation loop from the sibling's pin through
the golden exporter to the ladder, the mutation tables editing the RTL, the
ladder's verdicts, the ledger, and VERIFY=1 at 339 of 339 stems. Panel C draws
the verification ladder, rungs 0 to 7, with rung 6, boots on hardware,
highlighted as open. The title block reads v3.8.0 "Slipstream", 2026-12-20,
release candidate, no hardware has run any bitstream.](images/mister/mister-blueprint.svg)

*The v3.8.0 core at a glance. v3.8.1 and v3.8.2 changed none of its features, and v3.8.3 adds
three mapper numbers, 40 in all, and NSFe and NSF2 music; the seeds,
margins and logic counts of today are under "The v3.8.3 pair" below, and the goldens are
367 stems now. Drawn by agy from a fact sheet taken from the
sibling's README, CHANGELOG and seed table
([`images/mister/src/`](images/mister/src/HOW-MADE.md) holds the sheet and how
it was made); every label was read back against the sheet.*

The sibling holds a complete console: a cycle-exact 6502, the 2C02, the 2A03,
the mappers it implements, the Famicom Disk System, the Vs. System, an NSF
player, save states and rewind, all wrapped in the MiSTer framework (`sys/`, vendored verbatim). Its `README.md` is
the current feature list. Each release compiles a pair of bitstreams from it
and attaches them to the GitHub release of **both** repositories, as release
candidates.

**It may be declined as a duplicate.** `NES_MiSTer` already exists, and the
sibling's README records that the incumbent's accuracy work in September 2026
made the case for a second core weaker, not stronger. The comparison number is
re-measured against the current incumbent, on the same AccuracyCoin build,
before any submission is sent (the sibling's `docs/bringup-log.md` row F1, and
`docs/submission-case.md`). Public release metadata about a black-boxed core is
outside the firewall; its source is inside it (ADR 0040).

**Licence.** The combined bitstream is **GPL-3.0-or-later**, as this project was
until [ADR 0054](adr/0054-the-geranes-ports-and-gpl-version-3-only.md) (v3.8.0); the
core is written independently and holds none of the files that ADR names. The framework's `sys/` carries GPL-3.0-or-later files
that no core functions without (`hps_io.sv` among them) and no GPL-2.0-only file;
GPL-2.0-or-later combines upward and GPL-3.0-or-later does not reduce. The audit
and its re-verification against the vendored tree are the sibling's
`docs/licence-audit-2026-08-20.md`. This states the licence the bitstream must
carry; it is not a claim that the work is license-clean, which is for a human
reviewer to establish (`docs/originality-and-provenance.md`).

**The checkpoint encoding has two implementations.** `tb/checkpoint.h` in the
sibling reimplements this repository's checkpoint encoding in C++, and
`tb/checkpoint_selftest.cpp` asserts it against **the same hardcoded vector**
`the_wire_encoding_is_pinned_to_a_fixed_vector` pins on this side. That pairing
is the guard against a packing disagreement between the two halves, which
produces a hash mismatch indistinguishable from a wrong DUT. **Changing
`Observable::encode` here without changing `checkpoint.h` there breaks
co-simulation in the way that is hardest to diagnose** - so the selftest is the
first thing to run after touching either.

## The two builds

Both builds come from one RTL tree and differ in where cartridge memory lives.
The sibling's `README.md` ("The two builds") is the authoritative table; in
summary:

| | `RustyNES` (headline, off-die) | `RustyNES_Lite` (on-die) |
|---|---|---|
| Cartridge memory | off the die, in the SDRAM add-on (`USE_SDRAM` = 1) | on the die, in M10K (`USE_SDRAM` = 0) |
| SDRAM add-on on a DE10-Nano | required | not required |
| Boards | all 40 mapper numbers the core implements (37 up to v3.8.2; 67, 75 and 151 are new in v3.8.3), the **Famicom Disk System**, the Vs. System's own board (99) | the 28 it had at v3.4.1; the rest are refused as "Unsupported mapper" |
| Expansion sound (v3.8.0) | Sunsoft 5B, MMC5, VRC6, **VRC7 (FM)**, Namco 163, Disk System | Sunsoft 5B |
| Vs. System | the cabinet on mappers 1, 2, 206 and 99, and since v3.8.3 on 67, 75 and 151 | the cabinet on mappers 1, 2 and 206 |
| Size limit | bounded by the SDRAM | 256 KiB PRG / 128 KiB CHR |
| More than eight sprites per line | no | yes |
| `releases/` file | `RustyNES_YYYYMMDD.rbf` | `RustyNES_Lite_YYYYMMDD.rbf` |
| GitHub release asset | `RustyNES_MiSTer-<tag>.rbf` | `RustyNES_MiSTer-<tag>-lite.rbf` |

**The FDS is off-die only.** On the core's v3.7.0 to v3.7.5 a save in a Disk
System game fails and damages the game's `.sav`; v3.8.0 corrects it
(`T-MISTER-FDS-SAVE`: the real BIOS saves and reads back a file on each of 15
disks, in simulation), and a `.sav` such a game left must be deleted (the v3.7.6
and v3.8.0 release notes say so). Both builds keep the core name `RustyNES`, so they
share `games/RustyNES/` and its saves; a save state is refused by a build whose
chain layout or memory map differs (each state carries a fingerprint). The
`releases/` name is the only form both MiSTer parsers accept, which is why the
datecoded name is kept in the repository while the GitHub assets are
version-named (the sibling's `docs/bitstream-release.md`).

**One artifact, two boards.** The SuperStation One forks `Distribution_MiSTer`
and consumes MiSTer cores directly, so the same `.rbf` is what both a DE10-Nano
and a SuperStation One take. Whether the identical file boots both is a
hardware claim and is not made.

**How a pair is produced.** `scripts/release-rbf.sh` in the sibling verifies a
compile against the Quartus **reports** rather than its exit code (Quartus has
aborted after the resource summary and still exited 0): no errors, no negative
slack on any of the four timing corners, an unchanged warning set, and a
datecode that agrees with HEAD. `BUILD_DATE` is a constant in the design, so a
compile on a new day is a new placement; the fitter seed is pinned per release
(per build from v3.8.0 on) and each build is compiled twice from a clean database and required to be
byte-identical (`scripts/double-compile.sh`). The pinned seeds, the margins and
each file's md5 are in that release's notes, here (`.github/release-notes/`) and
in the sibling's `README.md` and `CHANGELOG.md`.

**Unverified by construction.** Every gate compares something upstream of the
video timing constants, the audio's absolute level, its band-limiting, and the
`sys/` menu options (aspect, scaling, crop). That partition is deliberate - it
is what stops a palette or mixer difference masquerading as a rendering or
channel one - and its price is that those properties have no evidence behind
them until a board runs the file. The palette itself is gated (`palette-gate`
compares `palette.sv`'s output entry for entry).

### The v3.8.3 pair

> **Publication.** These are the figures of the pair built for v3.8.3. The two
> files are named `RustyNES_MiSTer-v3.8.3.rbf` and `RustyNES_MiSTer-v3.8.3-lite.rbf`.
> Neither has run on a board (ADR 0043).

| Build | Fitter seed | `BUILD_DATE` | Setup / hold (ns, worst of four corners) | ALMs (of 41,910) | M10K (of 553) | DSP |
|---|---|---|---|---|---|---|
| `RustyNES` (off-die) | 1 | 261230 | +0.387 / +0.115 | 28,779 | 197 | 52 |
| `RustyNES_Lite` (on-die) | 8 | 261230 | +0.270 / +0.109 | 24,841 | 476 | 37 |

Their md5 sums are `ad15fea0aa32f2de54a16a964560cb34` (off-die) and
`f283d2e60cf045ff7a8973914f5e4046` (on-die), each compiled twice to the same bytes. They are built from the sibling's RTL
`0e651f9`. v3.8.2's pair was seed 8 off the die at +0.327 / +0.116 ns with 28,481 ALMs, and
seed 10 on it at +0.279 / +0.117 ns with 24,274 (`BUILD_DATE` 261226).

**What v3.8.3 changes in the core** (the detail is in the sibling's `CHANGELOG.md`):

- **New:** the Konami VRC1 (mappers 75 and 151) and the Sunsoft-3 (67) on the headline build, in
  the Vs. System too; NSFe files, and the NSF2 tunes that need the timer interrupt, an INIT that
  stays, or no PLAY, on both builds.
- **Saves:** bytes of a disk were lost while its save was loaded, a state loaded over another
  disk side could write on it, and a save that the card did not take whole counted as done.
  Every load clears every memory now, not work RAM alone.
- **Messages** for a missing disk BIOS, a refused disk and a refused save state, and all sides
  of a disk in the menu.
- **From emulation epoch 16:** two `$2007` accesses in successive cycles, the Disk System's
  envelopes under `$4083` bit 7, and two rules of the MMC5 and the Namco 163.
- **Known limits:** the MMC5 saves the first 8 KiB of its RAM (`T-MISTER-MMC5-SAVE`), and blargg's
  `dma_2007_read` fails on the headline build (`T-MISTER-OFFDIE-PD-DMA`). Vs. games with a
  protection chip (four, by the NES 2.0 header's types) load without it, and nothing says so
  (`T-MISTER-VS-PROTECTION`).

**Save states of v3.8.0 to v3.8.2 load.** A load compares the layout's fingerprint, the
chain's length, the memory's size and the region (the sibling's `rtl/savestate.sv`), and
none of the first three has changed since v3.8.0: `B9721255` off the die, `62B9C798` on it
(`rtl/ss_fingerprint.sv`).

**Verification at v3.8.3:** ladders 424 passed, 0 failed, 2 expected failures on the
die and 531, 0, 8 off it, no gate skipped, at the sibling's RTL `5669831`. One off-die gate
failed in the run against a golden from before epoch 16 and passes against the new one. The four RTL
files that changed afterwards are not in the ladder's console. `emu-hps-gate`, the whole core with
MiSTer's side of it, builds them, and passed on the final RTL: 25 of 25 scenario runs on the die, 33 of
33 off it, and blargg's 8 reset ROMs on both. `fds-bios-save-gate`, which saves on real disks with the real BIOS, passed all 16 runs
on 15 disks. Of the 683 deliberate faults in 20 tables, the rows new or changed since v3.8.2 were
run, and every one that a gate can catch is caught; the older rows were last run for earlier releases. `VERIFY=1` at this repository's v3.8.3 release commit, `8e640e65`, reproduced all 367
stems, 1,724 artifacts, byte for byte.
Two of v3.8.2's 345 stems moved, both by this repository's corrections: `mapper19n163437` (bit 7
of the Namco 163's `$5800`) and `fdsenvelope542` (the sound under `$4083` bit 7). 22 are new.

What the core gained in v3.8.0, in short (the sibling's `CHANGELOG.md` has the
detail and the ledger rows):

- **NSF playback** on both builds (the OSD's **Load NSF**), with each expansion
  chip at the addresses the format's page lists; NSFe and the NSF2 features that
  change playback were refused with a message until v3.8.3 (`T-MISTER-NSFE-NSF2`).
- **The Vs. System**: the cabinet around mappers 1, 2 and 206 on both builds and
  mapper 99 on the headline build, the nine PPU types with the four 2C04
  palettes, DIP switches, **Coin** and **Service**. Not built: the DualSystem,
  the Vs. light gun and the protection chips (`T-MISTER-VS-DUAL`, `T-MISTER-VS-GUN`,
  `T-MISTER-VS-PROTECTION`); mappers 67, 75 and 151 came with v3.8.3.
- **The VRC7's FM sound** (headline build), written from Yamaha's and the NESdev
  wiki's documents and equal to this emulator's sound sample for sample.
- **A band-limited sound option**, off by default on both builds, until it has
  been heard on a board; `Direct`, the default, is the earlier sound to the bit.
- **Fixes:** Disk System saves (above), four-screen cartridges, and a stray
  pixel in a top corner of the picture, as old as the published core (v2.6.7,
  v2.6.11, v3.0.0 and v3.7.5, rebuilt for simulation, all draw it).
- **Verification at v3.8.0:** `VERIFY=1` against this repository's v3.8.0 release head
  reproduced every stem byte for byte (339 of 339); the mutation tables are now
  checked against the RTL before anything is built, so a row that no longer
  edits the code fails instead of passing vacuously.

**KI-1 stays a known limit.** A battery save that is still being written is cut
short when another game is started before MiSTer's "Saving..." message has
gone. MiSTer's menu offers no game until then by itself, so the advice is to
wait for the message. The fix the v3.7.4 plan proposed, letting the write-back
finish, would write the old game's RAM into the next game's `.sav`, because the
framework has switched the file by then, so it is not built
(`T-MISTER-KI1-WRITEBACK-FINISH`, closed by the maintainer on 2026-12-20). This
comes from reading MiSTer's framework, not from a board.

<picture><source media="(prefers-color-scheme: dark)" srcset="images/mister/builds-dark.svg"><img src="images/mister/builds-light.svg" alt="Two groups of bars per resource, ALMs, M10K blocks and DSP blocks, for the off-die and the on-die (Lite) build, comparing v3.8.2 with v3.8.3. ALMs rise from 28,481 to 28,779 off the die and from 24,274 to 24,841 on it, against a device total of 41,910; M10K stays at 197 and 476, of 553; DSP stays at 52 and 37."></picture>

*The two builds' fitter resources, v3.8.2 against v3.8.3. Sources: the
Fitter summaries of each release's compiles, and the device totals in its `docs/rtl-subset-policy.md`. Drawn by
[`images/mister/plots.py`](images/mister/plots.py).*

<picture><source media="(prefers-color-scheme: dark)" srcset="images/mister/seed-sweep-dark.svg"><img src="images/mister/seed-sweep-light.svg" alt="A scatter of worst setup slack against worst hold slack for each fitter seed tried. A shaded corner marks the release bar, at least +0.20 ns setup and +0.10 ns hold. Of the v3.8.3 sweep, on-die seeds 10 and 16 fall outside it, both with negative setup slack, and seed 8 (+0.270, +0.109) is inside and pinned; off-die seeds 8, 10, 13, 14, 15 and 16 fall outside and seed 1 (+0.387, +0.115) is inside and pinned. Hollow markers show an earlier eight-seed study of an older RTL, most of whose seeds miss one of the two bars."></picture>

*Why one seed per build: a compile on a new day is a new placement, and the
margins move by tenths of a nanosecond from seed to seed. v3.8.2's seeds, 10 on
the die and 8 off it, were among those tried again, and both missed. The first seed tried that
met the bar is pinned.
At every seed but the off-die 16 the tightest setup path is on `pll_hdmi`, in the
framework's scaler, not in the console.
Source: the sibling's `RustyNES.qsf` (v3.8.3 seed table and the superseded study of
RTL `3be4462`).*

## The firewall applies to HDL

`NES_MiSTer` and `fpganes` `rtl/` are **strict black boxes**: never opened, read,
quoted or transcribed. This is the same rule
`docs/ai-emulator-provenance-guardrails.md` states for emulator source, extended
to hardware description.

- **Permitted:** instantiating a third-party core as an opaque testbench module
  and comparing its *outputs* against ours.
- **Not permitted:** reading its source, constants, tables, identifier names or
  comments - not "for reference", not once.
- **Anything unimplementable from documentation escalates to a new ADR before any
  source is opened.**

Enforcement is mechanical rather than dispositional: the repositories stay
physically outside the workspace, and CI carries a path denylist plus an
identifier grep - the same shape as the `/ref-proj/` guard.

> **What the identifier grep is (2026-11-15).** Until v3.7.1 the sibling's CI
> carried only the path denylist (it fails if a directory named `NES_MiSTer`
> or `fpganes` is in the tree) and an SPDX-header check; the grep was claimed
> here and not built. v3.7.1 adds it: `tb/check_hdl_firewall.py`, run with its
> self-test in the sibling's CI, fails when a black-boxed core's name,
> repository path or author's handle appears in `rtl/`, `tb/` or the Quartus
> build inputs. **It is a tripwire for references, not evidence that nothing
> was copied.** It cannot match those cores' module, signal or constant names,
> since listing them would mean reading their source; logic transcribed with
> every name changed passes it. Independence rests on the rule and on review,
> as [ADR 0037's amendment of 2026-11-15](adr/0037-mister-fpga-core-independent-hdl-implementation.md#amendment-2026-11-15-what-the-identifier-grep-does-and-does-not-catch)
> records.

The same rule, as the project states it in
[`agents/provenance-firewall.md`](agents/provenance-firewall.md) and the sibling
states it in `docs/provenance.md`, covers **any other NES `rtl/`** as well. Two
further terms bind HDL work:

- **The firewall is per-region, not per-repo.** Files in this repository carrying
  a `// Provenance:` header disclose a region derived from a GPL reference
  emulator. The sibling may read them, like the rest of this repository, at any
  time (maintainer, 2026-12-21; ADR 0037's amendment of that date), but porting
  one into SystemVerilog is a derivation of the third-party source: it carries
  that source's licence and attribution into the sibling (a site comment, its
  `docs/provenance.md` and `NOTICE`), and is flagged for review, never done
  silently. List them with `grep -rln "^// Provenance:" crates`; the command is
  the authority.
- **The TriCNES exception does not lift the HDL rule.** TriCNES may be consulted
  under the terms in `agents/provenance-firewall.md`, and only for this
  emulator; it opens no HDL source.

## `crates/rustynes-cosim`

A pure wrapper over `rustynes-core`. It adds **no** core API and changes **no**
core behaviour; it is additive, absent from the default build, and its presence
cannot move AccuracyCoin or nestest.

### It is excluded from the workspace, deliberately

`rustynes-cosim` is in the root manifest's `[workspace] exclude`, not its
`members`. That is the only mechanism that makes the isolation real.

The crate enables trace features on `rustynes-core`, and **cargo unifies
features across a workspace build**. As a member, it made `cargo build
--workspace` compile the core with the union, so every workspace build linked
the **instrumented** per-cycle PPU tick loop - `irq-timing-trace` selects a
different loop, not an inert branch - and the accuracy battery
(`cargo test --workspace --release --features test-roms`) validated a scheduler
no user runs. The measured cost was small (+1.2% to +1.9% on `full_frame`, below
the 3% adoption bar), which shows the fix was never about speed: a gate pointed
at the wrong code path is wrong at any percentage.

**What exclusion costs, and how each cost is closed:**

| Cost | Closed by |
|---|---|
| Cannot use `field.workspace = true`; version/edition/license/lints duplicated | `cosim_manifest_audit.rs` asserts every duplicated value equals the workspace's |
| Someone re-adds it to `members` | the same audit asserts it is still in `exclude` |
| `cargo fmt --all` / `clippy --workspace` / `test --workspace` do not reach it | explicit `fmt`, `clippy` and `test` steps in `ci.yml` |
| Its dependencies leave the workspace `cargo deny` graph | today only `sha2`, already in the graph; re-check if that changes |

### Crate types

`["rlib", "staticlib", "cdylib"]` - `rlib` so the golden-export binary and the
crate's own tests use the safe Rust API directly, `staticlib`/`cdylib` so a
Verilator C++ testbench links the same code through the C ABI.

### The trace features are mandatory

`Cargo.toml` enables `cpu-boot-trace`, `irq-timing-trace`, `ppu-fetch-trace`,
`cpu-instr-cycle-trace`, `cosim-interrupt-inject` (ADR 0038) and `debug-hooks`
on `rustynes-core` unconditionally, rather than re-exposing them as this crate's
own optional features. A build without them would compile, link, run, and export
**empty** goldens - an absence of signal that reads exactly like agreement.
Making them mandatory turns that into a compile error. Each one's comment in
`Cargo.toml` records how it was shown to change no emulated output.

The one optional feature, `ppu-state-trace`, is **off by default** and is a
diagnostic: it compiles out the core's fast dot path, and the default build is
the control that `tests/fast_path_does_not_bypass_the_fetch_trace.rs` needs.

### The power-on frame latch

The PPU is constructed at dot 340 of the pre-render line, so the 7-cycle reset
sequence ticks past the frame wrap and leaves `frame_complete` latched. **The
first `run_frame()` after construction therefore consumes that latch and returns
without stepping a single cycle.**

A bare `for _ in 0..n { run_frame() }` would emit an (n-1)-frame golden under a
manifest claiming n. `Oracle::advance_frames(n)` therefore gates on the **frame
counter**, not the call count, and bails out on a jammed CPU. The behaviour is
pinned by `the_first_run_frame_after_power_on_advances_nothing`, so a core change
that removes the quirk fails a test that names it rather than silently altering
every golden's length.

## Golden formats

`nes_golden_export --rom <path> --out <dir>` writes, under `<dir>`, the
artifacts its flags arm (the binary's module documentation and its usage
message list every flag):

| File | Format | Consumed by |
|---|---|---|
| `<stem>.boot.bin` | `CpuBootTrace` binary - 12-byte magic `RUSTYNES_CPU`, schema version, packed records | `cpu_boot_trace_diff` |
| `<stem>.irq.csv` | per-CPU-cycle IRQ/bus CSV, two samples per cycle | `scripts/irq_trace_cross_diff.py` |
| `<stem>.ckpt.bin` | rolling per-cycle hash checkpoints, `(u64 through_cycle, u64 hash)` LE, headerless | `checkpoint_diff` |
| `<stem>.obs.bin` | full-capture observable stream, repeated 16-byte records | the testbench's self-diff and bus gates, and a located-window re-run |
| `<stem>.index_fb.bin` | 256x240 little-endian `u16`, **pre-palette** | the testbench's frame comparison |
| `<stem>.index_fb_frames.bin` | every frame's index framebuffer in order (`--fb-every-frame`) | per-frame picture gates |
| `<stem>.fetch.bin` | per-dot PPU bus addresses, 12-byte records (`--fetch-trace`) | the PPU fetch gates |
| `<stem>.apu.bin` | per-CPU-cycle **integer** channel levels, 16-byte records (`--apu-trace`) | the APU gates |
| `<stem>.ext_audio.bin` | per-CPU-cycle expansion audio, 12-byte records (`--ext-audio-trace`) | the expansion-audio gate |
| `<stem>.ppu_state.csv` | per-dot PPU model state (`--ppu-state-trace`, feature-gated) | **diagnosis only** |
| `<stem>.ram_init.bin` | 2 KiB CPU work RAM **before** execution | the testbench, so its memory starts where the oracle's does |
| `<stem>.ram.bin` | 2 KiB CPU work RAM after the run | `accuracy_coin_catalog::decode_results` |
| `<stem>.manifest.txt` | provenance | humans, and the drift guard below |

**`--sync` (v3.7.4, DB-2, off by default).** Adds the 6502 SYNC
(opcode-fetch) bit to the three `--irq-trace` artifacts: a 24th `irq.csv`
column `sync`, flag bit 4 of every `obs.bin` record, and therefore the
`ckpt.bin` hashes; the manifest gains `sync = true`. SYNC is high on an
instruction's opcode fetch and on the discarded fetch that opens an interrupt
sequence (Visual6502 wiki, "6502 Timing States"); the 2A03 brings no SYNC pin
out, so it is the CPU core's T1 state recovered from the instruction boundary.
A DMA that steals the bus on an opcode fetch does not move SYNC onto its
halt or transfer cycles: SYNC marks the CPU's own completed opcode read
(`sync_bit_is_observation_only.rs` pins this with a looping DMC sample).
It is opt-in because this repository's testbench consumes the default
artifacts: `tb/checkpoint.h`'s decoder rejects flag bit 4 and the CSV readers
expect 23 columns. Without `--sync` every artifact is byte-identical to the
exporter before it: the nestest recipe (170 frames, `--irq-trace 5316814`)
exported by v3.7.4 and by `origin/main` at `5416b44d` gave the same SHA-256
for all seven files, and with `--sync` all 5,062,680 `obs.bin` records equal
the default stream once bit 4 is masked (1,688,287 SYNC cycles, all CPU reads,
167 of them interrupt fetches each followed 7 cycles later by the handler's).
Adopting it in the testbench needs the decoder to accept bit 4 and the RTL to
drive SYNC, gated off during DMA halt and transfer cycles (a real 6502 holds
T1, and so SYNC, high while RDY stalls it; this oracle marks only the CPU's
completed read); until then the sibling's hashes do not include it.

The framebuffer is exported **pre-palette** on purpose: a palette difference must
not be able to masquerade as a rendering difference. A trace that is armed and
fills its capacity is refused rather than written short (see *A
capacity-limited trace refuses*, below).

### The manifest is not decoration

The determinism contract covers the framebuffer and audio. It says **nothing**
about trace-format stability, and `cpu_boot_trace` has a history of being
reshaped. A routine RustyNES accuracy fix can therefore change a golden and turn
the sibling red for a reason unrelated to its RTL.

The manifest records the ROM SHA-256 (and, for a disk image booted with
`--bios`, the BIOS's), the seed, the **requested and actually simulated** frame
counts, the `run_frame()` call count, the cumulative CPU cycle count, the
checkpoint interval and counts, and the emulator version - so a red diff is
attributable to the right side of the boundary in one look rather than by
bisecting two repositories. Requested and actual are recorded separately because
they can legitimately differ: a ROM that jams stops advancing frames, and the
export still succeeds. What must never happen is the manifest claiming a frame
count that was not simulated.

A run option that changes what the ROM **executes** is recorded in the manifest:
`press_start` (as `A:B`, or `none`), the stimulus devices, `sprite_limit_off`.
Lines for options added later are written only when the option is given, so every
earlier manifest stays byte-identical.

### Input-device and cheat stimuli

The input and cheat gates need a golden with the same device attached on this
side. These exporter flags attach one for the whole run:

| Flag | Attaches | Manifest line |
|---|---|---|
| `--four-score P1:P2:P3:P4` | the Four Score, with four pads' button bytes (two hex digits each, `Buttons` bit order) | `four_score = 01:82:44:a8` |
| `--vaus POS:FIRE` | an NES (7-pin) Arkanoid controller on `$4017`: knob position (two hex digits) and fire (`0`/`1`) | `vaus = a7:1` |
| `--zapper X:Y:TRIG` | an NES Zapper on `$4017`: aim point (two hex digits each) and trigger (`0`/`1`) | `zapper = 0a:7f:0` |
| `--vs DIP:COIN:SERVICE:PPU` | a Vs. System cabinet's inputs: DIP switches (two hex digits, switch 1 in bit 0), coin switches (`0`-`3`, a bit each), service button (`0`/`1`), and the PPU by its NES 2.0 number or `-` for the header's | `vs = a5:2:1:a` |
| `--vs-gun X:Y:TRIG` (v3.8.4) | the Vs. System's light gun on `$4016`, its fields as in `--zapper` | `vs_gun = 80:70:1` |
| `--genie CODE` (repeatable) | a 6- or 8-letter Game Genie code | `genie = SXIOPO,YYKPOYZZ` |

They call the emulator's existing models (`Nes::set_four_score`,
`Nes::set_paddle`, `Nes::set_zapper`, `Nes::set_vs_dip` and its neighbours,
`Nes::add_genie_code`) and change no emulated behaviour of their own, so
`EMULATION_EPOCH` does not move. The inputs are held **constant** for the run: a frame-windowed schedule would need the
DUT's testbench to reproduce the frame boundaries, and a stimulus ROM that reads
the device every frame exercises every bit of it anyway.

`--nsf` makes `--rom` an NSF music file, on its starting song or on `--song N`
(from 1), and the manifest records `nsf_song`. The player is the emulator's own, so
such a golden holds another player to what the tune does inside a call of INIT or
PLAY, not to the cycles between calls.

These requests are refused rather than exported: `--four-score` with
`--press-start` (both write port 1's buttons), `--four-score` with `--vaus` (the
NESdev Arkanoid page: "No version is compatible with four player adapters"),
`--zapper` with `--vaus` or `--four-score` (all three use port 2, and the last
attached device would win it), `--vs` with any of those three, with `--bios`
or with `--nsf` (its inputs are the port bits they answer on, and neither a disk
image nor a music file has a cabinet),
`--vs` or `--vs-gun` on an image whose header declares no Vs. System, `--vs-gun` with
`--press-start` or any other device (it takes the right stick's place), a PPU number NES 2.0
reserves, two codes patching one address (the emulator
keeps one code per address, so the manifest would list a code that never
applied), and an undecodable code. The parsers, the refusals, the
manifest lines and the attach path are tested in the binary's `device_tests`;
the attach test runs a ROM that strobes the ports and reads them back, so a flag
that parsed and attached nothing fails it.

## The null-DUT gate

Rung 0's half of the ladder that lives here: feed RustyNES's own golden back in
as if it were the DUT and require zero divergences. Its tests are in
`crates/rustynes-cosim/src/lib.rs`, and the second and third exist because the
first alone proves less than it appears to.

- **Two independent exports are byte-identical** across the boot trace, the index
  framebuffer, work RAM, the cycle count and the call count
  (`the_null_dut_self_diff_is_zero_across_every_format`). This is the determinism
  contract observed at this crate's boundary; if it fails, a pre-generated golden
  is *not* the trace a lockstep run would produce and replay-as-oracle is
  unsound.
- **A one-bit corruption is caught**
  (`a_single_flipped_bit_is_not_mistaken_for_agreement`). A comparator that always
  reports agreement passes a self-diff trivially.
- **Five frames is five NTSC frames' worth of cycles**, in six `run_frame()`
  calls (`five_frames_requested_is_five_frames_of_cycles`), checked in integer
  half-cycles without trusting the counter that produced the number.

The cross-repository half is the sibling's `tb/selfdiff_check.sh`: it exports
goldens from the oracle, re-derives the checkpoints in C++ from `.obs.bin`
alone, compares them, and then, **in the same invocation**, flips one bit and
requires the divergence to be located - because a positive control alone is
satisfiable by a comparison that always agrees. It needs both repositories and a
test ROM, so it is not in CI; it exits **77** and says why when it cannot run, a
skip that reports itself rather than a silent pass.

## Replay, not lockstep

Build time: RustyNES emits goldens. Run time: Verilator runs the DUT, the C++
testbench writes **the same byte formats**, and the diff tools compare them.

The determinism contract makes this *equivalent* to lockstep - same seed + ROM +
input yields a bit-identical framebuffer and audio, so a pre-recorded trace is
exactly the trace a lockstep run would have produced. It is additionally better in
two ways: goldens are re-diffable without re-simulating, and the two sides can run
on different machines at different times. `Nes` exposes `run_frame()` and
`step_instruction()` and nothing finer, so lockstep would also need new core API
on the hot path.

The DUT is the **third** writer of `CpuBootTrace`, after the oracle itself and
`scripts/mesen2_cpu_boot_trace.lua`; `cpu_boot_trace_diff` reads it unmodified.
The comparison tooling does not know one side is hardware.

### No DPI-C

DPI-C would push `import "DPI-C"` into RTL that must also pass Quartus, then
require `` `ifdef SIMULATION `` guards - the exact construct that lets a simulated
netlist drift from the synthesised one.

Instead, observation ports live in `tb/nes_top_cosim.sv`, **never listed in
`files.qip`**, plus Verilator `--public-flat-rd` hierarchical reads. Net synthesis
impact: zero.

### Hash first, capture on divergence

A 4200-frame AccuracyCoin run is ~125 M CPU cycles, which as per-cycle CSV is
~7.5 GB per side. Both sides instead chain a 64-bit hash over the per-cycle tuple
and compare checkpoints every 4096 cycles (`DEFAULT_INTERVAL`) - **~480 KB** for
a full run at 16 bytes a checkpoint. On the first mismatch, re-run only that
window with full capture and waveforms. Implemented in
`crates/rustynes-cosim/src/checkpoint.rs`; measured on a real export, 3 frames of
AccuracyCoin (89,343 CPU cycles) is 5,372,427 bytes of `irq.csv` against 352
bytes of `ckpt.bin`.

#### What is hashed, and what deliberately is not

`CycleRecord` carries many fields, and most of them are *RustyNES's model*, not
hardware. `checkpoint::Observable` is the subset an external device-under-test
can genuinely produce, and `Observable::from_cycle_record` is the single place
the partition is applied - so widening it has to pass
`model_internal_state_cannot_cause_a_divergence`, which perturbs every dropped
field at once and asserts the hash does not move.

| In | Why |
|---|---|
| `cpu_cycle` | the axis both sides count on |
| `bus_access`, `bus_addr`, `bus_data` | pin-visible |
| `put_cycle` | the R/W phase half of the M2 cycle - pin-visible |
| `nmi_line` | a pin |
| `irq_line_at_low`, `irq_line_at_high` | the /IRQ pin, sampled twice per cycle |
| `pc` | **not** pin-visible; see below |

**The IRQ line is one wire.** `CycleRecord` splits its samples into
`irq_pending_mapper_*` and `irq_pending_apu_*`, which is RustyNES *attributing*
the assertion to a source. Hardware has a single wire-OR'd /IRQ input and cannot
make that distinction, so the pairs are OR'd before hashing. Hashing them apart
would fail a correct DUT for disagreeing about something it cannot observe.

**`pc` is DUT-observable, not pin-observable.** The 6502 does not expose its
program counter. It is in because the testbench wrapper can expose the internal
register and rung 1 compares it directly - but a `pc`-only mismatch means
something weaker than a bus mismatch.

`ppu_scanline`, `ppu_dot`, `ppu_frame` and `a12_events` are out of the hash.
A12 transitions are observable on the cartridge connector, so they are excluded
for **scope**, not observability; the PPU's address bus is compared through
`.fetch.bin` instead.

#### The hash must be reimplementable in ten lines of C++

The format-packing mismatch masquerading as an RTL bug is the risk this guards.
So the hash is **FNV-1a 64** - chosen because a testbench can reimplement it
without a library - and `Observable::encode` defines a fixed **16-byte
little-endian** layout with an explicit zero pad byte, so the C++ side cannot
hash uninitialised struct padding. Both are pinned to a hardcoded vector by
`the_wire_encoding_is_pinned_to_a_fixed_vector`; a reordered field fails that
test rather than producing a phantom RTL defect.

#### Three answers, and the third is the point

`checkpoint_diff <reference.ckpt.bin> <candidate.ckpt.bin>` exits `0` identical,
`1` diverged (printing the window to re-run), `2` usage/IO, and **`3`
inconclusive**. A truncated run, a DUT that stopped early, and two runs at
different intervals all produce "no divergence was found", and reporting that as
agreement is this project's recurring failure. A green job must mean the streams
were compared and matched, never that there was nothing to compare.

Cycle **alignment is checked before the hash**: two streams checkpointing at
different cycles cover different spans, so a hash difference between them says
nothing, and calling it a divergence would send a full-capture re-run at a window
where nothing is wrong.

#### Checkpoints must agree with full capture

Checkpoints approximate "where do these two runs first differ", traded for four
orders of magnitude of disk, and the scheme is worthless if the approximation
can disagree with the answer. `first_full_capture_difference` computes the answer
directly; `localisation_is_consistent` states the contract as a function.

| full capture says | the comparison must |
|---|---|
| identical | report `Identical` - anything else is a false positive, and a gate that cries wolf gets switched off |
| first differs at `k` | **not** report `Identical` - that false negative passes a wrong DUT |
| first differs at `k`, and it reports `Diverged` | name a window **containing `k`** |
| first differs at `k` | `Inconclusive` is an acceptable, honest refusal |
| identical | `Inconclusive` is **not** acceptable |

A divergence report naming the wrong window sends a full-capture re-run
somewhere nothing is wrong and returns "no problem here", which reads as evidence
the DUT is fine. A sweep in `checkpoint.rs` drives every run length around the
interval boundary, corrupting a different observable field at a different
position each time. The window before the first checkpoint is `Option<u64>`
(`None` = no prior checkpoint), so a divergence at cycle zero is located inside
its window, and `Divergence::contains` is offered so call sites do not
reimplement a boundary that is half-open at one end and open-ended at the other.

#### The CSV cannot re-derive the checkpoints, so `.obs.bin` exists

`irq.csv` does not carry `pc` or `put_cycle_post`, so an external testbench
reading the CSV cannot reproduce the checkpoint hashes. `<stem>.obs.bin` is
repeated 16-byte records in the **same wire encoding the hash folds**,
headerless: the only artifact the checkpoints can be independently re-derived
from, and the input a re-run of a located window consumes. The CSV is kept
unchanged, because `scripts/irq_trace_cross_diff.py` and the committed
`crates/rustynes-test-harness/golden/irq_trace/*.csv` depend on its shape.

`Observable::decode` is the inverse, and it **refuses what it does not
understand**: a non-zero reserved pad byte, an undefined flag bit, an unknown
bus-access code, a short record, a stream length that is not a multiple of 16.
Reading a record from a newer producer as though nothing had changed is how a
*format* divergence gets reported as a *DUT* divergence.

The stream is emitted even when the checkpoints are refused for overflow. A hash
over a truncated trace claims a coverage it does not have; the records
themselves are just records, and are worth keeping for a re-run.

#### A capacity-limited trace refuses rather than truncating

`IrqTrace::push` drops records once it reaches the capacity it was armed with,
advancing an `overflow` counter. A checkpoint stream computed over a
dropped-record trace hashes *fewer cycles than it claims*, and the two sides then
disagree for a reason that has nothing to do with the DUT. So
`Oracle::take_checkpoints` returns `CheckpointError::TraceOverflowed`,
`rn_write_checkpoints` returns `-5`, and the exporter aborts rather than writing a
short stream. The APU trace is refused the same way, before anything is written.

#### One take, two artifacts

`Bus::take_irq_trace` **moves** the trace out, so asking for the CSV and then the
checkpoints yields `None` for whichever came second - and `None` is
indistinguishable from "never armed". `Oracle::take_irq_artifacts` derives both
from a single take; the hazard is pinned by
`taking_the_csv_first_leaves_no_trace_for_checkpoints`.

## What is a gate and what is diagnostic

| Surface | Role | Why |
|---|---|---|
| nestest CPU fields | **gate** | independent oracle - RustyNES is 0-diff against the Nintendulator log |
| per-cycle bus / IRQ samples (`.obs.bin`, `.ckpt.bin`) | **gate** | where 6502 implementations actually die |
| per-dot PPU addresses (`.fetch.bin`) | **gate** | real pins, so a correct chip cannot differ |
| `index_framebuffer` | **gate** | pre-palette, so palette cannot masquerade as rendering |
| integer channel levels (`.apu.bin`) | **gate** | 0-15 per channel, 0-127 DMC |
| cartridge expansion audio per CPU cycle (`.ext_audio.bin`) | **gate** | the board's own output code, before any mixer gain, compared without the oracle's level table (the VRC7's FM sound among them from v3.8.0) |
| AccuracyCoin RAM status vector | **gate** | compared entry for entry, including `Skipped` / `NotRun` |
| `ppu-state-trace` FSM fields | **diagnostic only** | encodes RustyNES's *modelling choices*, not hardware facts |
| mixed `f32` audio output | **diagnostic only** | the non-linear mixer and BLEP resampler are software artifacts |

The two "diagnostic only" rows are the load-bearing ones. Gating on
`ppu-state-trace` would force the HDL to transliterate a Rust data structure - bad
hardware, and an odd form of self-derivation given the black-box premise. Gating on
mixed `f32` audio would either force the HDL to reproduce a software resampler or
produce permanent unresolvable false failures.

**Every trace field is partitioned into hardware-observable versus model-internal
before any gate reads it.** A diagnostic may explain a failure; it never becomes
a gate.

**AccuracyCoin is a status vector, not a RAM compare.** The sibling's gate reads
the work-RAM dump through `accuracycoin_status`, which decodes it against the
catalog in `accuracy_coin_catalog.rs` and reports by test. Comparing 2 KiB of
work RAM answers a different question wrongly in both directions: it reports
scratch bytes as failures, and it reports two runs that never started the
battery as a pass. An all-`NotRun` vector is refused with a non-zero exit, and
the golden uses a window measured to reach every scored entry. **A pass count is
a claim about what ran**, so the coverage number is read alongside the agreement
number.

## How the ladder is run

The ladder is the sibling's `tb/regress.sh`: every co-simulation gate, run
against a golden directory, ending in one `TOTAL` line of passed, failed and
expected-fail gates, with skips counted and named.

```sh
# In the sibling repository.
tb/fetch-goldens.sh                       # clone the pinned oracle, export goldens/
VERIFY=1 tb/fetch-goldens.sh              # regenerate elsewhere, compare byte for byte
ORACLE=.oracle-pinned bash tb/regress.sh  # on-die ladder, against the pin
ORACLE=.oracle-pinned USE_SDRAM=1 LADDER_JOBS=6 bash tb/regress.sh   # off-die, pooled
```

**The pin.** `tb/fetch-goldens.sh` reads a full 40-hex-digit oracle commit from
`tb/ORACLE_COMMIT`, clones that commit into `.oracle-pinned/` (or uses
`ORACLE_DIR`), and exports every row of `tb/golden-recipes.tsv` into `goldens/`
(gitignored; `GOLDEN_DIR` overrides it). **Pinning is the point rather than a
caveat**: the determinism contract says nothing about trace-format stability, so
an unpinned oracle could turn the sibling red for a reason unrelated to its RTL.
Green means green against one recorded commit, and moving the pin is a
deliberate edit. `VERIFY=1` regenerates into scratch, leaves `goldens/`
untouched, and passes only if every artifact of every stem reproduces byte for
byte - which is how a moved pin is shown not to have moved a golden. Each
release records the pin and the `VERIFY=1` result.

**The goldens are the oracle's output, not a copy in the sibling.** Nothing from
this repository is vendored there: a second copy would be a drifting copy. The
`golden-provenance` gate compares every golden manifest's `rom_sha256` against
the ROM actually in the oracle checkout, and names each STALE or UNRESOLVED
golden rather than folding it into a count.

**The job pool.** `LADDER_JOBS=N` (N > 1) runs up to N gates at once; unset or 1
runs them one at a time. The log is replayed in gate order and the tally is
summed per gate, so a pooled run reads as the serial one. Each gate gets its own
scratch directory, a gate whose Verilator model is not yet built runs alone, and
gates naming the same ROM take a per-ROM lock. The mutation tables are JSON
(`tb/*_mutations.json`). Most are run by `tb/run_mutants.py` (`make -C tb
mutants`, `fc-mutants`, `nsf-mutants` and the rest), which applies each edit to
a fresh copy of `rtl/`, `tb/` and `sys/` under `tb/scratch/mutants/` and never
edits the checkout; `make -C tb mutant-tables-audit` (in CI) checks every table
against the current sources, so a row whose text has gone fails rather than
passing vacuously. The older in-place mutators, which edit the checkout's RTL
(`tb/mutate.sh` for the 6502 rung, `tb/mutate_apu.sh` driving
`tb/apu_mutations.json`, and `tb/mutate_gate.py`), and the ladder exclude each
other through `tb/scratch/rtl-mutation.lock`. The pool's acceptance test is the
serial run's verdict for every gate, on both builds, with a planted failure.

**Expected failures are graded both ways.** `run_xfail` runs the gate in full and
fails the suite **if it starts passing**, so a stale allowance cannot hide
coverage. Checkpoint streams that are not compared are listed in `CKPT_DENY` in
`tb/regress.sh`, each with its reason recorded beside it; where a stream is
denied, the stem is compared another way (per cycle by `tb/obs_diff9.py`, or on
the bus and the cycle of every /IRQ rise by `tb/irq_rise_diff.py`). A per-cycle
allowance fails both ways too: an allowed cycle that stops differing is a
failure.

**Where it runs.** `regress.sh` is not a hosted CI gate and says so: it needs the
goldens (gigabytes) and a cargo build of this repository's `rustynes-cosim`.
The sibling's hosted `ci.yml` runs the selftests, the `sys/` and provenance
checks, the RTL lint and subset check, the module gates and rung 1 against the
pinned oracle, and its job names say it is a subset. The whole ladder runs by
hand or through the sibling's `ladder.yml`, a manual-dispatch workflow on a
self-hosted runner.

**Where the current pass counts live.** Not here: counts go stale. The sibling's
`README.md` carries the current release's ladder row (on-die and off-die,
passed / failed / expected-fail), the run that produced it and the RTL it ran
on; each release's notes in `.github/release-notes/` carry the same figures for
that release.

## The oracle can be wrong

RustyNES passing AccuracyCoin in full is not "matches silicon". Where RustyNES is
wrong, co-simulation will drive the RTL confidently toward its bug.

Every rung is therefore labelled by whether it has an **independent** oracle:
nestest (Nintendulator) and the blargg ROMs do; trace fields with no third-party
counterpart do not, and are advisory only.

**It has happened.** `rtl/cpu_bus.sv` was written from
`nesdev_wiki/CPU_memory_map.xhtml` and `Open_bus_behavior.xhtml` and disagreed
with this emulator only in `$6000-$7FFF`. **The DUT was right.** An NROM board
decodes nothing there, so the window reads open bus;
`crates/rustynes-mappers/src/m000_nrom.rs` allocates 8 KiB of PRG-RAM
unconditionally, the iNES-era emulator default the wiki names as a problem, and
it lists games that break on the WRAM answer, *Low G Man* and *Battletoads &
Double Dragon* among them. Three rules follow:

1. **The ladder can catch the oracle.** That is demonstrated, not asserted.
2. **The response is to record, not to fix on the spot.** Changing it alters
   shipped behaviour on every iNES-header NROM cartridge and needs the NES 2.0
   WRAM-size field, the per-game database and the full accuracy battery. It is
   in [`accuracy-ledger.md`](accuracy-ledger.md) with its citation.
3. **The gate ROM is narrowed rather than the DUT bent.** `busopen045` reads
   `$4020-$5FFF` and not `$6000-$7FFF`, because a gate that fails for the
   oracle's limitation rather than the DUT's teaches the wrong lesson and
   eventually gets switched off.

**It happened again in v3.8.0.** The core's VRC7 FM sound was written from
Yamaha's and the NESdev wiki's documents, and where they and this emulator
differed the core followed the documents: `$E000` bit 6 silences and clears the
sound and bit 7 does nothing to it, and the chip sits 11 dB above a 2A03 pulse.
This emulator had the two bits the other way round since v1.0.0, which silenced
the FM music of every VRC7 game, and played the chip 19.3 dB too quietly; v3.8.0
corrects both (the "Expansion-audio level — VRC7 FM" row of
[`accuracy-ledger.md`](accuracy-ledger.md), and the sibling's ledger 3.150 and
3.151). The levels of the Sunsoft 5B and the Disk System moved to their
documented values in the same release, in both repositories.

**A fix that greens the gate is not evidence the fix is right**, on an
oracle-defined compare surface: a compensating delay outside the real cause can
produce the same verdict. And **a green mutation catalog does not establish that
constants are individually right** - only that the combination in the tree is
not detectably wrong on the current stimulus. Cross-checking each constant
against documentation is a separate activity.

**Where disagreements are recorded.** Each place the DUT, this emulator and the
public documentation differed, which one won, and why:

- the sibling's `docs/oracle-vs-documentation.md` - the umbrella three-way
  ledger (the CPU, the PPU, the bus, the cartridge and the system substrate);
- the sibling's `docs/apu-oracle-vs-documentation.md` - the APU's deeper chapter,
  in the same categories; an item closes only when a gate exercises it **and** a
  mutation against it is caught;
- this repository's [`accuracy-ledger.md`](accuracy-ledger.md) - where the oracle
  itself was found wrong.

## Rung status

Strictly ordered: a rung may not start until the one below is green. This is the
state at v3.8.0, from the sibling's `README.md` ("The verification ladder") and
its `docs/rung*.md`; those are authoritative if they disagree with this table.

| Rung | Gate | Independent oracle? | Status |
|---|---|---|---|
| 0 · harness | null-DUT self-diff = 0 across every format | n/a | closed |
| 1 · 6502 functional | nestest 0-diff; per-cycle bus equality over blargg's `instr_test-v5` | **yes** - Nintendulator, blargg | closed |
| 2 · 6502 cycle-exact | per-cycle bus equality + swept interrupt injection (ADR 0038) | partial - blargg `cpu_interrupts_v2` | closed |
| 3 · 2C02 | pre-palette `index_framebuffer` equality, fetch and register gates | no | closed |
| 4 · 2A03 | integer channel levels, **not** the mixed `f32`; bus equality on blargg's battery | **yes** - blargg's APU suites | closed |
| 5 · NROM + AccuracyCoin | status vector identical **entry for entry** | no | closed |
| 6 · MiSTer integration | boots on hardware from one `.rbf` | n/a | **open** - no board has run it; `docs/bringup.md` reads NOT RUN |
| 7 · mappers + SDRAM | per-board bus and frame equality; SDRAM timing against a real part | no | banking green and shipped, with expansion audio, NSF and the Vs. System; the SDRAM path is unverified on hardware |

Rungs 0-5 are pure simulation and need no hardware. Rung 7's SDRAM controller
runs the headline build and its ladder, but its pin constraints are provisional
and its read capture assumes zero board delay (the sibling's `docs/sdram.md`).

Per-rung records, in the sibling: `docs/rung1-6502.md`, `docs/rung3-ppu.md`,
`docs/rung4-apu.md`, `docs/rung5-accuracycoin.md`, `docs/rung6-integration.md`,
`docs/rung7-mappers.md`. How rungs 1 to 5 were closed, release by release, is in
[`archive/mister-history-v2.5-to-v3.0.md`](archive/mister-history-v2.5-to-v3.0.md).

## Where to read more

- **The sibling repository**,
  [`doublegate/RustyNES_MiSTer`](https://github.com/doublegate/RustyNES_MiSTer)
  (private): `README.md` (current features, the two builds, the current ladder
  row, installation), `docs/provenance.md`, `docs/bitstream-release.md`,
  `docs/golden-fetching.md`, `docs/rtl-subset-policy.md` (the Quartus 17.0.2
  subset, fitted rather than read), `docs/bringup.md`.
- **Agent notes:** [`agents/mister-cosim.md`](agents/mister-cosim.md) - measured
  findings and traps for this boundary, each with its evidence.
- **History:**
  [`archive/mister-history-v2.5-to-v3.0.md`](archive/mister-history-v2.5-to-v3.0.md)
  (frozen) for v2.4.1 to v3.0.x, and `CHANGELOG.md` after that.
- **Each bitstream pair's md5, seed and timing margins:** that release's notes in
  [`.github/release-notes/`](../.github/release-notes/), and the sibling's
  `README.md` and `CHANGELOG.md`.
