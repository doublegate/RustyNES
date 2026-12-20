//! Mapper accuracy tiering (v1.2.0).
//!
//! `RustyNES` classifies every supported mapper family into one of three tiers.
//! The tier is an **honesty marker**, not a behavioural one: a mapper's runtime
//! behaviour is identical regardless of tier — the tier records only how much
//! external evidence backs its correctness, so accuracy claims stay precise as
//! the long-tail mapper set grows.
//!
//! - [`MapperTier::Core`] — the original spec-implemented families that are
//!   gated by the `AccuracyCoin` / commercial-ROM oracle suites.
//! - [`MapperTier::Curated`] — long-tail families added with concrete game
//!   demand plus a redistributable fixture or spec; register-decode unit-tested
//!   and boot-smoked (oracle-gated where a free fixture exists).
//! - [`MapperTier::BestEffort`] — long-tail families ported from reference
//!   emulators (`GeraNES` / `Mesen2`) that have no redistributable test fixture.
//!   The files with boards from `GeraNES` say so in their `Provenance:` headers
//!   and are GPL-3.0-only (ADR 0054); later batches name other sources.
//!   Register-decode unit-tested only, and **explicitly excluded** from the
//!   `AccuracyCoin` / oracle gate.
//!
//! The load-bearing invariant — *no `BestEffort` mapper may back a ROM in the
//! accuracy oracle corpus* — is enforced at the classifier level: `BestEffort`
//! is structurally never accuracy-gated, the three tier id-sets are disjoint,
//! and the byte-oracle corpus references only Core/Curated mappers by
//! construction. This [`mapper_tier`] classifier is the single source of truth.
//! See `docs/adr/0011-mapper-tiering.md`.

/// Accuracy-evidence tier for a supported mapper family. See the module docs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MapperTier {
    /// Original families, `AccuracyCoin` / oracle-gated.
    Core,
    /// Curated long-tail: demand + redistributable fixture/spec, unit + smoke tested.
    Curated,
    /// Best-effort long-tail: reference-ported, register-decode tested only,
    /// never part of the accuracy gate.
    BestEffort,
}

impl MapperTier {
    /// Human-readable tier name (for docs generation, UI badges, and logs).
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Core => "Core",
            Self::Curated => "Curated",
            Self::BestEffort => "BestEffort",
        }
    }

    /// Whether this tier is covered by the `AccuracyCoin` / commercial-ROM oracle
    /// gate. `Core` and `Curated` are; `BestEffort` is not.
    #[must_use]
    pub const fn is_accuracy_gated(self) -> bool {
        matches!(self, Self::Core | Self::Curated)
    }
}

/// Classify a mapper family by its iNES id and NES 2.0 submapper into a
/// [`MapperTier`].
///
/// Returns `None` for any id that [`crate::parse`] does not support — the two
/// sets are kept in lockstep, so a supported mapper always has a tier and an
/// unsupported one never does.
///
/// The submapper argument was reserved from the start for the case where one
/// variant of a family carries less evidence than the family as a whole.
/// **Mapper 176 submapper 2 is the first family to use it** (v2.3.4): the 8025's
/// submappers are documented as mutually incompatible boards, and WAIXING-FS005
/// is a distinct board whose evidence is its own — see the match arm below.
#[must_use]
pub const fn mapper_tier(id: u16, submapper: u8) -> Option<MapperTier> {
    // --- Per-submapper overrides, applied before the family classification.
    //
    // Mapper 176 submapper 2 (WAIXING-FS005/FS006) is NOT the FK23C the rest of
    // the family is oracle-gated on; it is a separate board added in v2.3.4. Of
    // its three known dumps two boot correctly and one renders no tiles, so it
    // has register-decode unit tests but no clean oracle across its own corpus.
    // Claiming the family's `Curated` for it would assert evidence that does not
    // exist, which is precisely what the tiering is here to prevent.
    if id == 176 && submapper == 2 {
        return Some(MapperTier::BestEffort);
    }
    // v2.9.6 "Roster": mapper 12 submapper 1 is the Magic Card 4M disk
    // extraction, a different device that `parse` does not support.
    if id == 12 && submapper != 0 {
        return None;
    }
    // Mapper 4 submapper 3, Acclaim's MC-ACC. v2.9.6 wrote it BestEffort: the
    // falling-edge /8 counter is on the MMC3 page, but the prescaler reset and
    // phase come from a forum measurement (`m004_mmc3.rs`, `Mmc3Variant::McAcc`).
    // v2.9.7 promoted it to Curated on real games. Six Acclaim titles with NES
    // 2.0 submapper-3 headers boot cleanly, and four of them (Alien 3,
    // Terminator 2, The Incredible Crash Dummies, WWF King of the Ring) draw
    // their status bars and title cards only under this model; forced to
    // standard MMC3 they corrupt. That needed the PPU's v2.9.7 A12 fix: before
    // it, the /8 was fed one edge per line instead of eight, and those four were
    // broken. Curated, not the family's Core: no AccuracyCoin-level oracle
    // covers it.
    if id == 4 && submapper == 3 {
        return Some(MapperTier::Curated);
    }
    // Mapper 91 submapper 1's M2 IRQ is described without saying when it
    // asserts (`m091_jy_sf3.rs`), so it carries less evidence than
    // submapper 0.
    if id == 91 && submapper == 1 {
        return Some(MapperTier::BestEffort);
    }
    // Mapper 1 submapper 7 is the KS-7058 (v3.8.0), as 171 is: one local dump.
    if id == 1 && submapper == 7 {
        return Some(MapperTier::BestEffort);
    }
    match id {
        // --- Tier 0 / Core: the original 51 families (AccuracyCoin/oracle-gated).
        0 | 1 | 2 | 3 | 4 | 5 | 7 | 9 | 10 | 11 | 13 | 16 | 18 | 19 | 21 | 22 | 23 | 24 | 25
        | 26 | 32 | 33 | 34 | 48 | 64 | 65 | 66 | 67 | 68 | 69 | 70 | 71 | 73 | 75 | 78 | 80
        | 82 | 85 | 87 | 88 | 89 | 93 | 99 | 118 | 119 | 151 | 152 | 159 | 184 | 206 | 210 => {
            Some(MapperTier::Core)
        }

        // --- Tier 1 / Curated: discrete-logic long-tail boards + the
        // v2.1.0 "Fathom" F3 promotion batch (86 previously-BestEffort families
        // with a cleanly-booting staged commercial-ROM dump — 57 already-staged +
        // 29 sourced from GoodNES v3.23b — wired into a byte-identity boot-snapshot
        // oracle in `external_extended.rs`; ADR 0011). Each is register-decode
        // unit-tested AND oracle-gated.
        15 | 28 | 30 | 31 | 35 | 36 | 38 | 40 | 41 | 42 | 44 | 46 | 49 | 51 | 52 | 56 | 57 | 58
        | 60 | 61 | 62 | 63 | 72 | 76 | 77 | 79 | 86 | 90 | 92 | 94 | 95 | 96 | 97 | 101 | 107
        | 112 | 113 | 115 | 120 | 132 | 133 | 134 | 136 | 137 | 138 | 139 | 140 | 141 | 142
        | 143 | 145 | 146 | 147 | 148 | 149 | 150 | 156 | 162 | 164 | 176 | 177 | 178 | 180
        | 185 | 189 | 193 | 200 | 201 | 202 | 203 | 204 | 205 | 209 | 211 | 212 | 213 | 214
        | 218 | 221 | 225 | 226 | 227 | 229 | 231 | 232 | 233 | 234 | 240 | 241 | 242 | 244
        | 245 | 246 | 250 | 253 => Some(MapperTier::Curated),

        // --- v2.9.6 "Roster": families written from a NESdev page that gives
        // exact register masks (ADR 0011's "precise decode spec"), each with
        // register-decode unit tests and a synthetic boot fixture, plus
        // GTROM (111), promoted from BestEffort once the board matched its
        // page (register window, bonus RAM, self-flashing) and a CC0 fixture
        // pinned it. None has a redistributable commercial ROM.
        //
        // v3.2.0 adds 157, the Datach Joint ROM System, written from
        // `INES_Mapper_157` (an LZ93D50 variant in m016) with the barcode
        // reader in `datach_barcode.rs`. Curated on the D23 record: six
        // staged dumps boot to their title screens and three accept a
        // scanned code (`docs/compatibility.md`).
        12 | 37 | 45 | 74 | 83 | 91 | 105 | 111 | 153 | 157 | 163 | 192 | 195 | 228 | 249
        // --- v3.2.0 D23 promotions (`T-CURATED-EVIDENCE`): a local dump counts
        // as Curated evidence when the record names the title, its hash, the
        // frames and a committed screenshot (`docs/compatibility.md`, "Curated
        // evidence from local dumps"). Each boots to a correct picture in the
        // byte-identity coverage harness:
        //   47: Super Spike V'Ball's menu, AND (`extended_m47_...`) Nintendo
        //       World Cup's team select, reached through the block register
        //       its page says is writable only with PRG-RAM enabled;
        //   121: Ultimate Mortal Kombat 3 in a fight, four other titles;
        //   154: Devil Man (Japan), its opening cutscene;
        //   191: Mighty Final Fight's cutscene with its CHR-RAM font;
        //   243: Honey Peach, the one game NESdev lists for the SA-020A (the
        //       Sachen titles GoodNES headers as 243 are SA-015 games, mapper
        //       150, and are not evidence for this board).
        // The v2.9.6 rule capped a page of only Disch's notes, or of masks
        // marked "probably", at BestEffort. The maintainer's ruling for
        // v3.2.0 (2026-10-09): such a family is Curated on a D23 record when
        // every behaviour its page leaves unstated was either not needed or
        // settled by the dump's boot visibly rejecting the alternative (47,
        // 121, 191; 165 below, whose three choices the screens settled).
        // Where the model chose an unstated behaviour no boot tested against
        // an alternative, a correct boot cannot tell a right choice from a
        // lucky one, and the family stays BestEffort (230, below). ADR 0011's
        // v3.2.0 amendment.
        | 47 | 121 | 154 | 191 | 243 => {
            Some(MapperTier::Curated)
        }

        // --- v3.2.0: MMC3-derived boards written from their NESdev pages
        // (`mmc3_boards_ext.rs`), each Curated on a D23 record in
        // `docs/compatibility.md`: a local dump that boots to its title, named
        // by title and `Nes::rom_sha256`, pinned by a boot snapshot in
        // `external_extended.rs` and a committed screenshot. 182 is a
        // duplicate of 114 (the 114 page) and shares its model; 116 (SOMARI-P,
        // three simulated chips) is in `m116_somari.rs`. A separate arm
        // so each release's batch keeps its own rationale beside its ids.
        #[allow(clippy::match_same_arms)]
        114 | 116 | 165 | 182 | 197 | 215 => Some(MapperTier::Curated),

        // --- v3.2.0: families written from a NESdev page with exact register
        // masks, each also booted on a local dump recorded with its title,
        // header-excluded hash, frames and a committed screenshot (D23,
        // `docs/compatibility.md`). A separate arm so each release's batch
        // reads as one list; the bodies match on purpose.
        #[allow(clippy::match_same_arms)]
        6 | 8 | 17 | 158 | 172 | 173 | 207 | 235 | 252 => Some(MapperTier::Curated),

        // --- Tier 2 / BestEffort: the reference-ported long-tail families
        // that lack a *cleanly-booting* redistributable ROM dump (so they cannot
        // be honestly oracle-gated and stay register-decode + save-state
        // unit-tested only). After the v2.1.0 "Fathom" F3 sweep promoted the 86
        // families with a booting staged/GoodNES dump, these are what is left:
        // the NES 2.0 high-id boards
        // (268/286/289/290/299/301/303/305/306/312/320/336/348/349/366/513 —
        // GoodNES v3.23b predates NES 2.0 headers, so no dump decodes to these
        // ids); 8 boards with no matching cart in the collection (29 Sealie
        // RET-CUFROM, 39 Subor BNROM, 81 NTDEC Super Gun, 104 Golden Five,
        // 174 multicart, 179 Hengedianzi, 238 MMC3+$4020-security, 261 BMC); and
        // 50, whose ONLY available dump (SMB2j FDS-conversion) halts ~18 frames
        // in — a jammed boot is not honest Curated oracle evidence. NOT
        // accuracy-gated (ADR 0011). 111 GTROM left this list in v2.9.6.
        //
        // v2.3.4 adds 154 (NAMCOT-3453) and 243 (Sachen SA-020A). Both became
        // visible only once the coverage harness started applying the per-game
        // database, which is what routes `Devil Man` from its m88 header to 154
        // and the Sachen 74LS374N set from m150 to 243. Their dumps are staged
        // but not redistributable, so neither can be honestly oracle-gated.
        // v3.2.0: both moved to Curated under D23 (above).
        29 | 39 | 50 | 81 | 104 | 174 | 179 | 238 | 261 | 268 | 286 | 289 | 290 | 299 | 301
        | 303 | 305 | 306 | 312 | 320 | 336 | 348 | 349 | 366 | 513
        // --- v2.9.6 "Roster" BestEffort: pages that give only Disch's notes
        // (194; 47 and 191 until v3.2.0) or register masks marked "probably"
        // (121 until v3.2.0).
        | 194
        // --- v3.7.2: 59 (BMC-T3H53 / BMC-D1038) latches the write address;
        // its page gives a complete register table but no dump is staged, and
        // the jumper value is a board input the page does not state.
        | 59
        // --- v3.7.2: 108 (FDS-to-cartridge conversions) is a page-only family
        // with four PCBs, an iNES 1.0 path that runs the page's own
        // disambiguation heuristic, and no staged dump.
        | 108
        // --- v3.7.2 BestEffort: 558 (Yànchéng YC-03-09 / Wàixīng-compatible)
        // is a page-only board. v3.7.4 (`T-BESTEFFORT-217-BOARDS`) models the
        // Yànchéng board's 93C66 from the page's ports plus the part's
        // datasheet (`eeprom_93c66.rs`), with its write timing collapsed and
        // its undriven-DO level chosen; the page's `$5300` diagram still
        // disagrees with its prose, and no dump of either variant is staged.
        | 558
        // --- v3.7.x: 319 (HP-898F / KD-7/9-E) is a page-only board with a
        // chosen power-on state and a solder pad whose effect the page does
        // not describe; no dump is staged.
        | 319
        // --- v3.2.0 BestEffort: 230 (reset-switched 22-in-1). Its page is
        // Disch's notes and does not say which mode the board powers on in
        // or what a console reset does to its register; the model chooses
        // both, so its correct boot is not Curated evidence (maintainer's
        // ruling, 2026-10-09; see the D23 arm above).
        //
        // --- v3.7.2 BestEffort: 196 (MRCM MMC3 clone). The 196 page gives
        // the submapper table but no register masks of its own, and the
        // variant for any given dump is unknown without an NES 2.0 header
        // (iNES 1.0 has no submapper field), so the model runs the page's
        // submapper-0 heuristic ("the MMC3's A0 input is (A1 or A2 or A3) and
        // not A0; normal PRG until $6000-$7FFF is written, then 189-style").
        // That is a documented approximation, not the board any one dump
        // runs on, so the family is register-decode tested only and stays out
        // of the accuracy gate (`m196_mrcm.rs`, module docs).
        //
        // --- v3.7.2 BestEffort: 199 (Waixing FS309). Its NESdev page is a
        // stub pointing at 176/TNROM and documents only the MMC3 subset, the
        // 12 KiB `$5000-$7FFF` window inside 32 KiB battery PRG-RAM and
        // unbanked CHR-RAM; the FS309-specific extra bank registers are
        // missing. The documented subset is implemented and unit-tested
        // (`m199_fs309.rs`), but a page with a known documentation gap cannot
        // back an accuracy claim, and the missing registers are not guessed
        // from another emulator. No redistributable dump is staged either.
        | 230 | 196 | 199
        // --- v3.7.2: 224 (Jncota KT-008 / AA6023). Written from the NESdev
        // mapper-224 stub and its NES 2.0 mapper 268 page, register-decode
        // unit-tested, but no redistributable dump is in the tree and the
        // GNROM / "weird" / 64 MiB modes are deliberately unmodelled, so it
        // cannot be honestly oracle-gated. BestEffort under ADR 0011.
        | 224
        // --- v3.7.2 BestEffort: 216 (Bonza / Magic Jewelry II). NESdev has no
        // register map for it; the model is written from behavioural prose
        // (Unko's `docs/mapper-audit.md`, lineage disclosed in §3) whose write window,
        // power-on select and reset behaviour the prose leaves open. Those
        // choices are pinned by unit tests but were never tested against an
        // alternative, so the boot is not Curated evidence (ADR 0011).
        | 216
        // --- v3.7.2 BestEffort: 222 (CTC-31, *Dragon Ninja*). Its NESdev
        // page defers entirely to a reference emulator's source, which the
        // firewall forbids; the model is written from behavioural prose
        // recorded in the Unko project (`m222_ctc31.rs`; lineage disclosed in
        // §3 of docs/originality-and-provenance.md), which fixes the
        // register set and the IRQ cadence but leaves the power-on banks and
        // the counter's mid-frame placement to this model. No redistributable
        // fixture either, so it cannot be gated.
        | 222
        // --- v3.7.4 BestEffort (wave 2A), each written from its NESdev page
        // in the local mirror with no accuracy gate behind it. 552 (Taito
        // X1-017, wired PRG bit order): the 82 model with `[xxAB CDxx]`
        // reversed; no 552 dump is staged, and 82's own dumps are what is
        // gated (Core).
        | 552
        // 183 (*Shui Guan Pipe*): the VRC4 wired `VRC4e` plus the page's
        // address-banked `$6000` PRG-ROM window; the one local dump boots,
        // but a page-only board with model-chosen power-on and reset
        // behaviour is not accuracy evidence.
        | 183
        // 487 (AVE NINA-08): NINA-03 and Color Dreams inner formats under an
        // outer `$4180` register; the cartridge was never released and no
        // dump is staged.
        | 487
        // 595 (NES-4MROM-512): a five-bit shift register and mapper 30's
        // flash model; page-only, no dump staged.
        | 595
        // --- v3.7.4 BestEffort (wave 5, MP-8 / MD-1). 682 (Broke Studio's
        // Rainbow): written from `rainbow-net`'s `NES/mapper-doc.md` alone,
        // a document that contradicts itself on the scanline-IRQ pending flag
        // and states no licence; no test ROM exists, the Wi-Fi chip is a
        // stub, and the one local dump (*Super Tilt Bro.*) is a boot check,
        // not accuracy evidence.
        | 682
        // --- v3.8.0 BestEffort (3.8-S3, batch A): twenty boards, each written
        // from its NESdev page in the local mirror (the module's docs name the
        // page and list the choices it leaves open). Local dumps of all of them
        // draw a correct picture, which is a boot check: none has a
        // redistributable fixture, a D23 record or an accuracy gate. 144 is
        // mapper 11 with a resistor on CPU D0. 285 read two sentences of its
        // page against a dump, and 304's IRQ length is one the page itself
        // attributes to an emulator.
        | 14 | 27 | 55 | 103 | 106 | 117 | 123 | 125 | 126 | 144 | 155 | 167 | 168 | 171 | 187
        | 188 | 190 | 198 | 236 | 262 | 263 | 264 | 265 | 266 | 283 | 285 | 287 | 298 | 300 | 302
        | 304 | 314 | 329 | 331 | 332 | 346 | 389 | 512 | 516 | 521 | 522 | 529 | 530 => {
            Some(MapperTier::BestEffort)
        }

        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The first `mapper_tier` branch that depends on the submapper. Nothing
    /// else fails if the early return is dropped during a later edit of the
    /// match arms, so pin both halves: the variant is downgraded, the family is
    /// not.
    #[test]
    fn m176_submapper_2_is_best_effort_but_the_family_stays_curated() {
        assert_eq!(mapper_tier(176, 2), Some(MapperTier::BestEffort));
        assert!(!mapper_tier(176, 2).unwrap().is_accuracy_gated());
        for sub in [0u8, 1, 3, 255] {
            assert_eq!(
                mapper_tier(176, sub),
                Some(MapperTier::Curated),
                "submapper {sub} must keep the family tier"
            );
        }
    }

    /// 154 and 243 landed in v2.3.4 and must be classified, or `parse` supports
    /// a mapper the tier table does not know -- the invariant this module exists
    /// to hold. `BestEffort` until v3.2.0, `Curated` since (D23).
    #[test]
    fn v234_additions_are_classified() {
        for id in [154u16, 243] {
            assert_eq!(mapper_tier(id, 0), Some(MapperTier::Curated), "mapper {id}");
        }
    }

    /// The 51 Core (Tier-0) families that shipped before v1.2.0. This list is
    /// the contract: every id here must classify as `Core`, and the count must
    /// stay at 51 until the curated/best-effort batches deliberately extend it.
    const CORE_IDS: &[u16] = &[
        0, 1, 2, 3, 4, 5, 7, 9, 10, 11, 13, 16, 18, 19, 21, 22, 23, 24, 25, 26, 32, 33, 34, 48, 64,
        65, 66, 67, 68, 69, 70, 71, 73, 75, 78, 80, 82, 85, 87, 88, 89, 93, 99, 118, 119, 151, 152,
        159, 184, 206, 210,
    ];

    #[test]
    fn all_core_ids_classify_as_core() {
        for &id in CORE_IDS {
            assert_eq!(
                mapper_tier(id, 0),
                Some(MapperTier::Core),
                "mapper {id} should be Tier-0 Core"
            );
        }
    }

    #[test]
    fn core_family_count_is_fifty_one() {
        assert_eq!(
            CORE_IDS.len(),
            51,
            "the Core tier is the original 51 families"
        );
    }

    /// The v1.2.0 curated (Tier-1) discrete-logic batch. Must stay in
    /// lockstep with the `parse()` match arms for those ids.
    const CURATED_IDS: &[u16] = &[
        15, 28, 30, 31, 35, 36, 38, 40, 41, 42, 44, 46, 49, 51, 52, 56, 57, 58, 60, 61, 62, 63, 72,
        76, 77, 79, 86, 90, 92, 94, 95, 96, 97, 101, 107, 112, 113, 115, 120, 132, 133, 134, 136,
        137, 138, 139, 140, 141, 142, 143, 145, 146, 147, 148, 149, 150, 156, 162, 164, 176, 177,
        178, 180, 185, 189, 193, 200, 201, 202, 203, 204, 205, 209, 211, 212, 213, 214, 218, 221,
        225, 226, 227, 229, 231, 232, 233, 234, 240, 241, 242, 244, 245, 246, 250, 253,
        // v2.9.6 "Roster".
        12, 37, 45, 74, 83, 91, 105, 111, 153, 163, 192, 195, 228, 249,
        // v3.2.0: the Datach (new), the D23 promotions, and the new boards in
        // `mmc3_boards_ext.rs` / `m116_somari.rs`.
        157, 47, 121, 154, 191, 243, 114, 116, 165, 182, 197, 215,
        // v3.2.0: FFE, TXC, Tengen, Taito, Waixing and two multicarts.
        6, 8, 17, 158, 172, 173, 207, 235, 252,
    ];

    #[test]
    fn all_curated_ids_classify_as_curated() {
        for &id in CURATED_IDS {
            assert_eq!(
                mapper_tier(id, 0),
                Some(MapperTier::Curated),
                "mapper {id} should be Tier-1 Curated"
            );
        }
    }

    /// The best-effort (Tier-2) sweeps: the v1.2.0 discrete / Sachen /
    /// multicart batches, the v1.3.0 "Bedrock" Workstream D1 batch, the
    /// v1.4.0 "Fidelity" Workstream G batch, the v1.5.0 "Lens" Workstream F
    /// batch, the v1.6.0 "Studio" J.Y. Company ASIC (90/209/211 + the 35
    /// sibling), the v1.6.0 "Studio" Workstream E batch (MMC3-clones, Sachen
    /// 8259 A/B/C, discrete multicarts), the v1.7.0 "Forge" Workstream G1
    /// reusable-ASIC BMC/pirate batch (FK23C, COOLBOY/MINDKIDS, Sachen
    /// 9602/3011, Waixing 164/253/286, Kaiser 56/142/303/305/306/312, and BMC
    /// multicarts 261/289/320/336/349), and the v1.8.9 "Backlog" beta.6
    /// NTDEC/TXC/BMC multicart batch (193/204/221/299).
    const BEST_EFFORT_IDS: &[u16] = &[
        29, 39, 50, 81, 104, 108, 174, 179, 238, 261, 268, 286, 289, 290, 299, 301, 303, 305, 306,
        312, 319, 320, 336, 348, 349, 366,
        513, // v2.9.6 "Roster" (47, 121, 191 Curated since v3.2.0):
        194, // v3.2.0: notes-only with chosen behaviour.
        59,  // v3.7.2: address-latched BMC-T3H53 / BMC-D1038, no staged dump.
        558, // v3.7.2: page-only; v3.7.4 adds the 93C66 from its datasheet, no dump.
        230, // v3.2.0: reset-switched 22-in-1.
        // v3.7.2: the MRCM MMC3 clone (submapper-0 heuristic; see the
        // classifier arm above and `m196_mrcm.rs`).
        // v3.7.2: 199 — NESdev stub; the FS309 extra registers are undocumented.
        196, 199, 224, // 224 = Jncota KT-008 (AA6023); see the classifier arm.
        216, // v3.7.2: no published register map; documented behavioural prose.
        // v3.7.2: 222 (CTC-31), documented behavioural prose only — the page is
        // a reference-emulator pointer and the model chooses what the prose
        // leaves open.
        222, 552, // v3.7.4: X1-017 in wired PRG order; page-only, no 552 dump.
        183, // v3.7.4: VRC4e clone + $6000 PRG-ROM window (Shui Guan Pipe).
        487, // v3.7.4: AVE NINA-08, page-only (unreleased cartridge).
        595, // v3.7.4: NES-4MROM-512, shift-register banking + UNROM 512 flash.
        682, // v3.7.4: Rainbow, from rainbow-net's mapper-doc.md; Wi-Fi stubbed.
        // v3.8.0 (3.8-S3, batch A): page-written boards, booted on local dumps.
        14, 27, 55, 103, 106, 117, 123, 125, 126, 144, 155, 167, 168, 171, 187, 188, 190, 198, 236,
        262, 263, 264, 265, 266, 283, 285, 287, 298, 300, 302, 304, 314, 329, 331, 332, 346, 389,
        512, 516, 521, 522, 529, 530,
    ];

    #[test]
    fn all_best_effort_ids_classify_as_best_effort() {
        for &id in BEST_EFFORT_IDS {
            assert_eq!(
                mapper_tier(id, 0),
                Some(MapperTier::BestEffort),
                "mapper {id} should be Tier-2 BestEffort"
            );
        }
    }

    #[test]
    fn best_effort_is_not_accuracy_gated() {
        for &id in BEST_EFFORT_IDS {
            assert!(
                !mapper_tier(id, 0).unwrap().is_accuracy_gated(),
                "BestEffort mapper {id} must not be accuracy-gated"
            );
        }
    }

    #[test]
    fn tiers_are_pairwise_disjoint() {
        // No mapper id may appear in more than one tier — a copy-paste guard for
        // the three classifier arms.
        for &id in CURATED_IDS {
            assert!(!CORE_IDS.contains(&id), "id {id} in both Core and Curated");
            assert!(
                !BEST_EFFORT_IDS.contains(&id),
                "id {id} in both Curated and BestEffort"
            );
        }
        for &id in BEST_EFFORT_IDS {
            assert!(
                !CORE_IDS.contains(&id),
                "id {id} in both Core and BestEffort"
            );
        }
    }

    /// v2.9.6: the per-submapper verdicts. Mapper 12 submapper 1 is not
    /// supported at all; mapper 91 submapper 1 carries less evidence.
    #[test]
    fn roster_submapper_overrides() {
        assert_eq!(mapper_tier(12, 0), Some(MapperTier::Curated));
        assert_eq!(mapper_tier(12, 1), None);
        assert_eq!(mapper_tier(91, 0), Some(MapperTier::Curated));
        assert_eq!(mapper_tier(91, 1), Some(MapperTier::BestEffort));
        assert_eq!(
            mapper_tier(4, 3),
            Some(MapperTier::Curated),
            "MC-ACC, v2.9.7"
        );
        assert_eq!(mapper_tier(4, 1), Some(MapperTier::Core), "MMC6");
    }

    #[test]
    fn unsupported_id_has_no_tier() {
        // A representative unsupported id; mapper 255 is not implemented.
        assert_eq!(mapper_tier(255, 0), None);
    }

    #[test]
    fn core_tier_is_accuracy_gated() {
        assert!(MapperTier::Core.is_accuracy_gated());
        assert!(MapperTier::Curated.is_accuracy_gated());
        assert!(!MapperTier::BestEffort.is_accuracy_gated());
    }
}
