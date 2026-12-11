# Digest findings, group 00 (digests 2026-07-08 to 2026-08-27, 15 digests)

Research agent report, 2026-12-10, saved verbatim. Research only: no
repository file was edited by the agent. The firewall held: no emulator or
HDL source, commit diff, or TriCNES-derived code (AprNes) was opened; sources
are release notes, changelog text, the MesenCE PR #96 conversation tab,
nesdev wiki pages (local mirror and online), NESdev forum threads, TASVideos
and RetroRGB. Every classification was checked against the tree at
`41630c23` (v3.7.2) and, where relevant, the sibling `RustyNES_MiSTer`.

## Summary

43 NES-relevant items: 12 already in RustyNES, 7 partial, 2 to verify, 5 new,
17 not applicable. Following the MesenCE 2.2.0 changelog the digests point at
added 13 checked items (section 2.3). Seven possible shared accuracy defects are
flagged.

Top 5:

1. **PPU open-bus decay.** The independent adjudicator both projects say they
   are waiting for already exists: lidnariq's `ppudecay` ROM (NESdev t=24639)
   with hardware results of roughly 4-25 ms. RustyNES and the sibling hold
   558.7 ms, and the "corpus needs at least 523 ms" constraint measures the
   sibling only against oracle-exported goldens, so it is circular.
2. **MMC5 PCM is missing from the oracle**: no read mode, no `$00` -> IRQ, no
   `$5010` read, and `$5011` is 7-bit where the wiki says 8. The sibling RTL
   implements all of these, so the two cores disagree and no gate sees it. A
   test exists: `mmc5_pcmread_test`.
3. **Two likely small mapper defects from the wiki text.** Mapper 132's read
   mask is effectively `$E103` where the wiki says `$E100`, and Sunsoft-1 (184)
   does not force the MSB of the upper CHR bank. Each is effort S with a
   unit-test gate.
4. **Missing documented mappers:** 552 (X1-017 with correct PRG order), 183
   (VRC4e clone, Shui Guan Pipe) and 487 (AVE NINA-08), each effort S; 682
   Rainbow is effort L.
5. **PAL forced OAM refresh (scanlines 265-310) is not modelled**, and the
   opt-in OAM decay window is about 26 scanlines where Battletoads needs about
   37.

The digests date from July and August; each classification reflects the tree
today, 2026-12-10. A Mesen changelog line can point at a behaviour, but any fix
must be derived from the nesdev wiki text quoted here, never from Mesen.

## 1. Every NES-relevant item

Class: **A** already in RustyNES, **P** partial, **V** verify (possible shared
defect), **N** new idea, **X** not applicable.

| # | Digest | Item | Class | Where in RustyNES / note | Link |
|---|---|---|---|---|---|
| 1 | 07-08 | Mesen 2.1.1 "minor accuracy improvements … based on test roms" | A | AccuracyCoin 147/147, blargg/kevtris suites | <https://github.com/SourMesen/Mesen2/releases/tag/2.1.1> |
| 2 | 07-08 | Mesen 2.1.1 Rainbow mapper fixes | N | Mapper 682 is not dispatched in `rustynes-mappers/src/lib.rs` (2.7) | <https://www.nesdev.org/wiki/NES_2.0_Mapper_682> |
| 3 | 07-08 | Mesen 2.1.1 "Fixed freeze in Mighty Bomb Jack's original release (mapper 185)" | V | `m185_cnrom185.rs` returns `$FF` for disabled CHR and uses a submapper-0 heuristic cited to Mesen2, not the wiki's (2.4) | <https://www.nesdev.org/wiki/INES_Mapper_185> |
| 4 | 07-08 | Mesen 2.1.1 NSF "rare scenario … no audio" | V | The notes give no cause, so nothing is actionable without a repro | same release |
| 5 | 07-08 | Mesen 2.1.1 mapper 552 ("fixed version of mapper 82") | N | Mapper 82 exists, 552 does not (2.5) | wiki Taito X1-017 |
| 6 | 07-08, 07-09, 07-15, 07-23, 08-10, 08-13 | MesenCE 2.2.x: "+11 AccuracyCoin tests", PAL, FDS | P | AccuracyCoin is already 147/147; the specific changelog items are triaged in 2.3 | <https://github.com/nesdev-org/MesenAutoUpdate/blob/main/Mesen2.2.0_Changelog.txt> |
| 7 | 07-08, 08-06 | nesium (Rust) | X | Reference only, behind the firewall | — |
| 8 | 07-08, 07-15 | NESdev / TASVideos as standing sources | X | Generic | — |
| 9 | 07-09, 07-15 | MiSTer NES June 4: mappers 45/52/200/212/487 added; fixes to 30/64/111/141/243/487 | P | All present except **487** (2.5). The fixes are not described, and NES_MiSTer is behind the HDL firewall | <https://retrorgb.com/mister-updates-to-many-cores-released.html> |
| 10 | 07-09, 07-15 | Region auto-set from the NES 2.0 header | A | Oracle `header.rs`/`cartridge.rs`; sibling OSD Region "Auto" (`README.md:40`) | same |
| 11 | 07-09 | OAM DMA / DMC DMA threads | A | Oracle DMA model; sibling v2.6.1/v2.6.4 | forums t=24368, t=14120 |
| 12 | 07-09, 08-17 | TASVideos NES accuracy test matrix | A | `rustynes-test-harness/tests/tasvideos_extended.rs` | — |
| 13 | 07-15 | jgenesis: NES greyscale masks palette-RAM reads | A | `Ppu::read_palette` applies `& 0x30` (`ppu.rs:3722-3727`); the `$2007` palette path uses it (`ppu.rs:3165`) | wiki PPU_registers |
| 14 | 07-15 | TakuikaNinja FDS tests | A | `fds_takuikaninja.rs` (gated); the DRAM-refresh watchdog is a recorded gap (`accuracy-ledger.md:46`) | wiki Emulator_tests |
| 15 | 07-15 | `n163_soundram` / `n163_soundram_init` | P | Readback and zero-initialised sound RAM are implemented; the ROMs are not in the corpus (2.6) | forums p=284414, p=285135 |
| 16 | 07-15 | Power Pad gesture test | P | Power Pad is supported; `powerpadgesture` is not in the corpus | forums t=24192 |
| 17 | 07-15, 07-16 | Sprite-evaluation and die-shot threads | A | Covered by AccuracyCoin and the sibling rung | — |
| 18 | 07-16 | nes-test-roms collection | A | `tests/roms/nes-test-roms` | — |
| 19 | 07-16 | GBA `openbuster` as a technique | X | NES open bus is covered by AccuracyCoin and `ppu_open_bus` | — |
| 20 | 07-16, 07-20 | MiSTer RetroAchievements on NES/FDS | X | RA ships in desktop and libretro; RA on the MiSTer core is separate fork work | — |
| 21 | 07-23, 08-03 | BizHawk as a deterministic TAS front-end | A | `rustynes-core/src/bk2_interop.rs` | — |
| 22 | 07-27 | MesenCE Rainbow out-of-bounds fix | N | Same as #2 | EmuCR 2026-07-20 |
| 23 | 07-27 | MesenCE loads BizHawk movies | A | `bk2_interop.rs`, plus `.fm2` | — |
| 24 | 07-27 | MesenCE VRR fullscreen black screen | X | Host-side bug in Mesen | — |
| 25 | 07-27 | SNES deinterlacing | X | SNES only | — |
| 26 | 07-30, 08-27 | GSU-3 / GSU profiler | X | SNES only | — |
| 27 | 07-30 | ares v148 Famicom Data Recorder | N | `input_device.rs:854` says "data-recorder lines unused" (2.10) | wiki Family_BASIC_Data_Recorder |
| 28 | 08-03 | `fdsmon` (FDS Woz Monitor) | P | A candidate FDS smoke ROM; licence unknown | forums f=22 |
| 29 | 08-03 | FDS BIOS disassemblies | X | Derived from Nintendo's copyrighted BIOS | — |
| 30 | 08-03 | Monty on the Run port | X | Homebrew in progress | — |
| 31 | 08-03 | segaloco disassembly thread | X | Commercial-code disassembly | — |
| 32 | 08-03, 08-06, 08-17 | x-nes v0.1 | X | AzzoDude, posted 2026-07-17: 86/141 AccuracyCoin, 6 mappers. RustyNES already has a `no_std` stack and C ABIs | forums t=26732 |
| 33 | 08-06 | AprNes ("ported from TriCNES", AccuracyCoin v2 138/138, NTSC composite) | X | Do not read it: TriCNES-derived code. RustyNES already has an NTSC filter | forums t=26533 |
| 34 | 08-06, 08-10, 08-17 | AccuracyCoin as the bar | A | 147/147 since v3.6.2 | — |
| 35 | 08-06 | "AccuracyCoin FPGA ranking, 22 systems" | P | Could place the sibling core among FPGA peers; the page failed TLS and was unread | metalgamesolid.com |
| 36 | 08-10 | Rust NES trend ("170+ mappers") | X | RustyNES has 217 | — |
| 37 | 08-10 | PPU digitizer (Lumacode) | P | A ground-truth capture path for the "no hardware run" gap (2.9) | RetroRGB 08-05 |
| 38 | 08-10 | Mesen2 archived; MesenCE is the maintained line | X | Use MesenCE builds as the black-box oracle | — |
| 39 | 08-17 | jgenesis NES APU sampling at 2 MHz | A | Band-limited synthesis | — |
| 40 | 08-17 | TASVideos SMB2 (U) "game end glitch", console-verified, BizHawk 2.11.1 `.bk2` (2026-07-28) | N | No console-verified TAS replay gate exists (2.8) | <https://tasvideos.org/7280M> |
| 41 | 08-17 | TASVideos AI policy / toolassisted.run PSA | X | Governance only | — |
| 42 | 08-24, 08-27 | RustyNES itself (co-sim ladder) | X | Own project, but the open-bus decay conflict it records is 2.1 | — |
| 43 | 08-27 | NES_MiSTer 20260823 (`sys` update only); MesenCE trace-logger and Lua callback fixes | X | No core change; Mesen debugger bugs | — |

## 2. Promising items

### 2.1 PPU open-bus decay: the adjudicator exists (top item)

**Current state.** Both projects hold 1,000,000 CPU cycles (558.7 ms):

- Oracle: `rustynes-ppu/src/ppu.rs:2926-2927`. Its comment still says
  "~600 ms", which `docs/ppu-2c02.md:859` already corrects to 558.7 ms.
- Sibling: `RustyNES_MiSTer/rtl/ppu2c02.sv:400-470`. Its comment says the
  constant stays fitted "the day an independent oracle can adjudicate — a
  hardware capture, or a test ROM written for decay".

**The evidence that now exists.** The wiki's reference [2] for "decays after
3ms to 30ms, faster when the PPU is warm" is lidnariq's **`ppudecay`** ROM,
<https://forums.nesdev.org/viewtopic.php?t=24639>. It was written because
"speedruns that depend on the PPU's internal data bus holding a byte were
failing hardware validation". Time = count × 15 / CPU clock. Hardware results
from the thread:

- lidnariq's NTSC NES: fastest bits about 0xA00 (≈21 ms), falling to 0x900
  (≈19 ms) warm.
- Other testers: 0x600 (≈12 ms) cold, falling to about 0x200 (≈4 ms) warm.
- Bigbass: slowest bits about 0xB2B (≈25 ms).
- Eugene.S: videos for 2C02G, 2C02H, 2C07 and Dendy clone boards.
- Alyosha: hardware decay is "a couple orders of magnitude faster than what
  NESHawk has now".

**Why the 523 ms constraint is circular.** It comes from the sibling's
divergence against goldens the oracle exported. The independent checks all pass
at 30 ms on the oracle side: `ppu_open_bus`, AccuracyCoin, nestest and blargg
(`ppu2c02.sv:416-418`).

**Assessment.** Effort M: one constant per project, plus an `EMULATION_EPOCH`
raise if any frame moves, plus re-exported sibling goldens. Risk medium: decay
depends on temperature, so pick a documented cold value (about 20 ms) and say
so. Provenance: docs only; the ROM's licence is unstated, so keep it gitignored
and local.

**Next step.** Run `ppudecay` on the oracle; it should read about 0x1046B today,
against hardware's 0x200-0xB2B. Then sweep 4-30 ms against the full suite.

**Gate.** `ppudecay` reads within the hardware range; `ppu_open_bus`,
AccuracyCoin 147/147 and nestest 0-diff stay green; the sibling's `ppudecay075`
stem and its mutants are re-run.

### 2.2 MMC5 PCM read mode, `$00` IRQ and 8-bit DAC missing from the oracle (defect)

**What the wiki says** (local mirror, `MMC5_audio.xhtml`): `$5011` uses "all 8
bits"; "MMC5's DAC is changed either by writing a value to $5011 (in write mode)
or reading a value from $8000-BFFF (in read mode). If you try to assign a value
of $00, the DAC is not changed; an IRQ is generated instead."; and a `$5010`
read returns bit 7 = `irqTrip AND irqEnable` and clears the trip.

**Where the oracle stands.** In `m005_mmc5.rs`, `:1365` masks `$5011` to 7 bits;
`:1838-1846` silences PCM in read mode instead of latching reads; there is no
`$00` IRQ and no `$5010` read, and `:1355` says "not modelled".

**Where the sibling stands.** It implements the wiki behaviour
(`rtl/cart/mmc5_audio.sv:316-334`). The two cores therefore diverge, and no gate
covers it.

**Test ROM.** `mmc5_pcmread_test` (HeeminTV), listed on the wiki Emulator_tests
page and attached in the MesenCE PR #96 conversation. No licence or hardware
results are posted. MesenCE 2.2.0 notes "MMC5: Added PCM read mode support".

**Assessment.** Commercial impact is small (only *Shin 4 Nin Uchi Mahjong* uses
`$5011`). Effort S; risk low (the snapshot gains an IRQ flag).

**Gate.** Unit tests from the wiki pseudocode; `mmc5_pcmread_test` run locally;
an oracle-vs-sibling co-sim stem on `$5010`.

### 2.3 MesenCE 2.2.0 changelog items checked against RustyNES and the wiki

Each line points at a behaviour; the verdicts rest on the wiki text.

- **Mapper 132 read mask, changelog "$E100 instead of $E103 (Creatom)".**
  RustyNES decodes reads on `(addr & 0x0103)==0x0100`
  (`m132_txc_22211.rs:187`); the wiki says "read $4100 … Mask: $E100". **V,
  likely defect, S.** Gate: a unit test reading `$4101-$4103`, plus booting
  Creatom locally.
- **Sunsoft-1 upper CHR bank, changelog "force banks 4-7".** RustyNES uses
  `(value>>4)&7` (`m184_sunsoft1.rs:134`); the wiki says "MSB of H is always set
  (range 4 to 7)". **V, likely defect, S.**
- **VRC2 latch, changelog "$6000-$6FFF".** RustyNES always provides 8 KiB of RAM
  at `$6000-$7FFF` (`m022_vrc2.rs:172,250`); the wiki puts a 1-bit latch at
  `$6000-$6FFF` and RAM only where the board has it. **P, S.**
- **Mapper 183, VRC4e variant (Shui Guan Pipe).** Not dispatched. **N, S.**
- **OAM decay, changelog "about 40 scanlines instead of 26 (Battletoads needs
  ~37)".** `ppu.rs:327` sets 3000 CPU cycles (about 26 lines). It is off by
  default and sits in a declared Mesen2-derived GPL region. **V:** with the
  opt-in decay on, Battletoads would likely break. Any change must extend the
  provenance note; the wiki's "~1.3 ms, not much longer" supports about 40
  lines.
- **PAL forced OAM refresh.** Not modelled. The wiki `PPU_OAM` says: "the 2C07
  forcibly refreshes OAM during scanlines 265 through 310 … incrementing the
  OAM address once every 2 pixels". **N, M**, PAL only; an epoch raise if any
  PAL frame moves.
- **OAMADDR-write corruption limited to NTSC/Dendy.** **V, S:** check the region
  gate.
- **Already in RustyNES:** N163 auto-increment stops at `$7F`
  (`m019_namco163.rs:114`); VRC4f (`mappers.md:336`); NSF uses the console's
  region (`nsf.rs:24`); the PPU items (`$2004`, `$2007` delay, shift-in of 1s,
  dot 257, two garbage NT reads in the sprite window at `ppu.rs:3567-3581`), all
  within AccuracyCoin 147/147.
- **Low-priority V items (S each, check against the local wiki):** RAMBO-1
  initial state, Namco 108 power-on registers, 180 oversize PRG, 16 save size,
  168 CHR-NVRAM, BNROM bus conflicts, and the H/late-G back-to-back DMC-DMA
  extra joypad clock (check against the `Rp2A03H` arm).

### 2.4 Mighty Bomb Jack (J), mapper 185 (verify)

**What the wiki says** (INES_Mapper_185): the J revision "relies on open bus at
PPU address $0000 being something other than $00" (PRG0 tests `$0000` against
`$00`; PRG1 tests `$0001` against `$3C`); disabled CHR "should return the LSB of
the address read, but real-world behavior varies"; and for submapper 0:
"Disable CHR-ROM for the first two reads from $2007 after a reset and then
enable it."

**Where RustyNES stands.** Disabled CHR returns `$FF`
(`m185_cnrom185.rs:168-189`). The submapper-0 rule is the Mesen2-cited one
(`:102-111`), not the wiki's, which is also a provenance flag already on the
maintainer's list.

**Next step.** Boot both J revisions locally, then replace the heuristic with
the wiki's, written from the wiki. Effort S.

### 2.5 Missing documented mappers

- **552:** a variant flag on `m082_taito_x1_017.rs`, from the wiki's X1-017
  page. Effort S.
- **183:** reuse `m021_vrc4.rs` plus an 8 KiB `$6000` PRG window. Effort S.
- **487:** AVE NINA-08. Outer register `$4180`, NINA-03-style inner `$4100`,
  Color-Dreams-style inner `$8000`; combine `m079` and `m011`. Effort S. The
  sibling may want it too (its own RTL, from the wiki).

Each needs a row in `docs/mappers.md` and the STATUS family count, and gets
unit-test gates.

### 2.6 N163 sound-RAM tests

Results from <https://forums.nesdev.org/viewtopic.php?p=285135>: N8 Pro,
PowerPak and Wii U Virtual Console all zero; an Erika cart shows a buzzy-channel
glitch on about 50% of power-ons; Mesen and puNES show "unknown static values".
RustyNES zero-initialises the RAM, which matches the flashcarts and Virtual
Console. Next step: run both ROMs locally; optionally extend the existing
RAM-init hardware option to N163 sound RAM. Effort S.

### 2.7 Rainbow mapper (682)

Effort L, and the spec is moving: MesenCE added the parity register, the
scanline-counter read and CIRAM CHR, and later a CPU-cycle IRQ fix. The wiki
page is a stub pointing at Broke Studio's `rainbow-net` documentation; check
that document's licence. **Defer**, with a ROADMAP research ticket.

### 2.8 Console-verified TAS replay gate (new)

TASVideos 7280M is console-verified with a `.bk2` replay, and RustyNES already
imports `.bk2` and `.fm2`. Next step: under `commercial-roms`, replay 3-5
console-verified movies to their recorded end state, this one first (its
arbitrary-code route stresses controller reads, DMA and the NMI cadence).
Effort M. Risk: some movies will not sync because NesHawk's RAM init and
CPU/PPU alignment differ; record those cases rather than tune them away.

### 2.9 PPU digitizer ground-truth capture (partial)

C0pperdragon's Lumacode board gives pixel-exact hardware frames. That addresses
ADR 0043's gap and is the "hardware capture" the decay comment in 2.1 asks for.
It is test infrastructure (hardware on the maintainer's side), not an emulator
change. Effort M.

### 2.10 Famicom Data Recorder (new, low priority)

The Family BASIC Keyboard exists but its tape lines are unused. The wiki's
Family_BASIC_Data_Recorder page is in the local mirror. Benefit: Family BASIC
programs and the tape save/load of edit modes (*Excitebike*, *Wrecking Crew*).
Effort M: a 1-bit in/out sampled against a WAV or bit-stream file, with movie
and snapshot support.

## 3. Accuracy defects RustyNES may share

1. Open-bus decay: 558.7 ms against 4-25 ms measured on hardware (2.1).
2. MMC5 PCM read mode, `$00` IRQ, `$5010` read and 8-bit DAC missing from the
   oracle; the sibling has them (2.2).
3. Mapper 132 read mask (2.3).
4. Sunsoft-1 upper CHR bank MSB not forced (2.3).
5. PAL forced OAM refresh not modelled (2.3).
6. Opt-in OAM decay at 26 lines; Battletoads needs about 37 (2.3).
7. Mighty Bomb Jack (J) submapper-0 heuristic is not the wiki's (2.4).

Also minor: the stale "~600 ms" comment at `ppu.rs:2926`.

## Sources

- <https://github.com/SourMesen/Mesen2/releases/tag/2.1.1>
- <https://github.com/nesdev-org/MesenAutoUpdate/blob/main/Mesen2.2.0_Changelog.txt>
- <https://github.com/nesdev-org/MesenCE/pull/96> (conversation only)
- <https://www.nesdev.org/wiki/Emulator_tests>
- <https://www.nesdev.org/wiki/PPU_registers>
- <https://www.nesdev.org/wiki/INES_Mapper_185>
- <https://www.nesdev.org/wiki/NES_2.0_Mapper_682>
- <https://forums.nesdev.org/viewtopic.php?t=24639>
- <https://forums.nesdev.org/viewtopic.php?p=284414>
- <https://forums.nesdev.org/viewtopic.php?p=285135>
- <https://forums.nesdev.org/viewtopic.php?t=26732>
- <https://tasvideos.org/7280M>
- <https://retrorgb.com/mister-updates-to-many-cores-released.html>
- Local mirror, `nesdev_wiki/`: MMC5_audio, INES_Mapper_132/183/184,
  NES_2_0_Mapper_487, VRC2_and_VRC4, PPU_OAM, CNROM, Family_BASIC_Data_Recorder

Notes for the maintainer: the metalgamesolid AccuracyCoin FPGA-ranking page
could not be read (TLS error), and the firewall held (AprNes and every emulator
or HDL source and commit diff were deliberately not opened).
