# Provenance, Derivation, and License

This document is the honest record of where RustyNES's code comes from. It exists
because earlier versions of this file, of `NOTICE`, and of the in-source comments
got the provenance **wrong** — they described code that was ported from other
emulators as "oracle cross-checks" and licensed the whole project under a
permissive MIT/Apache license it was not entitled to use. A NESdev community
review (thanks to Fiskbit and the NESdev staff) was correct on the substance, and
this document, the relicense to GPLv3, and the attribution below are the
correction.

The short version:

- **RustyNES incorporates and is derived from code from GPL-licensed emulators**,
  principally **Mesen2** (GPL-3.0-or-later), for a group of mapper files
  **GeraNES** (GPL-3.0-only), and, for several mappers and the FDS
  drive model, **puNES** / **FCEUX** / **Nestopia** (GPL-2.0-or-later). This is not
  oracle use; it is derivation. The original source comments said so ("Faithful
  port of Mesen2's `ProcessSpriteEvaluation`", "Ported bit-for-bit from puNES
  `JV001.c`", etc.) before a v2.2.5 edit reworded them.
- **RustyNES is therefore a derivative work, and as a whole it is distributed
  under [GPL version 3](../LICENSE) (GPL-3.0-only).** From v2.2.9 to v3.7.6 it said
  GPL-3.0-or-later, which the GeraNES-derived files do not allow (section 2). The earlier "MIT OR Apache-2.0" dual license
  and the "no GPL code is incorporated" claim were incorrect and are withdrawn.
- **Credit is given below and in `NOTICE`**, per subsystem, to the projects the
  code was derived from.
- Some parts of RustyNES *are* genuinely original — the crate topology, the
  determinism contract, the CI accuracy-honesty gates, the measure-first
  performance record. Those claims are kept, but they never justified calling the
  whole project "not a port," and they do not exempt the derived code from the GPL.

> **A note on AI assistance.** RustyNES is heavily AI-assisted software. That does
> not change any of the above: code an LLM emits by reproducing GPL source is still
> GPL-derived, and the human directing the tool is responsible for what lands in the
> tree. "Laundering others' code through an AI" — the reviewer's phrase — is exactly
> the failure mode this document exists to correct, not excuse.

Authoritative companions: [`NOTICE`](../NOTICE) (the legal attribution file),
[`docs/adr/0036-relicense-gplv3-derivative-work.md`](adr/0036-relicense-gplv3-derivative-work.md)
(the decision record for this relicense), `CHANGELOG.md`, and
`tests/roms/LICENSES.md` (test-ROM provenance).

---

## 1. What is derived from other emulators and libraries

The table below is the honest derivation record, rebuilt from the in-source
comments as they stood **before** the v2.2.5 rewording (recoverable from the git
history of that change) and cross-checked against the upstream sources at the time
(the local reference-emulator clone, since **removed from the repo and
the agent's reach** per the reference firewall — see
`docs/ai-emulator-provenance-guardrails.md`; the citations name each upstream
project + file so the record stands without the local clone). Each
row is code in RustyNES that was ported, adapted, or closely modeled from the named
upstream — not merely behavior observed and reimplemented from documentation. Most
upstreams here are GPL emulators; some are permissively licensed (emu2413,
TriCNES, BizHawk and rustico under MIT, TetaNES under MIT OR Apache-2.0, taken under
MIT (the election the maintainer confirmed on 2026-12-13), ares under ISC) and one is LGPL
(blip_buf). "Upstream license" is the license the upstream file carries. Every one
is compatible with distributing the combined work under GPL version 3: the GPL
upstreams are GPL-2.0-**or-later**, GPL-3.0-**or-later** or, for GeraNES since the
2026-12-19 correction (section 3, [ADR 0054](adr/0054-the-geranes-ports-and-gpl-version-3-only.md)),
GPL-3.0-**only**, and the permissive and LGPL-2.1-or-later ones may be incorporated
into a GPLv3 work. Section 2 says what keeps the whole at version 3 without "or
later".

| RustyNES file | Derived from | Upstream source | Upstream license |
| --- | --- | --- | --- |
| `crates/rustynes-cpu/src/cpu.rs` | Mesen2; TriCNES | `SyaSxaAxa` unstable-store opcodes, `Core/NES/NesCpu.h`; on uncertainty, the second interrupt poll of a page-crossing branch, cited to TriCNES's `Emulator.cs` at a commit (recorded v3.8.0, ADR 0055) | GPL-3.0-or-later (Mesen2) / MIT (TriCNES) |
| `crates/rustynes-ppu/src/ppu.rs` | Mesen2; TriCNES; ares | `ProcessSpriteEvaluation` (`NesPpu.cpp:1015-1141`), `ReadSpriteRam`, the OAM-data-bus / sprite-evaluation read paths; the optional OAM-decay model (`ReadSpriteRam` / `WriteSpriteRam`, `OamDecayCycleCount`), written at v2.1.4 and recorded here only at v2.9.4; attributed on uncertainty, the extra-scanline overclock (`extra_scanlines`) described as following `UpdateTimings` (recorded v3.7.4, T-PROV-OPEN-QUESTIONS); from TriCNES, the ALE / octal-latch address multiplex and the OAM-corruption behaviour, which the header and `REUSE.toml` already credited and this row did not (completed v3.8.0); on uncertainty, the palette backdrop override, which "mirrors" the ares output stage (recorded v3.8.0, ADR 0055) | GPL-3.0-or-later (Mesen2) / MIT (TriCNES) / ISC (ares) |
| `crates/rustynes-core/src/bus.rs` | TriCNES; Mesen2; MAME | the `Fetch` address-bus-window block (`oam_dma_read_reg_active`, a direct port); the DMA flags the unified DMA engine models (`dmc_halt`, `uni_oam_*`); from Mesen2, the deferred controller-strobe commit (`controller_write_pending` / `controller_write_value`), mirroring `NesControlManager::WriteRam` (`Core/NES/NesControlManager.cpp` lines 252-273, `_writeAddr` / `_writeValue` / `_writePending`) with the get/put parity rule quoted from `NesCpu.cpp`, and the bus half of the Vs. DualSystem port (`vs_is_sub`, `vs_external_irq`, `vs_4016_bit1` / `vs_4016_bit1_dirty`, bit 7 of `vs_overlay_4016`) after `IRQSource::External`, `UpdateMainSubBit` and `IsVsMainConsole`; attributed on uncertainty, the cycle-start DMC tick (`cpu_clock_apu_dmc`, `ProcessCpuClock` / `StartCpuCycle`) and the `cycle_count` hook the `SyaSxaAxa` port reads (Mesen2 part recorded v3.7.4, T-PROV-BUS-MESEN2; the in-source citations are kept as written); on uncertainty, the Vs. shared-RAM model, "the fully-shared MAME model" (recorded v3.8.0, ADR 0055) | MIT / GPL-3.0-or-later / GPL-2.0-or-later (MAME as a whole) |
| `crates/rustynes-ppu/src/raw_signal.rs` | Bisqwit; Mesen2 | The raw composite-signal model, which `docs/ppu-2c02.md` has called "the canonical Bisqwit `nes_ntsc` / Mesen2 'raw palette' generator" since v2.1.9 (recorded v2.9.8 at the maintainer's direction; found while the v2.9.8 emphasis model was written, which does not use it) | Bisqwit (see §6); GPL-3.0-or-later (Mesen2) |
| `crates/rustynes-ppu/src/palette_gen.rs` | Bisqwit; ares | Bisqwit NES palette method; ares `fc/ppu/color.cpp` integration | Bisqwit (see §6); ares ISC (until 2026-11-15 this said BSD-2/Apache-2.0, a misreading of ares's LICENSE, whose BSD-2 and Apache-2.0 sections cover bundled third-party components) |
| `crates/rustynes-apu/src/apu.rs` | TriCNES; Mesen2; TetaNES | the DMC-DMA state model (`Emulator.cs` fields, cited by name and line in the field docs); `_needHalt` / `_needDummyRead` (`NesCpu`) (recorded v2.9.9, NC-17); the length-counter reload ordering (the per-cycle `reload()` calls), with `length.rs` below (recorded v3.7.4, T-PROV-OPEN-QUESTIONS) | MIT (TriCNES) / GPL-3.0-or-later (Mesen2) / MIT (TetaNES, dual MIT OR Apache-2.0, taken under MIT; election confirmed by the maintainer 2026-12-13) |
| `crates/rustynes-apu/src/frame_counter.rs` | Mesen2 | `ApuFrameCounter::GetIrqFlag` lazy `$4015` clear; `stepCyclesPal` (recorded v2.9.9, NC-17); the separate IRQ-line driver `irq_line_active` (`IRQSource::FrameCounter`, `ApuFrameCounter.h` 104-107) and the `$4017` inhibit clear (`ApuFrameCounter::WriteRam` 207-211) (recorded v3.7.4, T-PROV-OPEN-QUESTIONS) | GPL-3.0-or-later |
| `crates/rustynes-apu/src/blip.rs` | blip_buf (Blargg) | band-limited synthesis (`blip_buf`) | LGPL-2.1-or-later |
| `crates/rustynes-apu/src/opll.rs` | emu2413 (upstream MIT; Mesen2 vendors it) | `emu2413.{h,cpp}` | MIT |
| `crates/rustynes-frontend/src/ntsc_bisqwit.rs` | Bisqwit; Mesen2 | Bisqwit `nes_ntsc`-style composite model as implemented by Mesen2's `BisqwitNtscFilter`; **numeric tables ported verbatim** | GPL-3.0-or-later (Mesen2) |
| `crates/rustynes-gfx-shaders/src/crt_stack.rs` | CRT-Royale, crt-guest-advanced, Sony Megatron | single-pass WGSL reimplementations of those shaders (see §6); `src/lib.rs` re-exports them | GPL-2.0-or-later / permissive |
| `crates/rustynes-gfx-shaders/src/lib.rs` | Bisqwit; Mesen2 | `BISQWIT_WGSL` (`src/bisqwit.wgsl`), a generated verbatim copy of `ntsc_bisqwit.rs`'s pass, tables ported from Bisqwit's C via Mesen2's `BisqwitNtscFilter` (recorded v3.0.1, T-NTSC-PROVENANCE: its doc comment had called it independent) | GPL-3.0-or-later (Mesen2) |
| `crates/rustynes-core/src/vs_dualsystem.rs` | Mesen2; MAME | `NesConsole::RunFrame` / `RunVsSubConsole`, `VsControlManager` (reset seed, coin routing), `UpdateMainSubBit` (recorded v2.9.9, NC-17); on uncertainty, the memory model, cited to MAME's `vsnes.cpp` (recorded v3.8.0, ADR 0055) | GPL-3.0-or-later (Mesen2) / GPL-2.0-or-later (MAME as a whole) |
| `crates/rustynes-mappers/src/m019_namco163.rs` | Mesen2 | `NesSoundMixer::GetOutputVolume`: the N163 `* 20` output weight (recorded v2.9.9, NC-17) | GPL-3.0-or-later |
| `crates/rustynes-core/src/input_device.rs` | Mesen2 | the Power Pad serial layout (`PowerPadState::reload`), which v1.1.0 wrote citing "Mesen's implementation" beside the NESdev page; classified derived by the maintainer on 2026-10-21 because whether Mesen2 source was read is not recorded (the layout is stated verbatim on `nesdev_wiki/Power_Pad.xhtml`) | GPL-3.0-or-later |
| `crates/rustynes-mappers/src/m016_bandai_fcg.rs` | Mesen2 | `Eeprom24C01` / `Eeprom24C02`, `Core/NES/Mappers/Bandai/` | GPL-3.0-or-later |
| `crates/rustynes-mappers/src/m035_jy_asic.rs` | Mesen2 | `JyCompany` register decode, `InvertPrgBits` | GPL-3.0-or-later |
| `crates/rustynes-mappers/src/m069_sunsoft_fme7.rs` | Mesen2 / Nestopia | Sunsoft 5B audio + FME-7; the 5B level target from Mesen2's `NesSoundMixer::GetOutputVolume` (`* 15` weight) over `Sunsoft5bAudio::_volumeLut` (v2.2.3 to v3.7.6; since v3.8.0 the level is the NESdev `NSFe` page's), as this file's pre-v2.2.5 "derived from Mesen2" comment recorded (recorded here v3.0.1); no Nestopia file is recorded | GPL-3.0-or-later / GPL-2.0-or-later |
| `crates/rustynes-mappers/src/m085_vrc7.rs` | Mesen2 | `Vrc7Audio.h`: the `$9010`/`$9030` register-write path and the `$E000` silence flag (classified v2.7.1, core audit §6.2) | GPL-3.0-or-later |
| `crates/rustynes-mappers/src/m099_vs_system.rs` | Mesen2; MAME | `VsSystem.h`: DualSystem sub-console `chrOuter` / `prgOuter` banking (classified v2.7.1, core audit §6.2); on uncertainty, the shared-RAM map and the `balonfgt` region layout, cited to MAME's `vsnes.cpp` (recorded v3.8.0, ADR 0055) | GPL-3.0-or-later (Mesen2) / GPL-2.0-or-later (MAME as a whole) |
| `crates/rustynes-mappers/src/m176_bmc_fk23c.rs` | Mesen2 | `Waixing/Fk23C.h`, `Mmc3Variants/MMC3_Coolboy.h` | GPL-3.0-or-later |
| `crates/rustynes-mappers/src/m244_cne_decathlon.rs` | GeraNES; Mesen2; puNES | `Mapper244` / `mapper_244`: the PRG and CHR data-byte scramble tables (classified v2.7.1, core audit §6.2); the board, from the v1.5.0 sweep that names all three (recorded v3.8.0, ADR 0054) | GPL-3.0-only (GeraNES) / GPL-3.0-or-later (Mesen2) / GPL-2.0-or-later (puNES) |
| `crates/rustynes-mappers/src/m250_nitra250.rs` | GeraNES; Mesen2; puNES | `MMC3_250`: the address decode, register data from A0-A7 and the MMC3 even/odd line from A10, quoted at the `cpu_write` site (recorded v2.9.7 at the maintainer's direction, 2026-09-30; the module doc's `GeraNES` cross-check is not a derivation); the board, from the v1.5.0 sweep that names all three, which replaces the last remark (recorded v3.8.0, ADR 0054) | GPL-3.0-only (GeraNES) / GPL-3.0-or-later (Mesen2) / GPL-2.0-or-later (puNES) |
| `crates/rustynes-mappers/src/m268_bmc_coolboy.rs` | Mesen2 / FCEUX | `Mmc3Variants/MMC3_Coolboy.h` banking | GPL-3.0-or-later / GPL-2.0-or-later |
| `crates/rustynes-mappers/src/m513_sachen_9602.rs` | Mesen2 | `Sachen/Sachen9602.h`, `Txc/TxcChip.h` | GPL-3.0-or-later |
| `crates/rustynes-mappers/src/mmc3_clones.rs` | Mesen2 | `Waixing/Mapper253.h`, `Sachen/Sachen8259.h`, `InvertPrgBits`, MMC3 variants | GPL-3.0-or-later |
| `crates/rustynes-mappers/src/multicart_discrete.rs` | GeraNES; Mesen2 | `Ntdec/Mapper221.h`, `Txc/Bmc11160.h`; mappers 15, 61, 62, 200-203 and 212-214 (v1.2.0, both named), 58, 60, 231 and 234 (v1.3.0, GeraNES) and 225-227, 229 and 233 (v1.4.0, both named) (recorded v3.8.0, ADR 0054) | GPL-3.0-only (GeraNES) / GPL-3.0-or-later (Mesen2) |
| `crates/rustynes-mappers/src/ntdec.rs` | GeraNES; Mesen2; puNES | NTDEC boards, `Txc/Bmc11160.h`; also `Ntdec/NtdecTc112.h` (mapper 193) and `Unlicensed/Mapper204.h` (mapper 204), named by this file's own pre-v2.2.5 "Ported from" comments (recorded v3.0.1); mappers 63 and 174 (v1.4.0) and 40, 81 and 112 (v1.5.0) (recorded v3.8.0, ADR 0054) | GPL-3.0-only (GeraNES) / GPL-3.0-or-later (Mesen2) / GPL-2.0-or-later (puNES) |
| `crates/rustynes-mappers/src/sachen_discrete.rs` | GeraNES; Mesen2; puNES | `Sachen/Sachen8259.h`, `Txc/TxcChip.h`; mappers 133 and 145-150 (v1.2.0, GeraNES / Mesen2) and 143 (v1.3.0, GeraNES); the JV001 chip of mapper 147 from puNES `JV001.c` / `mapper_147.c`, as its own comment says: the code the `lib.rs` row below describes (recorded v3.8.0, ADR 0054) | GPL-3.0-only (GeraNES) / GPL-3.0-or-later (Mesen2) / GPL-2.0-or-later (puNES) |
| `crates/rustynes-mappers/src/m036_txc_policeman.rs`, `crates/rustynes-mappers/src/m039_subor39.rs`, `crates/rustynes-mappers/src/m077_irem_napoleon.rs`, `crates/rustynes-mappers/src/m096_bandai96.rs`, `crates/rustynes-mappers/src/m097_irem_tam_s1.rs`, `crates/rustynes-mappers/src/m132_txc_22211.rs`, `crates/rustynes-mappers/src/m180_nichibutsu180.rs`, `crates/rustynes-mappers/src/m185_cnrom185.rs` | GeraNES; Mesen2 | mappers 36, 39, 77, 96, 97, 132, 180 and 185: the v1.2.0 sweep, "ported from the GeraNES / Mesen2 references" (`docs/mappers.md`, `CHANGELOG-FULL.md`); which board came from which is not recorded. Of 132 the read decode and of 185 the CHR enable were re-derived from the wiki in v3.7.4 (section 3), the rest of each was not (recorded v3.8.0, ADR 0054) | GPL-3.0-only (GeraNES) / GPL-3.0-or-later (Mesen2) |
| `crates/rustynes-mappers/src/m094_un1rom.rs`, `crates/rustynes-mappers/src/m107_magic_dragon107.rs`, `crates/rustynes-mappers/src/m177_hengedianzi.rs`, `crates/rustynes-mappers/src/m179_hengedianzi.rs` | GeraNES | mappers 94, 107, 177 and 179: the v1.3.0 sweep, "ported from the `GeraNES` reference (`Mapper0NN.h`)" (the original `sprint8.rs`, commit `8df2d8f7`) (recorded v3.8.0, ADR 0054) | GPL-3.0-only |
| `crates/rustynes-mappers/src/m076_namcot3446.rs`, `crates/rustynes-mappers/src/m246_fong_shen_bang246.rs` | GeraNES; Mesen2 | mappers 76 and 246: the v1.4.0 sweep, "ported from the concretely-documented nesdev decode tables (and the `Mesen2` / `GeraNES` reference implementations)" (`docs/mappers.md`) (recorded v3.8.0, ADR 0054) | GPL-3.0-only (GeraNES) / GPL-3.0-or-later (Mesen2) |
| `crates/rustynes-mappers/src/m095_namcot3425.rs`, `crates/rustynes-mappers/src/m156_daou156.rs`, `crates/rustynes-mappers/src/sachen_8259.rs` | GeraNES; Mesen2; puNES | mappers 95, 156 and 137: the v1.5.0 sweep, ported from the nesdev tables "(and the `Mesen2` / `GeraNES` / `puNES` reference implementations)" (`docs/mappers.md`) (recorded v3.8.0, ADR 0054) | GPL-3.0-only (GeraNES) / GPL-3.0-or-later (Mesen2) / GPL-2.0-or-later (puNES) |
| `crates/rustynes-mappers/src/homebrew_boards.rs` | GeraNES; Mesen2 | mappers 29, 31, 111 and 218 (v1.3.0, GeraNES) and 28 and 30 (v1.4.0, both named). 28 was rewritten against the wiki in v2.9.3 and 111 in v2.9.6; the file keeps the credit for the others (recorded v3.8.0, ADR 0054) | GPL-3.0-only (GeraNES) / GPL-3.0-or-later (Mesen2) |
| `crates/rustynes-mappers/src/jaleco_discrete.rs` | GeraNES; Mesen2 | mappers 72 and 92 (v1.2.0, both named) and 101 (v1.3.0, GeraNES) (recorded v3.8.0, ADR 0054) | GPL-3.0-only (GeraNES) / GPL-3.0-or-later (Mesen2) |
| `crates/rustynes-mappers/src/waixing.rs` | GeraNES; Mesen2; puNES | mappers 242 (v1.4.0) and 162 and 178 (v1.5.0) (recorded v3.8.0, ADR 0054) | GPL-3.0-only (GeraNES) / GPL-3.0-or-later (Mesen2) / GPL-2.0-or-later (puNES) |
| `crates/rustynes-mappers/src/kaiser.rs` | Mesen2 | Kaiser boards, `Waixing/Mapper253.h` | GPL-3.0-or-later |
| `crates/rustynes-mappers/src/fds.rs` | puNES | `fds.c` per-CRC drive-timing table | GPL-2.0-or-later |
| `crates/rustynes-mappers/src/lib.rs` (mapper 147 / JV001, UNIF dispatch) | puNES; FCEUX | `JV001.c` / `mapper_147.c` (**ported bit-for-bit**); UNIF board handling | GPL-2.0-or-later |
| `crates/rustynes-mappers/src/unif.rs` | Mesen2; FCEUX; puNES | `UnifLoader.cpp` + `unif.cpp` board-name tables; puNES `src/core/unif.c`, which the module doc names as a source of the table (recorded v3.7.4, T-PROV-OPEN-QUESTIONS) | GPL-3.0-or-later / GPL-2.0-or-later |
| `crates/rustynes-frontend/src/debugger/source_map.rs` | Mesen2 | `DbgImporter` / `NesDbgImporter` | GPL-3.0-or-later |
| `crates/rustynes-dap/src/debuginfo/cc65.rs` | Mesen2 (through `source_map.rs` above) | `DbgImporter` / `NesDbgImporter`: the ld65 `.dbg` reader, written from ld65's output after its author had read `source_map.rs`; classified derived by the maintainer, 2026-11-03 (v3.6.0) | GPL-3.0-or-later |
| `crates/rustynes-test-harness/src/bin/pgo_trainer.rs` | Mesen2 | `PGOHelper` corpus-sweep harness | GPL-3.0-or-later |
| `crates/rustynes-apu/src/length.rs` | TetaNES; Mesen2 | the deferred halt / reload mechanism (`new_halt`, `reload_val`, `previous_count`, `reload`): TetaNES `LengthCounter` (`new_halt` / `reload` / `previous_counter`) and Mesen2 `ApuLengthCounter` (`_newHaltValue` and its reload request), which the module doc says it mirrors "verbatim" (added v2.1.5, #275; recorded v3.7.4, T-PROV-OPEN-QUESTIONS) | MIT (TetaNES, dual MIT OR Apache-2.0, taken under MIT; election confirmed by the maintainer 2026-12-13) / GPL-3.0-or-later |
| `crates/rustynes-cpu/src/bus.rs` | Mesen2 | the `cycle_count` hook's contract for the `SyaSxaAxa` DMA test (`NesCpu.h` lines 716-745, `_state.CycleCount - cyc > 1`); attributed on uncertainty, the two-half hooks `run_ppu_to` / `cpu_clock` described as mirroring `StartCpuCycle` / `EndCpuCycle`, `ProcessCpuClock` and `NesPpu::Run` (recorded v3.7.4, T-PROV-OPEN-QUESTIONS) | GPL-3.0-or-later |
| `crates/rustynes-hdpack/src/hdpack.rs` | Mesen2 | the tile-key functions (`calculate_hash`, `chr_ram_key`, `chr_rom_key`, `tile_keys`): `HdTileKey::CalculateHash` / `GetHashCode` and the key layout in `HdData.h`, cited by line and "mirrored bit-for-bit"; attributed on uncertainty, the `hires.txt` loader's reading of the format (ADR 0018: confirmed against `HdPackLoader.cpp` and `HdData.h`) and the condition / watched-memory model (`HdPackBaseMemoryCondition::PpuMemoryMarker`, `HdScreenInfo::WatchedAddressValues`) (recorded v3.7.4, T-PROV-OPEN-QUESTIONS) | GPL-3.0-or-later |
| `crates/rustynes-ppu/src/snapshot.rs` | Mesen2 | attributed on uncertainty: the v8 sprite-evaluation field set and the restore-time cache invalidation, which the schema docs compare with `NesPpu<T>::Serialize` and its post-load block (`Core/NES/NesPpu.cpp`) (recorded v3.7.4, T-PROV-OPEN-QUESTIONS) | GPL-3.0-or-later |
| `crates/rustynes-core/src/zwinder.rs` | BizHawk | attributed on uncertainty: the design of the compressed, density-tiered state manager, which the module doc calls a "clean-room port of the BizHawk Zwinder concept" (`ZwinderBuffer.cs`, `ZwinderStateManager.cs`); the v1.7.0 research report that proposed it was mined from BizHawk source (recorded v3.7.4, T-PROV-OPEN-QUESTIONS) | MIT |
| `crates/rustynes-frontend/src/debugger/header_editor.rs` | FCEUX | attributed on uncertainty: the header editor, whose module doc names "Source inspiration: FCEUX `iNesHeaderEditor.cpp`"; the v1.7.0 research report that proposed it was mined from FCEUX source (recorded v3.7.4, T-PROV-OPEN-QUESTIONS) | GPL-2.0-or-later |
| `crates/rustynes-frontend/src/resampler.rs` | Mesen2; ares | attributed on uncertainty: the resampler stage's design, a 4-point Catmull-Rom Hermite kernel under a dynamic rate-control servo, which the module doc says has "the same shape" as Mesen2's `SoundResampler.cpp` / `HermiteResampler` and ares's `ruby/audio/audio.cpp` / `nall::DSP::Resampler::Cubic`; the kernel is a published formula and the control law Near's published DRC article, and no record shows whether either file was read (recorded v3.7.4, T-PROV-RESAMPLER, at the maintainer's direction, 2026-12-13; #737 had classified it a comparison) | GPL-3.0-or-later (Mesen2) / ISC (ares) |
| `crates/rustynes-test-harness/tests/audio_expansion.rs` | Mesen2 | the expansion-audio target levels: `NesSoundMixer::GetOutputVolume` weights, the 5B `_volumeLut`, `Mmc5Audio.h`; not the VRC6 targets, which v2.2.7 recalibrated away from Mesen2 to ~1.0 (recorded v3.7.4, T-PROV-OPEN-QUESTIONS) | GPL-3.0-or-later |
| `scripts/coverage/coverage.py`, `scripts/coverage/UNIF_BOARD_MAP.md` | Mesen2; puNES; FCEUX | the UNIF board-name to iNES mapper table (`UNIF_BOARD_MAP`), "sourced from the Mesen2 UNIF board table and puNES `src/core/unif.c`"; the Mesen2 file is not named at the table, and `UnifLoader.cpp` is the file `unif.rs`'s header names for its own, overlapping table (recorded v3.7.4, T-PROV-OPEN-QUESTIONS; not Rust, so `provenance_record_audit.rs` does not check it). The 36 names that only `unif.rs` had were copied from it in v3.8.0, and with them its derivation from Mesen2's `UnifLoader.cpp` and FCEUX's `unif.cpp`; SC-127 and 42IN1RESETSWITCH have the wiki's numbers | GPL-3.0-or-later / GPL-2.0-or-later |
| `crates/rustynes-script/src/lua_pattern.rs` | Lua 5.4.9 (not an emulator; v2.9.0, re-audit NF-02) | `lstrlib.c` pattern matcher (`match` and its helpers) and the `str_find_aux` / `gmatch` / `str_gsub` drivers, followed function for function so the script sandbox's step-metered replacement matches Lua exactly; read from the copy mlua vendors (`lua-src` 551.0.2) | MIT |
| `crates/rustynes-frontend/src/shader_pass.rs`, `crates/rustynes-frontend/src/debugger/settings_panel.rs`, `crates/rustynes-frontend/src/icons.rs`, `crates/rustynes-frontend/src/debugger/input_miniatures_panel.rs`, `crates/rustynes-frontend/src/debugger/hd_pixel_panel.rs`, `crates/rustynes-frontend/src/app.rs`, `crates/rustynes-frontend/src/ui_shell.rs` | GeraNES | attributed on uncertainty: the shader stack and its `#pragma parameter` parser (`ShaderPass::Parameter`, `parseShaderParameters`, `ShaderWindowUI.inl`), the stack's editor, the menu icons (`withMenuIcon`), the input display (`InputMiniaturesOverlayUI.inl`), the HD-pack pixel inspector (`ModPixelInspectorWindowUI.inl`), the replay lockout (`replayInteractionLocked`) and the menu-gating rules (`MenuUI.inl`). v2.3.0 had taken these names out of the comments; they are restored (section 9) (recorded v3.8.0, ADR 0055) | GPL-3.0-only |
| `crates/rustynes-frontend/src/debugger/event_panel.rs`, `crates/rustynes-frontend/src/debugger/replay_panel.rs` | GeraNES | attributed on uncertainty: the event viewer's grid and colour convention (`EventViewerWindowUI.inl`, named by the v1.5.0 plan) and the replay window, "modelled on" `ReplayWindowUI` (recorded v3.8.0, ADR 0055) | GPL-3.0-only |
| `crates/rustynes-mappers/src/m038_bitcorp38.rs`, `crates/rustynes-mappers/src/m041_caltron41.rs`, `crates/rustynes-mappers/src/m079_ave_nina03_06.rs`, `crates/rustynes-mappers/src/m089_sunsoft2.rs`, `crates/rustynes-mappers/src/m093_sunsoft3r.rs`, `crates/rustynes-mappers/src/m113_ave_nina006.rs`, `crates/rustynes-mappers/src/m232_camerica_bf9096.rs`, `crates/rustynes-mappers/src/m240_cne_multicart.rs`, `crates/rustynes-mappers/src/m241_bxrom241.rs` | GeraNES | attributed on uncertainty: mappers 38, 41, 79, 89, 93, 113, 232, 240 and 241, checked against `Mapper0NN.h`; 89 and 93 quoted a line of it. v2.3.0 had taken the file names out of the comments; they are restored (section 9) (recorded v3.8.0, ADR 0055) | GPL-3.0-only |
| `crates/rustynes-mappers/src/bmc_simple.rs`, `crates/rustynes-mappers/src/m136_sachen_3011.rs` | Mesen2 | mappers 164, 261, 286, 289, 320, 336 and 349 (`Waixing164.h`, `Bmc810544CA1.h`, `Bs5.h`, `Bmc60311C.h`, `Bmc830425C4391T.h`, `BmcK3046.h`, `BmcG146.h`) and 136 (`Sachen_136.h`, `TxcChip.h`), each "Ported from" its file in the batch source until the v2.2.3 split dropped the lines (recorded v3.8.0, ADR 0055) | GPL-3.0-or-later |
| `crates/rustynes-mappers/src/m042_fds_conv_bio_miracle.rs`, `crates/rustynes-mappers/src/m050_fds_conv_smb2j.rs` | Mesen2 | attributed on uncertainty: mappers 42 and 50, from a batch "ported from the reference emulators (`Mesen2` ...) and the nesdev wiki"; no file is named for them (recorded v3.8.0, ADR 0055) | GPL-3.0-or-later |
| `crates/rustynes-mappers/src/nsf.rs` | Mesen2; FCEUX; rustico | attributed on uncertainty: the NSF player's synthetic 6502 driver, "the Mesen2 / FCEUX / rustico approach", and the bank padding; the v1.1.0 plan gives Mesen2's `NsfLoader.h`, `NsfeLoader.h`, `NsfMapper.h` and `NsfPpu.h`, and no file for the other two (recorded v3.8.0, ADR 0055) | GPL-3.0-or-later (Mesen2) / GPL-2.0-or-later (FCEUX) / MIT (rustico) |
| `crates/rustynes-mappers/src/mapper.rs`, `crates/rustynes-core/src/vs_db.rs` | MAME | attributed on uncertainty: the Vs. shared-RAM map quoted in the trait's documentation, and the Vs. database, first compiled from `vsnes.cpp`; since v3.8.0 no value in it rests on MAME alone (section 9) (recorded v3.8.0, ADR 0055) | GPL-2.0-or-later (MAME as a whole; the file's own licence line was not read) |
| `crates/rustynes-core/src/movie.rs` | Mesen2 | attributed on uncertainty: the start-point design, a "clean-room analogue of Mesen2's `RecordMovieFrom`" (`MovieTypes.h`, named by ADR 0008) (recorded v3.8.0, ADR 0055) | GPL-3.0-or-later |
| `crates/rustynes-core/src/legacy_movie.rs` | BizHawk | attributed on uncertainty: the `.fcm` and `.fmv` importers (`FcmImport.cs`, `FmvImport.cs`, named by the v1.7.0 research report) (recorded v3.8.0, ADR 0055) | MIT |
| `crates/rustynes-frontend/src/tastudio/greenzone.rs` | BizHawk; FCEUX | attributed on uncertainty: the greenzone's design, which "mirrors" TAStudio's `PagedStateManager` and TASEditor's greenzone (recorded v3.8.0, ADR 0055) | MIT (BizHawk) / GPL-2.0-or-later (FCEUX) |
| `crates/rustynes-frontend/src/basic_bot.rs`, `crates/rustynes-frontend/src/input_macros.rs` | BizHawk | attributed on uncertainty: the Basic Bot's and the input macros' design (`tools/BasicBot/`, `tools/Macros/MacroInput.cs`, named by the v1.7.0 research report) (recorded v3.8.0, ADR 0055) | MIT |
| `crates/rustynes-script/src/lib.rs`, `crates/rustynes-script/src/mlua_backend.rs` | Mesen2; FCEUX; BizHawk | attributed on uncertainty: the Lua API, modelled by the v1.1.0 plan on `LuaApi.cpp` and `lua-engine.cpp`, and the `tastudio.*` and `comm.*` surfaces (`TAStudioLuaLibrary.cs`, `CommLuaLibrary.cs`, ADR 0016). Function names of a public scripting interface are not the question (recorded v3.8.0, ADR 0055) | GPL-3.0-or-later (Mesen2) / GPL-2.0-or-later (FCEUX) / MIT (BizHawk) |
| `crates/rustynes-script/src/tastudio.rs`, `crates/rustynes-script/src/types.rs` | BizHawk | attributed on uncertainty: the `tastudio.*` surface and the script IPC's types (`TAStudioLuaLibrary.cs`, `CommLuaLibrary.cs`) (recorded v3.8.0, ADR 0055) | MIT |
| `crates/rustynes-apu/src/dmc.rs` | TriCNES | attributed on uncertainty: the byte timer's re-enable phase, explained by TriCNES's `APU_ChannelTimer_DMC` (recorded v3.8.0, ADR 0055) | MIT |
| `crates/rustynes-apu/src/pulse.rs`, `crates/rustynes-apu/src/triangle.rs`, `crates/rustynes-apu/src/noise.rs`, `crates/rustynes-apu/src/envelope.rs` | Mesen2 | attributed on uncertainty: 61 lines that date from commit `6ce5baa3` (2025-12-30), whose message says it ported the core from Mesen2 and puNES (15 in `pulse.rs`, 18 in `triangle.rs`, 16 in `noise.rs`, 12 in `envelope.rs`, by `git blame` at `9be9b418`); not examined against Mesen2, which the firewall forbids; the behaviour is the NESdev APU pages' (recorded v3.8.1, ADR 0055) | GPL-3.0-or-later |
| `crates/rustynes-gamedb/src/game_database.txt`, `crates/rustynes-gamedb/src/lib.rs` | TetaNES | the per-game correction table, vendored from `tetanes-core/game_database.txt`; the code that reads it is ours (recorded v3.8.0, ADR 0055) | MIT (TetaNES, dual MIT OR Apache-2.0, taken under MIT) |
| `crates/rustynes-test-harness/tests/fast_dotloop_diff.rs` | Mesen2 | attributed on uncertainty: the scripted input, "Mesen2's `PGOHelper` trick" (recorded v3.8.0, ADR 0055) | GPL-3.0-or-later |
| `scripts/pgo/run.sh` | Mesen2 | attributed on uncertainty: the PGO recipe, "adapted from" `buildPGO.sh` / `PGOHelper` (recorded v3.8.0, ADR 0055) | GPL-3.0-or-later |
| `crates/rustynes-frontend/src/debugger/netplay_panel.rs`, `crates/rustynes-netplay/src/diagnostics.rs`, `crates/rustynes-frontend/src/debugger/mapper_panel.rs`, `crates/rustynes-frontend/src/config.rs` | GeraNES | attributed on uncertainty: the netplay diagnostics (`DesyncMonitor`), the mapper panel (`MapperInfo`) and the `[enhancements]` settings ("mirrors" the Improvements window) (recorded v3.8.0, ADR 0055) | GPL-3.0-only |
| `crates/rustynes-frontend/src/history_viewer.rs`, `crates/rustynes-frontend/src/debugger/callstack.rs`, `crates/rustynes-frontend/src/debugger/access_counter.rs`, `crates/rustynes-frontend/src/debugger/expr.rs` | Mesen2 | attributed on uncertainty: the session timeline (`HistoryViewer`), the call stack (`CallstackManager`), the access counter (`MemoryAccessCounter`) and the debugger's expressions (`ExpressionEvaluator`), each named in the file's own text (recorded v3.8.0, ADR 0055) | GPL-3.0-or-later |
| `crates/rustynes-mappers/src/m080_taito_x1_005.rs` | Mesen2 | attributed on uncertainty: mapper 80's third PRG register and mirroring polarity, "verified against the Mesen2 `TaitoX1005` board" (recorded v3.8.0, ADR 0055) | GPL-3.0-or-later |
| `crates/rustynes-frontend/src/tastudio/mod.rs` | BizHawk | attributed on uncertainty: the branch type (`TasBranch`) (recorded v3.8.0, ADR 0055) | MIT |
| `docs/adr/0002-irq-timing-coordination.md` | Mesen2 | a six-line excerpt of `NesCpu::MemoryRead`, marked there (recorded v3.8.0, ADR 0055) | GPL-3.0-or-later |

This list is maintained as the derivation is audited further; if additional
GPL-derived code is found, it is added here and in `NOTICE` rather than reworded
away. Beyond the files above, the reviewer specifically noted that bugs, constants,
variable names, and code ordering can carry provenance even without a comment —
where that is true of any code in this tree, it is GPL-derived and covered by the
GPL version 3 license of the whole.

---

## 2. License: GPL version 3, because RustyNES is a derivative work

RustyNES as a whole is distributed under **GPL version 3, without "or later"**
(SPDX `GPL-3.0-only`; [`LICENSE`](../LICENSE)). This is not a preference; it is a
requirement that follows from §1:

- incorporating GPL code makes the combined work a derivative that can only be
  distributed under the GPL;
- most of it (Mesen2 under GPL-3.0-or-later, puNES, FCEUX and Nestopia under
  GPL-2.0-or-later) would allow GPL-3.0-or-later for the whole;
- as we read the licences, **two things hold the whole at version 3** and no other: the 47
  files credited to GeraNES (34 mapper files, 12 of the frontend, 1 of netplay), which are
  GPL-3.0-only, and the two Game Genie tables from libretro-database, which are CC BY-SA
  4.0. That licence lets adapted material go into a work under GPL version 3, the only GPL
  version Creative Commons has declared compatible, and only in that direction
  ([list](https://creativecommons.org/share-your-work/licensing-considerations/compatible-licenses/),
  [policy page](https://wiki.creativecommons.org/wiki/ShareAlike_compatibility:_GPLv3),
  read 2026-12-20). This is our reading, not a legal finding.

**Per file.** Those 47 files say `GPL-3.0-only`. Every other file that was
GPL-3.0-or-later still is, and may be reused on those terms apart from the 47. In
`Cargo.toml`, a crate that contains or links them says `GPL-3.0-only`; the crates
that do not (`rustynes-cpu`, `-ppu`, `-apu`, `-hdpack`, `-gfx-shaders`, `-cheevos`
and `-ra`) keep `GPL-3.0-or-later`.

**The way back** to "or later" needs both gone: the code credited to GeraNES rewritten
from public documentation, one file at a time, with the maintainer's word on each, and the
two tables replaced by data under other terms, or kept apart as data that is not part of
the program
([ADR 0054](adr/0054-the-geranes-ports-and-gpl-version-3-only.md),
[ADR 0055](adr/0055-what-our-text-names-is-credited.md)).

This section said "GPL-3.0-or-later is the correct expression" from v2.2.9 to
v3.7.6. With respect to the files derived from GeraNES that was wrong, and, as we read it
now, also for the Game Genie tables (since v2.1.3).

The earlier **MIT OR Apache-2.0** dual license was wrong for this codebase and is
withdrawn. The `LICENSE-MIT` and `LICENSE-APACHE` files are removed. Source
released under the old license in prior tagged releases remains under whatever
terms accompanied it at the time — that history cannot be retroactively changed —
but the releases from v2.2.9 to v3.7.6 were offered under GPL-3.0-or-later, and
the current tree and every release after them is GPL version 3. What the earlier
offer was worth for the GeraNES-derived files is a legal question this document
does not decide.

Permissively-licensed components that RustyNES genuinely incorporates
(emu2413/MIT, TriCNES/MIT, TetaNES/MIT (dual MIT OR Apache-2.0; MIT
elected, confirmed by the maintainer 2026-12-13), BizHawk/MIT and rustico/MIT
(attributed on uncertainty), ares/ISC (`palette_gen.rs`; on uncertainty,
`resampler.rs` and `ppu.rs`), rcheevos/MIT, blip_buf/LGPL-2.1-or-later, bundled
fonts) keep their own licenses; each is GPL-compatible and is attributed in
`NOTICE`. Combining them in a GPLv3 work is what those licenses permit.

**libretro-database is not among them.** CC BY-SA 4.0 is a ShareAlike licence: it asks for
attribution, and for adapted material to stay under it or a compatible licence, as above.
It has its own section in `NOTICE`.

The `cargo-deny` license gate (`deny.toml`) allows `GPL-3.0-only` and
`GPL-3.0-or-later` for the project's own crates alongside the permissive licenses of the dependency graph.

---

## 3. The reference emulators still consulted as oracles

Separately from the derived code in §1, RustyNES also *does* use emulators as
behavioral oracles — running them to observe documented hardware behavior when a
test ROM is ambiguous, without deriving code. The distinction is real, but the
earlier documents abused it by filing genuine ports under this heading. The
honest position is: some use was oracle-only, and some was derivation (§1), and
this project previously mislabeled the second as the first.

| Reference emulator | License | Documented use |
| --- | --- | --- |
| Mesen2 / MesenCE | GPL-3.0-or-later | Derivation (§1) **and** oracle; for the v3.7.5 EPSM, oracle only (the MesenCE 2.2.1 binary) |
| puNES | GPL-2.0-or-later | Derivation (§1) **and** oracle |
| FCEUX | GPL-2.0-or-later | Derivation (§1) **and** oracle |
| Nestopia UE | GPL-2.0-or-later | Derivation (§1, FME-7/5B) **and** oracle |
| GeraNES | GPL-3.0-only | Derivation (§1, since the 2026-12-19 correction below) **and** reference / cross-check |
| higan | GPL-3.0-or-later | Scheduler-structure reference / oracle |
| ares | ISC (corrected 2026-11-15 from BSD-2-Clause / Apache-2.0) | Palette-integration reference (§1) / oracle |
| TriCNES | MIT | Incorporated (§5) **and** timing-calibration reference (§4) |
| rustico | MIT | Named as a source of the NSF player's design (§1, on uncertainty) |
| MAME 0.289 (binary) | GPL-2.0-or-later (the build used) | Derivation (§1, the Vs. System, on uncertainty) **and** oracle; for the v3.7.5 EPSM, oracle only: the released binary was run on register scripts and sample data this project wrote, and its audio output recorded; no source read |

**Correction (2026-12-19, v3.8.0): GeraNES is a source of 25 mapper files.** The
note below, written for v2.2.9, says that no GeraNES code is incorporated. At the
same time `docs/mappers.md`, `tier.rs` and `CHANGELOG-FULL.md` said that four
batches of mappers were *ported from* GeraNES, or from GeraNES beside Mesen2 and
puNES. Both cannot be right, and the v3.8.0 citation scan put them side by side.

The maintainer decided to take our own words at face value
([ADR 0054](adr/0054-the-geranes-ports-and-gpl-version-3-only.md)). The files are in
section 1, each says GPL-3.0-only, and the whole is GPL version 3.

**The note below was this project's own assessment, and it claimed more than its
evidence supported.** It compared two boards, mappers 89 and 93, with GeraNES's
source. Neither is in any of the four batches. It then concluded that no
GPL-3.0-only code was incorporated anywhere, without looking at the 63 boards our
own documents called ports. It is kept as written, **superseded** in that
conclusion, as the record of what we said.

What this correction does not say: which of the 63 boards really carries GeraNES's
expression. No GeraNES source was opened to make it, and where a batch names
several sources nothing records which board came from which. All are credited. It
is an attribution on our own record, not a finding of copying, and not a
certification of the rest.

**Second correction (2026-12-19, v3.8.0): the rewording below was not a correction.**
The note below ends by saying that the comments "have been reworded to state the
relationship accurately and to drop the now-removed source-path citations". What
v2.3.0 did was take the names of the GeraNES files and functions our comments cited
out of 32 files, and add "not copied", "independent" and "observed as a
black-box oracle", which nothing established. The names are back, and the nine mapper
files and seven frontend files that had no credit have one, mappers 89 and 93 among them
([ADR 0055](adr/0055-what-our-text-names-is-credited.md); section 9;
[`provenance-failure-postmortem.md`](provenance-failure-postmortem.md), addendum).

*Superseded on 2026-12-19, in its conclusion and in what it says of the rewording, as
explained above:*

**GeraNES specifically (honest note).** Some in-source comments previously cited
GeraNES *source* files, functions, and even quoted a line (e.g. a mapper
bus-conflict `data &= readPrg(addr)` in `Mapper093.h`) — which means GeraNES's
source was consulted as a cross-reference during development, not purely
black-box observation. Every behavior so cross-referenced is independently
documented: the nesdev wiki for the mapper bus-conflict / address-decode masks
(the affected comments already cite `INES_Mapper_089/093`), and RetroArch's
public `#pragma parameter` specification for the shader-parameter UI. The
RustyNES implementations are independent Rust (`value & self.read_prg(addr)`, not
the C++ line). On the evidence below, the maintainers' **assessment** is that only
unprotectable, publicly-documented *behavior* was relied on rather than GeraNES's
copyrightable *expression*, and therefore that no GPL-3.0-only code is
incorporated and the project's GPL-3.0-or-later grant is unconstrained. That is a
position supported by the record, **not a certification** — see the caveat at the
end of this section. The comments have been reworded to state the relationship
accurately and to drop the now-removed source-path citations (the local
reference-emulator tree was deleted from disk; see the reference firewall in
`AGENTS.md`).

This was verified two-sided at the maintainer's direction: the GeraNES source
(`gracioni/GeraNES`) for `Mapper089.h` / `Mapper093.h` was compared against
RustyNES's `m089_sunsoft2.rs` / `m093_sunsoft3r.rs` *and* against the nesdev wiki
(`INES_Mapper_089` `[CPPP MCCC]`, `INES_Mapper_093` `[.PPP ...E]`, both marked
"BUS CONFLICTS"). The operations that coincide with GeraNES — the bus-conflict
`written & rom_byte` mask and the bit-field extractions (`(v >> 4) & 0x07`, etc.)
— are exactly the nesdev-documented register layouts, i.e. the single correct
expression of the documented hardware (merger doctrine). No arbitrary,
non-hardware-dictated choice coincides (identifiers, decomposition, and idiom are
independent Rust), which is the signature distinguishing documented-fact
convergence from copying.

**UNROM 512 (mapper 30) mirroring, consulted (v2.9.9, NC-17).**
`crates/rustynes-mappers/src/homebrew_boards.rs` says its byte-6 decode was
"verified against Mesen2 `UnRom512::InitMapper`" and quotes a one-line
expression (`value & 0x80 ? Vertical : Horizontal`). That records Mesen2's source
as consulted. The behaviour is the NESdev "UNROM 512" page's register layout,
and the maintainer classified it (2026-10-04) with the GeraNES case above:
consulted for documented behaviour, not recorded as a §1 derivation. The
comments are kept as written.

**Mappers 185, 132 and the Waixing boards, cross-referenced (v3.3.0).** Three
mapper modules carry no `// Provenance:` header but cite reference emulators in
their comments, which records them as consulted:

| Module | Emulators named | What the comments say |
| --- | --- | --- |
| `m185_cnrom185.rs` (mapper 185) | GeraNES, Mesen2 | register decode "cross-referenced, not copied" against GeraNES; the power-on CHR enable and the per-submapper CHR-enable rule attributed to Mesen2's `CnromProtect` |
| `waixing.rs` (mappers 162, 178, 242, 253) | Mesen2, GeraNES | register decode "verified against" both; mapper 253's CHR-RAM escape described as "the Mesen2 `lo == 4\|5` window" |
| `m132_txc_22211.rs` (mapper 132) | Mesen2, GeraNES | register decode "verified against" both; one branch "cross-referenced against" GeraNES |

The maintainer classified all three on 2026-10-15 with the GeraNES and UNROM 512
cases above: cross-referenced for documented behaviour, not recorded as §1
derivations, and the comments are kept as written (for mappers 132 and 185,
until v3.7.4: see the next paragraph). The behaviour each names is on
the board's NESdev page (`INES_Mapper_185`, `INES_Mapper_132`, and the Waixing
mapper pages). The question was raised, not settled, by an automated review; like
everything in this section it is a record of what the comments say and how the
maintainer classified them, open to a reviewer who reads the code against the
sources. `m035_jy_asic.rs`, which also quotes Mesen2 in comments (`// Mesen: ...`),
is a different case: it is a declared §1 derivation with a `// Provenance:`
header, and those comments sit inside the derived region.

**Mappers 132 and 185 re-derived from the wiki (v3.7.4, maintainer decision MD-7, 2026-12-10).**
The v3.7.4 defect review (`docs/digests/analysis/SYNTHESIS-2026-12.md`, rows
MP-2 and MP-6; defects D6 and D10) met the two cross-referenced modules above
again, each with a real defect in the logic its comments credited to another
emulator. The maintainer decided (MD-7) to re-derive the affected logic from
the NESdev wiki alone, replace the emulator citations with wiki citations, and
record the history here rather than delete it. No GeraNES or Mesen2 source was
read for the change. What the comments said, and when:

| Module | Old comment (verbatim) | Where and since | Now |
| --- | --- | --- | --- |
| `m132_txc_22211.rs` | module doc: "register-decode correctness verified against the reference emulators (`Mesen2`, `GeraNES`) and the nesdev wiki" | since the module was split out in v2.2.3 (`2db927c7`, 2026-07-23) | the register model is restated from `INES_Mapper_132` ("Registers") and checked against it line by line |
| `m132_txc_22211.rs` | `cpu_read`: "The read is decoded on (addr & 0x0103) == 0x0100 (cross-referenced against the `GeraNES` reference emulator)." | wording from v2.3.0 (`be4fbef0`, 2026-08-05); the same decode since v2.2.3 | the read decodes on the page's mask `$E100` (D6: the old decode used the write mask `$E103`, so `$4101-$4103` read `$00`), with D7-D4 open bus |
| `m185_cnrom185.rs` | module doc: "register-decode correctness verified against the `GeraNES` reference emulator (cross-referenced, not copied)" | wording from v2.3.0 (`be4fbef0`) | removed; the module cites `INES_Mapper_185` and `CNROM` |
| `m185_cnrom185.rs` | `chr_enabled` field: "Powers on ENABLED (Mesen2 `CnromProtect`)"; `chr_enable_for`: "The per-submapper CHR-enable rule (Mesen2 CnromProtect): submapper 0 is a heuristic on the raw written latch" ("low nibble non-zero and the value not `$13`") | first in PR #116 (`1431c6b8`, 2026-06-17), in the module the v2.2.3 split moved to this file | submappers 4-7 compare the latch's low two bits with 0-3 (`INES_Mapper_185`); submapper 0 follows the online page's "Disable CHR-ROM for the first two reads from `$2007` after a reset and then enable it", with no register heuristic; disabled CHR reads `$FF`, which satisfies both *Mighty Bomb Jack* (J) checks on the `CNROM` page |

The local wiki mirror's `CNROM.xhtml` says the submapper-0 values are
"unknown" and predates the `$2007` rule, so the online pages were read on
2026-12-10. Both *Mighty Bomb Jack* (J) revisions (PRG0 and PRG1) boot to
their title screen before and after the change, with byte-identical frames at
1,200 frames. Like the rest of this section this records what the code and its
comments say; it is not a certification that no other expression survives.

**Mapper 216 (Bonza / Magic Jewelry II), written from documented behavioural prose (v3.7.2).**
NESdev publishes no register map for this board, so its behaviour comes from a
different kind of source: **prose** in Unko (MIT, by this contribution's
author), `docs/mapper-audit.md` §"Bonza / Magic Jewelry II (216)", describing
Unko's own implementation of the board and checked by rendering six local
images in Unko (6/6 load, 4/6 reach 600 frames, including the *Magic Jewelry
II* title screen). That prose gives a 32 KiB PRG page from write-address bit 0,
an 8 KiB CHR page from bits 1-3, the data byte ignored, and `$5000` reads
returning 0. In writing this module the contributor read no Unko source,
consulted no emulator source and no HDL, and copied no code; the lineage of
the prose itself is the subject of the maintainer decision below. The module
`crates/rustynes-mappers/src/m216_bonza.rs` is independent Rust written from that
sentence, in the crate's board idioms. The module's top comment says so at the
site, and it is recorded here in §3 rather than §1 because no code is derived.
The module also states, and its tests pin, every choice the prose left open (the
write window, the `$5000` mirror, power-on and RESET, mirroring, CHR-RAM and
bank wrapping).

**Mapper 222 (CTC-31 / *Dragon Ninja*), written from documented behavioural prose (v3.7.2).**
This board's NESdev page publishes no register map of its own; its only named
source is a reference emulator's implementation, which the firewall forbids
reading. Its behaviour therefore comes from the same kind of source as mapper
216's: **prose** in Unko (MIT, by this contribution's author),
`docs/mapper-audit.md` §"Dragon Ninja / CTC-31 (222)", describing Unko's own
implementation of the board and checked by rendering six local images in Unko
(6/6 load and render at 600 frames, including the *Dragon Ninja* title screen).
That prose gives eight 1 KiB CHR banks across `$B000-$E002`, two switchable
8 KiB PRG banks at `$8000`/`$A000` with the last 16 KiB fixed, a mirroring
register at `$9000`, and an A12-rise IRQ that counts rendered scanlines and
fires after 240 with `$F000` as its reload. In writing this module the
contributor read no Unko source, consulted no emulator source and no HDL, and
copied no code; the lineage of the prose itself is the subject of the
maintainer decision below. The module
`crates/rustynes-mappers/src/m222_ctc31.rs` is independent Rust written from that
prose, in the crate's board idioms. The module's top comment says so at the
site, and it is recorded here in §3 rather than §1 because no code is derived. The module also states, and its tests pin,
every choice the prose left open (power-on banks, `$F000` as a reload value
rather than an enable, what an `$F000` write does to the running counter, a
reload of 0, rendering off, register width and bank wrapping, and whether the
switchable registers may name the fixed tail).

**Lineage of the 216 and 222 specifications (maintainer decision, 2026-12-09).** Both mapper paragraphs above called Unko's records a black-box measurement when this decision was taken (they have since been reworded to its framing). Read precisely, `docs/mapper-audit.md` describes Unko's own implementation of each board, checked by rendering six local images in Unko, not a measurement of hardware; and Unko's documentation states that its boards were "added against the RustyNES and Mesen2 references" and cites Mesen2 register decodes for other boards. For mapper 222 the NESdev page names a reference emulator's implementation as the only source of information. So the lineage of these two specifications may include reference-emulator source, which RustyNES cannot rule out from Unko's prose alone. The maintainer accepted both mappers with that lineage disclosed here, in `NOTICE` and at each module, rather than rejecting them or filing them under §1: no code was copied into RustyNES, the behaviour is recorded as facts about the boards, and RustyNES is GPL-3.0-or-later, so even a transitive GPL lineage would remain licence-compatible. An outside reviewer who finds a closer derivation should raise it, and the response would be attribution under §1, never removal of this note.

**Mapper 682 (Broke Studio's Rainbow), written from its maker's mapper document (v3.7.4).**
The local NESdev page for this board is a stub that points at Broke Studio's
`rainbow-net` repository, `NES/mapper-doc.md`. Decision MD-5 of the v3.7.4
plan allows that one file and nothing else in the repository; the maintainer's
2026-12-11 amendment adds the repository's top-level licence file and README as
metadata. The document was read at commit `b624abb9fba9` (2026-12-03); the
repository has no top-level licence file and its README states none, so the
document's own licence is unknown. It is a register reference (bit diagrams,
reset values, behavioural prose), not code. No other file of that repository
(firmware, FPGA design, emulator forks), no reference-emulator source and no HDL
was opened. `crates/rustynes-mappers/src/m682_rainbow.rs` is independent Rust in
the crate's board idioms; it quotes short phrases of the document as citations
and says at the site which choices the document leaves open. Where the document
says the scanline IRQ is "very close to MMC5's", the model reuses this crate's
own MMC5 line detector (written from the NESdev MMC5 page), and the audio
channels are this crate's VRC6 channels, as the document directs ("work
exactly like VRC6 audio expansion"). Recorded here in §3 rather than §1 because no code is derived; the
unknown licence of the document is a fact for human review, not a clearance.

**Status, not a verdict.** The paragraphs above record what was examined and what
was found; they are deliberately not a clearance. This project's provenance rules
(`docs/ai-emulator-provenance-guardrails.md`) forbid self-certifying license
cleanliness, and for good reason: the original provenance failure was caught by an
outside NESdev reviewer, not by the project's own tooling or by the AI assistance
that produced the code. Two specific residual uncertainties are worth naming.
First, whether a given coincidence is "the single correct expression of a
documented fact" is ultimately a legal judgement about merger and scenes-a-faire,
not something a code comparison settles. Second, the review covered the files the
in-source comments pointed at; it does not prove the absence of consultation
elsewhere. This assessment is therefore offered **for human and expert review**,
and a qualified reviewer who disagrees should be treated as authoritative over it.
The remedy in that case is the same one v2.2.9 already applied once — relicense
and attribute, never quietly reword.

Because the license of the derived-from GPL code governs regardless of how any
one file was used, the whole project is under the GPL (version 3 only since v3.8.0, section
2; this said "GPL-3.0-or-later"); the oracle/derivation distinction affects attribution,
not that.

---

## 4. What is genuinely RustyNES's own

These claims are true and are kept — but they describe original *architecture and
method built around* the incorporated code, not a clean-room emulator. Owning the
derivation in §1 does not require pretending the surrounding system is not real
work; it requires not overstating it into a "not a port" claim, which is what the
earlier document did.

- **The crate topology and ownership model.** The strictly one-directional
  `rustynes-{cpu,ppu,apu,mappers,core}` graph, the Bus-owns-all-mutable-state
  design, and the narrow per-chip trait boundaries are RustyNES's own structure
  (`docs/architecture.md`).
- **The determinism contract and the `#![no_std]` core.** Same seed + ROM + input
  ⇒ bit-identical framebuffer and audio, enforced by the `thumbv7em-none-eabihf`
  no-default-features cross-compile in CI. This is a design discipline, not code
  taken from any emulator.
- **The one-clock, every-cycle-bus-access timebase (ADR 0029).** The single-cycle
  counter and split-around-access `start_cycle`/`end_cycle` PPU catch-up are
  RustyNES's implementation. It is conceptually similar to Mesen2's cycle-stepped
  approach (and, given §1, some of the surrounding NES code is Mesen2-derived), but
  the scheduler substrate itself is original design.
- **Machine-checked accuracy honesty (ADR 0011).** The Core/Curated/BestEffort
  mapper tiering, the `snapshot_schema_audit` field-vs-schema gate, and the
  build-fails-not-the-reader honesty posture are the project's own contribution.
- **Measure-first performance with published rejections.** `docs/performance.md`
  records optimizations that were measured and *rejected* with their numbers — an
  unusual discipline that is genuinely the project's own.
- **The 2-cycle-ALE octal-latch PPU model, verified correct (ADR 0030).** The
  physical octal-latch model was an independent modeling choice; v2.2.6 disclosed
  that its *timing* had been calibrated to TriCNES (MIT) rather than derived
  independently, and flagged a suspected TriCNES-specific Rad Racer hybrid-address
  artifact for a v2.3.0 rework. **v2.3.0 "Datum II" investigated it and found the
  suspected artifact does not reproduce in the shipped build:** the model passes
  the authoritative in-repo AccuracyCoin "Hybrid Addresses" / "ALE + Read" tests
  (141/141 — disabling the delayed-`CopyV` drops exactly that test to 140/141),
  and Rad Racer's road/horizon renders cleanly. The artifact lived in the
  pre-v2.0.3 "+1 coarse-X" approximation, which the promoted 2-cycle-ALE /
  delayed-`CopyV` model *superseded*. The current behavior is therefore
  documentation/oracle-derived — it matches the NESdev-documented
  delayed-`CopyV`-during-render timing and is pinned by the MIT AccuracyCoin ROM
  plus a CI gate that requires every scored AccuracyCoin test to pass (exact
  141/141 then; 147/147 since the v3.6.2 re-sync). TriCNES (MIT) is retained as the original
  cross-reference; this is an attribution/fidelity matter, not a GPL one.

### Features we found in no other NES emulator (checked 2026-12-20)

On 2026-12-20 we read the public feature documentation of other emulators and
tools: READMEs, manuals, websites, release notes and forum posts. We did not
read any emulator's source; the firewall above applies to this survey too. The
emulators checked were Mesen2, MesenCE, GeraNES, FCEUX, BizHawk (EmuHawk and
TAStudio), TetaNES, puNES, Nestopia UE, ares and Nintendulator, plus RetroArch,
Recalbox, published ghost scripts for FCEUX and BizHawk, and other FPGA NES
projects. Every page read, with its URL and the verdict for each feature, is in
[`audits/feature-uniqueness-survey-2026-12-20.md`](audits/feature-uniqueness-survey-2026-12-20.md).

This is a survey of what those documents say on that date. It is not a
certification. A feature missing from a manual can still exist, and we would
correct this list if shown otherwise. Features we did find elsewhere (an MCP
server, a source-level debugger over DAP, headless ROM tests in CI, the HD-pack
builder, EPSM sound, netplay, shaders and others) are left out of it.

- **Ghost racing** (v3.8.0, `docs/ghost-racing.md`). The recorded run plays on
  a second emulated console beside yours, frame for frame, and its player's
  sprites are drawn translucently from that console's own picture data, chosen
  by a small per-game ghost map. A ghost from an older version is raced only
  while its checkpoints show it still plays back exactly; a recording from
  another epoch with no run record has no checkpoints, and is raced only after
  a notice that nothing can check it (a same-epoch recording with no record
  plays without the notice, as it runs on the same emulation) (ADR 0053). *Nearest elsewhere:*
  per-game Lua scripts that log the player's position each frame and draw a
  stored sprite there (a Battletoads ghost for FCEUX, a 2008 Blackthorne script,
  a ghost for one PlayStation game in BizHawk), and a modified Snes9x that
  composited savestate playthroughs into a video. None of the emulators checked
  documents a built-in ghost.
- **Challenges whose times are checked by replay** (v3.8.0). A same-seed file
  starts two players from the same machine state, and a daily challenge or a
  shared race through the hosted service lists times that stay claims until
  **Check** replays the run on the player's own copy of the game; the service
  holds no ROM and cannot check a run itself. *Nearest elsewhere:* Recalbox
  Challenges and the Rec0m88 site run challenges with leaderboards and replays.
  Neither documents a check run by the player on their own copy, and no NES
  emulator checked has challenges.
- **The power-on hazard finder** (v3.8.0, `docs/hazards.md`). It runs a ROM from
  several power-on states, varying RAM, open bus and the CPU/PPU/APU clock
  alignment, and reports when the runs depend on them, with a read at fault
  where it can locate one (for RAM and open bus a read shown to matter, not
  necessarily the first; for alignment the likeliest read, or the write when
  no read explains it). Reads that come to nothing are not reported. *Nearest elsewhere:* Mesen2's "break on
  uninitialized memory read" and its highlighting of such reads, which look at
  RAM in one interactive run.
- **TAStudio branches with diff and merge** (v3.8.0). Branches form a named tree;
  two timelines can be compared frame by frame and a range of input copied from
  one into another, in the panel or from Lua. *Nearest elsewhere:* FCEUX's TAS
  Editor has a branches tree over ten bookmark slots, and BizHawk's TAStudio has
  branches that Lua can read and load. Neither documents a diff or a merge.
- **The latency oracle** (v2.3.6, `docs/latency-oracle.md`). It measures how many
  frames of input lag a game has and which run-ahead depth removes them. *Nearest
  elsewhere:* RetroArch documents a manual frame-advance procedure for the same
  number; we found no emulator that measures it.
- **The RAM Atlas** (v2.3.6, `docs/ram-atlas.md`). It classifies each byte of
  work RAM by how it behaves, then pokes the byte and re-runs the same interval to
  see whether the output changes. *Nearest elsewhere:* RAM search and watch
  (FCEUX, BizHawk) and Mesen2's memory access counters, which observe but do not
  test the effect of a byte.
- **Pixel provenance and the divergence lens** (v2.3.2 to v2.3.8,
  `docs/pixel-provenance.md`, `docs/divergence-lens.md`). A pixel is traced to
  the dot, the tile or sprite, and the CPU write behind each byte; and two
  configurations of one ROM are compared to the first frame, then the first
  pixel, where they differ. *Nearest elsewhere:* Mesen2's event viewer and PPU
  viewers show register writes by dot and the tile under the cursor. We found
  nothing like the two-configuration comparison.
- **An FPGA core checked cycle by cycle against this emulator** (v2.4.1 on,
  `docs/mister.md`). A separate MiSTer core, written from documentation, is
  compared with golden traces from a pinned RustyNES commit, and each gate is
  shown by mutation to fail before it is trusted. No hardware has run any of
  its bitstreams. *Nearest elsewhere:* other FPGA NES projects test against
  their own reference models or frames; we found none paired with a software
  emulator as a cycle-level oracle.

### The EPSM's YMF288 (v3.7.5): its sources, as the author states them

`crates/rustynes-apu/src/ymf288.rs` and the modules in
`crates/rustynes-apu/src/ymf288/` were written for v3.7.5 from
Yamaha's documents (the YMF288 data sheet and the YM2608 application manual and
data sheet), the nesdev wiki's EPSM pages, the Dialogic ADPCM application note
(1988) for the rhythm decoder's step table, and measurements of two released
emulator *binaries* run as black boxes: MAME 0.289 (FM details and the drum
decoder, from register scripts and sample data written for this project) and
MesenCE 2.2.1 (the board's interrupt and levels, and a note-by-note
comparison of pitch, timing and loudness). No
emulator or synthesis-library source was read for it: not MAME's, MesenCE's,
ymfm, Nuked-OPN, Genesis Plus GX, openMSX or any other. Where the documents and
a black box disagree, the code follows the documents, and each disagreement is
listed in [`docs/epsm.md`](epsm.md). Yamaha's documents and rhythm ROM are not
in the repository. This is the author's account and has not been reviewed by
anyone outside the project; it is recorded so that a reviewer can check it,
not as a certification.

### The Vs. System's light gun (v3.8.4): its sources, as the author states them

`ZapperState::new_vs` and what the bus does with it (`crates/rustynes-core/src/input_device.rs`,
`bus.rs`) were written from two documents: the nesdev wiki's pages "Zapper" and "Vs. System",
and Martin Korth's (Nocash's) hardware notes "Everynes", sections "VS System Lightguns" and
"VS System Controllers" (`https://problemkaputt.de/everynes.htm`, read 2026-12-31; the
maintainer approved it as a document source on 2026-12-29). Everynes is copyrighted: its facts
are used here, in our own words, and no text or table of it is in the repository. No emulator
source was read, MAME's included. This is the author's account, for a reviewer to check, and
not a certification.

---

## 5. Incorporated permissive components

Genuinely incorporated, each GPL-compatible and attributed in `NOTICE`:

| Component | License | <!-- REUSE-IgnoreStart -->Copyright<!-- REUSE-IgnoreEnd --> | Where |
| --- | --- | --- | --- |
| emu2413 v1.5.9 | MIT | 2020 Mitsutaka Okazaki | `crates/rustynes-apu/src/opll.rs` (Rust port; VRC7 audio, ADR 0006) |
| TriCNES | MIT | 2025 Chris Siebert | `crates/rustynes-{ppu,cpu,core}` (models ported from commit `9199870`) + vendored golden oracle (commit `94f1b117`, re-synced 2026-09-19) |
| rcheevos v12.5.0 | MIT | 2018 RetroAchievements.org | `crates/rustynes-cheevos/vendor/rcheevos/` (optional `retroachievements` feature); modified since v3.8.2: upstream's own later fixes, and four of ours, listed with commits and authors in `crates/rustynes-cheevos/vendor/PATCHES.md` |
| libretro.h (upstream `libretro/RetroArch`, commit `28f4c9c6a361`) | MIT | 2010-2024 The RetroArch team | `crates/rustynes-libretro/src/lib.rs`: the `GET_AUDIO_SAMPLE_BATCH_FLOAT` command number and its two declarations, transcribed as Rust (v3.6.0; interface definitions, newer than the vendored header) |
| blip_buf | LGPL-2.1-or-later | Shay Green (Blargg) | `crates/rustynes-apu/src/blip.rs` (band-limited synthesis; GPLv3-compatible) |
| Font Awesome Free / bundled fonts | their own licenses (OFL-1.1 etc.) | respective authors | `crates/rustynes-frontend/assets/fonts/` |

MIT, ISC, BSD, and LGPL-2.1-or-later are all compatible with GPL version 3, so
incorporating them into the GPL project is permitted; their own notices are
preserved in `NOTICE`.

---

## 6. Video shaders and NTSC-decode filters

The CRT shader stack (`crates/rustynes-gfx-shaders/`) and the NTSC-decode filters
(`ntsc_bisqwit.rs`, `ntsc_lmp88959.rs`) reproduce the look of community shaders —
CRT-Royale (TroggleMonkey, GPL-2.0-or-later), crt-guest-advanced (guest.r), Sony
Megatron (MajorPainInTheCactus), Bisqwit's NES composite model, and EMMIR's
NTSC-CRT. These were reviewed at the source level and reimplemented as single
fullscreen WGSL passes on RustyNES's own uniform/pipeline conventions.

Two honest points here, corrected from the earlier document:

- The Bisqwit NTSC filter's **numeric tables were ported verbatim** (the original
  comment said so). That is derivation, listed in §1. The two-level composite
  *signal shape* is documented at the NESdev wiki, but the specific coefficient
  tables came from Bisqwit's C as carried by Mesen2, so the GPL applies.
- The CRT shaders are single-pass reimplementations rather than translations of the
  upstream multi-pass sources, and copyright does not protect a visual look. But
  since the whole project is under the GPL anyway, and CRT-Royale is itself
  GPL-2.0-or-later, this is moot for licensing — they are credited as influences in
  `NOTICE` and the project's license covers them regardless.

All of these features are optional and default-off and do not affect the
deterministic emulation core or its AccuracyCoin results.

---

## 7. Test ROMs

Every ROM committed under `tests/roms/` is a homebrew test program written for
validating NES emulators, catalogued per-author in `tests/roms/LICENSES.md`
(blargg's suites, kevtris/AccuracyCoin material, and others). **No commercial
Nintendo software is bundled**; users test commercial dumps they own from the
gitignored `tests/roms/external/`. The AccuracyCoin battery is MIT-licensed
(Chris Siebert / 100thCoin); Holy Mapperel is zlib and DPCM Letterbox
all-permissive (Damian Yerrick); bbbradsmith's audio tests carry his own
permissive grant.

**Correction, 2026-11-15.** This section said until 2026-11-15 that every
committed ROM "is a public-domain work". That was not supported. For blargg's
suites, kevtris's `nestest`, and the ROMs mirrored from
`christopherpow/nes-test-roms` (including `nes-test-roms/`, `mmc5/`, `m22/` and
`mmc1_a12/`), no public-domain dedication and no licence was found: the suites'
own readme files state none, the NESdev wiki page cited for their status
(<https://www.nesdev.org/wiki/Emulator_tests>) states none, and
`christopherpow/nes-test-roms` has no LICENSE and no README. They are kept as
widely mirrored test material, labelled `LicenseRef-NoStatedLicense` (text in
`LICENSES/`): copyright stays with their authors, RustyNES grants no licence to
them, and the GPL does not cover them.

### REUSE 3.3

The tree follows the [REUSE 3.3 specification](https://reuse.software/spec-3.3/).
Every file's copyright holder(s) and licence are stated either in its own SPDX
header or in the root `REUSE.toml`, and every licence used has its text under
`LICENSES/`. The `REUSE.toml` comments record the evidence for each third-party
class (test ROMs, vendored code, fonts, commercial-game screenshots). Check
locally with `uvx reuse lint` (or `pipx run reuse lint`); CI runs the same check
in the `reuse` job of `.github/workflows/ci.yml`.

**Licence expressions of derived files.** A `// Provenance:` file gets an
exact-path `precedence = "aggregate"` annotation in `REUSE.toml` section 3 that
lists both `DoubleGate` and the upstream holder (the `.rs` files carry no
in-file copyright line, so the annotation is the only record of either). Its
`SPDX-License-Identifier` names every licence whose terms still bind the file:

- an upstream under GPL-2.0-or-later or GPL-3.0-or-later (Mesen2, puNES,
  FCEUX, Nestopia UE, CRT-Royale) is carried under GPL-3.0-or-later, so the
  expression is `GPL-3.0-or-later`;
- a file with any GeraNES-derived board is `GPL-3.0-only` as a whole, in its own
  header and in `REUSE.toml` (ADR 0054);
- an upstream under any other licence keeps its terms beside the GPL, so the
  expression is `GPL-3.0-or-later AND <upstream>`: `AND ISC` (ares, in
  `palette_gen.rs` and `resampler.rs`), `AND MIT` (TriCNES in `apu.rs`, `ppu.rs` and `bus.rs`; TetaNES in
  `apu.rs` and `length.rs`; BizHawk in `zwinder.rs`;
  emu2413 in `opll.rs`; Lua in `lua_pattern.rs`) and `AND LGPL-2.1-or-later`
  (blip_buf in `blip.rs`, whose option to convert to the GPL has never been
  exercised by any recorded act, so it is not assumed).

`provenance_record_audit.rs` enforces this: a file whose header names GeraNES as a
source must be GPL-3.0-only in both places, and every derived file's
annotation must list a `DoubleGate` holder and an upstream holder, and a
non-GPL licence named in parentheses after the upstream in its
`SPDX-FileComment` must also appear in the expression.

**Adding a file you did not write.** The check verifies that every file has a
label, not that the label is right. `REUSE.toml`'s default labels the
first-party roots as DoubleGate's GPL work, so a third-party file placed in one
of them (a font under `crates/`, say) would pass with the wrong label. The four
directories where outside material lands, `tests/roms/`, `screenshots/`,
`vendor/` and `ref-docs/` (Markdown excepted), are left out of that default on
purpose: a file added there fails the check until it gets an annotation of its
own, naming its real author and licence, with the evidence in a comment. Add
one for any third-party file, wherever it goes.

That guard has a second limit. Several annotations label a whole directory by
glob (`tests/roms/audio-tests/*.nes`, `tests/roms/blargg/**`,
`tests/roms/nes-test-roms/**` and others), so a new file placed inside one of
those directories inherits that directory's holder and licence and passes the
check without an annotation of its own: a new `.nes` in `audio-tests/` would be
labelled Brad Smith's, under his licence. Before adding a file anywhere under
`tests/roms/`, `screenshots/`, `vendor/` or `ref-docs/`, run
`uvx reuse spdx | grep -A6 '<the new path>'` and check that the holder and
licence it reports are really that file's; if not, add an exact-path
annotation after the glob's (the last matching annotation wins).

---

## 8. The correction, owned

For the record, because the reviewer was right that scrubbing the comments looked
like sweeping this under the rug:

- The in-source comments originally, and correctly, described this code as ports of
  Mesen2 / puNES / FCEUX (with file, function, and line-number references).
- v2.2.5 "Colophon" reworded those comments to call the same code "oracle
  cross-checks" and asserted "No GPL-licensed emulator source is incorporated."
  **That assertion was false**, and the rewording obscured the provenance rather
  than clarifying it.
- v2.2.9 corrects this the right way: it (a) relicenses the project to
  GPL-3.0-or-later, (b) states plainly that other emulators' code was incorporated
  during implementation, (c) credits every derived-from source here and in
  `NOTICE`, and (d) marks each derived source file with an accurate <!-- REUSE-IgnoreStart -->
  `SPDX-License-Identifier: GPL-3.0-or-later` header <!-- REUSE-IgnoreEnd --> and a specific provenance note
  (naming its upstream file/function) that points back to the §1 table. The old
  scattered, imprecise per-line "port of" comments are not restored verbatim — the
  SPDX + provenance headers plus this audited table are their accurate,
  discoverable replacement.

Responsibility for what the AI tooling put into this codebase, and for the earlier
mislabeling, rests with the project. This document is the correction of record.

A full forensic reconstruction of **how and why** this happened — the timeline, the
models involved, the root causes, and what is and is not recoverable from the logs —
is in [`provenance-failure-postmortem.md`](provenance-failure-postmortem.md).

---

## 9. Open attribution questions (v3.7.4 audit)

The v3.7.4 audit (T-PROV-BUS-MESEN2, maintainer's approval 2026-12-12) found
that `crates/rustynes-core/src/bus.rs` cited Mesen2 source (a file, its line
numbers and internal identifiers) while its `// Provenance:` header named only
TriCNES. Those regions are now attributed in §1, in `NOTICE`, in
`REUSE.toml` and in the header. The audit then scanned the rest of the tree, read-only, for the same
pattern: a reference-emulator **source** citation (a source-file path, line
numbers, an internal `Class::Member` or `_member` identifier, or a "mirrors"
or "port" claim) in a file whose `// Provenance:` header does not name that
emulator. No reference-emulator source was opened to classify any of them;
each entry records only what our own comment says.

The first audit changed none of these files and left each row as a question
for the maintainer. The v3.7.4 attribution pass (T-PROV-OPEN-QUESTIONS,
maintainer's approval 2026-12-12) classified each reference as **derived**,
**comparison** or **uncertain**, from our own code, comments, git history and
docs only; no reference-emulator source was opened. Derived and uncertain
references are attributed (a `// Provenance:` header, a §1 row, `NOTICE` and
`REUSE.toml`), on uncertainty where the record does not show whether code was
written from the source. No existing "mirrors", "port" or "verbatim" comment
was removed or reworded. Upstream licences came from each repository's
top-level licence file (readable metadata under MD-5) or from this document.
Nothing here clears a file: the classifications are offered for human and
expert review.

### Resolved in v3.7.4 (#737)

| File | Emulator | Classification and evidence | Now recorded |
| --- | --- | --- | --- |
| `crates/rustynes-apu/src/length.rs` | TetaNES; Mesen2 | **Derived.** The module doc says the deferred reload "mirrors the `TetaNES` `LengthCounter` (`new_halt` / `reload` / `previous_counter`) and Mesen2's `ApuLengthCounter` ... verbatim"; the fields carry TetaNES's names; the #275 commit body heads the mechanism "mirrors TetaNES LengthCounter::reload + Mesen2 _newHaltValue". TetaNES ships `LICENSE-MIT` and `LICENSE-APACHE` (dual, compatible); taken under MIT | header, §1, `NOTICE` (TetaNES entry with its MIT notice), `REUSE.toml` (`AND MIT`) |
| `crates/rustynes-apu/src/apu.rs` | TetaNES | **Derived**, the call site of the `length.rs` mechanism (the per-cycle `reload()` calls, cited to TetaNES `LengthCounter::reload` and Mesen2 `_newHaltValue`) | header and §1 row extended; TetaNES holder added in `REUSE.toml`; `NOTICE` (TetaNES entry) |
| `crates/rustynes-cpu/src/bus.rs` | Mesen2 | **Derived:** the `cycle_count` hook's contract ("we mirror via `bus.cycle_count() - before > 1`" after `NesCpu.h` lines 716-745). **Uncertain:** the two-half hooks `run_ppu_to` / `cpu_clock`, described as mirroring `StartCpuCycle` / `EndCpuCycle` / `ProcessCpuClock`, as #735 did for `cpu_clock_apu_dmc` in `crates/rustynes-core/src/bus.rs`. The trait's `cycle_count` doc is derived because it states the contract mirrored from `SyaSxaAxa`; #735 attributed the core bus's implementation of the hook on uncertainty, and the two are left as classified. **Comparison:** the `TetaNES` `clock_to` analogy and the `emu.eventType` oracle | header, §1, `NOTICE`, `REUSE.toml` |
| `crates/rustynes-hdpack/src/hdpack.rs` | Mesen2 | **Derived:** the tile-key functions, cited by `HdData.h` line and "mirror it bit-for-bit". **Uncertain:** the `hires.txt` loader and the condition model; ADR 0018 records the format was "confirmed against `Mesen2/Core/NES/HdPacks/HdPackLoader.cpp` + `HdData.h`". **Comparison:** the format-key and option names (`hmirror`, `<overscan>` and the rest), which are the pack format | header, §1, `NOTICE`, `REUSE.toml` |
| `crates/rustynes-core/src/nes.rs` | Mesen2 | **Uncertain:** `UpdateTimings`, which names the design of the extra-scanline overclock; the code is in `ppu.rs`, so it is attributed there. `EnableOamDecay` names the OAM-decay model `ppu.rs` has attributed since v2.9.4. **Comparison:** the power-up `S = $FD` note and the Lua `setState` / `cpu.nmiFlag` parity notes. `nes.rs` itself holds no derived code and is unchanged | `ppu.rs` header, §1 row and `NOTICE` (Mesen2 entry) |
| `crates/rustynes-apu/src/snapshot.rs` | Mesen2 | The cited identifiers name state whose model is derived and lives in `frame_counter.rs`; that file's header did not cover the `irq_line_active` / `IRQSource::FrameCounter` split its own comments cite by `ApuFrameCounter.h` line, so it is extended. The serializer is not itself derived; its existing module-doc pointer (NC-17) stands | `frame_counter.rs` header, §1 row, `NOTICE` |
| `crates/rustynes-ppu/src/snapshot.rs` | Mesen2 | **Uncertain.** The schema docs name the private fields `NesPpu<T>::Serialize` writes and its `if(!s.IsSaving())` post-load block, so Mesen2 source was consulted; they call it "independent confirmation", but whether the field set was settled before the consultation is not recorded | header, §1, `NOTICE`, `REUSE.toml` |
| `crates/rustynes-core/src/bus_snapshot.rs` | TriCNES; Mesen2 | Serializes state whose models `bus.rs` attributes (the `uni_oam_*` DMA flags, the controller-strobe commit); the serializer is not itself derived | a module-doc pointer to `bus.rs`'s header, the pattern `apu/src/snapshot.rs` uses |
| `crates/rustynes-core/src/irq_trace.rs` | TriCNES; Mesen2 | **Comparison.** The trace schema is aligned with the rows the `scripts/mesen2_irq_trace.lua` oracle script emits, and the upstream names label RustyNES's own state for cross-diffs | not attributed |
| `crates/rustynes-frontend/src/resampler.rs` | Mesen2; ares | **Comparison.** A textbook 4-point Catmull-Rom kernel and the published dynamic-rate-control architecture (Near's DRC article), each said to be "the same shape" as upstream; the file claims no port. It does cite `SoundResampler.cpp` and ares `ruby/audio/audio.cpp` as places that architecture appears, which shows those files were known; it is left as a comparison because the kernel is a published formula and no record (comment, commit or research report) ties the code to either file, unlike `header_editor.rs` and `zwinder.rs`, whose research report records the source being mined. This is the judgement most open to revision; a reviewer who reads it as uncertain would attribute Mesen2 (GPL-3.0-or-later) and ares (ISC). **Revised 2026-12-13 (T-PROV-RESAMPLER): the maintainer read it as uncertain; it is now attributed on uncertainty (below)** | not attributed in #737; attributed since (below) |
| `crates/rustynes-frontend/src/debugger/header_editor.rs` | FCEUX | **Uncertain.** "Source inspiration: FCEUX `iNesHeaderEditor.cpp`"; the v1.7.0 research report (`to-dos/archive/plans/research/v1.7.0-research-bizhawk-fceux.md`, D1) was mined from FCEUX source and names that file | header, §1, `NOTICE`, `REUSE.toml` |
| `crates/rustynes-core/src/zwinder.rs` | BizHawk | **Uncertain.** A "clean-room port of the `BizHawk` Zwinder concept"; the same research report (F1) was mined from BizHawk source and names `ZwinderBuffer.cs` / `ZwinderStateManager.cs`. BizHawk's top-level LICENSE gives the team's own C# work under MIT and warns that its embedded cores are licensed heterogeneously; the Zwinder classes are frontend code, not a core | header, §1, `NOTICE` (BizHawk entry with its MIT notice), `REUSE.toml` (`AND MIT`) |
| `crates/rustynes-cpu/tests/opcodes.rs` | Mesen2 | **Comparison.** The test checks the documented power-up `S = $FD` and notes that Mesen2's reset agrees | not attributed |
| `crates/rustynes-test-harness/tests/audio_expansion.rs` | Mesen2 | **Derived.** The module doc says the targets are "all derived from Mesen2 `NesSoundMixer::GetOutputVolume`", and the comments reproduce its weights and `_volumeLut`. The current VRC6 targets are not Mesen2's: v2.2.7 recalibrated them to ~1.0. The Nestopia / puNES / FCEUX / TetaNES cross-checks are comparisons | header, §1, `NOTICE`, `REUSE.toml` |
| `crates/rustynes-test-harness/tests/pal_apu_tests.rs` | TetaNES; Mesen2 | Describes the `length.rs` mechanism, now attributed there; the test holds no derived code | `length.rs` |
| `crates/rustynes-test-harness/src/bin/trace_dma_4015.rs` | Mesen2 | Names the `_needHalt` / `_needDummyRead` latches `apu.rs` has attributed since v2.9.9 | `apu.rs` |
| `crates/rustynes-test-harness/src/bin/trace_controller_strobing.rs`, `scripts/mesen2_controller_trace.lua` | Mesen2 | **Comparison.** Oracle tooling that labels trace rows by cycle parity to line them up with Mesen2's output; the parity rule itself is attributed in `bus.rs` | not attributed |
| `scripts/coverage/coverage.py` | Mesen2; puNES | **Derived.** The UNIF board table is "sourced from the Mesen2 UNIF board table and puNES `src/core/unif.c`"; `scripts/coverage/UNIF_BOARD_MAP.md` says the same. The audit also found that `unif.rs`'s module doc names puNES as a source of its overlapping board table (the two share entries but differ in scope: `unif.rs` has `11160`, for one, which `UNIF_BOARD_MAP` lacked until v3.8.0 made the two equal) while its header named only Mesen2 and FCEUX | `coverage.py` comment header, §1, `NOTICE`, `REUSE.toml`; `unif.rs` header, §1 row, `REUSE.toml` and `NOTICE` (puNES entry) extended with puNES |

### Resolved in the v3.7.4 follow-ups (#741: T-PROV-VSDB-MAME, T-PROV-SESSION24-HISTORY, T-PROV-RESAMPLER, T-PROV-TETANES-MIT)

The maintainer decided the two rows #737 left open, and two related points, on
2026-12-13. These rows are no longer open; what remains of `vs_db.rs` is
listed under "Still open" below.

| File | Emulator | Decision and what was done | Now recorded |
| --- | --- | --- | --- |
| `crates/rustynes-core/src/vs_db.rs` | MAME; FCEUX | **Re-derived from public documentation.** The v2.7.0 table took its DIP defaults and PPU assignments from MAME `src/mame/nintendo/vsnes.cpp` (cross-checked against FCEUX `src/vsuni.cpp`), whose per-file licence is not established (the #737 entry: MAME's top-level `COPYING` makes "MAME as a whole" GPL version 2 and leaves individual files to their header comments, which are source and were not read). Every value in the table (19 rows: a DIP default, a PPU type and a `dual_system` flag each, 57 values) was checked against public, non-code sources only, with no emulator source opened: the NESdev wiki ("Vs. System", "PPU palettes", the NES 2.0 Vs. fields), John's Arcade's Vs. PPU list, and the manufacturers' operator manuals (Internet Archive scans; the Tennis manual from playchoice.riemen.net). Each row's comment now names its source; the module doc defines the tags; the table is regrouped by PPU type under the wiki's names; and the v2.7.0 per-row MAME comments are kept verbatim beneath. **37 values are sourced, 19 pending (no public source found; current value kept), 1 differs** (held back; below). The NES 2.0 header database (`nes20db.xml`) was not used: it states no licence. The wiki's 2C04 lists are introduced as what "MAME's source claims", and John's Arcade does not say where its list comes from, so the PPU sourcing is to public statements that are not shown to be independent of MAME; the DIP defaults sourced here come from the manufacturers' own manuals. Nothing in this pass clears the file: it is offered for human review | the module doc and every row comment in `vs_db.rs`; the table below; `manual_sourced_dip_defaults_hold`, `manual_sourced_flags_and_tko_switches_hold` and the ignored `tko_boxing_documented_ppu_is_2c04_0004` |
| `docs/audit/session-24-phase3-controller-strobing-2026-05-23.md` | Mesen2 | **Git history left as it is, by the maintainer's decision of 2026-12-13.** Commit `4e1844f7` (2026-06-13) added this file, which has been ignored since `7aecf60e` (the same day, `/docs/audit/` in `.gitignore`), so the copy anyone can obtain is the one in history. That copy carries a verbatim excerpt of Mesen2's `NesControlManager::WriteRam` (`Core/NES/NesControlManager.cpp`, GPL-3.0-or-later) in its "Phase 3.5 Mesen2 source cross-reference". GPL-3.0-or-later is RustyNES's own licence, so the excerpt is compatible with it; history is deliberately not rewritten to remove or annotate it. The one untracked local copy known, outside git in the maintainer's checkout, was annotated above the code block in #737 (source, licence and why it is there), with the snippet kept. The code the excerpt informed is attributed in `crates/rustynes-core/src/bus.rs` (§1 row, `NOTICE`, `REUSE.toml`) | this row |
| `crates/rustynes-frontend/src/resampler.rs` | Mesen2; ares | **Attributed on uncertainty, at the maintainer's direction (2026-12-13).** #737 had classified it a comparison (the row above); the maintainer read it as uncertain. ares's licence was confirmed again from its top-level `LICENSE` through the GitHub API on 2026-12-13: ares's own section is ISC | `// Provenance:` header and SPDX line, §1 row, `NOTICE` (the Mesen2 and ares entries), `REUSE.toml` (`GPL-3.0-or-later AND ISC`, Mesen2 and ares holders) |
| `crates/rustynes-apu/src/apu.rs`, `crates/rustynes-apu/src/length.rs` | TetaNES | **MIT elected.** TetaNES is dual-licensed MIT OR Apache-2.0; the maintainer confirmed on 2026-12-13 that RustyNES takes it under MIT, as #737 had recorded | §1 (introduction and the two rows), §2, `NOTICE`, `REUSE.toml` |

#### `vs_db.rs` sourcing table (v3.7.4; nothing pending since v3.8.0)

Tags as defined in the module doc of `vs_db.rs`: [WIKI-VS] NESdev wiki "Vs.
System"; [WIKI-PAL] NESdev wiki "PPU palettes"; [JA] John's Arcade, Nintendo
Vs. PPU info; [OM-SMB], [OM-GR], [OM-EB], [OM-CV], [OM-GF], [OM-DH], [OM-TE]
Nintendo operation manuals (Super Mario Bros., Gradius, Excitebike,
Castlevania, Golf, Duck Hunt, Tennis); [OM-TKO] Data East's TKO Boxing
installation and service manual. In v3.7.4 a value with no public source
was kept and marked pending. **Since v3.8.0 (ADR 0055) it is dropped**: "none" means no
public source states it, so a DIP default is 0 (every switch OFF) and a flag is "no",
what a game outside the table gets. New tags: [RN-DIPS] John Pierce's DIP tables on
playchoice.riemen.net (`instr_vs_dips_all.pdf`, read 2026-12-19); [IAM] the International
Arcade Museum's Vs. Mahjong page, read only as a search engine quoted it.

| Row (dump) | DIP default | Source | PPU | Source | DualSystem | Source |
| --- | --- | --- | --- | --- | --- | --- |
| Duck Hunt (modified) | `0x00`, was `0x28` | none ([OM-DH] and [RN-DIPS] mark no factory setting) | RP2C03 | [WIKI-VS], [WIKI-PAL] | no | [OM-DH] |
| Mahjong | `0x00` | none | RP2C03 | [JA] | yes | [IAM]; [JA] "should be" |
| Tennis | `0x00` | none ([OM-TE] and [RN-DIPS] mark no factory setting) | RP2C03 | [WIKI-VS], [WIKI-PAL] | yes | [JA], [OM-TE], [OM-SMB] |
| Gradius (modified) | `0x80` | [OM-GR] | RP2C04-0001 | [WIKI-PAL], [JA] | no | [OM-GR] |
| Pinball (modified) | `0x00`, was `0x01` | none ([RN-DIPS] marks no factory setting) | RP2C04-0001 | [WIKI-PAL], [JA] | no | none; the default |
| Castlevania | `0x00` | [OM-CV] | RP2C04-0002 | [WIKI-PAL], [JA] | no | [OM-CV] |
| Golf (Stroke & Match Golf) | `0x21` | [OM-GF] | RP2C04-0002 | [WIKI-PAL], [JA] | no | [OM-GF] |
| Wrecking Crew (main-CPU-only) | `0x00`, was `0xF8` | none | RP2C04-0002 | [WIKI-PAL], [JA] | yes | [JA] |
| Wrecking Crew (combined) | `0x00`, was `0xF8` | none | RP2C04-0002 | [WIKI-PAL], [JA] | yes | [JA] |
| Balloon Fight (main-CPU-only) | `0x00` | none | RP2C04-0003 | [WIKI-PAL], [JA] | yes | [JA] |
| Balloon Fight (combined) | `0x00` | none | RP2C04-0003 | [WIKI-PAL], [JA] | yes | [JA] |
| Excitebike | `0x00` | [OM-EB] | RP2C04-0003 | [WIKI-PAL], [JA] | no | [OM-EB] |
| Excitebike (modified) | `0x00` | [OM-EB] | RP2C04-0003 | [WIKI-PAL], [JA] | no | [OM-EB] |
| The Goonies (modified) | `0x00`, was `0x80` | none | RP2C04-0003 | [WIKI-PAL], [JA] | no | none; the default |
| The Goonies (unmodified) | `0x00`, was `0x80` | none | RP2C04-0003 | [WIKI-PAL], [JA] | no | none; the default |
| TKO Boxing (modified) | `0x00` | none ([OM-TKO] requires switches 6-8 OFF and shows 5 "not used" OFF; no default for 1-4) | RP2C04-0003 | **differs**: [OM-TKO] RP2C04-0004; [JA] RP2C04-0003 | no | [OM-TKO] |
| Clu Clu Land | `0x00`, was `0x10` | none | RP2C04-0004 | [WIKI-PAL], [JA] | no | none; the default |
| Ice Climber (modified) | `0x00` | none ([RN-DIPS] marks no factory setting) | RP2C04-0004 | [WIKI-PAL], [JA] | no | none; the default |
| Super Mario Bros. | `0x10` | [OM-SMB] | RP2C04-0004 | [WIKI-PAL], [JA] | no | [OM-SMB] |

Counts: DIP defaults 6 sourced, 13 dropped (7 of them change); PPU types 18 sourced, 1
differing; `dual_system` flags 14 sourced, 5 at the default. The PPU types sourced only to
[WIKI-PAL] and [JA] (16) and the four flags sourced only to [JA] are public statements that
are not shown to be independent of MAME, which is why `vs_db.rs` carries a MAME credit.
A manual's settings are for the original game; the "modified" rows are dumps of the same games with changed
program bytes, and take the original's settings.

### Resolved in v3.8.1 (T-PROV-SCAN-QUESTIONS, plan row S4.15)

| File | Emulator | What our comment says, and how it was decided |
| --- | --- | --- |
| Repository history: commit `6ce5baa3` (2025-12-30, "feat(core): port NES emulation from Mesen2/puNES C++ to pure Rust", 69 files) and `docs/archive/dev-architecture-decisions-2025-12-30.md` | Mesen2, puNES (as the commit subject names them) | **Raised for the maintainer, nothing changed (v3.8.1 plan S4.15, from the v3.8.0 documentation pass, 2026-12-20).** Neither the commit nor the archived decisions record of the same date is cited by `docs/provenance-failure-postmortem.md` or by this file. Whether that commit's code survives in the tree, and whether the postmortem's account should name it, were not examined: answering needs a read of the commit against today's sources, which is the maintainer's call (the firewall forbids reading the reference emulators' source to compare). The answer is recorded here when given **Resolved 2026-12-21 (maintainer):** the post-mortem gains an addendum naming the commit and its design record (`docs/provenance-failure-postmortem.md`, "Addendum (2026-12-21)"). `git blame` at `9be9b418` attributes 337 lines in 17 files to it; eight of those files already carried a `// Provenance:` header; five others hold only boilerplate from it (blank lines, braces, `extern crate alloc;`, `pub use` re-exports, test scaffolding in three `lib.rs` files, `rustynes-cpu`'s `lib.rs` and `status.rs`) and are not credited; the four that hold behaviour (`rustynes-apu`'s `pulse.rs`, `triangle.rs`, `noise.rs`, `envelope.rs`; 61 lines) are now credited to Mesen2 on uncertainty (section 1, `NOTICE`, `REUSE.toml`, ADR 0055), not examined, since the comparison is the one the firewall forbids. |

### Still open

The v3.8.0 scan's questions were decided on 2026-12-19; they are at the end of this
section.

| File | Emulator | What our comment says, and why it is still open |
| --- | --- | --- |
| `crates/rustynes-core/src/vs_db.rs` (TKO Boxing PPU) | MAME (the kept RP2C04-0003 is the `vsnes.cpp` value) | **Held back, output-moving.** Data East's manual gives RP2C04-0004 for the DIP setting the row uses; the row keeps RP2C04-0003, which John's Arcade also gives. Changing it would move Vs. output (an `EMULATION_EPOCH` bump and a MiSTer golden re-export). The ignored test `tko_boxing_documented_ppu_is_2c04_0004` pins the documented value, red. The maintainer decides which source holds. **For v3.7.4 (maintainer, 2026-12-13):** RP2C04-0003 is kept and the test stays ignored; the value is still MAME's, so this row stays open (`T-PROV-VSDB-PENDING`) |

**Not listed, by judgement.** Citations of public file formats and scripting
APIs (FCEUX `.fm2`, BizHawk `.bk2`, Mesen `.mmo`, the HD-pack `hires.txt`
keys, Mesen2's Lua events), feature-class analogies in the debugger and
settings UI that name no class or window (the two examples given here until v3.8.0 named
one, and are credited since: section 1, ADR 0055), and output comparisons ("matches Mesen2"). The `hires.txt` exclusion covers mentions of the format's keys only; since
v3.7.4 the loader in `hdpack.rs` is attributed on uncertainty (above). Also not
listed are cases already decided: `crates/rustynes-frontend/src/eq.rs` (the
maintainer's in-file note of 2026-11-08) and the §3 mapper cases.

**Coverage.** The scan covered `.rs`, `.py`, `.lua`, `.sh`, `.wgsl`, `.kt` and
`.swift` files under `crates/`, `scripts/`, `android/` and `ios/`, and matched
lines that name an emulator and also carry a source signal on the same line. A
citation split across lines, or one that names no emulator, is missed, and the
`docs/` tree was not scanned beyond the one audit record above. The list is a
starting point for human review, not a complete inventory. The v3.8.0 scan
below covers those three gaps.

### Decided after the wider scan (v3.8.0, T-PROV-SCAN-EXTEND)

`scripts/provenance/citation_scan.py` replaces the one-off v3.7.4 scan. It
joins each comment block or Markdown paragraph before matching, so a citation
split across lines is one citation; it reports a C, C++ or C# file name or a
`_camelCase` member that names no emulator; and it reads every Markdown file
under `docs/`. It reads only files tracked here, and no emulator source was
opened for it.

It leaves out what a `// Provenance:` header or a table row in this document
already names. What remained at first (153 pairs of a file and an emulator; 49 more
with the second pass below) was triaged
from our own comments into `scripts/provenance/citation_reviewed.tsv`, one line
and one reason each, for human review. CI runs the scan on every change and
fails on a citation that is in neither place, and on a listed one that
disappears, because a deleted citation is the failure this document exists to
prevent.

It raised 16 questions. **The maintainer settled three on 2026-12-19**
([ADR 0054](adr/0054-the-geranes-ports-and-gpl-version-3-only.md)): the mappers our
documents called ported from GeraNES are credited to it and their files are
GPL-3.0-only (sections 1 to 3); the JV001 chip in `sachen_discrete.rs` is credited
to puNES; and `blip_kernel.rs` names blip_buf's licence correctly.

The maintainer decided the rest the same day
([ADR 0055](adr/0055-what-our-text-names-is-credited.md)): what our own text or plans
name is credited, marked uncertain where it is. The rows say what the question was;
the credit is in section 1, the files' headers, `NOTICE` and `REUSE.toml`.

| File | Emulator | What our text said, and the question |
| --- | --- | --- |
| `crates/rustynes-gamedb/src/game_database.txt`, `crates/rustynes-gamedb/src/lib.rs` | TetaNES | The per-game correction table is "vendored from TetaNES (MIT OR Apache-2.0, (c) 2021 Luke Petherbridge)", as the file itself says. `NOTICE` and section 1 credit TetaNES for the length counter only, and `REUSE.toml` labels the table DoubleGate's, GPL-3.0-or-later |
| `crates/rustynes-frontend/src/genie_database_full.tsv`, `crates/rustynes-frontend/src/genie_database_headerless.tsv` | libretro-database (not an emulator) | The Game Genie codes are "ingested from the openly-licensed libretro-database cheat files"; neither `NOTICE` nor `REUSE.toml` named it, and the licence was not stated. **Decided:** its LICENSE is CC BY-SA 4.0 (since 2024-08-25, read 2026-12-19), and both now say so. Not established: who first wrote each entry (its README says the cheats are "collected from any available source on the web"), and a licence for `nes20db.xml`, whose CRC32s key the second table |
| `crates/rustynes-mappers/src/bmc_simple.rs`, `crates/rustynes-mappers/src/m042_fds_conv_bio_miracle.rs`, `crates/rustynes-mappers/src/m050_fds_conv_smb2j.rs`, `crates/rustynes-mappers/src/m136_sachen_3011.rs` | Mesen2 | The v1.6.0 and v1.7.0 batch files these boards came from were "ported from the reference emulators (`Mesen2` ...) and the nesdev wiki". The files say "verified against" and have no header. For mapper 136 and the seven boards of `bmc_simple.rs` the record is firmer: until the batch file was split in v2.2.3 (`2db927c7`) its module doc gave each its own line, "Ported from `Mesen2 ...`", naming the file (`Sachen_136.h` and `TxcChip.h`, `Waixing164.h`, `Bs5.h`, `Bmc810544CA1.h`, `Bmc60311C.h`, `Bmc830425C4391T.h`, `BmcK3046.h`, `BmcG146.h`). The split dropped those lines |
| `crates/rustynes-cpu/src/cpu.rs` | TriCNES | The second interrupt poll of a page-crossing branch is cited to `Emulator.cs` at a commit; the header names Mesen2 only |
| `crates/rustynes-ppu/src/ppu.rs` | ares | The palette backdrop override "mirrors" Mesen2 and the ares output stage; the header does not name ares |
| `crates/rustynes-mappers/src/mapper.rs` | MAME | Quotes one line of the `vsnes.cpp` memory map; the file has no header. The licence question is the one `vs_db.rs` has above |
| `crates/rustynes-mappers/src/m099_vs_system.rs`, `crates/rustynes-core/src/vs_dualsystem.rs` | MAME | Cite MAME's `balonfgt` region layout and `vsnes.cpp` beside Mesen2; the headers name Mesen2 only |
| `crates/rustynes-frontend/src/tastudio/greenzone.rs` | BizHawk; FCEUX | "Mirrors" TAStudio's `PagedStateManager` and TASEditor's greenzone. The same research report proposed `zwinder.rs`, which is attributed on uncertainty |
| `crates/rustynes-frontend/src/ui_shell.rs`, `crates/rustynes-frontend/src/debugger/replay_panel.rs` | GeraNES | The menu-gating rules quote GeraNES identifiers; the replay window is "modelled on `GeraNES`'s `ReplayWindowUI`" |
| `scripts/pgo/run.sh` | Mesen2 | "Adapted from" `buildPGO.sh` / `PGOHelper`; only `pgo_trainer.rs` is in section 1 |
| `docs/adr/0002-irq-timing-coordination.md` | Mesen2 | Carries an excerpt of `NesCpu::MemoryRead` (named, but not recorded here; the session-24 excerpt above is the precedent) |
| `docs/adr/0008-tas-movie-format.md` | Mesen2 | Says the movie format's `StartPoint` follows a Mesen2 type, "structural reference only"; `movie.rs` is not recorded |
| `docs/adr/0016-host-mediated-script-ipc.md` | BizHawk | Says the script IPC is "modelled on" `CommLuaLibrary.cs`; its code is not recorded |

**Why it did not list `vs_db.rs` at first.** That file says its DIP defaults and PPU
types come from MAME's `vsnes.cpp`. The scan matched it, then called it settled,
because a row under "Resolved" names it too. An open row now wins over a resolved
one. The same correction reads a table's source when it is named in prose ("taken
from", "vendored from", "modelled on"), reads data tables (`.txt`, `.tsv`), and takes
only the `// Provenance:` comment itself for a header, not the module doc under it.
`--check` also fails when a header and section 1 disagree about whom a file credits.

### Decided after the wider scan: whose design it is (second pass, v3.8.0)

The NSF player says that it "follows the Mesen2 / FCEUX / rustico approach", and the
scan did not report it: it looked for words of copying ("ported from", "mirrors"), and
it did not know rustico. It now also reads "follows", "in the style of", "in the spirit
of", "à la", "inspired", "clean-room", "after X", and a noun behind the name ("the
BizHawk pattern", "the Mesen2 approach"). That raised 49 more pairs, 20 of them
questions, below. They were decided on 2026-12-19 as the ones above
(ADR 0055).

`header_editor.rs` and `zwinder.rs` (above) are the precedent: there our comment was
vague, but a plan or research report named the source file it was mined from, and the
file was attributed on uncertainty. So the rows say what our plans name. Those plans
predate the firewall, when the reference sources were in the working tree.

| File | Emulator | What our text said, and the question |
| --- | --- | --- |
| `crates/rustynes-mappers/src/nsf.rs` | Mesen2; FCEUX; rustico | "Follows the Mesen2 / FCEUX / rustico approach" (a synthetic 6502 driver behind the vectors), and pads a banked image as "(rustico/Mesen2)". The v1.1.0 plan's references are Mesen2's `NsfLoader.h`, `NsfeLoader.h`, `NsfMapper.h` and `NsfPpu.h`; for FCEUX and rustico no file is named. Our text is the same since the file was added (`37abdcdc`). No header, section 1 row or `NOTICE` entry |
| `crates/rustynes-frontend/src/shader_pass.rs`, `crates/rustynes-frontend/src/debugger/settings_panel.rs`, `crates/rustynes-frontend/src/icons.rs`, `crates/rustynes-frontend/src/debugger/input_miniatures_panel.rs`, `crates/rustynes-frontend/src/debugger/hd_pixel_panel.rs`, `crates/rustynes-frontend/src/app.rs` | GeraNES | **Citations that were reworded.** v2.3.0 (`be4fbef0`, 2026-08-05) took the source names out of these comments; `ui_shell.rs` lost some too. See the table below |
| `crates/rustynes-frontend/src/debugger/event_panel.rs` | GeraNES | "`GeraNES`-class" viewer, its `341 x 312` grid and colour convention; the v1.5.0 plan's reference is `GeraNESApp.EventViewerWindowUI.inl` |
| `crates/rustynes-script/src/tastudio.rs`, `crates/rustynes-script/src/types.rs`, `crates/rustynes-script/src/lib.rs` | BizHawk; FCEUX | "The `BizHawk` `TAStudioLuaLibrary` model", "the atomic-edit pattern", "the FCEUX / BizHawk model". The v1.7.0 plan gives `TAStudioLuaLibrary.cs` as the source; the v1.1.0 plan says to model the API on Mesen2's `LuaApi.cpp` and FCEUX's `lua-engine.cpp`. Names of a public scripting API are not listed (above); whether the code behind them was modelled on those files is the question, as for ADR 0016 |
| `crates/rustynes-frontend/src/basic_bot.rs`, `crates/rustynes-frontend/src/input_macros.rs` | BizHawk; FCEUX | "In the spirit of `BizHawk`'s Basic Bot"; "the FCEUX / `BizHawk` pattern tooling". The v1.7.0 research report that `header_editor.rs` and `zwinder.rs` rest on gives `tools/BasicBot/` and `tools/Macros/MacroInput.cs` |
| `crates/rustynes-core/src/movie.rs` | Mesen2 | "Clean-room analogue of Mesen2's `RecordMovieFrom`"; the code side of the ADR 0008 row above |
| `crates/rustynes-core/src/bus.rs` | MAME | "The fully-shared MAME model" of the Vs. DualSystem RAM; the code side of the `vs_dualsystem.rs` row above. The header does not name MAME |
| `crates/rustynes-apu/src/dmc.rs` | TriCNES | `bump_timer_phase` is explained by what TriCNES does to `APU_ChannelTimer_DMC`, an identifier of its source. Section 1 credits TriCNES in `apu.rs`, not here |
| `docs/release-notes/v2.6.0.md`, `crates/rustynes-mappers/src/fds.rs` | Mesen2; FCEUX | Calls the disk's synthesized wire image with a gap-skip "the standard Mesen/FCEUX model". `fds.rs` said no such thing and its header names puNES's timing table only. **Decided:** recorded as not known, here and in `fds.rs`; the framing and CRCs are on the NESdev disk-format pages |

**What v2.3.0 reworded.** The commit message does not mention it (the note it added to
section 3 does, and calls it a correction), and nothing put the names back until
2026-12-19. They now stand beside the v2.3.0 wording, dated, in each file. That wording
("as the reference emulator also does", "observed as a black-box oracle", "no code
copied") is not what the files said when the code was written,
so it is no evidence about where the code came from.

| File | Before `be4fbef0` | After |
| --- | --- | --- |
| `shader_pass.rs` | "GeraNES `ShaderPass`-inspired"; "Mirrors GeraNES' `ShaderPass::Parameter`"; the parser "mirrors GeraNES' `parseShaderParameters` (`GeraNESApp.ShaderWindowUI.inl`)" | "following the RetroArch multi-pass shader-preset model, as the `GeraNES` reference emulator also does"; "follows RetroArch's documented `#pragma parameter` convention" |
| `settings_panel.rs` | "mirrors `GeraNES`' `ShaderWindowUI.inl`" | "in the style of the `GeraNES` reference emulator's, independently built on egui" |
| `icons.rs` | "mirroring the `GeraNES` `withMenuIcon` model"; the glyphs `GeraNES` "uses in `FontAwesomeIcons.h`" | "following the common icon-before-each-menu-item convention (as the `GeraNES` reference emulator also does)" |
| `input_miniatures_panel.rs` | "Reference: `GeraNES/.../GeraNESApp.InputMiniaturesOverlayUI.inl` (UX/layout intent only; this is an independent Rust/egui reimplementation)" | the file name gone, "no code copied" added |
| `hd_pixel_panel.rs` | "Reference: `GeraNES/.../GeraNESApp.ModPixelInspectorWindowUI.inl`" | the file name gone, "no code copied" |
| `app.rs` | "Mirrors `GeraNES` `replayInteractionLocked` / `replayRecordingActive`" | "applies an equivalent replay-interaction lockout (observed as a black-box oracle ...)" |
| 23 mapper files: `homebrew_boards.rs`, `jaleco_discrete.rs`, 38, 39, 41, 79, 96, 107, 113, 156, 180, 185, 232, 240, 241, 244, 246, 250, `multicart_discrete.rs`, `ntdec.rs`, `sachen_8259.rs`, `sachen_discrete.rs`, and the read site of 132 | "the `GeraNES` reference (`GeraNES/src/GeraNES/Mappers/Mapper0NN.h`)"; 132: "GeraNES decodes the read on ..." | "the `GeraNES` reference emulator (cross-referenced, not copied)". Restored in 21; 132 and 185 were re-derived in v3.7.4 and their history is in section 3 |
| `m089_sunsoft2.rs`, `m093_sunsoft3r.rs` | "GeraNES `Mapper089::writePrg` does `data &= readPrg(addr)`"; "matching the designated reference `GeraNES/src/GeraNES/Mappers/Mapper093.h`, whose `writePrg` opens with `data &= readPrg(addr);`" | "independently expressed here, no code copied"; "an independent expression of that documented behavior (no code copied)" |
| `ui_shell.rs` | "mirroring GeraNES `MenuUI.inl`", `netplayRomChangeRestricted`, `replayInteractionLocked`, `replayRecordingActive` | "the `GeraNES` reference emulator's menu-gating behavior"; two later citations keep their identifiers |

**Other removals since 2026-08-04.** The history of `crates/` and `scripts/` was searched
for every commit since then that removed a comment naming an emulator's file, function or
identifier. Apart from `be4fbef0` none reworded one to hide a source:

| Commit | What it removed | Finding |
| --- | --- | --- |
| `bcc9c769` (v2.2.9, 2026-08-04) | the `ref-proj/` prefix of 25 paths | the files stayed named |
| `6340bb75` (2026-08-19) | `NesCpu.cpp:399-450` in `bus.rs` | went with the dead code it described; the derivation stays in section 1 (`apu.rs`, `bus.rs`) |
| `0bd814d3` (v2.9.8) | `NesConsole.cpp` line 72 and a `Fetch(addressBus)` note in `bus.rs`; `customMirroring` in `homebrew_boards.rs` | went with deleted code; the second file keeps a dated note of the old wording |
| `48173a39` (v3.0.1) | two paths into the vendored TriCNES copy | replaced by its upstream name, commit and place |
| `cb6982ee` (v3.7.4) | two Mesen2 `CnromProtect` comments in mapper 185 | re-derived from the wiki; quoted in section 3 |

The split of the batch files (`2db927c7`, v2.2.3, 2026-07-23) is older than that date. It
dropped the "Ported from" lines now restored as credits for mapper 136 and `bmc_simple.rs`.
A rewording that named no file, function or identifier could be missed by this search.

**What only our plans say.** These files name no source, or only a file format, but a
plan gave an emulator's source file as the reference for the feature. `legacy_movie.rs` is
credited to BizHawk, because its text also says how BizHawk reads a field. The others are
**recorded as consulted in planning, and not credited** (maintainer, 2026-12-19): whether
the source was read, and whether any code follows it, is not recorded. `genie_encode.rs`
(FCEUX `GameGenie.cpp`), `symbols.rs` (`GeraNESApp.h`), the per-channel gain
(`GeraNESApp.MenuUI.inl`), the breakpoints and trace logger (Mesen2 `BreakpointManager.h`,
`NesTraceLogger.h`; `GeraNESApp.CpuBreakpointsWindowUI.inl`), the PPU viewer
(`GeraNESApp.PpuViewerWindowUI.inl`), `assembler.rs` (Mesen2 `Base6502Assembler.cpp`,
though its opcode table is built from our own disassembler), `crt.rs` (TetaNES's
CRT-EasyMode shader, itself from libretro) and, for `legacy_movie.rs`, FCEUX `movie.cpp`.

**A third pass: a class named, and "mirroring".** `netplay_panel.rs` says it is "mirroring
`GeraNES`'s `DesyncMonitor`", and neither earlier pass listed it. The scan knew "mirrors"
but left out "mirroring", because that word is mostly nametable mirroring; and it took a
foreign name for a source identifier only with its member (`Class::Member`). It now reads
"mirroring" and "mirrored" directly before an emulator's name, "a mirror of", and a class
or function named directly behind one, also when a type of ours has the same name. That
found eleven files whose own text names a class or window, credited as above (the rows in
section 1), and mentions recorded in `citation_reviewed.tsv`.

**What it still misses.** A citation in wording none of its patterns match
("X-style" and "X-class" alone are left out on purpose: they compare features), a second
citation of an emulator already listed for the same file, text inside code strings, and
`to-dos/`, `CHANGELOG.md` and `.github/`. It reads the present text only, so it cannot
see a citation that was reworded or deleted before it existed; the table above came from
a search of the history for source names that no longer appear. A clean run says only
that nothing new matched.
