# 37. A MiSTer FPGA NES core: an independent HDL implementation verified against RustyNES, not a port

Date: 2026-08-20

## Status

Accepted. Opens the **v2.4.1 - v2.5.0 "Fabric"** line and the v2.6-v2.9 programme
that follows it. Extends the reference firewall of
`docs/ai-emulator-provenance-guardrails.md` from emulator source to **HDL source**.
*(Amended 2026-09-22 by [ADR 0041](0041-hardware-release-is-v3.0.0.md): the programme now ends at **v3.0.0**, the hardware-verified core, after the v2.7.x–v2.9.x audit lines.)*
Does not supersede any ADR.

## Context

The request was for "an initial MiSTer FPGA core port from RustyNES". Research
turned up five facts that shape what is actually buildable, each stated here
because the decision is built around them rather than despite them.

**There is no port path.** A MiSTer core is SystemVerilog compiled by Quartus
17.0.2 into a Cyclone V bitstream. Rust does not become a bitstream, and
high-level synthesis of a cycle-accurate emulator's control flow is not a
technique that produces usable hardware. What is buildable is a **new NES
implementation in SystemVerilog, written from public hardware documentation**,
with RustyNES serving as a **verification oracle**. That is the one role RustyNES
is uniquely equipped for and the reason to attempt this here rather than
elsewhere.

**`NES_MiSTer` already exists**, is GPL-3.0, covers ~150 mappers and FDS, and
scores 121/125 on AccuracyCoin -- where real Famicom AV hardware also scores
~121/125. Its four remaining failures are edge PPU behaviour where hardware
agrees with it. There is no published accuracy headroom, and MiSTer's
contribution guidance discourages redundant cores. **A second NES core may be
declined.**

**The Retro Remake SuperStation One is the same target, not a second one** -- a
Cyclone V with 128 MB integrated SDRAM that runs MiSTer cores directly. One
`.rbf` serves both boards. It removes a hardware prerequisite (a DE10-Nano needs
the SDRAM add-on for any NES core, since the NES reads cartridge ROM directly),
and Retro Remake hosts cores itself, so it is also a **second possible home** if
MiSTer-devel declines.

**RustyNES has no per-cycle step.** `Nes` exposes `run_frame()` and
`step_instruction()` and nothing finer. Live cycle-lockstep would require new
core API on the hot path.

**The schedule does not fit by roughly an order of magnitude.** A from-scratch
cycle-accurate NES core with per-cycle gating is 7-13 months of full-time work;
the demonstrated release cadence puts v2.4.1..v2.5.0 at two to four weeks.

## Decision

**1. Write the RTL independently; use RustyNES as an oracle.** Hardware behaviour
is a fact and may be implemented from `nesdev_wiki/`, `ref-docs/`, datasheets,
die studies and RustyNES's own subsystem specs. The specific code expression of
another implementation is copyrighted.

**2. Extend the reference firewall to HDL.** `NES_MiSTer` and `fpganes` `rtl/`
are **strict black boxes** -- never opened, read, quoted or transcribed.
Instantiating a third-party core as an opaque module to compare *outputs* is
permitted; reading its source is not. Anything unimplementable from documentation
escalates to a new ADR **before** any source is opened. This is the same rule
`ref-proj/` already encodes for emulator source, and it is enforced the same way:
the third-party repositories stay physically outside the workspace.

**3. Replay, not lockstep.** RustyNES emits goldens ahead of time; the Verilator
testbench writes the **same byte formats** from the DUT; the diff CLIs that
already exist compare them. The determinism contract -- same seed + ROM + input
yields a bit-identical framebuffer and audio -- makes a pre-recorded trace
*exactly* the trace a lockstep run would have produced, so this is not a
weakening. It is additionally better in two ways: goldens are re-diffable without
re-simulating, and the two sides can run on different machines at different times.
`scripts/mesen2_cpu_boot_trace.lua` already writes `cpu_boot_trace` from a foreign
emulator, so the FPGA testbench becomes the format's *third* writer, not its
first.

**4. No DPI-C.** It would push `import "DPI-C"` into RTL that must also pass
Quartus, then require `` `ifdef SIMULATION `` guards -- the exact construct that
lets a simulated netlist drift from the synthesised one. Observation ports live
in `tb/nes_top_cosim.sv`, never listed in `files.qip`, plus Verilator
`--public-flat-rd` hierarchical reads. Net synthesis impact: zero.

**5. Hash first, capture on divergence.** A 4200-frame AccuracyCoin run is
~125 M CPU cycles, which is ~7.5 GB of per-cycle CSV. Both sides instead chain a
64-bit hash over the per-cycle tuple and compare checkpoints every 4096 cycles
(244 KB for a full run); on the first mismatch, binary-search the window and
re-run only that window with full capture. This is a rung-0 design constraint,
not a later optimisation.

**6. Two repositories.** `crates/rustynes-cosim` here; the RTL in a sibling
`RustyNES_MiSTer`. MiSTer's fixed `rtl/` + `sys/` + `releases/` layout fights
Cargo's, and `sys/` carries its own licence terms.

**7. Scope v2.5.0 to "the 6502 rung closes".** The co-simulation harness plus a
cycle-exact 6502, gated on nestest 0-diff and per-cycle bus equality. PPU, APU and
MiSTer integration become the v2.6-v2.9 programme. Stating this now is better
than discovering it at v2.4.6.

**8. The emulation core is untouched.** **AMENDED by [ADR 0038](0038-cosim-interrupt-injection-api.md) (2026-08-23):** one default-off, feature-gated interrupt-injection API is admitted for rung 2's sweep, under constraints that void the decision if the byte-identity or zero-cost checks fail. The claim is therefore "untouched in the default build", and must be restated that way rather than quoted unqualified. No behaviour change to
`rustynes-{cpu,ppu,apu,mappers,core}`, no new hot-path API. AccuracyCoin stays at
141/141 on the RAM decoder and nestest stays 0-diff. `rustynes-cosim` is additive
and absent from the default build.

## Consequences

**Gained.** The verification apparatus is a deliverable in its own right and
retains its value even if the core is declined as a duplicate -- MiSTer's guidance
now explicitly asks that AI-assisted contributions "include some evidence of
quality and accuracy testing", and per-cycle co-simulation against a 141/141
oracle is a stronger form of that evidence than any existing core can show.
Building the harness also exercises RustyNES's trace formats against a genuinely
foreign consumer, which is how format defects surface.

**Paid.** The black-box rule is hardest to keep exactly where debugging pressure
is highest: when the DUT and RustyNES disagree at dot 260 of scanline 241 and the
documentation is ambiguous, the pull toward reading `NES_MiSTer` is maximal. The
mitigation is mechanical rather than dispositional -- a path denylist and
identifier grep in CI, and the repositories kept off disk.

**Accepted risk: the oracle can be wrong.** 141/141 on AccuracyCoin is not
"matches silicon". Where RustyNES is wrong, co-simulation will drive the RTL
confidently toward its bug. Mitigation: every rung is labelled by whether it has
an **independent** oracle. nestest (against the Nintendulator log) and the blargg
ROMs do; trace fields with no Mesen2 counterpart do not, and are advisory only.

**Accepted risk: cross-repository golden drift.** The determinism contract covers
the framebuffer and audio; it says nothing about trace-format stability, and
`cpu_boot_trace` is at schema version 1 with a history of being reshaped. A
routine RustyNES accuracy fix can therefore turn the FPGA repository's CI red for
a reason unrelated to its RTL. Mitigation: pin the RustyNES commit, encode its
hash in the golden filename, and record provenance in a manifest beside every
golden set.

**Open, with a scheduled experiment.** If any `Template_MiSTer` `sys/` file is
GPL-2.0-**only**, the combined bitstream is undistributable and the RTL must be
GPL-2.0-or-later instead. Tabulating every licence header in `sys/` is an hour of
work and must happen **before any RTL is written** -- relicensing after 10k lines
exist is precisely the failure `docs/originality-and-provenance.md` documents.

## Amendment (2026-10-07): when the board and the oracle disagree, and the Provenance-headered families

Two maintainer decisions taken while the v3.1 to v4.0 line was planned
([`v3.1-to-v4.0-line-plan.md`](../../to-dos/plans/v3.1-to-v4.0-line-plan.md),
D13 and D15). Both extend "Accepted risk: the oracle can be wrong" now that a
board will run the core.

**D13: the board against the oracle.**

- When the SuperStation One contradicts the oracle (palette, video timing,
  OAM corruption, APU power-on phase, or anything else), the board wins **only
  where it agrees with documented hardware behaviour**. A board result with no
  documentary support is recorded, not adopted.
- When it wins, the RTL and the oracle are fixed **in the same release**, red
  first, with an `EMULATION_EPOCH` rise (ADR 0045).
- Each case gets its own dated amendment to this ADR, naming the measurement.

**D15: families whose oracle source carries a `// Provenance:` header.**

- These are N163, FME-7/5B, VRC7 with its OPLL, Bandai FCG, FDS, Vs. System,
  and any other family the command finds: `grep -rln "^// Provenance:" crates`.
- Their RTL is written from rungs 1-3 of the escalation ladder: documentation,
  the Internet, and black-box comparison of outputs.
- **Rung 4, reading the derived oracle region, needs a dated amendment to this
  ADR naming the maintainer as the authoriser, one per family, before anything
  is read.** The derivation is then declared in the sibling: a site comment,
  its provenance document, and `NOTICE`.
- No rung-4 authorisation is given by this amendment.

## Amendment (2026-11-06): a rung-4 read of the PPU's ALE region, declared after the fact

**What happened.** While writing the MiSTer core's half of v3.6.2's attribute-read rule (ADR 0030's amendment of 2026-11-05: an attribute read takes the address its own ALE dot drove; the nametable read keeps the hybrid), the agent that wrote the RTL read, beyond the fix commit's diff (`e713c3c1`), the oracle's `ale_drive_at`, `drive_bus`, `ale_splice` and `ale_drive_data` in `crates/rustynes-ppu/src/ppu.rs`, to confirm the rule's scope. That file's `// Provenance:` header names its ALE / octal-latch address multiplex as ported from TriCNES (MIT). The TriCNES exception (the guardrails' section 3a) covers troubleshooting an AccuracyCoin test in the oracle and does not lift this ADR's HDL rule, so under D15 above this was a rung-4 read, made without the dated amendment that should have come first. The agent disclosed it in its own report.

**Decision (the maintainer, 2026-11-06).** Keep the RTL (sibling `8aae36b`, `rtl/ppu2c02.sv`'s `ale_hi` and `at_read_dot`) and declare the read. The rule it implements is the one ADR 0030's amendment states in prose, and the agent reports taking nothing from the functions beyond it. That is recorded as a claim for human and outside review, not a certification. The declaration is in the sibling: the site comment in `rtl/ppu2c02.sv` and the "Disclosures: oracle source read during v3.6.2" section of its `docs/provenance.md` (sibling `bf41f56`), and in a new sibling `NOTICE` carrying TriCNES's MIT notice, added whether or not the register is judged a derivative (CodeRabbit on #640).

**What does not change.** D15 still requires the amendment BEFORE a derived region is read. This one records a read after the fact and authorises nothing further. The next agent brief for sibling PPU work states the rule explicitly.

## Amendment (2026-11-15): what the identifier grep does and does not catch

**Context.** The Consequences above say the black-box rule is mitigated by "a path denylist and identifier grep in CI". Rewriting `docs/mister.md` on 2026-11-15 found that only the denylist existed: the sibling's CI failed on a `NES_MiSTer` or `fpganes` directory in the tree, and nothing grepped the sources.

**Decision (the maintainer, 2026-11-15).** Build the grep rather than amend the claim away. The sibling's `tb/check_hdl_firewall.py` (v3.7.1), run with its self-test in its CI, fails when a black-boxed core's name, repository path or author's handle appears in `rtl/`, `tb/` or the Quartus build inputs (`*.qsf`, `*.qip`, `*.sdc`, `*.tcl`). Documentation is out of scope, since it names `NES_MiSTer` legitimately (the stock core for hardware A/B tests, the firewall statement itself).

**What it does not do.** It is a tripwire for references, not evidence that nothing was copied. It cannot search for those cores' module, signal or constant names, because building that list would mean reading their source, which this ADR forbids. Logic transcribed with every name changed passes it. The rule itself, the escalation ladder, and human and outside review remain what independence rests on; a green run of this check is never to be cited as showing the RTL is independent. Its failure message says not to reword or delete a matching line: an attribution means derived code, which goes to the maintainer.

## Amendment (2026-12-21): the sibling may read the oracle's source at any time

**Decision (the maintainer, 2026-12-21).** Both repositories are ours, so the
MiSTer sibling may read RustyNES's own source at any time, for any family, with
no rung order and no per-family amendment before the read. This replaces, for
reads of the oracle, D15's "Rung 4 ... needs a dated amendment to this ADR
naming the maintainer as the authoriser, one per family, before anything is
read" and the 2026-11-06 amendment's "D15 still requires the amendment BEFORE a
derived region is read". The reads of `crates/rustynes-mappers/src/nsf.rs`
during the MiSTer NSF design (v3.8.0) were closed on this basis with no further
note (v3.8.1 plan, row S0.5).

**What does not change.** A region under a `// Provenance:` header is derived
from a third-party emulator, so porting it into the RTL is a derivation of that
source: it carries the source's licence (check the file's SPDX line, its
entry in `REUSE.toml`, which holds the complete licence expression, and its
provenance record in `docs/originality-and-provenance.md`, which names the
upstream source, its licence and its notice terms: `crates/rustynes-apu/src/opll.rs`, for one, is a
GPL-3.0-or-later file whose emu2413 source is MIT; a GPL-3.0-only file carries
GPL-3.0-only, ADR 0054) and its attribution in the
sibling, a site comment, the sibling's provenance document and `NOTICE`, in the
same change, and the port is flagged for review rather than made silently.
Third-party HDL (`NES_MiSTer`, `fpganes`, any other NES `rtl/`) and third-party
emulator source stay black boxes exactly as above; the TriCNES exception and its
ladder are unchanged. The current statement of both rules is
`docs/agents/provenance-firewall.md`.
