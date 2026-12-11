# BestEffort mapper boot-smoke screenshots (v1.3.0 D1)

> **v3.7.4: one directory, `mapper-183-ShuiGuanPipe`.** *Shui Guan Pipe
> (Unl)*, the only local dump among wave 2A's four new families, in gameplay
> at the `external_coverage` harness's `final` frame (1141), with its `.snap`
> baseline. No dump in the library decodes to 487, 552 or 595 (552's two
> checks used 82 dumps reordered into 552's bank order; those are test
> artifacts, not dumps, and are neither staged nor captured here).
>
> **v3.7.2: seven directories, 22 PNGs.** The first real-game captures of
> v3.7.2's new boards, the `external_coverage` harness's `final` frame (frame
> 1141, after the default capture script's five single-frame START taps, during frames 241, 391, 541, 691 and 841, counted from 1 like the checkpoint labels) for every dump in the maintainer's library whose header
> names the mapper, each with its `.snap` baseline. Frames in the right-hand
> column are kept as the best capture and pinned, like the Vs. DualSystem
> titles; `../README.md` lists them under "Known non-rendering frames".
> The directories are `mapper-108-FDS-Conversion`, `mapper-196-MRCM-MMC3`,
> `mapper-216-Bonza` and `mapper-222-CTC-31`, named by `coverage.py`'s
> `FAMILY` table, which v3.7.2 gave all nine of its new mappers.
>
> | Mapper | Frame looks right | Known frame, kept and documented (expected) |
> |---|---|---|
> | 108 (FDS conversions) | *Bubble Bobble* (Kaiser hack; attract gameplay), *Falsion* (gameplay), *Meikyuu Jiin Dababa* (story scene) | — |
> | 196 (MRCM MMC3 clone) | *Master Fighter II* (fight), *Street Fighter VI* (select player), *Super Mario Bros. 11*, *17*, *Jurassk Park* (paused) and *Mali Boss* (gameplay) | — |
> | 216 (Bonza / Magic Jewelry II) | *Magic Jewelry 2* (options menu) | *Bonza* REV0/REVA/REVB: the game's own Russian "cartridge malfunction" screen with empty bank fields (a lottery-terminal cartridge reporting hardware the model does not have); *Videopoker Bonza* REVA/REVB: a uniform grey backdrop |
> | 222 (CTC-31) | *Dragon Ninja* (character select) | *Super Mario Bros. 8*: the map screen, whose black lower band is where `docs/mappers.md` records the unresolved split residual |
>
> **No FS309 (mapper 199) dump is in the library.** `INES_Mapper_199` gives
> the board "8 KiB of unbanked CHR-RAM"; the only two 199-headered GoodNES
> images, *Silva Saga (J) [T+ChS]* and *San Guo Zhi 2 (Ch) [T+Chi2.3]*, are
> fan-translation hacks carrying 256 KiB of CHR-ROM, mis-headered for another
> board, and the model refuses them at load. They are not staged.
>
> No dump in the library decodes to 59, 224, 319 or 558.
>
> **v3.2.0: three directories, 230, 268 and 290.** 230 (*22-in-1 (Reset
> Based)*: *Contra* at power-on, *Sky Destroyer* from the menu a console reset
> brings up) is BestEffort because its notes leave the power-on mode and the
> reset behaviour to the model (the maintainer's ruling, 2026-10-09).
>
> **Before 230 arrived: two directories, 268 and 290.** 47, 121 and 191 moved to
> `external/` when D23 promoted them to Curated, with 154 and 243. 268 (*Gardman*,
> a Chinese story screen) and 290 (*Asder 20-in-1*, which booted to a uniform grey
> frame until v3.2.0 fixed its 32 KiB PRG mode) arrived here in v3.2.0 and stay
> BestEffort: 268 is not on the promotion list, and 290's capture shows a top band
> of scrambled tiles nobody has confirmed against hardware.
>
> **v2.9.8: three directories, all from v2.9.6's families.** Every family that
> had a capture here before has since been promoted to Core or Curated (the
> v2.1.0 "Fathom" sweep, then GTROM in v2.9.6), and `coverage.py categorize`
> moves a directory to `external/` with its tier. It was not re-run after those
> promotions until v2.9.8, which also fixed its `tier.rs` parser (it read only
> the first arm per tier, so v2.9.6's second Curated arm went unclassified).
> The captures here now are mappers 47, 121 and 191, which v2.9.6 tiered
> BestEffort because NESdev marks parts of their behaviour as unconfirmed
> (`tier.rs`). They are the `external_coverage` harness's `final` frames. The
> matrix below is the v1.3.0 record and names directories now under
> `external/`.

Reference captures for the 14 Tier-2 **BestEffort** mapper families added in the
v1.3.0 D1 sweep (`crates/rustynes-mappers/src/sprint8.rs`). These are **not** part
of the AccuracyCoin / commercial-ROM oracle (ADR 0011 + `mapper_tier_honesty.rs`
keep BestEffort out of the accuracy gate); they are a confidence check that each
port loads and runs a real homebrew / unlicensed / multicart title.

## How these were produced

The source ROMs are unlicensed / homebrew / multicart dumps (these mappers have
**no commercial fixtures** — that is the premise of the BestEffort tier). They
are staged in the gitignored `tests/roms/external/` alongside every other dump
(the coverage harness discovers a single `external/` ROM tree; the honesty gate
stays green because it keys on each mapper's *tier* in `tier.rs`, not the
directory). Only the **screenshots** are tier-split — BestEffort captures land
here in `screenshots/besteffort/` (Core/Curated go to `screenshots/external/`)
via `coverage.py categorize`. The original boot-smoke captures used frame 300:

```text
cargo run -p rustynes-test-harness --features commercial-roms --bin render_smoke \
    -- "<rom>" 300 screenshots/besteffort/mapper-NNN-NAME.png
```

**The ROMs themselves are never committed.** `render_smoke` drives **no input**,
so input-driven titles (press-Start menus) legitimately sit on a backdrop /
attract screen — a backdrop-only frame here means "boots without crashing", not
"broken".

## Boot-smoke matrix

| Mapper | Board (sample ROM) | Frame-300 result |
|---|---|---|
| 58 | multicart (116-in-1) | RENDERED |
| 60 | reset 4-in-1 multicart | RENDERED |
| 94 | UN1ROM (Senjou no Ookami) | boots; blank w/o input — flagged for input-driven re-test |
| 101 | Jaleco JF-10 (Urusei Yatsura) | RENDERED |
| 107 | Magic Dragon (Unl) | boots; backdrop w/o input |
| 111 | *Ninja Ryukenden* (Ch), which is not GTROM | **not supported since v2.9.6.** The image carries CHR-ROM: it is the MMC1 variant the GTROM page lists under "Variations", which ran as GTROM and jammed after 26 CPU cycles. The committed PNGs show that jam. GTROM itself is Curated and pinned by a CC0 fixture (`roster_boards.rs`) |
| 143 | Sachen TCA01 (Dancing Blocks) | boots; blank w/o input |
| 177 | Hengedianzi (American Man) | boots; backdrop w/o input |
| 218 | Magic Floor (homebrew) | boots (D1 PRG-size bug fixed; minimal-puzzle backdrop) |
| 231 | 20-in-1 multicart | RENDERED |
| 234 | Maxi 15 (AVE) | RENDERED |
| 29 | Sealie CUFROM | no ROM in library (homebrew, absent) |
| 31 | INL / 2A03 Puritans | no ROM in library (homebrew, absent) |
| 179 | Hengedianzi (variant) | no ROM in library (absent) |

The boot-smoke surfaced one real D1 defect — mapper 218 rejected its own 16 KiB
PRG (it required a 32 KiB multiple); fixed to accept + mirror 16 KiB NROM-128-style
(`sprint8.rs`, regression test `m218_accepts_16k_prg_and_mirrors_it`).
Input-driven re-capture of the backdrop-only boards is future work; they are
register-decode + save-state unit-tested and boot without panicking, which is the
BestEffort bar.
