// SPDX-License-Identifier: GPL-3.0-only
//
// Provenance: attributed on uncertainty to GeraNES (GPL-3.0-only): the menu icons (`withMenuIcon`, `FontAwesomeIcons.h`); until v2.3.0 (`be4fbef0`) the comments below named its source files and identifiers, and that wording is restored beside the present one. This is why the file is GPL-3.0-only (maintainer's decision, 2026-12-19, ADR 0055). See docs/originality-and-provenance.md (Section 1)
// and NOTICE for the derivation record.

//! `FontAwesome` menu icons (v1.2.0 Workstream H3).
//!
//! Adds Font Awesome 6 Free **Solid** glyphs in front of the menu-bar labels,
//! following the common icon-before-each-menu-item convention (as the `GeraNES`
//! reference emulator also does). This is a pure cosmetic layer: the glyphs are font codepoints
//! prepended to existing labels, so if the font fails to register the labels
//! still render as plain text (egui falls back to the proportional font for any
//! glyph the icon font lacks) — it never crashes.
//!
//! Restored 2026-12-19 (v3.8.0): until v2.3.0 (`be4fbef0`) the first sentence read "mirroring the `GeraNES`
//! `withMenuIcon` model (an icon before each top menu and its items)".
//!
//! ## Font asset
//!
//! The icon font is `assets/fonts/fa-solid-900.ttf` (Font Awesome 6 Free Solid
//! v6.5.2), embedded at build time via [`include_bytes!`]. Font Awesome Free's
//! desktop font files are licensed **SIL OFL-1.1** (see
//! `assets/fonts/LICENSE-FontAwesome.txt`); `deny.toml` already allows OFL-1.1.
//!
//! The full `.ttf` is ~410 KiB raw but is overwhelmingly composed of glyph
//! outlines we never reference; it compresses well and, measured against the
//! wasm deploy size-budget gate (`scripts/wasm_size_budget.sh`), fits inside the
//! 5 MiB budget on the browser build too — so the **same full font** ships on
//! native and both wasm flavours (no per-target subsetting needed). Should that
//! ever change, only [`FA_SOLID_TTF`] would become `cfg(target_arch = "wasm32")`
//! -gated to a trimmed subset; the glyph constants below are target-independent.
//!
//! ## Registering with egui
//!
//! [`install`] is called once after the egui [`egui::Context`] is created (in
//! `DebuggerOverlay::new`). It appends the font under a named family and wires
//! it as the **last** fallback for both the proportional and monospace families
//! so the regular UI text is unaffected and only the (private-use-area) icon
//! codepoints resolve to it.

/// Font Awesome 6 Free Solid (v6.5.2), embedded at build time.
///
/// OFL-1.1; license text ships alongside in
/// `assets/fonts/LICENSE-FontAwesome.txt`.
pub const FA_SOLID_TTF: &[u8] = include_bytes!("../assets/fonts/fa-solid-900.ttf");

/// The egui font-family key under which the icon font is registered.
const FA_FAMILY: &str = "fa-solid";

/// Font Awesome 6 Free **Solid** glyph codepoints used by the menu bar.
///
/// Each is the Unicode scalar value of a FA Solid icon (the same well-known FA
/// glyphs the `GeraNES` reference emulator uses for its menus). They live in the Unicode Private Use Area, so
/// they never collide with real text and degrade to a missing-glyph box (or
/// nothing) if the font is unavailable.
///
/// Restored 2026-12-19 (v3.8.0): until v2.3.0 (`be4fbef0`) this read "the same glyphs `GeraNES` uses in
/// `FontAwesomeIcons.h`".
pub mod glyph {
    /// `file` — top-level File menu.
    pub const FILE: char = '\u{f15b}';
    /// `folder-open` — Open ROM / Import / recent entries.
    pub const FOLDER_OPEN: char = '\u{f07c}';
    /// `folder` — folder-based actions (Open Recent submenu).
    pub const FOLDER: char = '\u{f07b}';
    /// `clock-rotate-left` — Open Recent / history.
    pub const CLOCK_ROTATE_LEFT: char = '\u{f1da}';
    /// `floppy-disk` — save state / save-slot actions.
    pub const FLOPPY_DISK: char = '\u{f0c7}';
    /// `barcode` — v3.2.0, the Datach barcode reader's "Scan Barcode..." item.
    pub const BARCODE: char = '\u{f02a}';
    /// `download` — load state / import.
    pub const DOWNLOAD: char = '\u{f019}';
    /// `camera`-like image; FA Solid `image` glyph for screenshots.
    pub const IMAGE: char = '\u{f03e}';
    /// `clipboard` — copy / logs / event viewer.
    pub const CLIPBOARD: char = '\u{f328}';
    /// `right-from-bracket` — Quit / exit.
    pub const RIGHT_FROM_BRACKET: char = '\u{f2f5}';
    /// `calculator` — top-level Emulation menu.
    pub const CALCULATOR: char = '\u{f1ec}';
    /// `pause` — pause/resume.
    pub const PAUSE: char = '\u{f04c}';
    /// `rotate-right` — reset / power-cycle.
    pub const ROTATE_RIGHT: char = '\u{f2f9}';
    /// `play` — frame advance / fast-forward / play.
    pub const PLAY: char = '\u{f04b}';
    /// `forward-step` — single-step / frame advance (v1.5.0 I2).
    pub const FORWARD_STEP: char = '\u{f051}';
    /// `forward-fast` — fast forward (v1.5.0 I2).
    pub const FORWARD_FAST: char = '\u{f050}';
    /// `stop` — stop recording / stop playback.
    pub const STOP: char = '\u{f04d}';
    /// `forward`/sliders — run-ahead & speed sliders.
    pub const SLIDERS: char = '\u{f1de}';
    /// `globe` — region.
    pub const GLOBE: char = '\u{f0ac}';
    /// `coins`-like; FA Solid `circle-dollar`/coin for Vs. insert-coin.
    pub const COINS: char = '\u{f51e}';
    /// `wrench` — top-level Tools menu.
    pub const WRENCH: char = '\u{f0ad}';
    /// `wand-magic-sparkles` — cheats / improvements.
    pub const WAND_MAGIC_SPARKLES: char = '\u{e2ca}';
    /// `video` — TAS movies / replay.
    pub const VIDEO: char = '\u{f03d}';
    /// `wifi` — netplay.
    pub const WIFI: char = '\u{f1eb}';
    /// `trophy`-like; FA Solid `trophy` for `RetroAchievements`.
    pub const TROPHY: char = '\u{f091}';
    /// `gauge`/chart — performance monitor.
    pub const GAUGE: char = '\u{f624}';
    /// `gamepad` — input display / input section.
    pub const GAMEPAD: char = '\u{f11b}';
    /// `database` — ROM database.
    pub const DATABASE: char = '\u{f1c0}';
    /// `puzzle-piece` — Mod / HD-pack menu.
    pub const PUZZLE_PIECE: char = '\u{f12e}';
    /// `magnifying-glass-plus` — HD-pack pixel inspector (v1.5.0 A4).
    ///
    /// Deliberately NOT `magnifying-glass` (U+F002): egui's default proportional
    /// font (`Ubuntu-Light`) maps U+F002 to its `fl` ligature in the Private Use
    /// Area, and the FA font is only the *trailing* fallback — so U+F002 would
    /// resolve to "fl" instead of the icon. U+F00E (`magnifying-glass-plus`) is
    /// above that collision range and renders from the FA font as intended.
    pub const MAGNIFYING_GLASS_PLUS: char = '\u{f00e}';
    /// `file-zipper` — ZIP pack.
    pub const FILE_ZIPPER: char = '\u{f1c6}';
    /// `xmark` — clear / unload / close.
    pub const XMARK: char = '\u{f00d}';
    /// `eye` — top-level View menu.
    pub const EYE: char = '\u{f06e}';
    /// `gear` — Settings / Advanced.
    pub const GEAR: char = '\u{f013}';
    /// `palette` — theme.
    pub const PALETTE: char = '\u{f53f}';
    /// `tv` — display / aspect / overscan / window size.
    pub const TV: char = '\u{f26c}';
    /// `expand` — fullscreen / pop a tool panel out into its own OS window.
    pub const EXPAND: char = '\u{f065}';
    /// `compress` — reattach a detached tool panel back into the main window.
    pub const COMPRESS: char = '\u{f066}';
    /// `bars` — show/hide menu bar.
    pub const BARS: char = '\u{f0c9}';
    /// `bug` — top-level Debug menu / CPU debugger.
    pub const BUG: char = '\u{f188}';
    /// `microchip` — PPU / chip viewers.
    pub const MICROCHIP: char = '\u{f2db}';
    /// `memory` — memory viewer.
    pub const MEMORY: char = '\u{f538}';
    /// `volume-high` — APU / audio.
    pub const VOLUME_HIGH: char = '\u{f028}';
    /// `headphones` — NSF player.
    ///
    /// Deliberately NOT `music` (U+F001): egui's default proportional font
    /// (`Ubuntu-Light`) maps U+F001 to its `fi` ligature in the Private Use
    /// Area, and the FA font is only the *trailing* fallback — so U+F001 would
    /// resolve to "fi" instead of the icon. U+F025 (`headphones`) is above that
    /// collision range and renders from the FA font as intended.
    pub const HEADPHONES: char = '\u{f025}';
    /// `code-branch` — fork a timeline (`TAStudio`, replay takeover).
    pub const CODE_BRANCH: char = '\u{f126}';
    /// `code` — Lua scripting.
    pub const CODE: char = '\u{f121}';
    /// `circle-question` — top-level Help menu.
    pub const CIRCLE_QUESTION: char = '\u{f059}';
    /// `keyboard` — keyboard shortcuts.
    pub const KEYBOARD: char = '\u{f11c}';
    /// `circle-info` — About.
    pub const CIRCLE_INFO: char = '\u{f05a}';
    /// `book-open` — in-app Documentation browser (v1.5.0 I10).
    pub const BOOK_OPEN: char = '\u{f518}';
}

/// Prefix a menu label with a Font Awesome glyph + a separating space.
///
/// The returned `String` is `"<glyph> <label>"`. When the font is missing the
/// glyph renders as a fallback box (or nothing), so the label text is always
/// legible — there is no crash path.
#[must_use]
pub fn label(icon: char, text: &str) -> String {
    // FA glyphs are multi-byte in UTF-8 (e.g. U+F15B = 3 bytes); size for the
    // glyph's real byte length + the separator space (gemini, PR #76).
    let mut s = String::with_capacity(text.len() + icon.len_utf8() + 1);
    s.push(icon);
    s.push(' ');
    s.push_str(text);
    s
}

/// The shell's complete font set: egui's defaults plus the embedded Font
/// Awesome Solid font as the trailing fallback of both text families.
///
/// Split out of [`install`] so the test below can lay text out against exactly
/// the definitions the shell installs, without an egui pass.
///
/// What `FontDefinitions::default()` contains is decided by egui's CARGO
/// FEATURES, not by this code, and egui 0.37 changed it twice (upstream #8583):
/// `default_fonts` stopped being a default feature, and the two emoji fonts
/// (`NotoEmoji-Regular`, `emoji-icon-font`) moved behind
/// `monochrome_emoji_fonts`. The workspace `Cargo.toml` enables that feature;
/// `the_shell_font_set_covers_every_glyph_the_ui_draws` is what notices if a
/// future bump drops a font, because neither change fails to compile.
#[must_use]
pub fn definitions() -> egui::FontDefinitions {
    let mut fonts = egui::FontDefinitions::default();
    fonts.font_data.insert(
        FA_FAMILY.to_owned(),
        std::sync::Arc::new(egui::FontData::from_static(FA_SOLID_TTF)),
    );
    // Append (not prepend) so the default UI fonts keep priority for ordinary
    // text; the icon glyphs live in the PUA, which the default fonts lack, so
    // they fall through to this font.
    for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
        fonts
            .families
            .entry(family)
            .or_default()
            .push(FA_FAMILY.to_owned());
    }
    fonts
}

/// Register the embedded Font Awesome Solid font with the egui context.
///
/// Idempotent-friendly: call once after the [`egui::Context`] is created. Adds
/// the font as the trailing fallback for the proportional + monospace families
/// so only the icon codepoints resolve to it and ordinary text is untouched.
pub fn install(ctx: &egui::Context) {
    ctx.set_fonts(definitions());
}

#[cfg(test)]
mod tests {
    use super::definitions;
    use super::glyph::CIRCLE_INFO;
    use egui::epaint::text::{Fonts, TextOptions};
    use egui::{FontFamily, FontId};

    /// Every glyph the shell and the debugger panels draw must resolve to a
    /// font in [`definitions`], in both families (a panel may render a label in
    /// either).
    ///
    /// The non-ASCII glyphs below were collected from every string literal
    /// under `crates/rustynes-frontend/src` (2026-10-16), and each one's font
    /// was read from the font files' cmaps. The nine media / file glyphs exist
    /// ONLY in egui's two emoji fonts, and U+25C0 exists in the proportional
    /// family only through them (of the text fonts, only the monospace Hack has
    /// it), so this is the test that fails when `monochrome_emoji_fonts` is
    /// missing. Measured by mutating the workspace feature list: with
    /// `["default_fonts"]` it fails on U+25C0 (Proportional), and with `[]` on
    /// U+00F3 -- not on `A`, because Font Awesome maps the ASCII letters and
    /// digits to icon glyphs, so a font-less shell would draw plain English
    /// labels as icons rather than as boxes. Three glyphs in the panels are covered
    /// by no bundled font and render as a box, as they did under egui 0.36:
    /// U+2442 (replay panel) and U+FF0B / U+FF0D (`TAStudio`). They are left out
    /// here rather than asserted missing, since adding a font that has them
    /// would be an improvement, not a regression.
    #[test]
    fn the_shell_font_set_covers_every_glyph_the_ui_draws() {
        // Latin text and the Spanish UI strings (`i18n.rs`).
        const TEXT: &str = "Aa09\u{f3}\u{ed}\u{e1}\u{e9}\u{fa}\u{f1}\u{bf}\u{e0}";
        // Punctuation and shapes the default text fonts carry.
        const PUNCT: &str = "\u{2014}\u{2013}\u{2026}\u{b7}\u{b1}\u{25b6}\u{25c0}\u{25cf}";
        // Present ONLY in `NotoEmoji-Regular` / `emoji-icon-font`.
        const EMOJI_ONLY: &str =
            "\u{23ee}\u{23ed}\u{27f2}\u{23f9}\u{23fa}\u{1f4be}\u{1f4c2}\u{23f7}\u{1f5d1}";

        let mut fonts = Fonts::new(TextOptions::default(), definitions());
        for family in [FontFamily::Proportional, FontFamily::Monospace] {
            let id = FontId::new(14.0, family);
            for c in TEXT.chars().chain(PUNCT.chars()).chain(EMOJI_ONLY.chars()) {
                assert!(
                    fonts.has_glyph(&id, c),
                    "U+{:04X} has no font in the {:?} family",
                    u32::from(c),
                    id.family
                );
            }
            // And the Font Awesome fallback is reachable from both families.
            assert!(
                fonts.has_glyph(&id, CIRCLE_INFO),
                "Font Awesome is not a fallback of {:?}",
                id.family
            );
        }
    }

    /// Every character the panels draw has a glyph. The list above is written by
    /// hand, and three `TAStudio` buttons were not on it: they showed empty boxes.
    /// This reads the panels' own source: the text of each string literal outside
    /// comments and tests.
    #[test]
    fn the_panels_draw_no_character_without_a_glyph() {
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut files = vec![src.join("ui_shell.rs"), src.join("i18n.rs")];
        for entry in std::fs::read_dir(src.join("debugger")).expect("src/debugger") {
            files.push(entry.expect("an entry").path());
        }
        files.retain(|f| f.extension().is_some_and(|e| e == "rs"));
        assert!(files.len() > 10, "only {} files read", files.len());

        let mut fonts = Fonts::new(TextOptions::default(), definitions());
        let id = FontId::new(14.0, FontFamily::Proportional);
        let mut missing = std::collections::BTreeSet::new();
        for file in files {
            let text = std::fs::read_to_string(&file).expect("a readable source");
            let code = text.split("#[cfg(test)]").next().unwrap_or_default();
            for (n, line) in code.lines().enumerate() {
                let line = line.split("//").next().unwrap_or_default();
                // Odd parts of a split at the quotes are inside a literal.
                for literal in line.split('"').skip(1).step_by(2) {
                    for c in literal.chars().filter(|c| !c.is_ascii()) {
                        if !fonts.has_glyph(&id, c) {
                            let name = file.file_name().and_then(|f| f.to_str()).unwrap_or("?");
                            missing.insert(format!("{name}:{} U+{:04X} {c}", n + 1, u32::from(c)));
                        }
                    }
                }
            }
        }
        assert!(missing.is_empty(), "drawn as empty boxes: {missing:#?}");
    }
}
