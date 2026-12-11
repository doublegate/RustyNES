# Digest findings, group 01 (digests 2026-08-31 to 2026-10-19, 15 digests)

Research agent report, 2026-12-10, saved verbatim. Research only: no
repository file was edited by the agent.

**Scope.** Part 2 (external news) of the 15 digests. Part 1 of each digest is
RustyNES's own release record and is not mined here.

**Firewall.** Read only: release notes; commit titles as quoted in the digests;
nesdev wiki pages and forum threads; the Rainbow `NES/mapper-doc.md`; the
AccuracyCoin commit list (a test ROM, not an emulator); the AprNes README. No
emulator source, no HDL, and no commit or PR diff was opened. The NES_MiSTer
items are recorded only from the digests' own prose.

## Summary

32 NES items and 6 cross-system items: 12 already in RustyNES, 7 partial, 6
new, 13 not applicable or unverified. (Review correction, v3.7.4 audit
of #707: the item table's Class column gives 14 already, 6 partial, 6 new and 12
not applicable or unverified, row 14-16 counted as three items. The table is
the record.) Most of each digest's external section was
quiet. The AccuracyCoin churn in these digests is covered: RustyNES was at
147/147 at `66e87112`, and the upstream commits since (including the changed
"DMA Landing on Write" test) are the v3.7.3 re-sync.

Top 5:

1. **MMC3 `$C001` double-write glitch (Astyanax), probably a defect RustyNES
   shares.** NESdev t=26832 shows that a second `$C001` write after exactly one
   counter clock ORs the counter with `$80` on Sharp chips and `$FF` on NEC
   chips. On NEC this makes Astyanax miss its status-bar IRQ, which desyncs
   TASes; SMB3 rev 0 is similar. `m004_mmc3.rs` models neither behaviour. Effort
   S-M in the oracle, M in the RTL. Gate: a red unit test plus N·K's
   `mmc3irqtest.nes` (no stated licence, so local use only).
2. **NES 2.0 expansion device `$50` (Hori Track) is missing from `header.rs`.**
   The table ends at `$4F`, so the code decodes as Unassigned. Adding it is S;
   the trackball device itself is M and BestEffort, because the wiki page leaves
   out port and strobe.
3. **Rainbow mapper 682 (Broke Studio, Super Tilt Bro.).** Not supported. Its
   prose documentation fully specifies the CPU-cycle IRQ, banking, VRC6-like
   audio and the ESP registers. Effort L with the Wi-Fi part stubbed; needs a
   maintainer scope decision.
4. **emu-russia/breaks (CC0) as a die-study source.** Its English wiki and Docs
   can settle internal-latch questions. Its `HDL/` (and arguably `Logisim/`)
   tree stays behind the ADR 0037 firewall. Suggest naming both rules in
   `docs/agents/provenance-firewall.md`.
5. **Board-level composite output stage.** `raw_signal.rs` and the WGSL decoders
   already exist, but the motherboard amplifier and RC filter are not modelled.
   Build it from published schematics as an optional CRT-stack stage;
   NES_MiSTer PR #468 is HDL and must not be read.

Smaller items: the debugger does not show DMC bits remaining (S); an
observation-only SYNC bit in the co-sim trace (S); EPSM audio (L); the Famicom
Data Recorder (M); no input device for NES 2.0 `$3B`, the Famicom Network
Controller (Mesen calls it the NTT Data Keypad).

Checked and not a defect: the nesdev APU Pulse page was overhauled in October
2026, and its sweep rules match `pulse.rs:142-187`.

**Class key:** Have = already in RustyNES / Partial = partly there / New = not
in RustyNES / N/A = not applicable or unverified.

## 1. Item table

| # | Digest | Item | Class | Where / links |
|---|---|---|---|---|
| 1 | 08-31 | MesenCE debugger fixes (trace logger, watch window, Lua memory callbacks) | N/A | <https://github.com/nesdev-org/MesenCE> |
| 2 | 08-31, 09-07 | AprNes (C#) | Have | Its README now claims blargg 184/184 including the PAL APU tests, and AccuracyCoin 138/138 at 03385dd (WTFPL). RustyNES already has `tests/roms/nes-test-roms/pal_apu_tests`. <https://github.com/erspicu/AprNes> |
| 3 | several | "TriCNES 125 / MiSTer 121 / Mesen 118" AccuracyCoin ranking | N/A | Stale: the post is from 2025-09-16 |
| 4 | 09-03 | RetroGameForge, an NES/SNES dev suite with Wi-Fi dev carts | N/A, but relevant to #9 | <https://www.timeextension.com/news/2026/08/this-new-suite-of-tools-aims-to-make-developing-nes-and-snes-games-far-more-intuitive> |
| 5 | 09-03 | x-nes v0.1, a Rust NES library | N/A | 86/141 AccuracyCoin, 6 mappers, no MMC3. <https://forums.nesdev.org/viewtopic.php?t=26732> |
| 6 | 09-07 to 10-12 | AccuracyCoin growth to 147 tests, plus fixes | Have | 147/147 at `66e87112`; the 9 later upstream commits are the v3.7.3 re-sync. <https://github.com/100thCoin/AccuracyCoin/commits/main> |
| 7 | 09-07 | TriCNES now models the 6502 SYNC pin | Partial | RustyNES has no explicit SYNC signal (2.6) |
| 8 | 09-07 | ares implements the PPU internal shift registers | Have | v2.6.5 already split the BG shift-register gates |
| 9 | 09-07, 09-10 | MesenCE fixes the Rainbow (682) CPU-cycle IRQ | New | Mapper 682 is not in `docs/mappers.md` (2.3) |
| 10 | 09-10 | emu-russia/breaks gate-level reverse engineering | Partial | CC0. Its docs are usable; its `HDL/` is a black box (2.7) |
| 11 | 09-10 | "NES Ultimate Emulator" passes AccuracyCoin but fails other tests | Have | Lesson only: RustyNES already gates on far more than AccuracyCoin |
| 12 | 09-17 to 10-01 | NES_MiSTer AccuracyCoin fixes | Have | Covers `$2004`/`$2007` during rendering, the ALE latch, the sprite shift chain, DMC DMA conflicts, D0-D4 joypad bits and the `$4015` latch. RustyNES already passes 147/147. HDL not opened. |
| 13 | 09-17, 09-21 | NES_MiSTer PR #468, a composite encoder | Partial | RustyNES has `raw_signal.rs`, `signal_decode.wgsl` and `bisqwit.wgsl`; the board-level stage is not modelled (2.5) |
| 14-16 | 09-17, 09-24 | js65 assembler; NESdev scanline-counter, JMP-indirection and DK/Radar Scope threads | N/A, unverified | Titles only |
| 17 | 09-24 | MesenCE adds shader support | Have | `crt.rs`, `rustynes-gfx-shaders` |
| 18 | 10-01, 10-05, 10-08 | **MMC3 `$C001` glitch (Astyanax)** | **New, likely shared defect** | 2.1 |
| 19 | 10-01 | MesenCE improves fast-forward audio | Partial, low value | RustyNES mutes audio during fast-forward (`emu_thread.rs:735`) |
| 20 | 10-01 | MesenCE shows "DMC Bits Remaining" in its register viewer | New, small | 2.8 |
| 21 | 10-05 | Wiki note on CPU pin 30 (TST) | N/A | |
| 22 | 10-05 | Wiki APU Pulse and Noise overhaul | Have, checked | Matches `pulse.rs:142-187` and the test at line 267 |
| 23 | 10-05 | **NES 2.0 device `$50`, Hori Track** | **New gap** | `header.rs` table ends at `$4F` (2.2) |
| 24 | 10-08 | MesenCE EPSM fix (ymfm sync) | New, feature absent | Only console type `$4` is parsed (`header.rs:109`) (2.4) |
| 25 | 10-08 | NESdev thread on NMI while PC points at an operand | Have | Turned out to be a newcomer bug report |
| 26 | 10-12 | MAME W65816 VDA/VPA and WAI/RDY tracking | Partial, technique | See 2.6 |
| 27 | 10-12 | MAME removes virtual calls from the VIC-II hot path | Have, evaluated | `docs/performance.md:160,201` |
| 28 | 10-15 | FCEUX 2.7.0 thread-safety work | N/A | RustyNES already runs the emulator on its own thread |
| 29 | 10-19 | NESdev MMC5 and FujiNet-for-NES threads | N/A, unverified | No content retrieved |
| 30 | several | Mesen2 archived, continued as MesenCE | Have | `docs/originality-and-provenance.md`, ADR 0036 |
| 31 | 09-17, 10-19 | Mesen 2.2.0: PAL, FDS, NTT keypad, EPSM reset, Rainbow | Partial | The notes give no specifics; RustyNES has no device for `$3B` (2.9) |
| 32 | 09-03 | Famicom Data Recorder (ares v148) | New | Only code `$20` is parsed (2.10) |
| X1 | 09-28 | BlastEm DC-offset high-pass filter | Have | `mixer.rs` high-pass chain |
| X2 | 10-01 | BlastEm libretro aspect-ratio report | Have | `rustynes-libretro/src/lib.rs:135-142` |
| X3 | 09-17 | BlastEm CPU cores generated from a DSL | N/A | |
| X4 | 10-15 | jgenesis nametable-write delay | Have, analogue | RustyNES already delays the PPUADDR `v<-t` copy |
| X5 | 10-15 | SMS sprite X=0 aliasing fix | N/A | |
| X6 | 10-05, 10-08 | CX4 fixed in both ares and the MiSTer core | Have, method | Same pattern as RustyNES's oracle plus RTL |

## 2. Promising items

### 2.1 MMC3 `$C001` double-write glitch (likely shared defect)

**What the threads report.**

- **The game (Alyosha_TAS):** Astyanax writes `$C001`, then sends palette data
  through `$2006`/`$2007` to `$3Fxx`, which toggles A12 once, then writes
  `$C001` again.
- **The effect:** on the cartridge's NEC MMC3B the status-bar IRQ is missed for
  1-2 frames. That desyncs the RNG and therefore TAS playback. A counter-freeze
  model synced a whole TAS.
- **NewRisingSun's hypothesis:** Sharp chips OR the counter with `$80`, NEC
  chips with `$FF`. He could reproduce the missed IRQ only with `$FF`.
- **Measured so far:** Sharp MMC3B gives OR `$80`; Sharp MMC3C behaves like
  Sharp; NEC MMC3A and MMC3B behave like NEC; Sharp MMC3A, NEC MMC3C and MMC6B
  are untested.
- **Blargg's older notes:** OR `$80` on revision B, frozen on revision A.
- **SMB3 rev 0:** a similar one-frame HUD glitch.
- **Wiki:** the Tricky-to-emulate games page now lists Astyanax.

**RustyNES today.** In `m004_mmc3.rs:31-59`, a `$C001` write sets
reload-pending and forces the counter to 0. `Mmc3Revision` (Sharp/Nec) only
covers what a reload to 0 does. The double-write case is not modelled.
Separately, it is unverified whether palette `$2006` traffic with rendering off
produces an A12 rise in RustyNES. The README's known gap ("one-PPU-clock MMC3
reload timing") is in the same family.

**Sources.**

- <https://forums.nesdev.org/viewtopic.php?t=26832>
- <https://forums.nesdev.org/viewtopic.php?t=21352>: test ROMs `testaaa.nes` and
  `mmc3irqtest.nes` by N·K, attachments 19288 and 19311. No licence is stated,
  so they are local-only.
- <https://www.nesdev.org/wiki/Tricky-to-emulate_games>
- <https://nesdev.org/wiki/Submapper>: submapper 0 is Sharp, 4 is NEC.

**Assessment.** Benefit high, for TAS and replay fidelity. Effort S-M in the
oracle, M in the RTL. Risk: the hardware research is unfinished; mark it
BestEffort, as was done for MC-ACC. Provenance: docs and forum only.

**Next step.** (1) A red unit test: `$C000=$BF`, write `$C001`, one A12 rise,
write `$C001` again, then count IRQs per revision. (2) Probe whether A12 toggles
during palette writes with rendering off. (3) Implement the Sharp `$80` / NEC
`$FF` OR, keyed on submapper 4 and `set_mmc3_revision_override`. (4) Update
`docs/mappers.md`.

**Gate.** mmc3_test, mmc3_test_2 and mmc3_irq_tests stay green on both
revisions; `mmc3irqtest` version 2 with `$C000=00`, run locally (no IRQ on NEC,
an IRQ every time on Sharp); the Astyanax round intro run locally under NEC;
raise `EMULATION_EPOCH` if any golden moves.

### 2.2 NES 2.0 device `$50` (Hori Track)

**What changed.** NES 2.0 now assigns `$50` to the Hori Track, a TRK-7
trackball. Per the wiki, its report is: byte 1, the embedded standard
controller; byte 2, two signed 4-bit axes XORed with `$F`, MSB first; byte 3, ID
in bits 5-4, speed switch in bit 6, rotation switch in bit 7. Supported games:
Moero!! Pro Soccer, Operation Wolf, Quarter Back Scramble, US Championship
V'Ball, and two FDS titles.

**RustyNES today.** The `header.rs` `expansion_devices!` table ends at `$4F`,
and there is no trackball device.

**Sources.** <https://www.nesdev.org/wiki/NES_2.0> and
<https://www.nesdev.org/wiki/Hori_Track>

**Assessment.** The header code is S, docs-only, no risk. The device is M and
BestEffort: the wiki gives no port, strobe or exact ID values.

**Next step.** Add `HoriTrack = 0x50` with a round-trip test, and ticket the
device separately.

### 2.3 Rainbow, NES 2.0 mapper 682 (Broke Studio)

**What it is.** An FPGA mapper with ESP8266 Wi-Fi, used by Super Tilt Bro. Its
documentation covers: PRG banking in 5 modes (`$4100`, `$4108-$411F`); PRG-RAM;
8K of FPGA-RAM at `$4800-$5FFF`; CHR banks from 8K down to 512B, from ROM, RAM,
FPGA-RAM or CIRAM; nametable fill, extended attribute and background modes, and
window split; sprite extended mode; VRC6-like audio at `$41A0-$41A8` plus IPCM
through `$4011`; a scanline IRQ at `$4150-$4154`; ESP registers at
`$4190-$4194`; a version register at `$4160` (version 1 adds EPSM).

**The CPU-cycle IRQ (`$4157-$415B`), as documented:**

- A 16-bit latch is written at `$4158` and `$4159`; writing the latch does not
  reload the running counter.
- `$415A` holds three flags: E (bit 0), A (bit 1) and I (bit 2). Any write to it
  clears pending, and setting E reloads the counter from the latch.
- While enabled and non-zero, the counter decrements once per M2; at zero it sets
  pending and reloads.
- A latch of 0 leaves the counter stopped; a latch of 1 fires after one cycle.
- Writing `$415B` clears pending and copies A into E. A=0 gives a one-shot IRQ;
  A=1 gives a periodic one.
- With I set, reading `$4011` acknowledges the IRQ.
- The IRQ line is asserted only while E and pending are both set.

**Sources.** <https://www.nesdev.org/wiki/NES_2.0_Mapper_682> (a stub);
<https://github.com/BrokeStudio/rainbow-net>, `NES/mapper-doc.md` (read only that
document, never the firmware or FPGA code).

**Assessment.** Benefit medium (the homebrew Wi-Fi platform). Effort L, with the
ESP stubbed. Risk: the documentation conflicts on the scanline-IRQ pending flag
(`$4151` vs `$4161`) and states no licence; there are no test ROMs.

**Next step.** A maintainer scope decision. If yes, build it in tiers: banking
and both IRQs, then audio, then the extended modes.

**Gate.** Unit tests for each documented IRQ rule, then an offline boot of Super
Tilt Bro. from a local ROM.

### 2.4 EPSM audio (YM2608-family)

An expansion-port FM module, extended console type `$4`. MesenCE synced its EPSM
to upstream ymfm, a frequency-latch fix. RustyNES parses the console type and has
no synthesis. Benefit low-medium, effort L. Provenance: ymfm is BSD-3-Clause and
could be used as a library, but that is a maintainer decision, as with ADR 0006.
Next step: ROADMAP candidate only.

### 2.5 Board-level composite output stage

NES_MiSTer PR #468 models the motherboard's composite filter on a 4x video clock;
that is HDL, so do not read it. RustyNES: `raw_signal.rs` produces the 12-phase
per-pixel waveform, and `signal_decode.wgsl` and `bisqwit.wgsl` decode it; the
amplifier and RC stage between the PPU pin and the TV is missing.

Sources: <https://nesdev.org/wiki/NTSC_video>,
<https://nesdev.org/wiki/PAL_video>, <https://www.nesdev.org/wiki/PPU_pinout>,
and consolemods "NES:Video Output Notes" (returned 403 this run; read by hand).

Assessment: medium benefit, effort M as a shader stage, low risk (frontend-only,
no effect on determinism). Next step: derive a FIR filter from published
schematic component values. Gate: the visual corpus is unchanged with the stage
off, and a frequency-response plot of the filter is recorded.

### 2.6 SYNC / opcode-fetch bus signal

TriCNES now models the SYNC pin, and MAME's 65816 now reports VDA/VPA on every
cycle. The 6502's SYNC is high during the opcode-fetch cycle
(<https://www.nesdev.org/wiki/CPU_pin_out_and_signal_description>). In RustyNES
the opcode fetch is implicit in `cpu.rs` `step()`. Benefit low-medium: exact
instruction boundaries for the debugger, DAP and Lua, and another co-sim trace
column. Effort S as an observation-only bit. Gate: the co-sim hash includes the
bit and nestest agrees on all 5,062,680 cycles.

### 2.7 emu-russia/breaks as a documentation source

CC0, with top-level trees `BreakingNESWiki`, `BreakingNESWiki_DeepL`, `Docs`,
`HDL`, `Logisim` and `Topo`. On 2026-09-07 it added testbenches that found an ALU
latch race and PPU `BGC` datapath bugs. Provenance: the wiki and `Docs` trees are
die studies, which the firewall allows; `HDL/` (and arguably `Logisim/`) is NES
HDL and stays a black box under ADR 0037 regardless of the CC0 licence. High
value as a tie-breaker on internal latch timing; S effort per question. Next
step: record both rules in `docs/agents/provenance-firewall.md`.

### 2.8 DMC internals in the debugger

MesenCE added "DMC Bits Remaining" to its register viewer. `dmc.rs` holds the
state, but the RustyNES debugger does not show it. Next step: expose the DMC
shifter, bits remaining, address, bytes remaining and DMA-pending in the APU
panel and in the MCP/DAP register views. Effort S. Gate: a panel test against a
snapshot.

### 2.9 Mesen 2.2.0's PAL and FDS improvements

The release highlights name improved PAL and FDS accuracy, the NTT Data Keypad
(NES 2.0 `$3B`, the Famicom Network Controller) and an EPSM reset fix, with no
details (<https://github.com/nesdev-org/MesenCE/releases/tag/2.2.0>). Next step:
read the full changelog prose; turn each PAL and FDS entry into a nesdev-sourced
check; compare outputs black-box on `pal_apu_tests` and `fdsirqtests`.

### 2.10 Famicom Data Recorder

Cassette save/load for Family BASIC and a few titles' track saves. RustyNES
parses code `$20` only; `input_device.rs:854` notes the lines are unused. Effort
M: a 1-bit `$4016` write / `$4017` read stream to and from a WAV or TAP file.
Docs-only. Next step: ROADMAP candidate.

## 3. Accuracy-defect flags

- **Likely shared defect:** the MMC3 `$C001` double-write quirk (2.1), in both
  the oracle and the MiSTer MMC3.
- **Checked, not a defect:** the APU Pulse page overhaul matches `pulse.rs`.
- **Expected baseline move:** the AccuracyCoin commits after `66e87112`, handled
  by the v3.7.3 re-sync.
