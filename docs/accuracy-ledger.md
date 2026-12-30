# Accuracy Ledger

The single at-a-glance record of where RustyNES is **cycle-exact**, where it uses
a **documented approximation**, and where a behavior is a **by-design non-goal**
or **out of scope**. This exists so an audit can tell those apart — "not modeled"
is very different from "no oracle exists to model against" or "deliberately out of
scope." `docs/STATUS.md` remains the authoritative per-suite pass-count record;
this ledger is the approximation map. The remediation line is **v2.1.0
"Fathom"** (accuracy work, shipping ahead of the v2.2.0 mobile store launch).

**Headline:** every suite on the oracle path is green, with **no named
exception** — AccuracyCoin **147/147 (100.00%, RAM decoder)** at upstream `a4807f1` since v3.7.3 (and at `66e87112` from v3.6.2); the v3.1.0 re-sync to `f5f41dc2` (146/146) showed that the 144/144 reported from v2.6.18 to v3.0.1 was overstated, because the older ROM's `Misaligned OAM behavior` fail path fell through to a pass and hid a real failure. Before that: **144/144** as of v2.6.18,
which closed `Advanced Sprite Evaluation :: Frozen OAM2 Increment`, the last
entry the 2026-09 upstream re-sync left open. `KNOWN_FAILING` is now empty; it
is retained, because it fails BOTH ways and is what caught this closure.
nestest 0-diff, `cpu_interrupts_v2` 5/5, `ppu_sprites` 19/19,
mmc3 A12-IRQ 18/18, `ppu_vbl_nmi` 10/10, the 60-ROM commercial byte-identity
oracle 60/60. The items below are the residual approximations, each with its
disposition under the v2.1.0 "Fathom" accuracy-remediation line
(`to-dos/archive/plans/v2.x/v2.1.0-fathom-accuracy-remediation-plan.md`).

## Legend

- **Remediated** — closed (or being closed) in the Fathom line.
- **No stricter oracle** — the reference test only defines a tolerance band /
  visual bar; there is nothing to tighten against. Not a defect.
- **Deferred** — genuine engineering, scheduled but not yet done.
- **Out of scope** — deliberately not modeled.

| Area | Nature | Oracle | Disposition |
|---|---|---|---|
| Palette backdrop-override ($3F00-$3FFF, render disabled) | Was not modeled; PPU outputs `palette[v & 0x1F]` not the backdrop | `full_palette` / `flowing_palette` visual corpus | **Remediated** (F1.1) |
| OAMADDR forced to 0 across dots 257-320 + `$2004` `$E3` attribute-byte mask | Already modeled; both correct | AccuracyCoin `$2004` / `Sprite0Hit` (141/141) | **Verified** — F1.2 added a fast unit regression guard |
| `OAMADDR & 0xF8` render-start OAM copy | Not modeled on the default revision (revision-dependent, unreliable) | none | **Out of scope** on the default `Rp2c02H` — Mesen2, ares, and TriCNES all omit it. The related OAMADDR `$2003` write corruption is an opt-in `Rp2c02G` model (row below) |
| OAMADDR (`$2003`) write-during-render OAM corruption (P5) | A `$2003` write while rendering is active copies OAM row 0 over the row `(value>>3)&0x1F` (reuses the `CorruptOAM` row-copy), gated behind the opt-in `PpuRevision::Rp2c02G`; default `Rp2c02H` never arms it | No test ROM in-suite; *Huge Insect* is the reference title but its per-title byte output is not independently oracle-verified here | **Landed (v2.1.7 P5) — default-off / byte-identical.** Honest **opt-in approximation**: the exact 2C02 letter-revision taxonomy of the glitch and its per-title bytes are not oracle-verified; offered as a single "earlier revision" model, not exact silicon fidelity. Config re-applied on load (not snapshotted); the corruption state it arms already round-trips via the v6 PPU snapshot tail. **Region gate (v3.7.4 wave 3D, AO-9):** until v3.7.4 the gate had no region term, so with `Rp2c02G` selected a PAL (2C07) console armed it too. `PPU_registers` ("OAMADDR precautions") states the 2C07's OAMADDR "works as intended" and that the Dendy needs the bug for 2C02 compatibility, so the gate now excludes PAL only (`rp2c02g_2003_write_during_render_is_ntsc_and_dendy_only`; red on PAL before, a Dendy-gating mutant caught). Opt-in only, so no default frame moved |
| Power-up palette RAM (P5) | Palette RAM is uninitialized at power-on; optional `PaletteInit::Blargg` loads the canonical blargg power-up dump (6-bit masked) instead of the all-zero default | No pass/fail ROM (blargg dump is the de-facto reference) | **Landed (v2.1.7 P5) — default-off / byte-identical.** Default `Zeroed` keeps the established all-zero power-up palette; writes only `palette_ram` (already snapshotted) so no snapshot-format change |
| Power-on work-RAM model (P5) | Work RAM is uninitialized at power-on; optional `PowerOnRam::Seeded(u64)` (deterministic xorshift64) / `Filled(u8)` for software that reads it (FF RNG, RCR, Cybernoid) | No pass/fail ROM (hardware is itself non-deterministic; RustyNES stays deterministic per config) | **Landed (v2.1.7 P5) — default-off / byte-identical.** Default `Zeroed` = all-zero (what CI/oracle/save-state tests use); all fills deterministic (no wall-clock/OS RNG); stored so `power_cycle == fresh boot` |
| PAL 2C07 forced OAM refresh, lines 265-310 (v3.7.4 wave 3D, synthesis AO-6 / D8) | Was absent: PAL OAMADDR held still through vblank and `$2004` / DMA writes landed anywhere in it | `PPU_OAM` "Dynamic RAM decay" (265-310, +1 every 2 dots except dot 0) and `PPU_registers` (OAMDMA: OAM "cannot be written" in the window); no test ROM | **Remediated (v3.7.4)** — PAL only, rendering on or off; writes in the window dropped (their OAMADDR effect, undocumented, stays +1). Unit tests `pal_forced_oam_refresh_*`; dot-0 and idle-line-exclusion mutants caught. NTSC and Dendy byte-identical |
| Page-crossing taken branch, NMI at the C4 poll (v3.7.4 wave 3D) | An /NMI edge during C2-C3 of a 4-cycle branch was taken one instruction late: the C4-start poll covered IRQ only | `CPU_interrupts` (a detection at either polling point triggers); `branch_nmi_delay.rs` | **Remediated (v3.7.4)** — `Cpu::branch` copies the NMI edge latch into the dispatch copy at C4-start; the wave-1A expected-fail probe is an ordinary test; nestest and `cpu_interrupts_v2` unchanged |
| PPU open-bus decay | Refresh map matches the Blargg `ppu_open_bus` table exactly (per-group model). The decay time was a fixed 558.7 ms (1,000,000 NTSC CPU cycles) until v3.7.4 | `ppu_open_bus` (verifies the map, not a stopwatch); lidnariq's `ppudecay` (forum t=24639, public domain, run locally, not committed) | **Verified (map); remediated (time), v3.7.4 wave 3D, AO-4 / MD-3** — the decay is a hardware option defaulting to 38,400 NTSC CPU cycles (21.46 ms, the cold 2C02G reading), rescaled per region; `ppudecay` reads `0x09FC` at the default (hardware `0x200`-`0xB2B`). The MiSTer sibling moves in step in wave 4 (AM-3) |
| Optional OAM decay (F2.3) | Dynamic-RAM sprite decay when rendering stays off: per-8-byte-row 3000-CPU-cycle refresh model (Mesen2 `ReadSpriteRam`/`WriteSpriteRam`), rows refreshed by sprite-eval + `$2004`/DMA, decayed rows read `((a&3)==2)?a&0xE3:a` | No decay test ROM (Mesen2 code-level parity); NTSC/Dendy-only | **Landed on `main`** (Unreleased, next tag; F2.3) — **default-off** so the golden vectors / AccuracyCoin / commercial oracle (all decay-off) stay byte-identical; a real core feature (affects the framebuffer when ON), deterministic off `dot_counter`, save-state v7 tail (relative-age) |
| NTSC generated palette (F1.4) | Optional composite-model base palette synthesized in-core (`rustynes_ppu::generate_base_palette`) in place of the hand table | `full_palette` visual corpus + Mesen2/ares baselines (visual only) | **Shipped** (v2.1.2) — **default-off**, golden-locked cross-target; select via Settings → Palette → "Generated NTSC". Default build byte-identical |
| NTSC composite shader ladder (F2.2) | Display-only GPU post-passes: simplified blur (`Ntsc`) → LMP88959 composite → Bisqwit per-dot (`CompositeRt`) | No pass/fail ROM (visual only); `visual_regression` stays byte-identical with any filter active | **Shipped** (v2.1.2) — three-rung ladder verified end-to-end, live emulator-synced dot-crawl now on both composite passes (`Lmp88959` phase wired), palette↔pass split documented; no separable-kernel rung (LMP covers that tier). See `docs/frontend.md` |
| Vs. `DualSystem` second screen | Core modeled + `sub_framebuffer()` exposed; desktop frontend now presents both screens (side-by-side / stacked), routes P1-P4 + coin, plays the main console's audio | Synth harness + boot of the 4 DualSystem titles (real-cabinet boot stays fixture-limited — see below) | **Shipped** (v2.1.2 F2.1, desktop) — netplay / TAS scoped out in dual mode per ADR 0032; dual save-state since v2.9.7, rewind and run-ahead since v3.1.0 (the ADR's amendments). Since v2.9.7 the browser's wasm-winit build runs the cabinet and presents both screens (the `wasm-canvas` embed too since v3.5.0, side by side through the same compositor; the browser runs are a manual check), and the mobile bridge carries the cabinet since v2.9.7, with a screen switch rather than two screens; its on-device rows (run sheet T8-T10) are NOT RUN and the Swift half is uncompiled |
| NSF non-60 Hz playback + NSFe | **Done** (F4.1/F4.2): the play-speed divider (`$6E-$6F`/`$78-$79`) is parsed and a non-standard rate (PAL 50 Hz / custom µs) drives `play`. Since v3.8.0 every rate is counted in CPU cycles without interrupts, a PAL tune runs on the PAL console, and the RAM, the sound registers and the banks are set up before INIT as `nesdev_wiki/NSF.xhtml` lists them (`docs/mappers.md`, "NSF player"). `NSFE` chunked container parsed (INFO, DATA, BANK, RATE, NSF2, auth); a file that needs a chunk this player cannot read is refused by name (v3.8.3). | `nsf` unit + core integration tests | **Done** (F4.1/F4.2) |
| FDS medium model (F4.3) | Byte-stream wire medium: gap / `$80` mark / block / **CRC-16-KERMIT** per block, with the controller's **CRC register sent on write** (v3.7.6; re-emitted by `resynth_block_crc` before) and an opt-in **continuous belt-velocity head-seek** model (distance-proportional re-seek, default-off) replacing the fixed-cycle window | **CI-verifiable (synthetic):** `medium_write_verify` BIOS-free oracle — write via the register path, re-walk the wire, assert every block's CRC-16 + gap/mark framing round-trips (`fds::tests::synthetic_write_verify_*`). **Local-only:** the real-BIOS write-CRC path needs a copyright `disksys.rom`, kept in gitignored `tests/roms/external/` and out of CI | **Shipped (v2.2.0 "Capstone")** — additive: default (model-off, non-writing) `.fds` run is **byte-identical**; new state round-trips the **v4** save-state tail. AccuracyCoin has no FDS ROM, so 141/141 is unaffected |
| Famicom microphone ($4016.2) | Not modeled | Built-in controller-2 mic bit surfaced on `$4016` D2 (`Nes::set_microphone`); `famicom_microphone_drives_4016_bit2` bus unit test | **Shipped (v2.2.0)** — additive / default-off (mic released ⇒ `$4016` byte-identical); a `$4016`-only signal (never touches `$4017`). No pass/fail mic ROM exists (real-cart local test only) |
| FDS DRAM-refresh-watchdog IRQ (`$4030.D1`) | **Modeled (v3.7.4, ACC-05).** The 2C33 keeps a 7-bit DRAM refresh counter (increments on CPU cycles that access memory outside PRG-RAM, pauses on cycles that access PRG-RAM `$6000-$DFFF`) and a 12-bit CPU-cycle timer that reloads to 3245 when the refresh counter overflows and otherwise decrements; the IRQ is asserted when the timer underflows **while `$4023.D7 = 1`**, and both counters keep running while it is asserted. **While `$4023.D0 = 0`** (disk registers disabled) the watchdog does not run: the refresh counter is held at 0 and the timer at 4095, and the IRQ source is disabled and acknowledged. Clearing `$4023.D7` also acknowledges it (counters untouched), as does reading `$4030` (`nesdev_wiki/User_TakuikaNinja_FDS_Registers.xhtml`, "DRAM Refresh Watchdog" and "Disk I/O reset"; corrected v3.7.4: this row previously said the IRQs are raised *while* `$4023.D0=0`, which inverts the condition). The device classifies each cycle from its own address decode, so the step runs one CPU cycle behind the access stream (`docs/mappers.md`, "FDS DRAM-refresh watchdog"). The analog DRAM decay when the watchdog is ignored is **not modeled** (it varies by RAM adapter and DRAM part) | `fds::tests::watchdog_*` (reset values, 3245 reload, PRG-RAM pause, D7 gate, the three acknowledge paths, counting while asserted, v5/v4 save state), each run against a mutant reverting its rule; `TakuikaNinja`'s `FDS-4030D1-Addr` probe (gitignored, `tests/roms/external/fds-takuikaninja/`, no permissive license — see `tests/roms/external/README.md`), consumed by the `RUSTYNES_FDS_BIOS`-gated `fds_4030d1_addr_with_real_bios` test and the `fds_takuikaninja_4030d1_addr_fds` coverage snapshot | **Implemented, partly verified** — the unit tests pin the wiki rules; the gated probe test asserts that the probe prints real PRG-RAM return addresses (`$67FF`, `$6E25` at 600 frames) and no `XXXX` (watchdog absent). Those addresses are this core's output, not a hardware capture, so they are recorded, not pinned; the one-cycle lag and the exact IRQ edge are not verified against hardware |
| Zapper light-timing | Single-pixel per-frame framebuffer sample | **Photodiode aperture** (3x3 field-of-view, >=2 bright pixels — `ZAPPER_APERTURE_*`) vs the PPU per-dot output, plus (v2.2.3 A3) the **beam-relative temporal model**; `zapper_light_detected_for_bright_region` / `zapper_aperture_rejects_lone_bright_pixel` / `zapper_temporal_light_follows_the_beam` / `zapper_frame_model_is_scanline_invariant_but_temporal_is_not` unit tests | **Hardened (v2.2.0), temporal model added opt-in (v2.2.3 A3), PROMOTED TO DEFAULT (v2.3.6).** The ~19-26-scanline photodiode hold is modelled: `ZapperState::light_at_scanline` makes light a function of where the CRT beam is at the moment of the read — dark before the beam paints the aim row, lit for `ZAPPER_LIGHT_HOLD_SCANLINES`, dark once drained — which the frame-granular model structurally cannot express (it returns one answer per frame, sampled at end-of-frame, so every read during frame N reports frame N-1). **v2.3.6 CORRECTION:** this row previously justified `Default OFF` with "the supported titles re-poll every frame and are satisfied by either model". **That was false.** *Duck Hunt* requires the gun to see nothing for one frame and then a bright spot in the next; under the frame model it received that probe inverted (bright on the blanked frame, dark on the target frame) and discarded every shot before hit-testing, so **no duck could ever be hit** — reported by the maintainer, reproduced headlessly from the game's own `$4017` traffic. The claimed absence of an oracle was also wrong: the game itself is one. Also fixed in v2.3.6: the beam-relative sampler read aperture rows the beam had **not finished painting**, so it reported light on an all-black screen (`aperture_is_bright_painted`). Measured A/B, same ROM/aim/inputs — frame model: score 000000, duck flying; beam-relative: score 000500, duck hit. Regression test `duck_hunt_zapper_shot_can_score` asserts the game's own scoreboard, mutation-checked. Deterministic and stateless either way — a pure fn of framebuffer + aim + scanline, so nothing new to serialize and no save-state or rollback impact |
| BestEffort mapper tier (26 families, was 112) | Register-decode + save-state round-trip only; off the oracle gate | `mapper_tier_honesty.rs` invariant | **Mostly remediated** (F3): 86 promoted to Curated with commercial-ROM oracle; the 26 left have no cleanly-booting dump (16 NES 2.0 high-id + 8 no-cart + 2 jam-at-boot). *As of v2.1.0. At v3.8.0 the tier holds 84 of 265 families, after later promotions and the BestEffort families added since, most of them written from their NESdev pages (`docs/mappers.md`, "Mapper accuracy tiering")* |
| MMC3 R1/R2 scanline-IRQ (ADR 0002) | **Closed (T-MMC3-BG-A12, in v3.0.0)**: both `4-scanline_timing` ROMs pass all 13 sub-tests | `mmc3_test_2/4` + `mmc3_test/4` strict tests (un-ignored); `background_a12_rises_at_the_mmc3_pages_dot_324` and `scanline_0_dot_0_drives_bg_chr_only_when_the_skip_did_not_replace_it` (PPU unit tests); `mmc3_r1r2_phase_probe` A12-phase probe (v2.1.5) | The background fetches report A12 at the MMC3 page's dot 324 (they reported at their read dots, two dots later), and a visible line's dot 0 drives "the same CHR address that is later used to fetch the low background tile byte" (NESdev PPU rendering), except scanline 0's on an odd frame, which the skip replaces with a nametable tick: the MMC3 page's "decrement the counter twice every other vertical redraw". **Moved v2.9.9 (T-ORACLE-001)** before that: the NESdev reload rule replaced the `$C001` non-zero-clear discriminator and the IRQ output was deferred to the next per-cycle hook (ADR 0002's 2026-10-05 correction): sub-test 3 → 9, `mmc3_test/5-MMC3` passes, `mmc3_test/6-MMC6` fails only at its alternate-revision assertion (by design). The v2.1.5 phase study and the v2.9.5 refutation of the M2-edge low-time filter stand as history in ADR 0002 |
| PPU register write placement — M2-low vs phi2 (v2.6.17) | A 6502 commits a write at **phi2**, the last of a CPU cycle's three PPU dots; this core applies PPU register writes at **M2-low**, the first, because `Cpu::start_cycle` catches the PPU up before the bus access. Measured **half a dot** early: the commit lands 6 master clocks into the CPU cycle (1.5 dots) where phi2 is 8 (2.0). **v2.6.17's "two dots early" figure is RETRACTED** — see the plan's *SETTLED* section; a 2-master-clock nudge is sufficient to flip `Frozen OAM2 Increment`, which a two-dot error could not be. Several PPU behaviours compensate for it, one of which — `mask_for_skip_check`, the two-stage delay pipeline consumed by the dot-339 odd-frame skip — documents itself as a compensation in its own comment | AccuracyCoin `Frozen OAM2 Increment` (the ROM names the dots it writes on: 242 and 256, where this core applies 240 and 254); `ppu_vbl_nmi/10-even_odd_timing` as the independent adjudicator; `terminus_control.rs` as the first-difference control | **Known divergence, measured and deliberately NOT corrected (v2.6.17 "Terminus", maintainer decision).** The diagnosis is confirmed and the *change* was refuted by its own pre-written gate: the write moved alone reads **141/144** and breaks `10-even_odd_timing` (code `09`), and the best combination found — phi2 + the dot-321 OAM2 increment + a one-stage `mask_for_skip_check` — reads **142/144** against the **143/144** that shipped at v2.6.17 (144/144 from v2.6.18, by a different mechanism entirely -- see the Frozen OAM2 row), plus a save-state epoch and six re-baselined framebuffer goldens. Replacing a documented compensation with an undocumented one is worse than keeping it. The knob survives as the default-off `phi2-write-sweep` feature so a future attempt re-measures rather than rebuilding the apparatus; the three conditions for reopening are listed in the plan's *CLOSED* section **Re-measured v2.9.5** on the 144/144 tree (`phi2sweep.rs`): write +2 or +4 alone reads **142/144** (loses `Arbitrary Sprite zero` and `Stale Sprite Shift Regs`), read and write both moved reads **138/144** (loses the six NMI entries), and read +2 / write +2 reads 142/144. It gains nothing at any placement. No test adjudicates in favour of moving it, so it stays as shipped. **Re-measured v3.3.0 (`T-PHI2-WRITE`)** on the re-synced 146-test battery (`phi2sweep.rs`): the write at phi2 alone reads **145/146**, losing only `Stale Sprite Shift Regs`; moving the read too reads 140/146 (the six NMI entries). With the odd-frame skip at the one stage v2.6.17 derived for phi2, sweeping the dot-339 sprite re-arm's gate depth (live, 1, 2, 3, and the shared gate) and the shared rendering gate (0, 1, 2): never 146. The re-arm depth moves nothing, a shallower shared gate trades the loss for `Misaligned OAM2 Address`, and a deeper one loses `Frozen OAM2 Increment` as well. Refuted against its gate a second time, on the current battery; the knob is kept as the instrument that measured it |
| Frozen OAM2 Increment (AccuracyCoin, `$0493`) | Secondary-OAM address behaviour while rendering is toggled mid-fetch, and the dot on which a `$2001` change reaches each consumer | AccuracyCoin `Advanced Sprite Evaluation :: Frozen OAM2 Increment`, and its `sub-tests/` standalone ROM | **CLOSED in v2.6.18.** The row's previous cause is RETRACTED and kept here because each wrong part cost a refuted fix: it blamed the write placement, and all four writes the ROM names take effect during dot N-1 and are in force from the START of dot N, exactly where the ROM says; it read the failure as test 2 or 3, and it was test **4**, whose `$0E` code is indistinguishable from test 3's because the ROM omits an `INC <ErrorCode` between them; and it implicated the OAM2 freeze, which per-dot instrumentation showed byte-identical to the passing case. The real rule is that a mask change during dot N must not act on dot N -- applied at the dot-256 vertical increment (a two-dot gate, hoisted out of the shared block) and the dot-339 OAM2 reset (which stopped conjoining the live mask) |
| Misaligned-OAM out-of-range `OAMADDR` advance (v2.6.17) | AccuracyCoin's README states two rules: secondary OAM **full** is `+5` (the buggy `n+m` increment, implemented for releases), **not full** is `+4` then `& $FC` — which clears the byte index. The second was not implemented; the FSM carried the misaligned index forward | No ROM in the corpus discriminates it. Instrumented, the not-full out-of-range branch fires 56,953,944 times per battery run, of which exactly **114** have a non-zero byte index — the only case the rule changes, and the battery reads 143/144 either way | **REMEDIATED (v2.6.17)** — adopted only once a stimulus existed that could fail without it: `misaligned_oam_out_of_range_advance_follows_both_rules` drives one y-test from `OAMADDR = $05` past an out-of-range Y and asserts `(n, m)` for both rules. Recorded here because "the battery did not move" is a measured quantity rather than an absence of evidence, and because the test — not the README — is what authorises the change |
| APU non-linear mixer | Lookup-table matches within the `apu_mixer` band | `apu_mixer` (analog-cancellation, tolerance) | **No stricter oracle** — the LUT already passes; ±4% is honest |
| Expansion-audio levels — VRC6 / MMC5 / N163 (v2.1.6; VRC6 recalibrated **v2.2.7**) | Full-volume expansion square vs 2A03 pulse: VRC6 ≈1.0× (was ≈1.51×), MMC5 ≈1.0× ("equivalent"), N163 1-ch ≈6.0×. MMC5/N163 calibrated to Mesen2 mixer weights (the accuracy bar), cross-checked vs nestopia/puNES/fceux/tetanes; VRC6 now calibrated to the NESdev/field consensus instead | bbbradsmith `db_vrc6a/b`, `db_mmc5`, `db_n163` via the `audio_expansion.rs` `level_db_*` oracle (measured peak ratio) | **Remediated** (v2.1.6); **VRC6 re-remediated (v2.2.7 "Timbre II")** — the v2.1.6 VRC6 target (`VRC6_MIX_SCALE=979`, ≈1.51×) reproduced Mesen2's `×5` mixer weight, but that convention is a Mesen2-only outlier: the NESdev wiki states the VRC6 pulse is loudness-equivalent to a 2A03 pulse, and rustico/tetanes/BizHawk each encode that equivalence exactly (ares/higan/nestopia reach it via a `sum/61` normalization). `VRC6_MIX_SCALE` moved 979 → 650 (≈1.0×); the `db_vrc6a/b` snapshots were re-blessed (audio-only, framebuffer/cycle-count byte-identical). MMC5 `650/40`, `NAMCO163_MIX_SCALE=261` unchanged since v2.1.6 (were 256, 256/16, 64 — N163 was ~12 dB too quiet). Base-APU byte-identity preserved (expansion is a separate additive `mix_audio` term = 0 for non-expansion mappers) |
| Expansion-audio level — Sunsoft 5B absolute (v2.1.6 → **v2.2.3**). **Superseded in v3.8.0** by the Sunsoft 5B and FDS row below: the level is the NESdev page's now, -1.30 dB; the step law stands | Log-volume DAC *shape* exact (`×1.4126`/step, `LUT[12]=668`/`LUT[15]=1882` vs Mesen2 `[63,177]`). The *absolute* level is now calibrated too: `SUNSOFT5B_MIX_SCALE_NUM/DEN = 2549/138 ≈ 18.471`, measured (`db_5b` read `0.0685×`, ~23 dB too quiet) against the Mesen2-derived target `LUT[12]=63 × weight 15 / 746.9 = 1.265×` (full scale `177×15/746.9 = 3.554×`) | `db_5b` via the new `level_db_5b` oracle (`1.265 ± 0.04`, measured **1.2651**); step law by `sunsoft5b_volume_dac_follows_logarithmic_step_law` | **REMEDIATED (v2.2.3, A1)** — the blocker was never the value but the type: `Mapper::mix_audio` returned `i16` and the corrected full-scale tone is `1882 × 18.471 = 34,761`, past `i16::MAX` for ONE channel (three tones ≈104 k, 3.2× over). Widening the trait return to **`i32`** unblocked it; shape and level are now separately pinned. Non-5B boards return the values they always did — the widening is representational only, and the other 24 audio-expansion tests plus AccuracyCoin 141/141 are unchanged. **v2.2.7 "Timbre II"** completed the DAC shape for envelope mode: the 5-bit hardware envelope level previously truncated to 4 bits (`>> 1`) before indexing the 16-entry `SUNSOFT5B_LOG_VOL` shape table (the wiki's documented 3 dB/step approximation), and now indexes a new 32-entry `SUNSOFT5B_LOG_VOL32` table (`×1.1885`/step = 1.5 dB, matching nestopia/rustico) with the full 5-bit level — `LOG_VOL32`'s odd entries equal `LOG_VOL` exactly (`log_vol32_odd_entries_match_4bit`). Fixed 4-bit volume (already correct 3 dB/step) and the absolute level (1.265×) are unchanged; committed 5B snapshots stayed byte-identical since the extant 5B test ROMs don't exercise odd envelope levels |
| Expansion-audio level — VRC7 FM | Until v3.8.0 the FM sound was 19.3 dB under the documented level, and muted altogether in the one commercial game that uses it (`$E000` bits 6 and 7 swapped, since v1.0.0). Now +11.00 dB RMS against the APU square, by the method and the figure of `nesdev_wiki/NSFe.xhtml` | `level_db_vrc7`; `patch_vrc7` = `vrc7_all_15_melodic_patches_match_nuke_ykt_canonical`; `vrc7_e000_bit_6_silences_and_bit_7_does_not` | **Closed in v3.8.0** for the level and the silence bit. The amplifier's clipping curve is not modelled. |
| Expansion-audio level — Sunsoft 5B and FDS (v3.8.0) | By the method and the figures of `nesdev_wiki/NSFe.xhtml`: the 5B at volume 12 is -1.30 dB RMS against the APU square (+2.04 from v2.2.3, the "Sunsoft 5B absolute" row above), the FDS square at full volume +7.00 dB (+3.21 before) | `level_db_5b` (`db_5b.nes`); `level_fds` (an NSF of our own) | **Closed in v3.8.0** (`T-AUDIO-NSFE-LEVELS`, maintainer 2026-12-19). Not modelled: the 5B amplifier's bend at high volume and the FDS's ~2 kHz low-pass. The APU triangle (+0.48 dB for -0.20) and the Namco 163 (+15.59 dB for +11 or +19 by game) stay, for the reasons in `docs/apu-2a03.md` |
| PAL APU frame-counter step positions | **Modeled (v2.1.5):** `frame_counter.rs` now clocks the PAL (2A07) sequencer at 8313/16627/24939/33252-33254 (4-step) and 8313/16627/24939/41565-41566 (5-step), region-gated by `FrameCounter::pal` (true only for `Region::Pal`; NTSC/Dendy keep 7457/14913/22371/29828-30, 37281-82). PAL *scheduler* timing (3.2:1, 50 Hz, PAL DMC/noise tables) was already modeled | `pal_apu_tests` (10 sub-ROMs, forced PAL, on-screen verdict via `run_nes_screen`) | **10/10 pass** — the 3 region-independent checks + the 5 PAL frame-counter-timing checks (clock jitter, mode-0/1 length timing, IRQ-flag/IRQ timing) that flipped to PASS with the PAL step positions, plus `10.len_halt_timing` / `11.len_reload_timing` (see the next row). NTSC byte-identity preserved (AccuracyCoin APU 141/141, `apu_test` 8/8, NTSC `blargg_apu_2005` 11/11 all unchanged). |
| Length halt/reload write-vs-half-frame-clock ordering | **Modeled (v2.1.5):** the length counter (`length.rs`) now defers a halt change (`new_halt`) and a length reload (`reload_val` + `previous_count` snapshot); the APU promotes both once per CPU cycle in `tick_with_external`, AFTER the half-frame length clock and BEFORE the mixer sample — so a halt/reload write that coincides with the clock is applied *after* it (halt) or dropped when the counter was clocked non-zero (reload). Mirrors `TetaNES` `LengthCounter::reload` + Mesen2 `_newHaltValue`. | `pal_apu_tests` `10.len_halt_timing`, `11.len_reload_timing` (forced PAL, on-screen verdict); NTSC `blargg_apu_2005` 10 & 11 + `f2a_*` (`f2_accuracy_audit.rs`) | **CLOSED (v2.1.5)** — both PAL ROMs now report on-screen `PASSED` (was `FAILED: #3` / `#4`). Region-agnostic ordering fix: byte-identical on NTSC (the reload settles in-cycle on the common non-coincident write, and halt does not affect channel output directly), so AccuracyCoin 141/141, `blargg_apu_2005` 11/11 and `f2_accuracy_audit` 6/6 are all unchanged. |
| APU analog HPF/LPF chain | First-order 90 Hz high-pass and 14 kHz low-pass, the two corners the nesdev `APU_Mixer` page gives. The 440 Hz high-pass shipped up to v3.7.5 followed that page until it was withdrawn on 2026-10-27 (revision 24528; `docs/apu-2a03.md`) | No pass/fail ROM; `the_filters_match_the_documented_corners` | **FIXED v3.7.6** (ACC-06): within 0.1 dB of the documented corners, 20 Hz to 14 kHz |
| PlayChoice-10 Z80 second-screen menu | Not modeled | — | **Out of scope** |
| MMC1 software WRAM write-protect | **REMEDIATED (v2.2.3 A2).** MMC1 has two software PRG-RAM write-protect layers -- the `$E000` bit-4 disable common to every board, and SNROM's second layer where a CHR-**RAM** board's CHR register bit 4 is wired to the RAM's other enable. Neither was modelled: `$6000-$7FFF` was read and written unconditionally | Holy Mapperel `M1_*` WRAM nibble (`1000` SJROM = `$E000` layer; `5000` SNROM = both) | **Closed** -- both layers modelled; a disabled window reports `cpu_read_unmapped` so the read floats to open bus rather than returning stale RAM, and writes are discarded. The CHR-register layer is gated on `chr_is_ram` so a CHR-ROM board still treats those bits as CHR banking. Holy Mapperel's README calls this a game-compat hazard (FCEUX / PowerPak omit it), so it was validated before landing rather than assumed: commercial oracle **60/60** (incl. 7 battery-backed MMC1 saves -- Zelda, Metroid, Final Fantasy, Mega Man 2, Castlevania II, Ninja Gaiden, Kid Icarus) and the extended corpus **138/138**. Pinned by three new unit tests, incl. a negative control that a CHR-ROM board ignores the SNROM layer |
| FME-7 open bus on RAM-selected-but-disabled `$6000-$7FFF` | **REMEDIATED (v2.2.3 A2).** FME-7 models the command-`$8` RAM-enable (bit 7) / RAM-select (bit 6) bits; the one unmodelled state was **selected but disabled** (bit 6 = 1, bit 7 = 0), which drives neither the RAM nor the ROM chip, so the databus floats. RustyNES fell through to the PRG-ROM bank and returned its tag byte `1`, failing Holy Mapperel's "read open bus" sub-check (requires `>= 3`) and setting `MAPTEST_WRAMEN` | Holy Mapperel `M69_*` WRAM nibble | **Closed** — routed through `Mapper::cpu_read_unmapped`, the trait's existing "not wired to mapper-resident memory" contract, so the bus preserves whatever value the open-bus latch already holds rather than clobbering it with the ROM tag byte — the disabled window now returns open bus, not a fixed constant. (In the Holy Mapperel `M69_*` run that latch value is observed as `$7F`, which is the test's observation, not a universal result.) `M69_*` detail goes `1000` -> `0000`. Verified by negative control (reverting flips the on-screen digit back `0` -> `1`) and against the commercial oracle, where the FME-7 titles are unaffected |
| VRC7 OPLL synthesizer state carried by the mapper save state (v2.2.3 → **v2.3.7**) | **REMEDIATED (v2.3.7).** `Vrc7::save_state` wrote only the *shadow* register bytes (`audio.addr_latch`, `audio.data_latch`, `audio.silenced`, `audio.regs[0..64]`) and never the live `self.opll`, `opll_clock_counter`, or `last_opll_sample`; `load_state` never replayed them either, so after a rewind / netplay rollback / TAS restore the FM voice resumed from whatever envelope and phase state it happened to hold. `rustynes_apu::Opll` now exposes a `snapshot`/`restore` pair (`OPLL_SNAPSHOT_VERSION` 1, a fixed `OPLL_SNAPSHOT_LEN`) carrying the register shadow, the EG/LFO counters, the per-channel patch selection, all 18 operator slots, the user patch pair and the per-channel outputs. The lookup tables and the patch ROM are NOT carried — they are constants of construction — and `chip_type` rides only as a tag that rejects a cross-chip restore. The VRC7 mapper section is **v2**: the tail appends `opll_clock_counter`, `last_opll_sample` and that blob after the VRAM | `vrc7_save_state_carries_the_live_opll_so_audio_resumes_identically` (key a note, advance 20,000 cycles, save, then compare 4,000 mixed samples from the source against 4,000 from a **fresh** mapper restored from the blob — equal sample for sample), plus `Opll` round-trip / snapshot-idempotence / cross-chip-rejection / truncation / bad-tag tests, and `Opll` is now registered in `snapshot_schema_audit.rs` so a future field cannot be added without being classified | **CLOSED (v2.3.7)** — additive, so a v1 blob still loads and leaves the synthesizer exactly where the pre-v2.3.7 build left it (an old save is no worse than it was, not newly silent). A build without `mapper-audio` has no synthesizer to describe, so it still writes v1 and validates-then-ignores a v2 tail, preserving the cross-feature portability ADR 0004 promises. The rejected alternative is recorded because it is the one a reader will think of first: replaying `audio.regs` through `Opll::write_reg` needs no new format, but restarts every keyed-on channel at attack, so every rewind frame would produce an audible transient. Mutation-checked — making the tail carry a *reset* synthesizer reproduces the pre-fix failure |
| 2A03 die-revision "unexpected DMA" extra read (`Cpu2A03Revision`, ADR 0033) | The DMC-halt-overlaps-OAM-halt "double-halt" extra parked-address re-read is revision-gated: `Rp2A03G` (default) performs it, `Rp2A03H` omits it. On this engine the gate fires (~75× in a synthetic DMC+OAM+`$2007` probe) but is a no-op — the parked address during a DMC+OAM overlap is always the post-`$4014` instruction fetch, never a side-effect register — so `Rp2A03H` is byte-identical to `Rp2A03G` on every oracle | **None exists** — no public reference (Mesen2/ares/BizHawk/TriCNES/fceux/nestopia/GeraNES/higan) branches DMA behavior on 2A03 die stepping, and no test ROM captures it; both `sprdma_and_dmc_dma` ROMs pass on the default and are the verified floor (with the five `dmc_dma_during_read4` ROMs since v3.8.3, next row) | **Frontier — documented, not closed** (v2.1.7, ADR 0033). Config surface + mechanism-correct gate shipped **default-off / byte-identical**; the `Rp2A03H` direction is an unverified hypothesis; the H≡G equality is pinned by `cpu_2a03_revision::rp2a03h_matches_rp2a03g_documented_residual`. The reference-grounded **console-type** DMC-glitch axis (Mesen2 `isNesBehavior`) is a separate deferred knob (`T-PS-dmc-glitch-console-type`) |
| `dmc_dma_during_read4`: three of five ROMs failed, and `read_joy3/thorough_test` (`T-DMC-DMA-READ-ALIGNMENT`, found and fixed in v3.8.3) | Until v3.8.3 `dma_4016_read` printed `08 07 07 08 08` and "Failed"; `dma_2007_read` printed `11 22 / 22 33 / 44 55 / 11 22 / 11 22` (CRC 94D63A20); `double_2007_read` printed `22 33 44 55 66 / 33 44 55 66 77` (CRC D84F6815); `thorough_test` printed "Failed" | The ROMs' own sources: `08 08 07 08 08`; `11 22 / 11 22 / 33 44 or 44 55 / 11 22 / 11 22` (159A7A8F or 5E3DF9C4); second line `22 44 55 66 77`, `22 33 44 55 66`, `02 44 55 66 77` or `32 44 55 66 77` (85CFD627, F018C287, 440EF923, E52F41A5). The author allows the alternatives because they depend on how the CPU and the PPU line up at power-on. None of ours was among them | **Closed (v3.8.3).** Two causes. (1) A rule with no source repeated a register read when a DMC DMA halted the CPU one cycle BEFORE it, on the operand's high byte; the CPU repeats the read it is halted on and nothing else (NESdev `DMA`). Removed. (2) A `$2007` read in the CPU cycle after another returned the byte the first had only just asked for; it returns the old one now (`docs/ppu-2c02.md`). Outputs now: `08 08 07 08 08`, 5E3DF9C4, 85CFD627, and "Passed" from `thorough_test`. What it meant in a game: a mapper 244 image reads `$4016` eight times a frame while samples play; in the same 1,141 frames with only START pressed it saw a "Right" nobody pressed 22 times before, 12 of them from cause (1), and 12 times now, each from a DMA that halts one of the eight reads, which the console does too; its title menu therefore stands on another entry. The tests of v1.0.0 to v3.8.2 could not fail (`docs/STATUS.md`, "Correction") |
| MMC5 scanline counter and in-frame flag (v3.5.0) | **Remediated (v3.5.0).** Until v3.5.0 the counter ticked at dot 0 of the pre-render line and of every visible line, rendering or not: visible line N read N + 1, a `$5203` = N IRQ rose at dot 0 of line N - 1 (a whole line early), and it counted with rendering off. The MiSTer sibling found it (its ledger 3.100). Now the page's read-watching detector: three consecutive reads of one `$2000-$2FFF` address, then the next read (line N's attribute fetch, dot 4) detects line N; in frame clears after three CPU cycles with no PPU read, on a `$2001` disable and on a `$FFFA`/`$FFFB` read. The page's prose and diagram detect at the read after the third match, its pseudocode at the third match (two dots earlier); the model takes the prose. Not modelled: the `$2002` / `$4014` counter resets, pin 92. The 8x16 CHR-set background window still follows the PPU's line hooks (`render_window`), unchanged | `nesdev_wiki/MMC5.xhtml` ("Scanline Detection and Scanline IRQ"); blargg's 2005 hardware timings (NESdev forum t658: in frame at visible line 0, `$5203`=1 at line 1, 239 at 239); `tests/mmc5_scanline_irq.rs` (synthetic cartridge) | **Remediated**; no public MMC5 test ROM here checks IRQ timing (the three in `tests/roms/mmc5/` are smoke tests) |
| Small mapper defects, v3.7.4 (synthesis MP-2 to MP-6: mappers 132, 184, 16/157/159, 22, 185) | **Remediated (v3.7.4).** 132 read decode on `$E100` (was the write mask `$E103`); 184 upper CHR bank MSB forced (banks 4-7); Bandai `$800D` bit 7 releases SDA (`bit 6 OR bit 7`, I²C open drain); VRC2 `$6000-$6FFF` 1-bit latch unless the header declares RAM; 185 submapper 0 disables CHR for the first two `$2007` reads after reset (online `INES_Mapper_185`), replacing a register heuristic. 132 and 185 re-derived from the wiki under MD-7 | Unit tests written from the NESdev pages, each red first, each with a reverting mutant caught; bus tests for the VRC2 latch merge and the `$2007` bracket; *Mighty Bomb Jack* (J) PRG0/PRG1 boot unchanged | **Closed.** No committed golden, snapshot or epoch fingerprint moved. Battery round trips on real Datach / 24C02 titles were not run (no movie gate yet) |
| Tengen RAMBO-1 (mapper 64) IRQ, power-on state and PRG width, v3.7.4 (synthesis MP-1, D11) | **Remediated (v3.7.4).** Modelled from the teaguecl hardware measurements (F-001 to F-096): the M2-fall IRQ engine (16-fall A12 filter, `$C001` swallow, /IRQ one fall after the clock with the enable tested there, latch 0 once per `$C001`), CPU-cycle mode at 4(L+1)+2 with the F-087 early switch, 5-bit PRG with `$E000` = `$1F`, and the measured power-on state. The v2.9.8 rule that a reload landing on 0 always expires (CHANGELOG [2.9.8]) is **refuted** for the automatic reload: only the reload after `$C001` expires, which keeps *Skull & Crossbones*'s one interrupt per frame | `tests/roms/rambo1/` (six MIT ROMs, 65 tests, all passing on a real 337006): `crates/rustynes-test-harness/tests/rambo1.rs` decodes every per-test verdict, 65 of 65 (baseline 33 of 65); every INFO line matches the console except `g3_bus` 7's open-bus discovery, which depends on the cartridge's pull-ups and is never a failure. Each finding has a unit test written red first (where it was wrong) and a reverting mutant caught | **Closed.** F-074 (A12 enable race) cannot be observed from the CPU and is unit-tested only; F-098's power-history spread (+-4 cycles on the power-on expiry) and very short power cycles (F-078, F-079) are not modelled. Two mapper-64 coverage snapshots (*Hard Drivin'*, *Skull & Crossbones*) re-blessed with the epoch rise to 11 (v3.7.4); the other RAMBO-1 rows and mapper 158's *Alien Syndrome* did not move |
| MMC5 audio frame clock, v3.7.4 (synthesis AO-1, D2) | `MMC5_audio`: no frame sequencer, "envelope and length counter are fixed to a 240Hz update rate", M2/7424, length "twice as fast as the APU length counter". Was: envelope on the 2A03 quarter frame and length on the half frame, so lengths lasted twice as long and followed `$4017`. Now a free-running M2/7424 divider clocks both counters of both pulses, in the cartridge and the NSF paths alike. **7424 from die images, not bench-measured** (the wiki says so; a 0.45% error is possible). Phase 0 at power-on is a decision (MD-9), not a measurement; a console RESET leaves the divider running. | Unit tests in `m005_mmc5.rs` and `nsf_expansion.rs`; `mmc5_audio_clock.rs` (all four `$4017` modes give the same expiry). No hardware bench measurement of the rate or phase. | **Remediated (v3.7.4).** |
| MMC5 PCM channel, v3.7.4 (synthesis AO-2, D3) | `MMC5_audio` lines on `$5010`, `$5011` and the IRQ pseudocode. Was: `$5011` masked to 7 bits and a `$00` stored (silencing the DAC), no `$5010` read and no PCM IRQ, and read mode silenced the channel with no `$8000-$BFFF` feed. Now: 8-bit DAC; a `$00` input keeps the DAC and trips the IRQ, any other clears the trip; read mode feeds the DAC from `$8000-$BFFF` reads; `$5010` reads trip AND enable and acknowledges; the IRQ shares the cartridge line. Reset detection and the power-on DAC level (`$EF`/`$FF` observed) stay unmodelled. | `pcm_*` unit tests in `m005_mmc5.rs`, the NSF test, and the whole-console IRQ test in `mmc5_audio_clock.rs`. `mmc5_pcmread_test` (HeeminTV), run locally since v3.7.4 by `mmc5_pcmread.rs` from a copy the maintainer supplied, not the MesenCE pull-request attachment MD-4 keeps closed (gitignored under `tests/roms/external/mmc5-pcmread/`, no licence stated; the test skips without it): the 355,265 DAC changes up to the sample's first `$00` (PRG offset 383,315) equal its bytes with runs of a repeated value collapsed (a repeated input is not a change), the trip rises there, every later change and trip follows the stream to the program's rewind at a `$00`, and playback restarts from the first byte. Reverting read mode to silence fails it. | **Remediated (v3.7.4).** |
| Rainbow (mapper 682) scanline-IRQ pending flag: `$4151` or `$4161`? (v3.7.4 wave 5, MP-8) | `rainbow-net` `NES/mapper-doc.md` disagrees with itself. **Reading A:** "Scanline IRQ is very close to MMC5's", whose `$5204` bit 7 is the pending flag, so `$4151` bit 7 = pending (a version-0 game's view). **Reading B:** the `$4151` read diagram is `HF.. ....` (bit 7 HBlank, bit 6 In-Frame), and the version table says version 1 "updated register `$4151` to remove the IRQ pending flag (now read from `$4161`)", whose bit 7 is set only when the scanline IRQ is "both enabled and pending". Both say a `$4151` read acknowledges. | No test ROM; *Super Tilt Bro.* boots to its menu under B (a boot check only) | **Chose B, A recorded here.** The board reports version 1 at `$4160` (`$21`), and B is version 1's register layout field by field. Unit test `status_4151_is_hblank_and_in_frame_without_pending`. If a version-0 game appears, A would be a submapper or a version option, not a change to the default |
| Rainbow (mapper 682) unspecified behaviour (v3.7.4 wave 5) | Model choices where the document is silent: registers outside its reset table power on at `$00` except the `$6000` window (PRG-RAM bank 0); an absent chip floats the bus (CHR reads `$00`); readable registers drive all eight bits; the scanline compare counts PPU reads (one per two dots) after the MMC5-style detection, so HBlank (from the 128th read) stays set through dots 1-3 of the next line and offsets above 169 never compare on line 239; a header declaring CHR-NVRAM is refused; ROM writes (flash) ignored, since the document gives no flash protocol | none (vendor document only) | **BestEffort** (MD-1); each choice pinned by a unit test in `m682_rainbow_tests.rs` |
| Rainbow (mapper 682) scanline-IRQ offset in the sprite-fetch window (v3.7.4 wave 5) | "increasing the offset by 1 delays the IRQ by two PPU dots"; the model counts PPU reads, one per two dots while rendering. This PPU issues each sprite slot's two pattern reads together with its second garbage nametable read at dot 260 + 8k (hardware: 260, 262, 264), so within dots 258-320 the count can run up to two reads (four dots) ahead, and an offset landing there (about 130-160, including the default 135) can assert up to four dots early | none (vendor document only) | **Known approximation (BestEffort).** Exact timing needs the PPU to report its dot with each read, a change to the shared PPU hook that this board alone does not justify; the bound is stated here |
| Rainbow (mapper 682) tiers 2-3: extended modes and OAM routines (v3.7.4 wave 5) | The document describes the extended modes in prose, without fetch-level timing. Model choices: a window column is the fetch's index in the line plus 2 (fetches 32-33 are the next line's columns 0-1; the right-edge column 32 goes with column 31, and 33 is never substituted); fill mode suppresses both extended modes; the board's OAMADDR copy restarts at 0 on each rendered line, as the PPU's does through dots 257-320; the audio channel registers (`$41A0-$41A8`) keep their state across a console reset, since the reset table lists only `$41A9` (all outputs off) and `$41AA`; an interrupt or DMC DMA inside an OAM routine re-reads the same bytes (served by offset from the entry point) and the routine ends at the `RTS`'s read of the byte after it; a routine abandoned without its `RTS` leaves its range claimed, so an abandoned ext update leaves `$4280` callable but an abandoned slow update keeps `$4282` as its own third byte until an `RTS` or a reset; "rendering" is the PPU's fetch window with `$2001` bit 3 or 4 set; the board holds CIRAM itself (zeroed at power-on) so nametables and CIRAM pattern tables share it; Sprite Extended Mode evaluates the first eight sprites in OAM order from the board's own OAM copy, which an OAM DMA updates when `$4014` is written (the whole page, read side-effect free); the OAM routines are the `LDA #imm` / `STA abs` stream the documented cycle counts imply | none (vendor document only); *Super Tilt Bro.* boot frames unchanged | **BestEffort** (MD-1); each choice pinned by a unit test in `m682_rainbow_tests.rs` |
| Rainbow (mapper 682) tiers 2-3: known limits of the snooped PPU state (v3.7.4 wave 5, #732 review) | The board follows the PPU through what it can observe. Its model has these known limits. (1) A window column is counted from the line's tile fetches, so forced blank over the first fetches of a line moves the window's columns for the rest of that line. (2) The board snoops `$2000` / `$2001` / `$2003` / `$2004` writes as the CPU makes them, including writes the PPU itself rejects: during the power-on and reset write mask, and `$2004` writes during rendering. Its sprite size and OAM copy can then differ from the PPU's until the game rewrites them. (3) An OAM DMA copies the whole page at the `$4014` write, through the side-effect-free peek. A DMA whose puts the PPU drops (PAL forced refresh, lines 265-310), or one that reads a page with read side effects, leaves the board's copy different from PPU OAM. (4) Rendering turned off late on line 239 and back on during line 240 leaves the board taking line 240's PPU reads as rendering fetches until vblank. (5) Rendering turned on after pre-render dot 339 makes the window prefetch line 0's row for line 1's first two columns. (6) A debugger peek of CHR or a nametable while rendering shows the background fetch the PPU would make at that moment, including the tile latches; in Sprite Extended Mode the PPU's sprite fetches use per-sprite banks, so a peek can differ from them. (7) With the `hd-pack` feature, a background tile fetched through a Background Extended Mode bank, or a sprite through a Sprite Extended Mode bank, reports the ordinary CHR slot's physical index to the HD pack (`Rainbow::chr_phys`), so a pack's replacement tiles follow the ordinary banking. Default builds do not compile that path. Items (1)-(5) each need a game to drive the PPU outside documented use; item (6) needs only a debugger. None affects *Super Tilt Bro.* | none (no test ROM drives these cases); *Super Tilt Bro.* boot frames unchanged | **Known approximation**, BestEffort (MD-1); not modelled |

## Oracles / regression nets

- **Holy Mapperel bank-reachability + IRQ net** (v2.1.5, `crates/rustynes-test-harness/tests/holy_mapperel.rs`, `--features test-roms`): the 17 committed zlib-licensed ROMs (`tests/roms/holy_mapperel/`) each run to their settled result screen, pinned by an `insta` framebuffer-hash snapshot with settled + non-blank structural guards. Catches silent mapper-detection / bank-layout / RAM-sizing / IRQ regressions the `AccuracyCoin` / blargg suites don't cover; **all 17** detect + reach all banks with detailed code `0000` as of v2.2.3 A2, which closed the last two residuals (the MMC1 WRAM write-protect and the FME-7 open-bus-on-disabled-RAM rows above).

- **`tests/roms/extra/apu/apu_test_{1..10}`: the `$4017` clock that shares an
  APU cycle with the sequencer's step (surfaced v2.6.2, CLOSED v2.9.5).**
  Nineteen ROMs sat in that directory referenced by nothing in the workspace.
  They had been dismissed as audio-output-only on the strength of a `$6000`
  probe, but `$6000` is unmapped on this vintage and reads back `0`, which is
  blargg's *success* code. That probe could not tell "passed" from "not
  present", the same false oracle that had made the NTSC `blargg_apu_2005`
  suite vacuous for five minor releases. Re-read with the on-screen decoder:
  - nine are audio-only;
  - ten report a verdict, and four of those (`_1`, `_2`, `_5`, `_6`) failed.

  v2.9.5 read the ten ROMs' code, and they are one program with ten delays. Each
  loads pulse 1's length counter, spends some of it with `$80` writes to
  `$4017`, sets a mode, waits almost exactly one sequencer period, writes
  `$4017` again, and checks whether the length counter reached zero. ROMs 9 and
  10 show that the sequencer's last half-frame step happens before a reset
  landing at those deltas. ROMs 1, 2, 5 and 6 then require that a mode-1
  write's immediate clock, maturing one CPU cycle after that step, adds **no
  second decrement**; one cycle later (3, 4, 7, 8) it must. The quarter- and
  half-frame triggers are emitted on APU-cycle boundaries (nesdev wiki, *APU
  Frame Counter* and its Talk page), so the two are one pulse.

  `FrameCounter::prev_tick_step` suppresses the write's clock when the
  sequencer fired the same clock on the previous tick. It is derived from the
  sequencer position, so the save-state format is unchanged. **Pinned by
  `apu_frame_clock_coincidence.rs`, 10/10.** Before the fix, exactly 1, 2, 5
  and 6 failed. Each ROM's pass branch was decoded from its own
  `lda $4015 / and #$01 / beq|bne` rather than trusted from the screen.

  The quarter-frame half of the rule rides the same mechanism, but no ROM here
  observes envelopes, so it is by construction rather than pinned.

## Notes

- **PPU A12 stream, corrected (v2.9.7).** The PPU reported the A12 level of
  pattern fetches only, so the garbage nametable reads of the sprite window
  never pulled A12 low, and each rendered line delivered one rise where the
  hardware makes eight. MMC3 filters the extra seven, so every MMC3 test ROM
  and AccuracyCoin passed. Boards that count raw edges were starved eightfold:
  the MC-ACC (mapper 4.3), mapper 91 submapper 0 and the J.Y. ASIC's A12 mode.
  Found by real games, not a test ROM. Six Acclaim MC-ACC titles run with
  v2.9.6's model lost their status bars, and Alien 3 went black. Measured: 242
  falls per frame reached the mapper, against the 1,928 a correct stream
  gives. Fixed at the source: `Ppu::read_vram` reports every read's A12. Four
  MMC3-core boards that clocked on every rise gained MMC3's filter
  (`a12_filter.rs`). The filter clocks on `notify_cpu_cycle`, which the bus
  sends only to boards that declare `cpu_cycle_hook`. The first draft left it
  undeclared on those four, so their IRQ never fired on a real `Nes` while
  their unit tests, which drove the hook by hand, passed. *AV Jiu Ji Ma Jiang
  2* (mapper 115) showed it. The shared test helper now asserts the flag.
  Changed goldens: `mmc1_a12` (9 pixels; SNROM's RAM enable follows CHR A12).
  Commercial frames that moved, each checked against v2.9.6: the
  *Donkey Kong Country 4* world map (mapper 211), garbled before and correct
  now; *Time Diver* (mapper 250, its own IRQ fix). Mappers 115, 134 and 189
  match v2.9.6 frame for frame. Pinned by
  `a12_reports_the_hardware_stream_and_an_mmc3_filter_still_sees_241` and a
  per-board `irq_counts_scanlines_not_raw_a12_pulses`.
- **`T-COMMERCIAL-GARBLE`, v2.9.7.** *Time Diver: Avenger* (mapper 250) is
  **fixed**. The IRQ was an 8-bit M2 cycle counter, which
  `INES_Mapper_250.md` does not support ("a regular MMC3 chip connected in [a]
  different way"). It is now the MMC3 scanline counter, and the playfield,
  intro and second stage render correctly. *Uchuu Keibitai SDF* (MMC5) is
  **localised, not fixed**. Frames 120-400 of the intro are wrong in every
  frame, and later screens, including its vertical-split "ROUND WAVE" screen,
  are correct. The intro's MMC5 state:
  - `$5100=3`, `$5101=3` (1 KiB CHR), `$5104=0` (ExRAM nametable), `$5105=$10`;
  - BG set `$5128-$512B` = `$30-$33`, 8x16 sprites (`$2000=$B0`);
  - no IRQ register written; split off (`$5200=0`); `$5130=0`; 128 KiB CHR.

  The corrupted frames show recognisable letter tiles scattered in wrong
  places, so the nametable contents look displaced, not the CHR banks. The
  next step is a per-access comparison against a reference run of the intro.
  It stays open under the same ticket.
  **Fixed v2.9.9:** the game reads CHR data through `$2007` with 8x16 sprites
  selected and the A set written last, so the MMC5 serves it from the A set;
  the model always used the B set. The "displaced nametable" was correct
  nametable data read from the wrong CHR bank. Closed by the MMC5 page's
  `$2007` rule (T-MMC5-8X8-SET below), with no game-specific code.
- **MMC5 CHR bank sets, fixed v2.9.9 (`T-MMC5-8X8-SET`, found v2.9.7).**
  `MMC5.md`: "When using 8x8 sprites, only registers $5120-$5127 are used."
  The model had used the background set for both kinds of fetch in 8x8 mode,
  ignored `$5101` for sprites, indexed 1 KiB banks in the 8/4/2 KiB modes and
  served `$2007` from the background set always. It now follows the page's
  table and the hardware results the page cites (8x8: A set for everything;
  8x16: B for background while rendering, last-written for `$2007`, A for
  `$2007` reads under extended attributes), learning the sprite size from its
  own decode of `$2000` / `$2001`. Five of six local MMC5 dumps are
  byte-identical; *Uchuu Keibitai SDF* is fixed.
- **Terminator 2 (MC-ACC) pause screen, unexplained.** Pressing Start shows a
  "PAUSED" screen overlaid with CPU-register-like text (`ADC $0C15`, `TAX`,
  `CLI`). It looks the same under MC-ACC and standard-MMC3 timing, and the
  same before and after the A12 fix, so it is not an IRQ symptom. Whether it
  is the game's own pause display or an emulation fault is not established;
  it is recorded rather than guessed.

- **Determinism boundary.** Display-only work (the NTSC composite filter/shader
  ladder) stays in the frontend/shader and never feeds the framebuffer/audio
  golden-vector or save-state hash. Two accuracy features DO change deterministic
  core output when enabled — the generated NTSC palette (F1.4) and optional OAM
  decay (F2.3) — so both ship **default-off**: with the default the golden vectors
  / AccuracyCoin / commercial oracle / save-state hashes are byte-identical, and
  turning either on is a deliberate, deterministic opt-in (OAM decay is driven off
  the monotonic `dot_counter`, never wall-clock, and its per-row state round-trips
  the save-state via the v7 relative-age tail). The v2.1.7 P5 hardware-revision
  knobs (opt-in `PpuRevision::Rp2c02G` OAMADDR corruption, `PaletteInit::Blargg`
  power-up palette, `PowerOnRam::Seeded`/`Filled` work RAM) are likewise all
  **default-off / deterministic**: at their defaults the core is byte-identical,
  and every configured fill is seeded or uniform (no wall-clock / OS RNG). They
  need no snapshot-format change — the state they touch (`oam_corruption_pending`,
  `palette_ram`, work RAM) is already serialized, and the selections themselves
  are config re-applied on load like `region`.

- **NROM provides PRG-RAM at `$6000-$7FFF` where the board has none, and the
  MiSTer co-simulation DUT found it (2026-08-25, v2.6.3 rung 5).**
  `crates/rustynes-mappers/src/m000_nrom.rs` allocates 8 KiB of PRG-RAM
  unconditionally so accesses "don't fall off the edge". `cpu_read` returns
  `self.prg_ram[addr - 0x6000]` and `cpu_write` stores into it, so the window
  behaves as **real, writable RAM**: an *unwritten* location reads `$00`
  (the array is zero-filled at construction) and a written one reads back what
  was stored. On hardware an NROM board decodes nothing there and the read
  floats — it returns **open bus**, the last value the data bus held, whether
  or not the program has written to that address.

  This is the emulator default `nesdev_wiki/Open_bus_behavior.xhtml` names as a
  problem in its own words (public source:
  <https://www.nesdev.org/wiki/Open_bus_behavior>): *"A few games read the region $6000-7FFF but have no
  WRAM present here. This can be a problem for emulators, as the original iNES
  file format had no way to specify a lack of WRAM, leaving the emulator to
  provide WRAM behavior in that region by default. The NES 2.0 format corrects
  this with a WRAM size field."* The page then names titles that break on the
  WRAM answer — **Low G Man** (a crash in Chapter 1 Scene 3B, or boomerang
  graphical glitches) and **Battletoads & Double Dragon** (a `$00` read at the
  end of level 1 crashes it).

  **Not fixed here, and the reason is scope rather than doubt.** The fix is a
  behaviour change to the shipped emulator on every iNES-header NROM cartridge,
  so it needs the NES 2.0 WRAM-size field honoured where present, a decision
  about iNES-header defaults, the per-game database consulted, and the full
  accuracy battery plus the commercial-ROM oracle re-run — the same shape as the
  header-override hazard that froze *Wizards & Warriors* (ADR 0031). It is a
  correctness item with a citation and named symptoms, recorded rather than
  quietly carried.

  **How it was found is the point.** The v2.6.3 co-simulation step wrote a
  `cpu_bus` module from the wiki and ran it against this emulator; the DUT and
  the oracle agreed on `$4016`, `$4017`, `$5000` and `$5C34` and disagreed only
  in `$6000-$7FFF`. This is the first time the verification ladder has found the
  **oracle** wrong rather than the DUT, which the v2.5.0 plan listed in advance
  as risk 6: *"the oracle can be wrong. 141/141 is not 'matches silicon'."*

## AccuracyCoin's coded passes, triaged (v2.6.5)

Over a **4500-frame** window, where all 146 catalog entries execute, the vector
reads `total=146 pass=130 pass_with_code=16 fail=0 skipped=0 not_run=0`. The
sixteen are triaged here because `pass_with_code` is easy to read as "did not
pass cleanly", and for most of them that is simply wrong: AccuracyCoin uses the
code to say **which of several accepted outcomes occurred**, and for several
tests code 1 IS the canonical answer.

| entry | code | what the code means | disposition |
|---|---|---|---|
| `Controller Clocking` | 2 → **1** | Famicom → NES / AV Famicom | **FIXED v2.6.5** |
| `DMA + $4016 Read` | 2 → **1** | Famicom → NES / AV Famicom | **FIXED v2.6.5** |
| `Sprites On Scanline 0` | 2 | "RGB PPU Detected" | **open — see below** |
| `Implicit DMA Abort` | 2 | "pre-1990 CPU" | revision selection: code 1 with `set_dmc_unexpected_reload` (v3.8.0) |
| `APU Register Activation` | 2 | the OAM-DMA bus conflict **clocked** the controller ports | **an accepted console variant, closed v2.9.5** |
| `PPU Read Buffer` | 16 | `$41` = ASCII **`G`** — revision-G PPU | the revision this core models |
| `Address $2004 behavior` | 16 | `$41` = ASCII **`G`** | the revision this core models |
| `$93`/`$9F`/`$9B` SHA/SHS | 1 | the test's FIRST success code | a clean pass |
| `DMA + $2002 Read` | 1 | the test's FIRST success code | a clean pass |
| `PPU Reset Flag`, `CPU RAM`, `CPU Registers`, `PPU RAM`, `Palette RAM` | 53 | — | **not tests** |

**`APU Register Activation` code 2 is a console variant, not a defect.** Its
finale reads `$4016` twice and branches on whether the OAM-DMA bus conflict
clocked the controller port. The routine's own comment says *"This used to be
an error code, but different consoles behave differently, so let's just print
if it did or not"*, and it returns code 1 ("OAM DMA Bus Conflict no Clock") or
code 2 ("OAM DMA Bus Conflict Clocks") as two success codes. Read from upstream
`AccuracyCoin.asm` (`TEST_APURegActivation_Finale`) in v2.9.5.

**The five "code 53" entries are not tests.** Each routine opens with
`JSR RTS_If_Running_All_Tests` and its own comment says so: *"This isn't actually
testing anything anyway."* They print the recorded power-on bytes on screen and
return early under `RunningAllTests`, so the byte left in the result slot is
whatever `A` held. There is no clean pass to earn.

**The two "code 16" entries are a revision selection, not a defect.** `$41` is
ASCII `G`, and the ROM writes it as *"Success code 'G', referring to revision G
PPU (or later) behavior"* — the revision this core models. Its counterpart is
`$39` = `E` for pre-revision-G.

**`Sprites On Scanline 0` was the one genuinely open item. v2.9.5 found that
the paragraph below had the wrong half open, and closed it.**

The ROM (upstream `AccuracyCoin.asm`, `TEST_Scanline0Sprites`) runs two sets
of two consecutive frames:

- **`$500`/`$501`:** is there a sprite-zero hit at X=`$80` on scanline 0?
- **`$502`/`$503`:** is there one at X=0?

The result then says:

- **code 2, "RGB PPU":** both `$500` and `$501` hit;
- **code 1, composite:** the two sets alternate, `40 00 00 40` or `00 40 40 00`.

So this core already produces the scanline-0 sprite from stale secondary OAM
(the pre-render line's in-range check reads `261 & 255 = 5`). **What it lacks
is the alternation.**

The mechanism is stated in the forum thread the ROM cites
(`forums.nesdev.org/viewtopic.php?t=26291`, from Visual2C02 analysis). The
sprite shifters are told to start counting on dot 339 and see that signal a dot
late. When an odd frame skips dot 340 of the pre-render line, every shifter
therefore starts scanline 0 still in the drawing state. It outputs its first
pixel at X=0, shifts, and only then begins counting, one dot late. The delayed
count cancels the extra shift, so pixels 1-7 land where they always do, and
only the first pixel moves, to X=0.

In this core that is the dot-339 re-arm (`spr_halted = false`) taking effect
after pixel 0 on a skipped frame. It is one piece of deferred state that lives
from pre-render dot 339 to scanline-0 dot 1. That span contains the frame
boundary, which is exactly where save states and run-ahead snapshots are taken,
so the state must be serialized. `PPU_SNAPSHOT_VERSION` 10 → 11 is a `.rns`
epoch, because the container compares the PPU section's version for equality
(ADR 0028). **Implemented in v2.9.5**, with the epoch taken now at the
maintainer's direction rather than deferred to v3.0.0's. The skip in
`advance_dot` sets `spr_rearm_deferred`, and `emit_pixel` releases the slots
after pixel 0. The PPU snapshot's v11 tail carries it, and
`snapshot_v11_carries_the_deferred_sprite_rearm` pins it. `Sprites On
Scanline 0` now reads code 1, the only AccuracyCoin entry that moved against
v2.9.4, and the per-entry sub-test ROM moved with it.

**Superseded, kept for the record (the text before v2.9.5):**

The ROM reports
"RGB PPU Detected" because this core produces no sprite-zero hit at x=0 on
scanline 0. A composite 2C02 does, and the ROM cites the mechanism
(`forums.nesdev.org/viewtopic.php?t=26291`): the pre-render line is treated as
scanline `261 & 255 = 5` for the in-range checks during the sprite-fetch phase,
so stale secondary-OAM slots whose pixel lands on row 5 load into the shifters
for scanline 0.

Half of that is **already implemented**: `Ppu::tick`'s fetch phase computes
`next_line = prerender_line() & 0xFF` and the shifter `load` gate filters on it,
both tagged for this very test. What suppresses it is `in_use = slot <
spr_count`: evaluation on the pre-render line runs with `next_line = -1`, finds
nothing, and sets `spr_count = 0`, so no slot reaches the `load` gate.

Relaxing `in_use` on the pre-render line alone was **measured and is not
sufficient** — AccuracyCoin held 141/141 and the entry stayed at code 2, because
the stale secondary-OAM content is not present either. The remaining question is
what secondary OAM holds across the pre-render line, which is sprite-evaluation
work and the item this programme's own plan names as its hardest. Deferred with
the evidence rather than attempted on a partial understanding; the experiment was
reverted, not left behind a flag.

## Wave 5 audits (v3.7.4)

The plan's AO-10 to AO-15 rows and the mapper-136 follow-up from wave 2A. Each
row is one verdict: **CONFIRMED-CORRECT**, **DEFECT-FIXED** (landed because no
default output moves), **DEFECT-DEFERRED** (a red `#[ignore]`d test pins it and
the maintainer decides) or **NO-BASIS** (the sources cannot settle it). The
wiki pages are the local `nesdev_wiki/` mirror unless a revision id is given;
for AO-14 the 2026-11 edits were read as old/new wikitext from the live wiki
(`index.php?oldid=N&action=raw`), because `MMC5.xhtml` and
`Bandai_FCG_pinout.xhtml` were not refreshed in the mirror.

| Item | Verdict | Evidence |
|---|---|---|
| AO-10 OAM decay window, *Battletoads* | **Observation recorded; window unchanged (MD-10)** | `Battletoads.nes` (mapper 7, local dump), 8,000 frames with a scripted Start / Right / A / B input, OAM decay off vs on (the opt-in model). With the 3,000-cycle window every frame is identical up to frame 2,506; from frame 2,507, the start of stage 1, every frame differs and the decay-on screen stays a frozen diagonal smear of tiles for the rest of the run, so stage 1 never starts. A scratch sweep of `OAM_DECAY_CPU_CYCLES` (not committed; the constant stayed 3,000) over the first 3,200 frames: 3,500 and 4,000 cycles fail the same way at frame 2,507; 4,100, 4,200, 4,250, 4,300 and 5,000 run identical to decay-off. So the game needs a window above 4,000 and at most 4,100 CPU cycles (35.2 to 36.1 NTSC lines, 2.24 to 2.29 ms), which agrees with the MesenCE changelog's "about 37" and not with `PPU_OAM`'s "at least ~1.3 ms, but not much longer". The model is opt-in and default-off, so no default output is involved; changing the window is the maintainer's call (MD-10) and the region is Mesen2-derived (`ppu.rs` `Provenance:` header) |
| AO-11 PPU variants and `PpuRevision` | **CONFIRMED-CORRECT** (`Rp2c02H`, `Rp2c02G`); **DEFECT-DEFERRED** (RGB PPUs); **NO-BASIS** (pre-G 2C02s, 2C05-99) | `PPU_variants`: OAMDATA and palette RAM are unreadable on the "RP2C02E-0 ... and all previous revisions", the RP2C03B, and the RC2C05-99; `PPU_registers`: readability "was added on the RP2C02G" and palette reads are "supported by the 2C02G, 2C02H, and PAL PPUs". `PpuRevision` has only `Rp2c02H` (default) and `Rp2c02G`, both readable, which is correct. The Vs. System's RGB PPUs (2C03, the 2C04s "Equivalent to 2C02D", the 2C05-01 to -04 "behave like 2C03") read the palette here although the page says they cannot; a read there should return the read buffer ("behaves the same as the rest of PPU memory"). Pinned red by `ppu::tests::rgb_2c03_palette_read_returns_the_read_buffer` (`#[ignore]`d). Deferred because it changes what the Vs. path's `$2007` palette reads return; whether a committed Vs. golden reads the palette was not measured. No pre-G 2C02 or 2C05-99 (Famicom Titler) model exists to audit, and what an unreadable `$2004` returns is not documented ("not readable" only), so no model for it is offered |
| AO-12 MMC5A | **Added, opt-in** | `MMC5.xhtml` "MMC5A" and `MMC5_audio.xhtml` `$5010`: `Mmc5Revision::Mmc5A` (default `Mmc5`) reads `$5010` bit 0 as 1, and runs the `$5209` / `$520A` 16-bit M2 timer with its own IRQ (starts on a `$5209` write of a non-zero count, `$0001` -> `$0000` sets the flag and stops, the `$5209` read acknowledges, independent of `$5204`, cleared by a reset). `$5207` / `$5208` and the `$5800-$5BFF` strobes drive pins no emulated board uses. The letterless MMC5's `$2005` 3-bit CHR A0-A2 counter, which the MMC5A lacks, is not modelled on either revision ("It is not known how or when"). Configuration via `Nes::set_mmc5_revision`: the bus re-applies it when a power cycle rebuilds the board, and a restore keeps the mapper's own (its state does not carry it; restoring onto the letterless chip drops any timer state); not in `HardwareOptions` (no movie or netplay field, no frontend control). Save state `MMC5` v9 appends the timer (a v7 or v8 state loads it stopped). Unit tests `m005_mmc5::tests::mmc5a_*` and `letterless_mmc5_has_no_timer`, `mmc5a_revision.rs`; each rule's reverting mutant caught |
| AO-13 N163 sound RAM | **CONFIRMED-CORRECT** | `n163_soundram` and `n163_soundram_init` (forum posts p=284414 and p=285135, no licence, gitignored under `tests/roms/external/n163-soundram/`, run by `n163_soundram.rs`, which skips without them). The init ROM prints 128 zero bytes: RustyNES powers the RAM on at zero, as the thread reports for the N8 Pro, PowerPak and Wii U VC. The read-back ROM does **not** print the screen its source says to expect: that expectation assumes the auto-increment wraps `$7F` -> `$00`, and `Namco_163_audio` says "Despite previous statements, it does not wrap, instead stopping at `$7F`", citing a 2024 bench test of a 1988 N163 (p=294940), later than the 2022 program. The core prints the screen the wiki's rule gives (the test models both rules from the program's source, and they differ); a wrapping mutant is caught. The optional N163 RAM-init option was not added |
| AO-14 `INES_Mapper_179` (rev 24674) | **CONFIRMED-CORRECT** | The edit names the game (Xing He Zhan Shi); no register change. The page still says 179 duplicates 176; RustyNES's 179 is its own Hengedianzi board (`m179_hengedianzi.rs`), unchanged |
| AO-14 `NES_2.0_Mapper_345` (rev 24672) | **NO-BASIS** | Category and layout only. Mapper 345 is not implemented |
| AO-14 `NES_2.0_Mapper_359` (rev 24673) | **NO-BASIS** | Heading levels and the "nametable arrangement" terms ("0: Horizontal (A10)" is the old "0: Vertical" mirroring). Mapper 359 is not implemented |
| AO-14 `INES_Mapper_016` (rev 24671) | **CONFIRMED-CORRECT** | "CHR-ROM" became "CHR" and mirroring became "arrangement" ("0: Horizontal (A10)" = vertical mirroring). `m016_bandai_fcg.rs` decodes `$x009` 0 as vertical and banks CHR-RAM through the same registers as CHR-ROM |
| AO-14 `Bandai_FCG_pinout` (revs 24669, 24670) | **CONFIRMED-CORRECT** | Pin 22 grounded on one FCG-2 too; pin 41's 375 ns strobe every 256 counted cycles on the FCG-2. Neither is visible to the CPU or PPU, so nothing models them |
| AO-14 `MMC5` (rev 24658, and 24329 before it) | **CONFIRMED-CORRECT** | 24658 rewords the `$2000` mirror note. 24329 (2026-09-29) renames `$5800-$5BFF` the MMC5A "Peripheral Address Range" and states "The MMC5A definitely does not have any built-in peripheral or RAM here"; RustyNES keeps no RAM there (reads return the window's long-standing zero approximation) |
| AO-15 Namco 108 power-on registers | **NO-BASIS** | Neither `Namcot_108_family_pinout` nor `INES_Mapper_206` gives power-on register values; `INES_Mapper_206` says the 32 KiB games "initialize their PRG registers to work on a normal board". The registers power on at 0 here |
| AO-15 Mapper 180 oversize PRG | **DEFECT-FIXED** | `INES_Mapper_180`: register `xxxx xPPP`, capacity "128K/4096K" (the oversize convention). The bank was always masked to three bits, so an image past 128 KiB wrapped at bank 7. Now the full byte past 128 KiB and the three bits at or under it, which is byte-identical for every such image (*Crazy Climber* included). `m180_oversize_image_banks_past_128k`, `m180_small_image_keeps_three_bank_bits`; both mutants caught |
| AO-15 Mapper 16 save size | **DEFECT-DEFERRED** | `INES_Mapper_016`'s game list: submapper 5 with no EEPROM has NES 2.0 byte 10 `$00` (*Crayon Shin-chan: Ora to Poi Poi*), with a 24C02 `$20`. The loader gives every submapper-5 image a 24C02, so that board gets a 256-byte battery save and an EEPROM on `$6000-$7FFF`. Pinned red by `m016_bandai_fcg::tests::submapper_5_without_declared_nvram_has_no_eeprom` (`#[ignore]`d). Deferred because the fix changes that title's battery file and save-state layout |
| AO-15 Mapper 168 CHR-NVRAM | **NO-BASIS** | `INES_Mapper_168` documents the battery-backed half of the 64 KiB CHR-RAM (U2, banks 8-15). Mapper 168 is not implemented |
| AO-15 BNROM bus conflicts | **DEFECT-FIXED** | `INES_Mapper_034`: "The original BNROM board is always subject to AND-type bus conflicts". None were modelled. Now on for NES 2.0 submapper 2 ("the BNROM circuit board"); submapper 0 and iNES 1.0 images, which may be the conflict-free clones oversize homebrew uses, keep the old register. The local *Deadly Towers* dump is submapper 2 and its coverage snapshot did not move. `m34_bnrom_bus_conflict_ands_with_the_prg_byte`, `parse_enables_bus_conflicts_on_submapper_2_only`; both mutants caught |
| AO-15 H / late-G back-to-back DMC DMA joypad clock | **NO-BASIS** | `DMA` "Bugs": "On RP2A03H and late RP2A03G CPUs, when playback is stopped implicitly on the same APU cycle that a reload DMA would schedule ..., an unexpected reload DMA occurs from the same address"; the extra joypad clock is that DMA's reads landing on `$4016` / `$4017`. `Cpu2A03Revision` gates a different mechanism (the DMC/OAM double-halt parked re-read, ADR 0033), and no in-tree ROM exercises the implicit-stop case, so there is nothing to measure a change against |
| Mapper 136 follow-up (wave 2A) | **DEFECT-FIXED** | `INES_Mapper_136`: Register latched by the `$4100` write (Mode 0 copies Input with bits 0-3 inverted by Invert; Mode 1 increments bits 0-3, keeping 4-5), read back with bits 4-5 inverted by Invert and no side effect; Output := Register on a `$8000` write; CHR = Output & 7, PRG A15 = Output bit 4. The old model was mapper 132's shape (a 3-bit adder, D5-D3 live from `$4102`, a `$4100` replay on read, PRG fixed). Rewritten from the page; the *Metal Fighter* coverage snapshot did not move. Six new unit tests, all red on the old model; each mutant caught. `Sachen3011` save state v2 (a v1 state is refused) |

## Wave 5 research gates (v3.7.4)

The plan's TI-2, RS-2, RS-4 and AM-5 rows, the stuck *Tobidase Daisakusen*
disk from #717, and the digest's missing EEPROM battery gate. Verdicts use the
wave 5 audit vocabulary above, plus **DESYNC** (a console-verified movie that
our replay does not follow, recorded and not tuned for) and **MATCH** (a
black-box comparison with MesenCE that agrees screen for screen).

### TI-2: console-verified TAS movies (`tas_bk2_replay.rs`, `commercial-roms`)

Each movie is a TASVideos publication with the console-verified badge,
imported with `bk2_interop::import_bk2` and replayed from its canonical
power-on start, then 300 idle frames. The ROM must match the movie's `SHA1`
header; for every movie here that is the SHA-1 of the whole iNES file. The
movies and ROMs stay local (`tests/roms/external/tas/` and its `rom/`, gitignored): TASVideos
licenses site content CC BY 2.0, but its movie pages ask not to be hot-linked.
Each desync's end-of-run framebuffer hash is pinned, so a change that alters a
replay fails the gate and the movie is looked at again.

| Movie | Recorded on | Verdict | Evidence |
|---|---|---|---|
| 7280M *Super Mario Bros. 2* (U), "game end glitch" | BizHawk 2.11.1 SubNESHawk | **NOT RUN** | Its `SHA1` (D3F8CFD7...) matches no local dump, whole or headerless: GoodNES PRG0 and PRG1 and No-Intro Rev 1 all differ. Skipped with a note. Replayed on the PRG0 image anyway (not evidence), Toad clears the first area of 1-1 and never takes the door the run needs |
| 3421M *Adventures of Lolo 2* (U) "Pro levels" | BizHawk 1.13.0 NesHawk | **SYNCS** (corrected in v3.8.0) | Clears all four Pro levels; the last input is the step onto the last chest (`0x5d21faa2c28f9cd7`). v3.7.4 read the title screen at the end as a desync, but that is where the game goes after its last Pro level |
| 5767M *Alfred Chicken* (U) | BizHawk 2.9.1 NesHawk | **DESYNC** | Ends on the pause screen (score 120, no lives left) since `T-PPU-POWER-ON-PARITY`, on the title screen before it; `0x2da3d9114ad5eece` |
| 3650M *10-Yard Fight* (J) | BizHawk 2.2.1 QuickNES | **DESYNC** | The movie taps Start on frames 3, 7, 9 and 11. Our replay starts the game on the first tap and the next three toggle pause, so it sits paused at the first kickoff (High School, 60:00, 0-0) for all 33,723 frames. See "T-TAS-DESYNC-TRIAGE" below: MesenCE does the same with the same input. `0x15514eff854e39e4` |
| 3667M *Adventure Island* (U) | BizHawk 1.12.1 QuickNES | **DESYNC** | Ends on the title screen (PUSH START); `0x403e5fb36eef5c36`. `#[ignore]`d for its run time (128,945 frames, about 15 minutes in release) |

One of the four replayable movies syncs to its end; the other three do not. The
importer was checked as far as the movies allow: the controller columns map (the
player moves as the log says), no movie presses the console's Power or Reset
after frame 0, and the power-on RAM fill (zeroed, `$FF`) does not change either
short movie's end.

#### T-TAS-DESYNC-TRIAGE: where each desync starts (v3.8.0)

Method. The same input log was played, one row per frame, on RustyNES and on the
installed MesenCE binary (black box: the 2.2.1 AppImage used for RS-2, run
headless with a Lua script that sets the pad at each input poll and logs RAM, or
the CPU cycle and PPU dot at chosen program addresses). Where the two agree with
each other and not with the movie, the difference lies in the recording. No
emulation was changed for a movie.

A console-verified badge does not promise that the per-frame log replays on
another emulator. TASVideos' verification guide says emulators save input "on a
frame by frame basis", that "this does not match how most systems actually handle
input", and that a console replay "often requires additional information or an
entirely different method of timing inputs".

| Movie | First difference | Whose |
|---|---|---|
| 3421M (NesHawk) | None. It plays to its last input on RustyNES and on MesenCE | - |
| 3650M (QuickNES) | Row 3, the first Start tap. RustyNES and MesenCE both accept it, so the taps on rows 7, 9 and 11 pause, resume and pause, and both sit at "PAUSE, 60:00". The recording goes on from there, so its first tap cannot have counted: QuickNES was still starting the game. Dropping that tap (the log moved 4 to 7 rows earlier) lets the game run here too, but not in step. v3.7.4's note that no offset helps tried later input only | **The recorder's** power-on timing |
| 3667M (QuickNES) | The Start taps on rows 7 and 9. RustyNES and MesenCE both start the game and are both back on the title at frame 6,000. At every offset from -2 to +2 rows the replay is at that point on the title or still in the first area | **The recorder's**, as above. Judged from screens and not from a cycle log |
| 5767M (NesHawk) | Row 377, a Start tap on the first frames of the title: missed here at offset 0, taken at -1. The game draws its random numbers in the loop that waits for NMI, so a cycle matters. RustyNES and MesenCE run the same cycles and dots through the first 1.28 million cycles of start-up; at the first frames with rendering on they separate by one PPU dot on every second frame, because the odd-frame skip fell on opposite frames | **Ours, in part.** The skip was on the wrong frames here: see `T-PPU-POWER-ON-PARITY`. Since that fix the PPU dot agrees with MesenCE's at all 468 logged points and the tap is taken, but the movie still leaves its route in the first level, as it does on MesenCE. The rest is the power-on state the recorder started from |

**`T-PPU-POWER-ON-PARITY` (FIXED in v3.8.0).** `PPU_power_up_state` gives "odd
frame: no" at power-on, and `Visual_2C02` describes the simulated chip's first
pre-render line as an "even frame", which keeps its last dot. Our skip read the
low bit of the frame number, and the first whole frame is number 1, so with
rendering on it shortened the first, third and fifth frames and not the second,
fourth and sixth. The parity is now a toggle of its own, and the frame number
keeps its meaning for everything that counts frames. Pinned by
`ppu::tests::the_first_frame_after_power_on_is_an_even_one`.

- **No test ROM can tell.** AccuracyCoin (147 of 147) and the blargg PPU, VBL/NMI
  and interrupt suites pass either way: they synchronise to the skip first.
- **What moves:** the PPU by one dot on alternate frames, for every NTSC game that
  has rendering on at the end of the pre-render line.
- **Save states** from v3.7.6 load and keep the parity they ran with
  (`docs/ppu-2c02.md`, "v14").

**`T-PPU-WARM-RESET` (FIXED in v3.8.0).** A warm reset kept the PPU's dot,
scanline and parity, where a front-loading NES restarts all three and the colour
phase (`PPU_pinout`, `PPU_power_up_state`). It also kept T and fine X, which that
page's reset clears. The Famicom model keeps them all, as documented
(`docs/ppu-2c02.md`, "Power-up and reset state").

### RS-2: MesenCE 2.2.0 changelog, PAL and FDS entries

The changelog text only (`nesdev-org/MesenAutoUpdate`
`Mesen2.2.0_Changelog.txt`); no MesenCE source, pull request or diff was
opened. The binary is the user's installed AppImage
(`~/AppImages/mesen.appimage`, SHA-256 `2365e956...`, its `settings.json`
reports version 2.2.1), run headless with `--testrunner` and a Lua script that
prints the nametable as text after a fixed frame count, under a scratch `HOME`
holding a copy of the settings and the BIOS (`disksys.rom`, SHA-256
`fdc1a76e...`). Our side is the same nametable readout.

| Changelog entry | Verdict | Evidence |
|---|---|---|
| "PPU: Reimplemented PAL forced OAM refresh to match hardware behavior" | **Covered by AO-6** | Modelled from `PPU_OAM` in wave 3 (`T-PAL-OAM-REFRESH`); nothing in the entry text adds a check |
| "PPU: Limited OAM corruption to NTSC and Dendy PPUs (except $2003 write corruption on Dendy)" | **NO-BASIS** | `PPU_registers` documents the OAMADDR-write corruption for the 2C02G only and says nothing of the PAL or Dendy PPUs, so the wiki cannot check the region split or the Dendy exception. RustyNES models the corruption only as an opt-in per die revision (`models_oamaddr_corruption`, off by default; a declared TriCNES-derived region, not read); nothing changed |
| "FDS: Significantly improved accuracy to match new research" | **NO-BASIS** (entry), **MATCH** (output) | The entry names no behaviour to check. Black box: `fdsirqtests.fds` and `fdsirqtestsV7_patched.fds` (V7 2017-09-22) at frame 2,400 show all 21 rows `O` on both MesenCE and RustyNES, line for line |
| "FDS: Updated most of the debug labels and descriptions"; "FDS: Improved performance 25-30% when using automatic disk switching" | **NO-BASIS** | Debugger text and performance; no emulated behaviour |
| PAL APU (no changelog entry; the plan's black-box target) | **MATCH** | `pal_apu_tests`, all ten ROMs, NES 2.0-stamped PAL as `pal_apu_tests.rs` does: MesenCE prints PASSED on all ten, as RustyNES's suite does (10/10). Control: the unstamped `04.clock_jitter` FAILS (#2) on MesenCE, so its PAL run was a real PAL run |

### RS-4: `fdsmon`

**Not used: no licence.** `TakuikaNinja/fdsmon` ("A port of Woz Monitor for
the Famicom Disk System") has no licence file and GitHub reports none; its
README says it is based on `TakuikaNinja/nesmon` (also unlicensed) and
originally on the Woz Monitor code and documentation from sbprojects.net.
Without a grant it cannot be committed, and a local-only smoke ROM would add
nothing the committed FDS corpus does not already cover. Only the repository
metadata and README were read.

### AM-5: the metalgamesolid AccuracyCoin ranking

"NES Accuracy FINAL RANKING! 22 Systems Tested with AccuracyCoin!"
(metalgamesolid.com, 17 October 2025; the live site fails TLS, read from the
Internet Archive capture of 2025-11-11). It ran the 129-test AccuracyCoin of
that date, scored out of 128. S tier, 128/128: an unmodified NES with an
Everdrive and five DE10-Nano-class MiSTer boards. A tier (114-127): Analogue
Pocket (agg23 core and a Terminator2K2 edit), Mesen standalone, a LavaRGB
Famicom, Sipeed Tang Console 138K and Tang 20K. B: Mesen's RetroArch core. C:
Nestopia (both), Analogue NT Noir, QuickNES, the Pocket "Spiritualized" core,
FCEUMM, FCEUX. D: Jnes, BizHawk (crashed). **Comparison:** our sibling core runs
the newer 147-test AccuracyCoin (`a4807f1`) in co-simulation against this
oracle, which passes 147/147, but **no hardware has run any bitstream**
(ADR 0043), so it has no score comparable to the ranking's board results. The
ranking also predates 18 of the tests we run. Nothing to change.

### *Tobidase Daisakusen* (FDS) stuck on "PLEASE WAIT" (#717)

**Partly diagnosed; one defect fixed; the stall remains.** With no input, the
disk reaches its title and "PRESS START" by frame 900, as MesenCE's does
(black box). The stall follows a Start press: MesenCE then shows the game's
"PLACE SIDE B" screen, while ours stays on "PLEASE WAIT". `fds_trace`-style
tracing shows why it waits: after Start the game rewrites side A's
file-amount block (the image says 9 files; it writes 8), re-reads it, and
retries the write for ever. Two causes were looked for:

- **DEFECT-FIXED: `$4025.D4`, the CRC transfer bit, was not modelled on
  writes.** `Family_Computer_Disk_System` documents D4 as "CRC Transfer
  Control (1: transfer CRC value)". At the end of a block write the BIOS sets
  it and the controller shifts out its CRC; RustyNES stored the stale `$4024`
  latch at the CRC positions and in the gap after them, which broke the
  block's CRC and the next block's lead-in (the re-read found a stray `$29`
  where the gap was). Fixed in `Fds::store_byte`, pinned by
  `crc_transfer_bit_writes_the_crc_not_the_data_latch` (red before).
  No default output moves: no snapshot or golden writes to a disk.
- **Still open:** with the fix, the re-read gets the new count (8) and a clean
  gap after the block, but the two CRC bytes read back as `$00 $00`, and the
  first byte delivered from the next block is `$02` where a file-header block
  (`$03`) should start. The game then rewrites again. So the rewritten medium
  is still not what a real drive leaves; how the controller frames a
  rewritten block (its CRC on the wire, the gap it writes after it) needs
  more than the wiki text read so far. Follow-up `T-FDS-TOBIDASE-FILECOUNT`. The mapper 120 conversion of the same
  game still reaches play. The per-CRC drive-timing table in `fds.rs`, a
  declared puNES-derived region, was not read.
- **REVERSED in v3.7.6; do not restore.** The rule below (#742) stores a byte
  written to `$4024` just before D4 rises. The BIOS's own `EndOfBlkWrite` makes
  that write at the end of every block and needs it ignored, so the rule is
  wrong. It did not break disk saves: they failed before it as well, with error
  $24 ("The FDS batch", below). A D4-set transfer always sends the
  CRC register: "The FDS batch (v3.7.6)", item 3, pinned by
  `a_rewritten_file_amount_block_reads_back_in_place`. The finding as it was
  recorded:
- **DEFECT-FIXED (v3.7.4, after #734): the D4 rule depended on WHERE the
  write landed.** The MiSTer sibling's ledger 3.141 found that #734 dropped a
  D4-set byte at a gap position of the synthesized wire but stored it inside an
  image block payload. Its `fdswrite544` stimulus writes a block's last byte to
  `$4024`, then sets D4 before that byte loads; with `K` extra gap transfers
  before the block, the byte read back `$00` (K = 0, 102), as written (`$AF`,
  K = 97-99), or `$55` / `$5B` (K = 100, 101). Traced here: at K = 100 and 101
  the byte's transfer falls on the image file-data block's CRC lo and CRC hi,
  which D4 left as `resynth_block_crc` had recomputed them over the payload the
  stimulus had just overwritten. CRC-16/KERMIT over `$80` + that payload gives
  `$DF55` (lo `$55`) at K = 100 and `$5BE0` (hi `$5B`) at K = 101. The image was
  not corrupted; the readback showed the CRC because the byte was dropped.
  The wiki's `$4024` is "the next 8-bit quantity to load into the shift
  register (next time the byte transfer flag raises)", and nothing in it ties
  the CRC transfer to a position on the medium. Now a byte programmed while D4
  is clear is stored on its transfer even if D4 rose first, at any position,
  and a transfer whose latch was written while D4 was set stores nothing, at
  any position (`write_latch_pending`, disk-flags bit 3 of the save state).
  Pinned by `crc_transfer_keeps_the_byte_latched_before_d4_wherever_it_lands`
  (red before, on both its payload and gap cases) and
  `save_state_carries_the_pending_write_latch`. Mutants caught: dropping the
  pending rule, restoring the payload exception, not saving the bit, and
  marking every `$4024` write pending. Still not modelled: the CRC value the
  controller shifts out on a write that does not line up with the image
  (`T-MISTER-FDS-RAW-STREAM`). The declared puNES-derived region of `fds.rs`
  was not read.

### The FDS batch (v3.7.6)

Sources: the local wiki mirror of May 2026 and the live pages, read 2026-12-18:
*Family Computer Disk System* (revision 24640), *User:TakuikaNinja/FDS
Registers* (24617), *FDS audio* (24639), *FDS disk format* (23575) and *FDS
BIOS* (24615); Brad Taylor's *FDS technical reference* (nesdev.org); the NESdev
forum threads 26313, 18668 and 10233 (prose only).

- **`T-FDS-STATE-WIRE-EDITS`: DEFECT-FIXED.** The wire image was rebuilt from
  the raw `.fds` side on every load, so a byte written to a gap or a CRC was
  lost. FDS state version 6 carries the wire when it holds written bytes, in a
  region of constant length (libretro asks for a state's length once). v4 and
  v5 blobs load as before. Pinned by
  `a_state_taken_mid_write_keeps_the_bytes_only_the_wire_holds`.

- **In-game disk saves: DEFECT-FIXED.** Every `AppendFile` and `WriteFile` the
  BIOS made ended in error $24, "File header block expected", and had for as long
  as it was tried: on 14 disks with v3.7.3 and v3.7.5, and on three with v1.2.0
  to v3.5.0. Cause 1 below is the reason, so neither #734 nor #742 broke saves.
  `fds_bios_save.rs` asks the real BIOS to write a file twice in a row on every
  staged disk, after the last file or over it, then starts the saved image and
  does it again. All answer 00 (local only: it needs the user's BIOS and disks).
- **`T-FDS-TOBIDASE-FILECOUNT`: DEFECT-FIXED; the game plays.** Its file-count
  rewrite goes through the BIOS: read block 1, leave a 10 ms gap, write the
  block, send the CRC. Three things were wrong, all settled by Brad Taylor's
  text and its BIOS listing:
  1. The gap was not written. The head stood still, so the new block landed two
     bytes into the old gap and the old block still followed it. That was the
     `$02` where a `$03` should be.
  2. The CRC was never sent on a write off the image's blocks. That was the
     `$00 $00`.
  3. **#742's rule was wrong** ("a byte written before D4 rose is data"). At the
     end of every block `EndOfBlkWrite` waits for the last byte to load, writes
     `$4024` again, and then sets D4. Storing that byte puts it where the CRC
     belongs. With cause 1 fixed and this rule left, the read-back would fail with
     error 27 instead of $24. The register sends the CRC from the first transfer with D4 set. The
     sibling's `fdswrite544` set D4 without waiting for the last byte to load,
     so on hardware that byte is lost. The sibling has since reversed its
     ledger 3.141 and made the stimulus wait, as the BIOS does. Its core stored
     the same byte, so its disk saves never worked either (v3.7.0 to v3.7.5)
     and damaged the `.sav`; that is corrected there (ledger 3.143), built and
     not yet released (`T-MISTER-FDS-SAVE`).

  After the fix the disk image differs from the dump (checksum prefix
  `b988dd65`) in one byte, the count (9 to 8); the game asks for side B and,
  given it, reaches play. Files appended after the last block now reach the
  image too. Also fixed: `$4025.D5` and D6 were not decoded on a state load, so
  a transfer armed before the drive was ready never started in a fresh device.
- **Row 3 of `T-FDS-WIKI-DIVERGENCE`, a block's CRC as written: DEFECT-FIXED**
  by the same change.

`T-FDS-WIKI-DIVERGENCE`, the first ten rows of the sibling's ledger 3.137. The
"dump" is a photograph of TakuikaNinja's FDS-4023-Test running on a Twin
Famicom, posted in forum thread 26313: the value of every address from `$4020`
to `$409F`. FDS-Mirroring-Test reports on its own screen; its README says
hardware passes all three lines.

| Row | Settled by | Before | Now |
| --- | --- | --- | --- |
| 1. `$4020-$402F`, `$4034-$403F` read | the dump: `$40`, the open bus, at each, and at `$4080-$408F` and `$4098-$409F` too | `$00` | open bus, at all four ranges |
| 2. `$4030.D3` | FDS-Mirroring-Test, "$4030.D3 R"; the dump (`$4030` = `$08`) | 0 | `$4025.D3` |
| 2, the same test's third line: `$4023.D0` = 0 | FDS-Mirroring-Test, "$4023.D0=0"; "`$4025` is set to `$06`" | `$4025` unchanged | reset to `$06` and held |
| the same bit and `$4024`, `$4026` | a monitor session on a Twin Famicom (thread 26313): with D0 clear, `$4026` = `$55` leaves `$4033` at `$FF` | writable, and `$4026` kept its value | no write taken; `$4026` reset to `$7F` |
| 3. a block's CRC as written | the file-count item above | the byte in `$4024`, or nothing | the CRC register |
| 4. the disk IRQ in write mode | *Family Computer Disk System*, "Byte Transfer Flag" | already raised, every 149 cycles | unchanged; now tested |
| 5. when a gain change is heard | *FDS audio*, `$4080`, from loopy's measurements with a scope (forum thread 10233, 2019) | at once | at wave position 0; a direct write of 0 at once |
| 6. master volume 2/3, 2/4, 2/5 | the ratios are analog: `$4089` grounds resistors in the DAC, giving 3.33 V, 2.5 V and 2 V of 5 V (decap, forum thread 25226) | rounded down to whole DAC steps, merging levels | exact, to one unit of the output scale |
| 7. `$4087.6`, the forced carry | *FDS audio*, `$4087`: "Step every clock"; in loopy's post a clock is an M2 clock (thread 10233). No test ROM reaches it | ignored | one step per CPU cycle |
| 8. `$4089.7`, the hold | *FDS audio*, `$4089`; heard on hardware by rainwarrior (thread 10233, 2013) | the wave stopped | it runs on; only the level is held |
| 9. `$4023.D1` clear | *FDS audio*, "Audio reset", from two test programs on a Twin Famicom (thread 26313) | the channel played on, and no sound register took a write | reset and silent; the registers the page lists take writes. BestEffort: a short pause loses the volume, where hardware sometimes keeps it |
| 10. `$4040-$407F` bits 7-6 | the dump: `$42` throughout | `00` | `01` |
| not listed: `$4032` bits 7-3 | the dump (`$42`); `$46` and `$47` as a disk comes out (thread 26313) | `00000` | `01000`, the open bus |
| not listed: `$4030.D4`, the CRC error | "clear if the CRC register contains 0" (Brad Taylor; NewRisingSun in thread 18668 says the same); *FDS disk format*, error 27 | never set | the CRC register, over reads as well as writes |
| not listed: `$4091`, `$4093`, `$4094`, `$4095` | *FDS audio*, from loopy's measurements (thread 10233) | `$00` | the accumulators, the product and the next step. BestEffort: the multiplier's steps and the upper half of `$4095` are not modelled |

What moved, over the 24 staged FDS images (checksum prefixes). The sweep was run
at seven points of the batch, which separates the rows as given:

- **Frames:** `b988dd65` (the file-count fix); the probes `501bda77` (row 2),
  `958dfad1` (rows 1, 2 and 10, and `$4032`) and `80ccda54` (row 9 and the test
  registers), which print registers.
- **Samples only:** `7f34fdb8`, `567cfbaf`, `6a4fa984`, `c6afbc7c`, `0bf24b1e`
  (rows 5 and 6, and row 8 for `567cfbaf`); `e700ded6`, `af1c7cc0`, `f65cc381`
  (row 5); `f3e3a7b8` (row 6). In a longer run with button presses `1cf0fa4b`
  and `30734a7e` move too.
- **Nothing:** the rest, `fdsirqtests` included. The CRC error flag moves no image, in
  a minute of play with button presses either. No staged image reaches row 7:
  with its bit ignored, every baseline still matches.

Rows 11 and 12 (a read resumed before `$00` bytes, a block overwritten from
inside) keep their behaviour, as the maintainer decided on 2026-11-12.

FDS-Mirroring-Test now passes all three lines (it passed one).
`fds_mirroring_test_with_real_bios` and `fds_4023_test_with_real_bios` assert the
screens.

**`$4083.7` and the envelopes: changed in v3.8.3, `BestEffort`.** The *FDS audio* page
contradicts itself: the register table says the bit makes "envelopes run 4x faster", the
text above it asks "which ones?", and the same section keeps "The envelopes are not ticked
while the waveform is halted", under a note asking whether to remove that.

The two are not equal evidence. The first is loopy's (forum thread 10233, 22 January 2019),
who read the chip's test registers and used an oscilloscope: "When 4083.7=1, envelopes run
4x faster (envelopes are NOT disabled). 4083.7 also stops the mod table accumulator." The
second is rainwarrior's of July 2013, from recordings and hedged: "Volume envelopes seem to
be disabled when $4083 bit 7 is set". He answered the later post without disputing it. No
later measurement was found: TakuikaNinja's test programs leave the bit alone, and no
published trace of the die covers the sound unit.

So both envelopes run on, at a quarter of their period, and the modulation accumulator
stops. Bit 6 and a master speed of 0 stop the envelopes all the same.

- **No recording of ours confirms it.** One of `$4090` and `$4092` with the bit set would.
- What is not said: how a period under way changes its speed. Here its remaining part runs
  four times as fast.
- Not built: "I'm guessing there's a 4-bit free running counter, held in reset by 4083.7
  (haven't fully analyzed this yet)", which would move the first tick after a rest by up to
  16 cycles.

Games set the bit for rests, so it is heard. Over the 24 staged disk images, a minute each
with button presses, five change their sound and none its picture. Four of them keep their
level within 1 dB in every tenth of a second; three of those by less than 0.0001 RMS.
`9a523757` differs most: 0.0123 RMS beside 0.0219, from 11 to 15 seconds in, mostly another
phase and depth of the same notes, and 1 dB louder in three tenths of 89.

### The Namco 163's `$5800` bit 7, read (v3.8.3)

**DEFECT-FIXED.** v2.9.8 made bit 7 of `$5800` the IRQ enable, which it is when written, and
had a read give it back; the test `namco163_5800_bit7_is_the_irq_enable` held both. The write
came from a game that turns its raster interrupt off with `$00`. The read came from the page
alone: *INES Mapper 019* as it was then, one drawing `EIII IIII` under a heading that ends in
"r/w". No program or recording was behind it.

The page of today draws the two apart. "Note that the bit 7 of $5800 has completely different
meaning when reading. In all commercial boards, pin 22 is wired to GND, therefore this bit
always returns 0 regardless of the current value of $E000.7." Its ground is a die shot by
Quietust (17 November 2026), after which pin 22 is an I/O pin with `$E000` bit 7 as its
direction: an input with 0, and an output that always gives 0 with 1. So 0 either way, unless
a board of someone's own wires the pin.

The renamed test holds the enable on the write and 0 on the read.

**DEFECT-FIXED beside it (`T-N163-IRQ-READ-ACK`): a read of `$5000-$5FFF` acknowledged the
interrupt.** The page: "Writes to $5000 or $5800 will acknowledge any pending IRQs, but not
reads from these registers. Scroll/CHR bankswitch splits will frequently fail and cause
flickering in games [...] if emulated incorrectly." Only writes do now, held by
`namco163_irq_is_acknowledged_by_writes_and_not_by_reads`. The four staged mapper 19 images
do not move, over 1,800 frames each with button presses. The fault was small: the counter
rests at `$7FFF` and, still enabled, raised the interrupt again on the next CPU cycle, so a
read dropped the line for one cycle. A program sees that only if the CPU looks at the line in
that cycle. The page is the only source.

### The corners of a disk write (`T-FDS-WRITE-CORNERS`, v3.8.3)

What a program gets that does not write as the BIOS does, or that damages the disk. Brad
Taylor's *FDS technical reference* (nesdev.org) says enough of what the drive does to decide
it: the pulses are recorded as they come; "there is no size limit to any GAP period", and a
gap ends at the first 1 bit; "there really is no mechanism implemented" that marks where a
block's data end, so its length comes from the block itself; the adapter "always ignores the
first 488 bits (aprox.)" after a block, because a write starts and ends between two pulses;
and nothing removes what lies behind the last write.

| Corner | The track | Now | Before |
| --- | --- | --- | --- |
| A program stays in write mode from block to block and is cut off in one | has the blocks it finished | the side is taken as each block ends: at the second byte of a CRC the controller sends, or, if the program sends its own, at the next start mark | the blocks written since write mode began were lost with the last one |
| A shorter rewrite before a data block without a header | still has that block | it stays in the image | dropped, if damage lay before it |
| A file grows over the next one's header, into the gap before its empty data block | has the file, and that block if the write stopped short of it | both are in the image, or the file alone. The BIOS writes on for 0.5 ms after a block, four zeros past the CRC, which counts as reaching it | the whole save was refused |
| `disk_dirty` is set before the image changes | (a host's matter) | unchanged: it makes a host try again when a game is closed inside a write | the same |
| `$4023.D1` = 0 sets the volume envelope's disable bit | (not the disk) | unchanged; see below | the same |

Each has a red test in `fds.rs`: `a_program_that_never_leaves_write_mode_keeps_the_blocks_it_finished`,
`a_shorter_rewrite_leaves_a_data_block_without_a_header` and
`a_file_grows_into_the_gap_before_a_data_block_without_a_header`.

**What a `.fds` image cannot hold.** It has no gaps, marks or CRCs: a reader finds each block
from the ones before it.

- **Leftover bytes** of a block that was partly overwritten are not in the image. On the track
  a reader meets them and fails there; after the disk is put in again it finds the next whole
  block instead. That is kinder than the disk, and stays: the files behind were not harmed.
- **A header whose data are damaged**, with a data block of no header behind it: in a file the
  two would make a pair. That data block alone is left out, and since the header then has no
  data the side is refused, as before.
- **A block inside the 488 ignored bits.** The adapter would miss its mark. Here a block
  counts at any distance from a whole one, as it did, because the disk does hold it.

A disk that cannot be stored still never overwrites the save of before.

**`$4023.D1` clear and the volume envelope.** TakuikaNinja's FDS-Audio-Registers on a Twin
Famicom (forum thread 26313, April 2026) shows `$4090` at 0 while the bit is clear, and a note
that stays silent when it is set again after more than about 1/20 s. That supports the gain of
0 and that no envelope brings it back. That it is the disable bit of `$4080` which does this
is the author's guess ("being forced to $80 or some other value"), which the wiki repeats with
"likely". The model keeps it: with the gain at 0 the two differ only for an envelope that
rises, and none was tried. The thread "Copy protection methods on FDS disks" and the drive's
pinout page (`$4025.D0` "seems to forcefully [...] disable the write logic", marked TODO by its
editor) were not used.

### EEPROM battery round trip (Datach / 24C02)

**Added: `eeprom_battery_round_trip.rs`** (synthetic, default build). The game's
side of the I²C bus, written from `INES_Mapper_157` (`$800D` SCL bit 5, SDA bit
6, direction bit 7; `$6000` bit 4 data out; device address `1010 000b`),
writes a pattern, reads it back, takes `save_data()`, loads it into a fresh
board and reads it back again, for mapper 16 submapper 5 (LZ93D50 + 24C02) and
mapper 157 (the Datach main unit's 24C02). The EEPROM model itself sits in a
declared Mesen2-derived region of `m016_bandai_fcg.rs` and was driven only
through the `Mapper` trait. A synthetic test was used because a local dump
would need scripted play to reach a save. The two test-side mutants (skip the
load; flip one saved byte) fail it.

### Mapper 558's 93C66 (Microwire) and the KI-3 audit (`T-BESTEFFORT-217-BOARDS`)

**ADDED in v3.7.4 (no existing output moves).** `NES_2_0_Mapper_558` names
the Yànchéng board's save as "a 93C66 512-byte serial EEPROM, its "ORG" pin
tied to GND" and gives its `$5200` / `$5500` ports; v3.7.2 left the chip
unmodelled because the page does not give the command protocol. That comes
from Microchip's public AT93C56B/AT93C66B datasheet (Table 5-1 and sections
5.1-5.7), and the chip is new code in `eeprom_93c66.rs` (no Provenance
header; nothing was ported). It is built only for a 512-byte PRG-NVRAM field,
which no v3.7.3 image used to change, so every existing image keeps its
v3.7.3 behaviour; `EMULATION_EPOCH` already rose to 11 in this release.
Evidence: `tests/yc0309_93c66_eeprom.rs` drives the game's side of the
Microwire bus through the `Mapper` trait only (EWEN, WRITE, Ready, READ,
`save_data()` into a fresh board, READ again; write-disabled at power-up;
CLK and DAT trading places with the D0/D1 swap on), and was red on the
v3.7.3 code in 3 of its 4 tests (the fourth pins the unchanged WRAM board).
24 mutants of the chip, the board wiring and the loader are each caught.
Choices the datasheet's text leaves to its timing figures (rising-edge
sampling, zero-time programming, an undriven DO reading `1`) are listed in
the module and `docs/mappers.md`. No Yànchéng dump was available, so no game
has saved through it.

The same audit compared 196, 199 and 222 with their refreshed pages and
changed nothing: 196 and 199 match, and 222's page has no specification to
compare with.

### Signal-decode pass, left edge (found in the VC-1 review, #738)

**FIXED in v3.7.4 (presentation only; maintainer-approved 2026-12-13).**
The raw NTSC signal-decode shader's main window loop computed the sub-sample
index as `floor(abs_sub) % 8`; WGSL's `%` keeps the dividend's sign, so on the
leftmost pixels, where the window reaches negative positions (pixel 0 at every
sharpness, since its centre is 4 sub-samples in and the narrowest half-width
is 8; the next pixels at the default and softer settings), the reconstructed
subcarrier phase was eight sub-samples off. A CPU mirror of the pass shows a
flat `$16` field decoding with a different hue at the edge than mid-line. The
VC-1 board stage's own history taps were fixed in #738 (`sub = floor - col * 8`);
the main loop was left as it was because the stage-off output had to stay
identical, and it was pinned red:
`shader_pass::tests::signal_decode_main_loop_left_edge_matches_mid_line`
(`#[ignore]`), ticket `T-SIGNAL-DECODE-LEFT-EDGE`. Fix: the main loop now uses
the same non-negative `sub = floor - col * 8` (shader and CPU mirror), and the
test is un-ignored and widened to every sharpness. Reverting the mirror's main
loop to `% 8` fails it. No core, golden or epoch effect: the pass is an opt-in
display shader.

### Wave 5 input devices (IN-2 to IN-5)

Spec: `docs/input-devices.md`. Verdicts use the Wave 5 audit legend above.

| Item | Verdict | Evidence |
| --- | --- | --- |
| Family BASIC keyboard `$4016` protocol | **DEFECT-FIXED** | The model took bit 0 as the column and bit 1 as a rising-edge row clock. The wiki's "Family BASIC Keyboard" page gives `xxxx xKCR`: R resets the row, a falling C advances it, a disabled matrix reads 0, and the keyless tenth row reads 1s and wraps. Under the old model Family BASIC's intro never saw a key in its place; under the new one the round trip below runs. Unit tests `family_basic_scan_sees_every_key_where_the_matrix_puts_it` and `family_keyboard_keyless_tenth_row_reads_high_then_wraps`. Mutants: C-rise rows and disabled-reads-1s are each caught. Opt-in device, so nothing recorded moved. |
| Data Recorder readback line | **CONFIRMED-CORRECT** (`$4016` D1) | Both wiki article pages put it on `$4016` D1; a talk-page comment says `$4017.1`. Family BASIC (Japan) (Rev 2): `SAVE` (`WRITING`, `OK`), `NEW`, rewind, Play, `LOAD` (`LOADING`, `OK`); `LIST` prints the program and `$6000-$77FF` equals the saved bytes (`family_basic_saves_to_tape_and_loads_back`, local dump). The mutant that reads 0 is caught by the playback snapshot tests. |
| Hori Track ID bits and post-report reads | **NO-BASIS** (`BestEffort`) | The page says "1 or 2 depending on version" and does not say what follows the 24th bit. The model reports ID 1 and 1s after the report. No supported game was run. |
| `powerpadgesture` (IN-5) | **CONFIRMED-CORRECT** | `powerpadgesture-0.01.zip` (zlib, Damian Yerrick, from the forum thread the wiki's Power Pad page links), run locally and not committed. The README's example on port 2 (9 down, 10 down, 9 up, 6 down, 10 up, 7 down) draws sensors 6 and 7 held with the centroid disk between them, and the ticker reads those six events in order. |

### Vs. System database re-derivation (T-PROV-VSDB-MAME)

`crates/rustynes-core/src/vs_db.rs` was re-derived from public documentation
(sourcing table: `docs/originality-and-provenance.md` §9). Every value stayed
byte-identical in v3.7.4; one documented value disagrees with the table and is held back.
In v3.8.0 the 13 DIP defaults no public source states became 0 (ADR 0055); seven rows
change. The DIP bank is an option that movies, states and netplay carry, so no recording
plays back differently.

| Item | Verdict | Evidence |
| --- | --- | --- |
| Vs. TKO Boxing PPU type | **HELD BACK** (output-moving; `tko_boxing_documented_ppu_is_2c04_0004`, `#[ignore]`) | Data East's installation and service manual (Internet Archive `vstkoboxing`), Table 1 "P.P.U. SELECTION", gives `RP2C04 0004` for DIP switches 6-8 OFF, which the row's DIP default selects. The row has RP2C04-0003, as John's Arcade's Vs. PPU list also gives. The NES 2.0 page says the header's PPU field is the PPU "when those DIP switches are all set to zero", which is this setting. Switches 6-8 tell the program which PPU is installed so it can remap its palette, so the disagreement could also mean the DIP encoding of switches 6-8 is wrong rather than the PPU; that is part of the question. Changing either moves Vs. output (`EMULATION_EPOCH`, MiSTer goldens); the maintainer decides (`T-PROV-VSDB-PENDING`). **Decided for v3.7.4 (maintainer, 2026-12-13):** the row keeps RP2C04-0003, and the documented RP2C04-0004 stays an ignored red test. |

## v3.8.0 accuracy items (sprint 3.8-S4)

Wiki pages are the local mirror unless a revision is given.

| Item | Verdict | Evidence |
|---|---|---|
| ACC-10, the unexpected reload DMA (RP2A03H, late RP2A03G) | **ADDED, opt-in** | `DMA`, "Bugs" (live text, 2026-12-18), gives the timeline cycle by cycle. `Nes::set_dmc_unexpected_reload`, off by default and byte-identical then. The page's three examples are tests over all 432 alignments of an output cycle (`dmc_stop_bug_tests`); the two aborted ones already held. AccuracyCoin's *Implicit DMA Abort* accepts both chips' answers: the default gives code 2, "pre-1990 CPU", and the option code 1, "post-1990 CPU", with no other result byte moved. Its third answer key also showed that a **looping** one-byte sample reloads at once on the later chips, which the page does not say; a first version without that failed the test with code 4. AO-15's H / late-G row above said no in-tree ROM covers this case: AccuracyCoin does. **Open:** the 2A07 (the page says unknown, so the option does nothing on PAL or Dendy), UA6527P clones (documented one APU cycle earlier, not modelled), a sample longer than one byte in the same position (BestEffort, as the looping one), and whether the second fetch raises the DMC IRQ again (it does not here) |
| AO-11, palette reads on the RGB PPUs | **DEFECT-FIXED** | `PPU_variants`: palette RAM is not readable on the RP2C03B or on the RP2C02E-0 "and all previous revisions"; the RP2C04s are "Equivalent to 2C02D" and the RC2C05-01 to -04 "behave like 2C03". `PPU_registers`: there, "this memory range behaves the same as the rest of PPU memory". So a `$2007` read at `$3F00-$3FFF` returns the read buffer and loads it with the byte at `$2F00-$2FFF`, on every Vs. System and PlayChoice-10 game. `rgb_2c03_palette_read_returns_the_read_buffer` is un-ignored and covers all six RGB PPUs. What an unreadable `$2004` returns is still not documented, so OAMDATA is unchanged |
| ACC-07, the combined Vs. DualSystem dump of *Wrecking Crew* that never reached attract mode | **CONFIRMED-CORRECT** (the emulation); the test was wrong | Traced from the program: the two consoles pass the shared RAM back and forth with `$4016` bit 1 and the other side's /IRQ, as `Vs__System` describes, and both run their whole frame loop. Three things hid it. (1) The test built the cabinet without the Vs. database's PPU type, which every real host applies. The text uses colours `$2D` and `$2F`, black and white on the RP2C04-0002 the wiki lists for the game, both black on the default 2C03. (2) With the coinage switches at 0 the game is on free play and has no attract mode; it waits on its player-select screen. (3) The staged dump holds its two 8 KiB CHR banks in the opposite order to the one the program selects with `$4016` bit 2, so title and playfield draw each other's tiles. The other combined dump draws correctly through the same mapper, so the file is at fault, not mapper 99. `gvs_wrecking_crew_dual_combined_reaches_attract_mode` sets the PPU type and one coin per credit, exchanges the banks in memory, and pins both screens of the demo. The other combined dump's snapshot changed its colours only (cycles identical). The four main-CPU-only dumps stay ignored: the second CPU's program is not in them. **Open:** a correctly assembled file, which is the maintainer's to make |
| AO-15, mapper 16 submapper 5's EEPROM | **DEFECT-FIXED** | `INES_Mapper_016`: submapper 5 is the "LZ93D50 with no or 256-byte serial EEPROM (24C02)", and its game list gives byte 10 `$00` without one and `$20` with one. An NES 2.0 submapper-5 header that declares neither PRG-NVRAM nor a battery now builds the board without the EEPROM: no save file, open bus at `$6000-$7FFF`. A header with either keeps the 24C02. `submapper_5_without_declared_nvram_has_no_eeprom` is un-ignored. That board's save states from earlier releases are refused (their length differs); the epoch had already refused its movies |
| T-MMC5-SPLIT, the ExRAM mode | **DEFECT-FIXED** | The `MMC5` page, on `$5200`: "RAM modes %10 or %11 disable split mode". The split ignored the mode register. Modes 2 and 3 now switch it off while they last (`exram_modes_2_and_3_disable_the_split`) |
| T-MMC5-SPLIT, columns 0 and 1 | **NO-BASIS** | Our split draws tile columns 0 and 1 with the row of the line before. The PPU fetches those two tiles at the end of the previous line, and the split takes its row from the line in progress at that moment. The page says the MMC5 "has a separate v-split scanline counter that resets to the vertical scrolling value in `$5201` each v-blank", and that it finds the threshold by counting 34 nametable fetches per line, but not at which fetch that counter steps. So it does not say whether the two prefetched tiles belong to the old row or the new one. Unchanged; it needs a capture from a cartridge |
| AO-12, a control for the MMC5A | **ADDED** | Settings > Emulation has an "MMC5A (mapper 5)" switch (`[emulation] mmc5a`), off by default. The revision joins `HardwareOptions`, so movies (`.rnm` format 10) and the netplay handshake carry it; the wave 5 row above said neither did. The chip's model is unchanged |

## Ignored-test dispositions

Every `#[ignore]`'d test in the workspace at v2.1.0, with its disposition (20
then; the seven permanent historical pins were deleted at v2.9.8, see below).
**None is an
open accuracy gap** — each is either a superseded historical pin, a by-design
revision/fixture/network limitation — except the three v3.7.4 wave 5 pins in the
last row, which are open gaps on purpose. The MMC3 `4-scanline_timing` residual
(sub-test 9 from v2.9.9's T-ORACLE-001 fix, sub-test 12 after the dot-324
step) closed with T-MMC3-BG-A12 for v3.0.0.

| Group | Count | Tests | Disposition |
|---|---|---|---|
| Permanent historical pins | 7 → **0** | APU `$4015`-load / reload-arm / `put_cycle` (`apu.rs`), CPU interrupt-dispatch ×3 (`opcodes.rs`), PPU BG-shifter (`ppu.rs`) | Pinned **superseded pre-master-clock** unit assertions on mock buses that could never be un-ignored. **Deleted at v2.9.8** (ADR 0042): the CPU three overrode the removed `poll_irq` / `poll_nmi` hooks, and all seven were records of a scheduler that no longer exists. Real coverage supersedes them: AccuracyCoin 100%, `cpu_interrupts_v2` 5/5 strict, `visual_regression` |
| MMC3 R1/R2 scanline-IRQ | 4 → 3 → **1** | `mmc3_test_v1/6` (alternate-revision assertion, by design) | **Closed in v3.0.0 (T-MMC3-BG-A12)**: both `4-scanline_timing` ROMs pass all 13 sub-tests, so their strict tests run un-ignored and their `_currently_fails` probes are deleted. The background fetches report A12 at the MMC3 page's dot 324, and a visible line's dot 0 drives the background CHR address except where the odd-frame skip replaced scanline 0's (NESdev PPU rendering, "Cycle 0"). **Moved v2.9.9 (T-ORACLE-001)** before that: the NESdev reload rule plus the IRQ output deferred to the next per-cycle hook took both ROMs from sub-test 3 to 9 and made `mmc3_test_v1/5` pass. History, kept: closed for the shipping default under ADR 0002 F5.0 (2026-07-09, refined 2026-07-11); the M2-edge low-time filter tried and refuted at v2.9.5 |
| MMC3 NEC-rev-B | 1 | `mmc3_test_2/6-MMC3_alt` | By-design: only one of the two *opposite* silicon revisions can pass; the project defaults to Sharp rev A (sub-ROM 5 passes strictly) |
| Vs. DualSystem GVS boots | 5 → **4** | `vs_dualsystem` boot ×4; the combined-dump diagnostic is a real test since v3.8.0 (ACC-07) | Fixture-limited: the staged GVS dumps are the MAME maincpu half only (sub-CPU PRG absent), so boot cannot complete; needs a combined 64 KiB dual dump (see `docs/audit/vs-dualsystem-combined-dumps-2026-07-02.md`) |
| Live-network probes | 2 | `stun_probe`, `turn_probe` | Hit live public STUN / TURN servers; `#[ignore]`'d so CI/offline runs stay hermetic — run manually with `--ignored` |
| HD-pack local | 1 | `hdpack` | Needs a copyrighted local HD pack via `RUSTYNES_HDPACK_LOCAL` |
| v3.8.0 deferred defect | 1 → **0** | none left | `the_first_frame_after_power_on_is_an_even_one` (`ppu.rs`, `T-PPU-POWER-ON-PARITY`) was fixed within v3.8.0 |
| Wave 5 deferred defects (v3.7.4) | 3 → 2 → **0** | none left | `signal_decode_main_loop_left_edge_matches_mid_line` (frontend, `T-SIGNAL-DECODE-LEFT-EDGE`) was fixed in v3.7.4; AO-11's and AO-15's in v3.8.0 ("v3.8.0 accuracy items" above) |

The nine in the rows above the two deferred-defect rows (the counts in bold; this said "the 13 in the five rows above the wave 5 row" until v3.8.0, from before the seven historical pins were deleted) are documented in `docs/testing-strategy.md`; the
MMC3 R1/R2 pins (4 until v2.9.9, 3 since) are dispositioned in ADR 0002, whose
2026-10-03 update records the v2.9.9 move (T-ORACLE-001) on top of the F5.0
closure, the v2.1.5 A12-phase study and the v2.9.5 filter refutation.
