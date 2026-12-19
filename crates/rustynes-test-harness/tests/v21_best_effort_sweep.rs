//! Boot-smoke **sweep of every `BestEffort` (Tier-2) mapper family** — Fathom
//! task F3.1.
//!
//! ## Why this exists
//!
//! `BestEffort` mappers are the reference-ported long-tail boards that have no
//! *cleanly-booting* redistributable ROM dump, so — unlike `Core` / `Curated`
//! families — they can never be honestly gated by the `AccuracyCoin` /
//! commercial-ROM oracle (see `crates/rustynes-mappers/src/tier.rs` and
//! `docs/adr/0011-mapper-tiering.md`). Their per-register behaviour is
//! unit-tested inside `rustynes-mappers` against the nesdev spec, but nothing
//! previously exercised the **full parse -> construct -> dispatch -> run-loop
//! integration** for the whole set. A panic hiding in a `BestEffort` mapper's
//! register decode, bank wiring, or per-tick hook (an unchecked index, a missing
//! default, a divide-by-zero on a degenerate bank count) would therefore only
//! surface when a user loaded a real cart on that board — never in CI.
//!
//! This sweep closes that gap. It is a **pure safety net**: it promotes nothing
//! (every id here stays `BestEffort`) and asserts nothing about accuracy — only
//! that constructing the mapper from a synthetic minimal iNES / NES 2.0 image
//! and running the emulator for ~60 frames never panics and always produces a
//! framebuffer of the expected shape. Per-mapper behavioural correctness remains
//! the job of the `rustynes-mappers` unit tests; this file guards the
//! integration boundary.
//!
//! ## Determinism & cost
//!
//! Each ROM is built in-process (no fixture files, no real dumps), the core is
//! seeded deterministically by `Nes::from_rom`, and the whole sweep runs
//! headless in a couple of seconds. There is no wall-clock, OS RNG, or thread
//! scheduling in the path.
//!
//! ## Data-driven by construction
//!
//! The target set is derived at runtime by querying the
//! [`rustynes_mappers::mapper_tier`] classifier — the single source of truth —
//! for every id in `0..=MAX_MAPPER_ID`, rather than hand-listing the ids. Any
//! future family promoted *into* (or out of) `BestEffort` is therefore swept (or
//! dropped) automatically the next time CI runs, with no edit here required.
#![cfg(feature = "test-roms")]
#![allow(clippy::doc_markdown)]

use rustynes_core::Nes;
use rustynes_core::rustynes_mappers::{MapperTier, mapper_tier};

mod common;
use common::boot_sentinel;

/// Upper bound (inclusive) of the iNES / NES 2.0 mapper-number space we probe
/// when enumerating the `BestEffort` set. The NES 2.0 mapper field is 12 bits,
/// so we scan the FULL space (0..=4095) — a future high-id BestEffort board is
/// then swept automatically with no silent gap, and the classifier scan stays
/// trivially cheap (a `const fn` match per id, ~4096 iterations in well under a
/// microsecond).
const MAX_MAPPER_ID: u16 = 4095;

/// Framebuffer geometry: RGBA8, 256x240 (see `Nes::framebuffer`).
const FRAMEBUFFER_LEN: usize = 256 * 240 * 4;

/// Frames to advance per mapper. ~60 frames (~1 s of emulated time) is enough
/// for a board to run its reset handler, take its first mapper-driven IRQ, and
/// exercise the bank registers the boot code touches, while staying fast.
const SWEEP_FRAMES: usize = 60;

/// Build a minimal iNES 1.0 / NES 2.0 ROM declaring `mapper` (with `submapper`),
/// `prg_banks_16k` 16 KiB PRG banks, and either `chr_banks_8k` 8 KiB CHR-ROM
/// banks or, when 0, CHR-RAM (the mapper allocates its own).
///
/// An **NES 2.0** header is emitted whenever the mapper number exceeds the 8-bit
/// iNES range (`> 255`) or a submapper is requested — those cases need the byte-8
/// mapper-MSB / submapper nibble that only NES 2.0 carries. Otherwise a plain
/// iNES 1.0 header is emitted.
///
/// Comparability with the sibling `v21_coverage_mappers.rs` synth: both take
/// their PRG payload from `common::boot_sentinel` (the per-4 KiB sentinel
/// routine and vectors), and for a plain iNES 1.0
/// image (mapper <= 255, no submapper) the two emit byte-identical ROMs. They
/// differ for NES 2.0 images: only this synth writes the mapper-MSB nibble in
/// byte 8 and the CHR-RAM shift in byte 11, because only this suite reaches
/// the high-id boards that need them.
///
/// The PRG image is filled so the CPU runs a known, observable program: every
/// 4 KiB block opens with `LDA #$A5 / STA $10 / JMP $C000` and ends with NMI /
/// RESET / IRQ vectors pointing at `$C000`. Writing the routine and vectors at
/// every 4 KiB boundary (the smallest PRG window any of these boards maps) is
/// what makes the fixture board-agnostic: whatever bank a board powers on with
/// at `$C000` and `$F000`, the CPU finds a real reset vector and the routine.
/// A single JMP loop was not enough to verify: a bank with zero vectors BRKs in
/// RAM forever and the framebuffer still looks fine, so the test also checks the routine's
/// zero-page sentinel (see `every_best_effort_mapper_boot_smokes`). Payload and
/// check both live in `common::boot_sentinel`, shared with
/// `v21_coverage_mappers.rs`.
fn synth_rom(mapper: u16, submapper: u8, prg_banks_16k: usize, chr_banks_8k: usize) -> Vec<u8> {
    let prg_size = prg_banks_16k * 16 * 1024;
    let chr_size = chr_banks_8k * 8 * 1024;
    let mut bytes = Vec::with_capacity(16 + prg_size + chr_size);

    // A high mapper id or a submapper forces the NES 2.0 header layout.
    let needs_nes2 = mapper > 0x00FF || submapper != 0;

    bytes.extend_from_slice(b"NES\x1A");
    bytes.push(u8::try_from(prg_banks_16k).unwrap()); // byte 4: PRG 16 KiB units (LSB).
    bytes.push(u8::try_from(chr_banks_8k).unwrap()); // byte 5: CHR 8 KiB units (LSB).

    let m_lo = (mapper & 0x0F) as u8;
    let m_mid = ((mapper >> 4) & 0x0F) as u8;
    let m_hi = ((mapper >> 8) & 0x0F) as u8;

    // byte 6: low mapper nibble in bits 4-7 + flags (vertical mirroring bit 0).
    bytes.push((m_lo << 4) | 0x01);
    // byte 7: middle mapper nibble in bits 4-7; NES 2.0 marker (bits 2-3 = 10 ->
    // 0x08) only when the high nibble / submapper is needed.
    let nes2_marker = if needs_nes2 { 0x08 } else { 0x00 };
    bytes.push((m_mid << 4) | nes2_marker);
    // byte 8: submapper (high nibble) + mapper MSB (low nibble). Zero for a
    // plain iNES 1.0 image.
    bytes.push((submapper << 4) | m_hi);
    // byte 9: PRG/CHR size MSB nibbles — 0 here (all our sizes fit the LSB).
    // byte 10: PRG-RAM shift — 0.
    // byte 11: CHR-RAM shift (NES 2.0). A CHR-RAM cart (`chr_banks_8k == 0`) with
    // a NES 2.0 header must declare its CHR-RAM size in the low nibble here —
    // size = 64 << shift — or `parse_header` reads 0 bytes of CHR-RAM and the
    // header is internally inconsistent. Declare 8 KiB (shift 7 -> 64 << 7 =
    // 8192) so the high-id CHR-RAM boards get a coherent cart. iNES 1.0 CHR-RAM
    // (no NES 2.0 marker) keeps the implicit 8 KiB, so leave byte 11 at 0 there.
    let chr_ram_shift: u8 = if needs_nes2 && chr_banks_8k == 0 {
        7
    } else {
        0
    };
    // bytes 9-15: MSB nibbles / PRG-RAM shift / region / etc. — 0 except the
    // CHR-RAM shift in byte 11 (index 2 of this seven-byte tail: 9,10,[11],…).
    bytes.extend_from_slice(&[0, 0, chr_ram_shift, 0, 0, 0, 0]);

    // PRG payload: the shared boot sentinel (`common::boot_sentinel`): the
    // routine at every 4 KiB block base and the tri-vector at every block end,
    // so whatever bank a board powers up with, the reset vector is real and
    // the post-boot check can prove the routine ran.
    bytes.extend_from_slice(&boot_sentinel::sentinel_prg(prg_size));

    // CHR-ROM (if any); when `chr_banks_8k == 0` the cart is CHR-RAM.
    bytes.extend(core::iter::repeat_n(0u8, chr_size));
    bytes
}

/// Enumerate every mapper id the classifier tags [`MapperTier::BestEffort`].
///
/// Queried live from [`mapper_tier`] so the sweep tracks the classifier without
/// a hand-maintained parallel list (Golden-Vector single-source discipline).
fn best_effort_ids() -> Vec<u16> {
    (0..=MAX_MAPPER_ID)
        .filter(|&id| mapper_tier(id, 0) == Some(MapperTier::BestEffort))
        .collect()
}

/// Uniform synthetic geometry that satisfies **every** `BestEffort` constructor.
///
/// 256 KiB PRG (16 x 16 KiB) is a multiple of the 4 KiB / 8 KiB / 16 KiB / 32 KiB
/// bank granularities the various boards validate against, and is large enough
/// that no board's outer-bank index degenerates. CHR defaults to CHR-**RAM**
/// (zero CHR-ROM banks): most `BestEffort` families fall back to an
/// internally-allocated CHR-RAM bank when the cart provides none.
///
/// A few families are the documented exception. The NTDEC boards **81** (Super
/// Gun) and **174** validate that the cart carries a non-zero multiple of 8 KiB
/// of CHR-**ROM** and honestly reject a CHR-RAM header with a typed
/// `RomError::InvalidConfig` (not a panic); **319** (HP-898F) and **59**
/// (BMC-T3H53) are CHR-ROM boards with no CHR-RAM fallback on their pages. They
/// are given 32 KiB of CHR-ROM so the sweep exercises their real boot path
/// instead of tripping that guard.
///
/// Two of them also get a PRG image scaled to what the board can address, so the
/// sweep stays inside the board's real bank windows: **319**'s PRG bank is three
/// bits (`A16 A15 A14`), so eight 16 KiB banks are all it can address, and
/// **59** powers on in NROM-256 with PRG banks 0/1 at `$8000`/`$C000`, so a
/// 32 KiB (2 x 16 KiB) image is its whole power-on window. **558** gets 8 x
/// 16 KiB (4 x 32 KiB) because its reset mode maps 32 KiB bank #3 at power-on;
/// `m558_yc0309.rs`'s `reset_boots_in_bank_three_and_the_vector_comes_from_it`
/// pins the same shape. The arms are not needed merely to reach a vector -- the
/// shared `common::boot_sentinel` fixture writes the tri-vector and the routine
/// at every 4 KiB block, so any 4 KiB-aligned window boots -- but they keep each
/// image honest about what its board can actually see. Any future family needing
/// a distinct shape gets a documented arm here rather than a silent skip.
///
/// **Mapper 108** (FDS-to-cartridge conversions) needs no distinct shape, and
/// that is checked rather than assumed: all four of its PCBs fix the last
/// 32 KiB of PRG at `$8000-$FFFF`, so the sentinel fixture's NMI / RESET / IRQ
/// vectors and the routine they reach are both inside the fixed tail. The iNES
/// 1.0 heuristic picks submapper 3 for this image (CHR-RAM, vertical), whose
/// `$8000-$FFFF` register is write-only, so the reset vector is read from the
/// fixed tail and boot proceeds. The module's
/// `the_reset_vector_always_comes_from_the_fixed_tail` test proves the vector's
/// bytes come from the fixed tail in every submapper, rather than relying on
/// this sweep's no-panic check.
fn synth_for(id: u16) -> Vec<u8> {
    match id {
        // NTDEC 81 / 174 and AVE NINA-08 487 require CHR-ROM (a non-zero
        // multiple of 8 KiB).
        // v3.8.0: 55, 106, 117, 171, 190, 262, 300, 332, 389 and 512 are
        // CHR-ROM boards too.
        55 | 81 | 106 | 117 | 171 | 174 | 190 | 262 | 300 | 332 | 389 | 487 | 512 => {
            synth_rom(id, 0, 16, 4)
        }
        // 304 (UNL-SMB2J) addresses 32 to 48 KiB of PRG and refuses more.
        304 => synth_rom(id, 0, 2, 0),
        // 59 (BMC-T3H53) is CHR-ROM only *and* powers on in NROM-256, with PRG
        // banks 0/1 at $8000/$C000, so 2 x 16 KiB is its whole power-on window.
        // 266 powers on in 32 KiB bank 0.
        59 | 266 => synth_rom(id, 0, 2, 4),
        // 558 (Yànchéng YC-03-09) boots in 32 KiB PRG bank #3 -- its mode
        // register clears bit 2 on reset, which holds PRG A15/A16 high. 8 x
        // 16 KiB (4 x 32 KiB) makes bank #3 the last bank, the shape
        // `m558_yc0309.rs`'s `reset_boots_in_bank_three_and_the_vector_
        // comes_from_it` pins.
        // 188, 287 and 516 power on inside the first 128 KiB, so that is the
        // image: the outer bank of the last two, and the internal ROM of 188,
        // whose 256 KiB image would be two ROMs.
        188 | 287 | 516 | 558 => synth_rom(id, 0, 8, 0),
        // HP-898F 319 is CHR-ROM only and addresses at most 8 x 16 KiB PRG; 331
        // powers on in the first 128 KiB.
        319 | 331 => synth_rom(id, 0, 8, 4),
        // 103, 125 and 522 map PRG-RAM at $C000, where the fixture usually
        // runs, so theirs runs in the fixed ROM at $E000.
        _ if entry_for(id) != boot_sentinel::DEFAULT_ENTRY => {
            let mut rom = synth_rom(id, 0, 16, 0);
            let prg = boot_sentinel::sentinel_prg_at(256 * 1024, entry_for(id));
            rom[16..16 + prg.len()].copy_from_slice(&prg);
            rom
        }
        _ => synth_rom(id, 0, 16, 0),
    }
}

/// Where the fixture routine runs on `id`: `$C000`, or `$E000` on the boards
/// with PRG-RAM at `$C000-$DFFF`.
const fn entry_for(id: u16) -> u16 {
    match id {
        103 | 125 | 522 => 0xE000,
        _ => boot_sentinel::DEFAULT_ENTRY,
    }
}

#[test]
fn best_effort_set_is_nonempty_and_matches_classifier() {
    let ids = best_effort_ids();
    assert!(
        !ids.is_empty(),
        "the classifier reports no BestEffort mappers — the sweep would be a no-op"
    );
    // Documents the current count so an accidental tier reshuffle (e.g. a
    // silent promotion that empties the tier) is caught. Update deliberately
    // when the BestEffort set legitimately changes. As of Fathom F3.1 the set
    // is the reference-ported long-tail boards that lack a cleanly-booting
    // redistributable dump (see `tier.rs`): the high-id NES 2.0 BMC/pirate
    // boards plus a handful of no-dump / jam-at-boot discrete boards.
    //
    // 26 -> 28 in v2.3.4: mapper 154 (NAMCOT-3453) and 243 (Sachen SA-020A).
    // Both have a staged dump that boots, but neither dump is redistributable,
    // so neither can be oracle-gated and both stay BestEffort.
    //
    // 28 -> 31 in v2.9.6 "Roster": 111 (GTROM) left for Curated, and 47, 121,
    // 191 and 194 arrived, whose NESdev pages give only Disch's notes or
    // "probably" masks. The submapper-level BestEffort variants (4.3 MC-ACC,
    // 91.1, 176.2) are not counted here: this sweep classifies submapper 0.
    //
    // 31 -> 26 in v3.2.0: 47, 121, 154, 191 and 243 moved to Curated under
    // D23 (a local dump with its record in `docs/compatibility.md` is
    // evidence). Then 26 -> 27: 230 arrived BestEffort (its page is Disch's
    // notes and its model chooses the power-on mode and the reset behaviour;
    // the maintainer's ruling, 2026-10-09). Every other v3.2.0 family is
    // Curated.
    //
    // Then 27 -> 28 in the unreleased mapper-319 change: HP-898F / KD-7/9-E is
    // a page-only board (chosen power-on state, an unspecified solder pad) with
    // no staged dump, so it stays BestEffort.
    //
    // 28 -> 29 in v3.7.2: 224 (Jncota KT-008 / AA6023) joined as a
    // doc-derived board with register-decode tests but no redistributable
    // fixture (and with the GNROM / "weird" / 64 MiB modes unmodelled).
    //
    // 29 -> 30 in v3.7.2: 216 (Bonza / Magic Jewelry II) arrived. NESdev
    // publishes no register map; the model is written from behavioural prose
    // in Unko whose open questions (write window, power-on select, reset)
    // the module documents and its tests pin.
    //
    // 30 -> 31 in v3.7.2: 222 (CTC-31 / *Dragon Ninja*) arrives BestEffort.
    // Its NESdev page defers to a reference emulator's source, so the model is
    // written from behavioural prose recorded in the Unko project, which
    // fixes the register set and the IRQ cadence but leaves the power-on banks,
    // the `$F000` write's effect and the counter's mid-frame behaviour to this
    // model; there is no redistributable fixture either. 222 needs no
    // `synth_for` arm: its reset vector sits in the fixed last 16 KiB, which
    // `synth_rom` already writes (pinned in the module by
    // `the_reset_vector_always_comes_from_the_fixed_tail`).
    //
    // 31 -> 36 across the five mappers of this batch: 59, BMC-T3H53
    // / BMC-D1038, is a page-only address-latched multicart with a jumper value
    // the page does not state and no staged dump; 196, the MRCM MMC3 clone,
    // gives no register masks of its own, and iNES 1.0 cannot name a
    // submapper, so its model runs the page's submapper-0 heuristic; 108, the
    // four FDS-to-cartridge PCBs, is page-only as well (the scan/heuristic
    // choice and the power-on registers are the model's); 558, Yànchéng
    // YC-03-09, is page-only and its 93C66 EEPROM protocol is undocumented, so
    // its save is not implemented; and 199 (Waixing FS309) arrived BestEffort
    // on the documented MMC3/RAM-window subset, its NESdev page omitting the
    // FS309-specific extra bank registers. The 256 KiB synthetic geometry and
    // CHR-RAM default suit 199, so no `synth_for` arm is needed: the MMC3 fixes
    // the last 8 KiB bank at $E000, which carries the reset vector, and the
    // board's CHR memory is RAM.
    //
    // 36 -> 37 in v3.7.4 (wave 2A): 552, the Taito X1-017 with its PRG bank
    // bits in wired order (`NES_2.0_Mapper_552`). Its fixed last 8 KiB bank
    // holds the reset vector, which `synth_rom` writes, so it needs no
    // `synth_for` arm.
    //
    // 37 -> 38: 183, the *Shui Guan Pipe* VRC4e clone with an 8 KiB PRG-ROM
    // window at `$6000` (`INES_Mapper_183`). The VRC4 fixes the last 8 KiB
    // bank at `$E000`, so the sentinel's vectors are reached without an arm.
    //
    // 38 -> 39: 487, AVE NINA-08 (`NES_2.0_Mapper_487`), a CHR-ROM board
    // that refuses a CHR-RAM image, so it gets the CHR-ROM arm in `synth_for`.
    //
    // 39 -> 40: 595, NES-4MROM-512 (`NES_2.0_Mapper_595`). The default 256
    // KiB CHR-RAM image suits it (the chip holds up to 512 KiB; CHR-ROM is
    // refused), and its fixed last 16 KiB at `$C000` carries the vectors.
    //
    // 40 -> 41 in v3.7.4 (wave 5): 682, Broke Studio's Rainbow
    // (`rainbow-net` `NES/mapper-doc.md`). Its reset table maps the first
    // 32 KiB at `$8000`, where the sentinel's vectors are, and a CHR-RAM
    // image is one of its documented configurations, so it needs no arm.
    //
    // 41 -> 61 in v3.8.0 (3.8-S3, batch A): twenty boards written from their
    // NESdev pages: 55, 103, 125, 144, 167, 190, 236, 265, 283, 285, 300, 302,
    // 304, 314, 329, 332, 346, 389, 521 and 522. Five are CHR-ROM boards,
    // 304 has a 48 KiB limit, and 103, 125 and 522 run the fixture at `$E000`
    // (`synth_for`); the default image suits the rest.
    //
    // 61 -> 84 (batch B): twenty-three more, the MMC3, VRC4 and MMC1 boards
    // first: 14, 27, 106, 117, 123, 126, 155, 168, 171, 187, 188, 198, 262,
    // 263, 264, 266, 287, 298, 331, 512, 516, 529 and 530.
    assert_eq!(
        ids.len(),
        84,
        "BestEffort family count changed to {} — if intentional, update this \
         assertion and docs/mappers.md; if not, a tier arm regressed",
        ids.len()
    );
}

/// The load-bearing sweep: construct and run every `BestEffort` mapper.
///
/// Each family is exercised under [`std::panic::catch_unwind`] so that (a) a
/// panic is attributed to the exact mapper id and (b) the sweep reports **all**
/// failing families in one run instead of stopping at the first. This is *not*
/// masking — a caught panic is recorded and the test still fails loudly at the
/// end with the aggregated list. A `BestEffort` mapper that panics on boot is a
/// real bug to fix in `rustynes-mappers` (or to convert into a clean typed
/// error), never something to paper over.
#[test]
fn every_best_effort_mapper_boot_smokes() {
    let ids = best_effort_ids();
    let mut failures: Vec<(u16, String)> = Vec::new();

    for id in ids {
        let rom = synth_for(id);
        // `AssertUnwindSafe`: the closure owns its `rom`/`Nes` locals and shares
        // nothing across the boundary, so no observer can witness a
        // half-mutated value after a caught unwind.
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            // Parse first so a header/geometry problem is a clean typed error,
            // not a panic. `parse` also proves the mapper number round-trips
            // through the header exactly as declared.
            let (cart, _mapper) = rustynes_core::rustynes_mappers::parse(&rom)
                .unwrap_or_else(|e| panic!("mapper {id}: parse failed: {e}"));
            assert_eq!(
                cart.mapper_id, id,
                "mapper {id}: header round-trip produced id {}",
                cart.mapper_id
            );

            let mut nes =
                Nes::from_rom(&rom).unwrap_or_else(|e| panic!("mapper {id}: boot failed: {e}"));
            for _ in 0..SWEEP_FRAMES {
                nes.run_frame();
            }
            assert_eq!(
                nes.framebuffer().len(),
                FRAMEBUFFER_LEN,
                "mapper {id}: framebuffer geometry wrong"
            );

            // Prove the fixture's reset vector actually ran, not merely that
            // nothing panicked: a bank with zero vectors (the bug this pins)
            // BRKs in RAM forever and never writes the sentinel. The check is the
            // one `v21_coverage_mappers.rs` makes, from `common::boot_sentinel`.
            boot_sentinel::assert_sentinel_ran_at(&mut nes, &format!("mapper {id}"), entry_for(id));
        }));

        if let Err(payload) = outcome {
            // Recover the panic message for the aggregate report.
            let msg = payload
                .downcast_ref::<&str>()
                .map(|s| (*s).to_string())
                .or_else(|| payload.downcast_ref::<String>().cloned())
                .unwrap_or_else(|| "<non-string panic payload>".to_string());
            failures.push((id, msg));
        }
    }

    assert!(
        failures.is_empty(),
        "{} BestEffort mapper(s) failed boot-smoke:\n{}",
        failures.len(),
        failures
            .iter()
            .map(|(id, msg)| format!("  - mapper {id}: {msg}"))
            .collect::<Vec<_>>()
            .join("\n")
    );
}
