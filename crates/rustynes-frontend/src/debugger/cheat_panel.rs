#![allow(
    clippy::cast_lossless,
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    clippy::missing_const_for_fn,
    clippy::suboptimal_flops,
    clippy::items_after_statements,
    clippy::too_many_arguments,
    clippy::too_many_lines,
    clippy::needless_pass_by_ref_mut
)]
//! Game Genie + raw RAM cheat panel (Game Genie: v1.6.0 Sprint 1; raw RAM
//! cheats: v1.7.0).
//!
//! The Game Genie section lists the configured codes with an enabled checkbox,
//! the canonical code, and the decoded address / data (+ compare for
//! 8-character codes). New codes are validated through `rustynes_core::GenieCode::new`;
//! an invalid code shows the `GenieError` `Display` text inline instead of
//! panicking. On any change (add / remove / toggle), the running `Nes` is
//! re-synced — `clear_genie_codes` followed by `add_genie_code` for every
//! ENABLED entry — and the per-ROM file is persisted (native only; see
//! [`crate::cheats`]). Game Genie codes are a PRG-read overlay, so disabling
//! them all restores byte-identical PRG reads.
//!
//! The raw RAM section (GameShark-style) lists `{ address, value, compare }`
//! entries. Unlike Game Genie codes these are NOT pushed into the `Nes`
//! object: they are applied caller-side, once per produced frame, by the app's
//! produce path which reads the enabled list via [`CheatPanelState::enabled_raw_cheats`]
//! (poking RAM mid-`run_frame` would not be deterministic). On any change the
//! per-ROM file is persisted (native); there is no `Nes` re-sync for raw cheats
//! (they have no resident state — an empty enabled list simply pokes nothing,
//! so the no-cheat path is byte-identical).
//!
//! Like Game Genie, raw RAM cheats are a runtime overlay that is NOT captured
//! in the `.rnm` TAS movie stream, so a movie recorded with cheats active will
//! not replay identically with them off (and vice-versa).

use rustynes_core::{GenieCode, Nes};

use crate::cheats::{CheatEntry, RawCheat};

/// Native-only persistence context for the cheat panel: where the per-ROM
/// cheat file lives. Built by the app when a ROM is loaded; `None` on wasm32
/// (no filesystem) or before a ROM is loaded.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone, Debug)]
pub struct CheatPersist {
    /// Data directory root (`<data_dir>/cheats/<sha>.toml`).
    pub data_dir: std::path::PathBuf,
    /// SHA-256 of the loaded ROM.
    pub rom_sha256: [u8; 32],
}

/// Persistent state of the cheat panel.
#[derive(Debug, Default)]
pub struct CheatPanelState {
    /// In-memory Game Genie list (source of truth for the UI; mirrored to disk).
    cheats: Vec<CheatEntry>,
    /// Game Genie add-field buffer.
    add_text: String,
    /// Last Game Genie add error (cleared on a successful add).
    error: String,
    /// In-memory raw RAM cheat list (v1.7.0; source of truth for the UI;
    /// mirrored to disk and read by the app's produce path each frame).
    raw: Vec<RawCheat>,
    /// Raw RAM add fields: address (hex), value (hex), compare (hex, optional).
    raw_addr_text: String,
    raw_value_text: String,
    raw_compare_text: String,
    /// Last raw RAM add error (cleared on a successful add).
    raw_error: String,
    /// v1.7.0 H9 — Game Genie ENCODER fields: PRG address (hex, $8000-$FFFF),
    /// data byte (hex), optional compare byte (hex). The inverse of the decoder
    /// (`crate::genie_encode`): produce a code from a known substitution.
    enc_addr_text: String,
    enc_data_text: String,
    enc_compare_text: String,
    /// The last successfully-encoded code (display + "Add to list" source).
    enc_result: String,
    /// Last encoder error (cleared on a successful encode).
    enc_error: String,
    /// Last cheat-file save error (cleared on a successful save).
    ///
    /// Shown in the panel rather than printed. `cheats::save` used to write this
    /// to `stderr`, which nobody reads on a windowed build — so a save that
    /// failed looked exactly like one that worked, and the user lost their cheat
    /// list for that ROM without a signal. Same defect class as the swallowed
    /// latency-config save fixed in #411.
    save_error: String,
    /// v1.8.9 / v2.1.3 — the loaded ROM's category-grouped DB codes, cached so
    /// the pick-list does not re-query + sort + group the database every frame.
    /// Keyed on the ROM's CRC *set* (`Vec<u32>` — the header-excluded + full-file
    /// keys); rebuilt only when that set changes (i.e. a new ROM loads).
    genie_cache: Option<(Vec<u32>, GenieGroups)>,
    /// v3.8.2 — the list was edited while the console could not have it.
    codes_wait: bool,
}

/// Category-grouped Game Genie DB codes for one ROM: `(category, codes)` rows.
type GenieGroups = Vec<(String, Vec<crate::genie_db::GenieDbCode>)>;

impl CheatPanelState {
    /// Replace the in-memory cheat lists (called by the app after loading a
    /// ROM's persisted cheats). Clears the add-fields and errors. Native-only —
    /// the wasm32 panel starts empty (no per-ROM persistence to seed from).
    #[cfg(not(target_arch = "wasm32"))]
    pub fn set_cheats(&mut self, cheats: Vec<CheatEntry>, raw: Vec<RawCheat>) {
        self.cheats = cheats;
        self.raw = raw;
        self.add_text.clear();
        self.error.clear();
        self.raw_addr_text.clear();
        self.raw_value_text.clear();
        self.raw_compare_text.clear();
        self.raw_error.clear();
        self.enc_addr_text.clear();
        self.enc_data_text.clear();
        self.enc_compare_text.clear();
        self.enc_result.clear();
        self.enc_error.clear();
        // A save error names the PREVIOUS ROM's cheat file, so carrying it across
        // a ROM change would report a failure against a game it never touched --
        // the stale-panel-state seam this project has hit three times.
        self.save_error.clear();
        self.codes_wait = false; // the caller has put these in
    }

    /// v3.8.2 — whether an edit has not reached the console yet ([`Self::sync`]).
    pub const fn codes_wait(&self) -> bool {
        self.codes_wait
    }

    /// v3.8.2 — keep the console to the list, except while it is `held`: a movie, a
    /// netplay session or `TAStudio` has it, and began with the codes it has. An
    /// edit then waits, and the app applies it when that is over, with the window
    /// closed too. Until v3.8.2 it reached the console in the middle of the session,
    /// and of this peer only.
    fn sync(&mut self, nes: &mut Nes, changed: bool, held: bool) {
        if held {
            self.codes_wait |= changed;
        } else {
            resync_nes(self, nes);
        }
    }

    /// The currently-ENABLED raw RAM cheats, cloned for the app's produce
    /// path. Pulled once per pacer iteration (like the fps / movie readouts)
    /// so the per-frame poke loop reads the live edited list without threading
    /// the panel through the produce call stack. Empty when nothing is enabled,
    /// so the no-cheat path stays free of any `poke_ram` calls.
    #[must_use]
    pub fn enabled_raw_cheats(&self) -> Vec<RawCheat> {
        self.raw.iter().filter(|c| c.enabled).cloned().collect()
    }

    /// v1.0.0 (UX3 BUG-3) — push the panel's enabled Game Genie codes into
    /// `nes`, clearing any stale ones first. Called by the app after a Reset /
    /// Power-Cycle (and on ROM load) so the live core reflects the configured
    /// codes even while the panel is closed (the every-frame resync in [`show`]
    /// only runs while the panel is open). An empty enabled set is just a
    /// `clear_genie_codes` on an already-empty map — byte-identical no-cheat path.
    pub fn reapply_to_nes(&mut self, nes: &mut Nes) {
        resync_nes(self, nes);
    }
}

/// Render the cheat panel. Re-syncs `nes` and persists (via `persist`, native
/// only) whenever the cheat set changes.
#[cfg(not(target_arch = "wasm32"))]
pub fn show(
    ctx: &egui::Context,
    detached: &mut std::collections::HashSet<&'static str>,
    open: &mut bool,
    state: &mut CheatPanelState,
    nes: &mut Nes,
    persist: Option<&CheatPersist>,
    rom_crcs: &[u32],
    held: bool,
) {
    let mut changed = false;
    super::detachable_window(
        ctx,
        detached,
        "cheat",
        crate::t!(CheatTitle),
        super::WindowCfg {
            default_pos: Some([560.0, 64.0]),
            default_size: Some([420.0, 380.0]),
            ..Default::default()
        },
        open,
        |ui| {
            changed = body(ui, state, rom_crcs, held);
        },
    );
    // v1.0.0 (UX3 BUG-3) — re-sync the live core to the panel's enabled set on
    // EVERY frame the panel is open, not just when the list `changed` (but see
    // `CheatPanelState::sync` for who may hold the console). The core
    // could have silently lost the codes between edits (a Reset / Power-Cycle, a
    // fresh ROM load that built a new `Nes`, or any future state swap), in which
    // case the `changed`-only resync never re-applied them and the codes "did
    // nothing". An every-frame resync is cheap (a `clear` + a few `BTreeMap`
    // inserts over the typically tiny enabled set) and makes the live core always
    // reflect what the panel shows. With no enabled codes this is just a
    // `clear_genie_codes` on an already-empty map, so the no-cheat PRG-read path
    // stays byte-identical. Persistence still only fires on an actual change.
    state.sync(nes, changed, held);
    // v3.8.2: the write itself waits for the pass to end, which can hold the
    // emulator lock.
    if changed {
        persist_cheats(state, persist);
    }
}

/// wasm32 variant: identical UI + `Nes` re-sync, but no filesystem
/// persistence (the `persist` argument is absent).
#[cfg(target_arch = "wasm32")]
pub fn show(
    ctx: &egui::Context,
    detached: &mut std::collections::HashSet<&'static str>,
    open: &mut bool,
    state: &mut CheatPanelState,
    nes: &mut Nes,
    rom_crcs: &[u32],
    held: bool,
) {
    let mut changed = false;
    super::detachable_window(
        ctx,
        detached,
        "cheat",
        crate::t!(CheatTitle),
        super::WindowCfg {
            default_pos: Some([560.0, 64.0]),
            default_size: Some([420.0, 380.0]),
            ..Default::default()
        },
        open,
        |ui| {
            changed = body(ui, state, rom_crcs, held);
        },
    );
    // v1.0.0 (UX3 BUG-3) — every-frame resync (see the native variant above).
    state.sync(nes, changed, held);
}

/// The window body. Returns `true` if the cheat set changed this frame.
fn body(ui: &mut egui::Ui, state: &mut CheatPanelState, rom_crcs: &[u32], held: bool) -> bool {
    let mut changed = false;

    if held {
        ui.add(egui::Label::new(crate::t!(CheatsHeld)).wrap());
    }

    // A failed save is reported FIRST, above the lists it failed to persist. It
    // used to go to `stderr`, which nobody reads on a windowed build -- so the
    // panel showed a cheat list that looked saved and was not. Placed at the top
    // rather than beside the add-fields because it is not about any one edit: it
    // says the whole list on screen is not on disk.
    if !state.save_error.is_empty() {
        // Wrapped, not truncated. An OS-level I/O error can be long, and an
        // unwrapped label widens the window to fit it — the panel's other error
        // fields carry short messages this crate authored, so they never showed
        // the problem. Truncating would be worse than wrapping here: the tail of
        // an I/O error is usually the part naming the actual cause.
        ui.add(
            egui::Label::new(
                egui::RichText::new(state.save_error.clone())
                    .color(egui::Color32::from_rgb(0xE0, 0x40, 0x40)),
            )
            .wrap(),
        );
    }

    ui.horizontal(|ui| {
        let r = ui.add(
            egui::TextEdit::singleline(&mut state.add_text)
                .desired_width(140.0)
                .hint_text("SXIOPO"),
        );
        let submit = ui.button(crate::t!(CheatAdd)).clicked()
            || (r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)));
        if submit {
            changed |= try_add(state);
        }
    });

    // v1.8.9 — reverse lookup: identify the typed/pasted code's game + effect.
    genie_code_identity(ui, &state.add_text);

    // v1.2.0 Workstream D (D3) — Game Genie code-name database pick-list for the
    // loaded ROM. Pure frontend: a chosen code is appended through the same
    // validated path as a typed code (`add_code_by_str`), feeding the existing
    // `GenieCode` decode + persistence. The list only appears when the loaded
    // ROM's CRC matches a database entry, so it never clutters an unknown ROM.
    changed |= genie_db_picklist(ui, state, rom_crcs);

    if !state.error.is_empty() {
        ui.colored_label(
            egui::Color32::from_rgb(0xE0, 0x40, 0x40),
            state.error.clone(),
        );
    }

    ui.separator();
    if state.cheats.is_empty() {
        ui.label(crate::t!(CheatNoGenie));
    } else {
        let mut remove: Option<usize> = None;
        egui::Grid::new("cheat-grid")
            .num_columns(4)
            .striped(true)
            .show(ui, |ui| {
                ui.label(crate::t!(CheatColOn));
                ui.label(crate::t!(CheatColCode));
                ui.label(crate::t!(CheatColEffect));
                ui.label("");
                ui.end_row();
                for (i, entry) in state.cheats.iter_mut().enumerate() {
                    if ui.checkbox(&mut entry.enabled, "").changed() {
                        changed = true;
                    }
                    ui.monospace(&entry.code);
                    ui.monospace(decode_label(&entry.code));
                    if ui.button("\u{2715}").clicked() {
                        remove = Some(i);
                    }
                    ui.end_row();
                }
            });
        if let Some(i) = remove {
            state.cheats.remove(i);
            changed = true;
        }
    }

    ui.add_space(8.0);
    egui::CollapsingHeader::new(crate::t!(CheatEncoder))
        .default_open(false)
        .show(ui, |ui| {
            changed |= encoder_body(ui, state);
        });

    ui.add_space(8.0);
    ui.heading(crate::t!(CheatRamHeading));
    changed |= raw_body(ui, state);

    changed
}

/// v1.7.0 H9 — the Game Genie ENCODER section: turn a known
/// `(address, data[, compare])` substitution into a canonical code (the
/// inverse of the decoder). Returns `true` if a generated code was added to the
/// Game Genie list. A power user who found the value with a RAM search / hex
/// editor can author the code without a code-book lookup.
fn encoder_body(ui: &mut egui::Ui, state: &mut CheatPanelState) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.label(crate::t!(CheatAddrDollar));
        ui.add(
            egui::TextEdit::singleline(&mut state.enc_addr_text)
                .desired_width(56.0)
                .hint_text("91D9"),
        );
        ui.label("=");
        ui.add(
            egui::TextEdit::singleline(&mut state.enc_data_text)
                .desired_width(40.0)
                .hint_text("AD"),
        );
        ui.label(crate::t!(CheatIf));
        ui.add(
            egui::TextEdit::singleline(&mut state.enc_compare_text)
                .desired_width(40.0)
                .hint_text(crate::t!(CheatAnyHint)),
        );
        if ui.button(crate::t!(CheatEncode)).clicked() {
            encode_from_fields(state);
        }
    });
    if !state.enc_error.is_empty() {
        ui.colored_label(
            egui::Color32::from_rgb(0xE0, 0x40, 0x40),
            state.enc_error.clone(),
        );
    }
    if !state.enc_result.is_empty() {
        ui.horizontal(|ui| {
            ui.monospace(state.enc_result.clone());
            if ui.button(crate::t!(CheatAddToList)).clicked() {
                state.enc_result.clone_into(&mut state.add_text);
                changed |= try_add(state);
            }
        });
    }
    ui.label(egui::RichText::new(crate::t!(CheatEncoderNote)).weak());
    changed
}

/// Parse the encoder fields and produce a code into `state.enc_result` (or an
/// error into `state.enc_error`). Address must be `$8000-$FFFF`; the data +
/// optional compare are single hex bytes.
fn encode_from_fields(state: &mut CheatPanelState) {
    state.enc_error.clear();
    // Clear any previously-encoded code up front so an error path below cannot
    // leave a stale success result (and its "Add to list" button) showing.
    state.enc_result.clear();
    let addr_str = state.enc_addr_text.trim().trim_start_matches('$');
    let data_str = state.enc_data_text.trim();
    let cmp_str = state.enc_compare_text.trim();

    let Ok(addr) = u16::from_str_radix(addr_str, 16) else {
        state.enc_error = crate::t!(CheatErrAddrHex).to_string();
        return;
    };
    if addr < 0x8000 {
        state.enc_error = crate::t!(CheatErrAddrRange).to_string();
        return;
    }
    let Ok(data) = u8::from_str_radix(data_str, 16) else {
        state.enc_error = crate::t!(CheatErrDataHex).to_string();
        return;
    };
    if cmp_str.is_empty() {
        state.enc_result = crate::genie_encode::encode_6(addr, data);
    } else if let Ok(cmp) = u8::from_str_radix(cmp_str, 16) {
        state.enc_result = crate::genie_encode::encode_8(addr, data, cmp);
    } else {
        state.enc_error = crate::t!(CheatErrCompareHex).to_string();
    }
}

/// The raw RAM cheat section of the window body. Returns `true` if the raw
/// cheat set changed this frame.
fn raw_body(ui: &mut egui::Ui, state: &mut CheatPanelState) -> bool {
    let mut changed = false;

    ui.horizontal(|ui| {
        ui.label(crate::t!(CheatAddr));
        ui.add(
            egui::TextEdit::singleline(&mut state.raw_addr_text)
                .desired_width(56.0)
                .hint_text("0042"),
        );
        ui.label("=");
        ui.add(
            egui::TextEdit::singleline(&mut state.raw_value_text)
                .desired_width(40.0)
                .hint_text("0A"),
        );
        ui.label(crate::t!(CheatIf));
        ui.add(
            egui::TextEdit::singleline(&mut state.raw_compare_text)
                .desired_width(40.0)
                .hint_text(crate::t!(CheatAnyHint)),
        );
        if ui.button(crate::t!(CheatAdd)).clicked() {
            changed |= try_add_raw(state);
        }
    });
    if !state.raw_error.is_empty() {
        ui.colored_label(
            egui::Color32::from_rgb(0xE0, 0x40, 0x40),
            state.raw_error.clone(),
        );
    }

    ui.separator();
    if state.raw.is_empty() {
        ui.label(crate::t!(CheatNoRam));
        return changed;
    }

    let mut remove: Option<usize> = None;
    egui::Grid::new("raw-cheat-grid")
        .num_columns(3)
        .striped(true)
        .show(ui, |ui| {
            ui.label(crate::t!(CheatColOn));
            ui.label(crate::t!(CheatColEffect));
            ui.label("");
            ui.end_row();
            for (i, entry) in state.raw.iter_mut().enumerate() {
                if ui.checkbox(&mut entry.enabled, "").changed() {
                    changed = true;
                }
                ui.monospace(raw_label(entry));
                if ui.button("\u{2715}").clicked() {
                    remove = Some(i);
                }
                ui.end_row();
            }
        });
    if let Some(i) = remove {
        state.raw.remove(i);
        changed = true;
    }

    changed
}

/// Validate the add-field code via [`GenieCode::new`] and append it. Returns
/// `true` on success (caller re-syncs + persists). On failure, sets the inline
/// error text and returns `false`.
fn try_add(state: &mut CheatPanelState) -> bool {
    let raw = state.add_text.trim().to_string();
    if raw.is_empty() {
        return false;
    }
    let added = add_code_by_str(state, &raw);
    if added {
        state.add_text.clear();
    }
    added
}

/// Validate `raw` via [`GenieCode::new`] and append it (canonical form),
/// deduplicating against the existing list. Returns `true` if added. On failure
/// (invalid or duplicate) sets the inline error and returns `false`. Shared by
/// the typed-code add field and the database pick-list.
fn add_code_by_str(state: &mut CheatPanelState, raw: &str) -> bool {
    match GenieCode::new(raw) {
        Ok(code) => {
            let canonical = code.code().to_string();
            if state.cheats.iter().any(|c| c.code == canonical) {
                state.error = crate::tf!(CheatAlreadyInList, canonical);
                return false;
            }
            state.cheats.push(CheatEntry {
                code: canonical,
                enabled: true,
            });
            state.error.clear();
            true
        }
        Err(e) => {
            state.error = e.to_string();
            false
        }
    }
}

/// v1.2.0 Workstream D (D3) — render the Game Genie code-name database pick-list
/// for the loaded ROM (by CRC32). Shows nothing when the ROM has no CRC or no DB
/// match. Selecting a row appends that code through [`add_code_by_str`] (the
/// same validated path as a typed code). Returns `true` if the cheat set
/// changed.
fn genie_db_picklist(ui: &mut egui::Ui, state: &mut CheatPanelState, rom_crcs: &[u32]) -> bool {
    if rom_crcs.is_empty() {
        return false;
    }
    // v1.8.9 / v2.1.3 — codes for the loaded ROM (matched on ANY of its
    // identifying CRC32s — the header-excluded key + the full-file No-Intro key,
    // so any common dump resolves), grouped by effect category. Cached on the
    // CRC set so the (union + sort + group) runs only on a new ROM, not per frame.
    if state
        .genie_cache
        .as_ref()
        .is_none_or(|(c, _)| c.as_slice() != rom_crcs)
    {
        state.genie_cache = Some((
            rom_crcs.to_vec(),
            crate::genie_db::codes_for_crcs_by_category(rom_crcs),
        ));
    }
    let Some((_, groups)) = state.genie_cache.as_ref() else {
        return false;
    };
    if groups.is_empty() {
        return false;
    }
    let game = crate::genie_db::game_for_crcs(rom_crcs).unwrap_or_default();
    // Collect picks, then apply after the `&state` borrow ends (so the selection
    // can mutate the cheat list via `add_code_by_str`).
    let mut to_add: Vec<String> = Vec::new();
    ui.horizontal(|ui| {
        ui.label(crate::t!(CheatKnownCodes));
        egui::ComboBox::from_id_salt("genie-db-picklist")
            .selected_text(if game.is_empty() {
                crate::t!(CheatPickCode).to_string()
            } else {
                crate::tf!(CheatGamePickCode, game)
            })
            .show_ui(ui, |ui| {
                for (category, codes) in groups {
                    // A bold category header above each group of effects.
                    ui.label(egui::RichText::new(category).strong());
                    for entry in codes {
                        // Mark already-added codes so the list reads as a checklist.
                        let already = state.cheats.iter().any(|c| c.code == entry.code);
                        let label = if already {
                            format!("  \u{2713} {} ({})", entry.name, entry.code)
                        } else {
                            format!("  {} ({})", entry.name, entry.code)
                        };
                        if ui.selectable_label(already, label).clicked() && !already {
                            to_add.push(entry.code.clone());
                        }
                    }
                    ui.separator();
                }
            });
    });
    let mut changed = false;
    for code in &to_add {
        changed |= add_code_by_str(state, code);
    }
    changed
}

/// v1.8.9 — the code -> game/effect reverse lookup: when the add field holds a
/// cataloged Game Genie code, show which game + effect (+ category) it is, so a
/// pasted code auto-identifies itself. Renders nothing for an unknown/empty code.
fn genie_code_identity(ui: &mut egui::Ui, add_text: &str) {
    let trimmed = add_text.trim();
    if trimmed.is_empty() {
        return;
    }
    if let Some(entry) = crate::genie_db::entry_for_code(trimmed) {
        ui.label(
            egui::RichText::new(format!(
                "\u{2139} {} — {} [{}]",
                entry.game, entry.name, entry.category
            ))
            .weak(),
        );
    }
}

/// Validate the raw-cheat add fields and append the entry. Returns `true` on
/// success (caller persists). On failure, sets the inline error text and
/// returns `false`.
///
/// Address and value are parsed as hex; the compare field is optional (blank =
/// no compare). The address must be `< 0x2000` (CPU work RAM; the core no-ops
/// outside that range but we reject it up-front so the user gets feedback).
fn try_add_raw(state: &mut CheatPanelState) -> bool {
    let addr_text = state.raw_addr_text.trim();
    let value_text = state.raw_value_text.trim();
    let compare_text = state.raw_compare_text.trim();

    let Ok(address) = u16::from_str_radix(addr_text, 16) else {
        state.raw_error = crate::tf!(CheatErrBadAddr, addr_text);
        return false;
    };
    if address >= 0x2000 {
        state.raw_error = crate::tf!(CheatErrAddrOutOfRange, format!("{address:04X}"));
        return false;
    }
    let Ok(value) = u8::from_str_radix(value_text, 16) else {
        state.raw_error = crate::tf!(CheatErrBadValue, value_text);
        return false;
    };
    let compare = if compare_text.is_empty() {
        None
    } else if let Ok(c) = u8::from_str_radix(compare_text, 16) {
        Some(c)
    } else {
        state.raw_error = crate::tf!(CheatErrBadCompare, compare_text);
        return false;
    };

    state.raw.push(RawCheat {
        address,
        value,
        compare,
        enabled: true,
    });
    state.raw_addr_text.clear();
    state.raw_value_text.clear();
    state.raw_compare_text.clear();
    state.raw_error.clear();
    true
}

/// A read-only "$ADDR = $VV" (or "$ADDR = $VV if $CC") label for a raw cheat.
fn raw_label(entry: &RawCheat) -> String {
    entry.compare.map_or_else(
        || format!("${:04X} = ${:02X}", entry.address, entry.value),
        |cmp| {
            format!(
                "${:04X} = ${:02X} if ${cmp:02X}",
                entry.address, entry.value
            )
        },
    )
}

/// A read-only "addr=data" (or "addr=data cmp" for 8-char) label decoded from
/// `code`. Falls back to a dash if the code no longer decodes (shouldn't
/// happen — entries are only stored after a successful decode).
fn decode_label(code: &str) -> String {
    GenieCode::new(code).map_or_else(
        |_| "-".to_string(),
        |g| {
            g.compare().map_or_else(
                || format!("${:04X} = ${:02X}", g.addr(), g.data()),
                |cmp| format!("${:04X} = ${:02X} if ${cmp:02X}", g.addr(), g.data()),
            )
        },
    )
}

/// Re-sync the running `Nes` to the in-memory cheat list: clear all codes,
/// then add back every ENABLED entry. A failed `add_genie_code` (shouldn't
/// happen — entries are pre-validated) disables that entry and surfaces the
/// error inline.
fn resync_nes(state: &mut CheatPanelState, nes: &mut Nes) {
    state.codes_wait = false;
    nes.clear_genie_codes();
    for entry in &mut state.cheats {
        if !entry.enabled {
            continue;
        }
        if let Err(e) = nes.add_genie_code(&entry.code) {
            state.error = format!("{}: {e}", entry.code);
            entry.enabled = false;
        }
    }
}

/// Persist the in-memory cheat lists (Game Genie + raw RAM) to the per-ROM
/// file (native only).
#[cfg(not(target_arch = "wasm32"))]
fn persist_cheats(state: &CheatPanelState, persist: Option<&CheatPersist>) {
    let Some(p) = persist else { return };
    let (p, cheats, raw) = (p.clone(), state.cheats.clone(), state.raw.clone());
    crate::after_ui::write(
        crate::after_ui::For::Game(p.rom_sha256),
        move || crate::cheats::save(&p.data_dir, &p.rom_sha256, &cheats, &raw),
        |saved, panels| match saved {
            Ok(()) => panels.cheats.save_error.clear(),
            Err(e) => panels.cheats.save_error = crate::tf!(CheatNotSaved, e),
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    /// v3.8.2 — an edit made while a session has the console waits for its end, and
    /// the open window does not put the list back in either. Shown through the real
    /// window, whose every pass syncs.
    #[test]
    fn an_edit_during_a_session_waits_for_its_end() {
        use crate::debugger::PanelStates;
        let mut nes = PanelStates::game(0xEA);
        let mut state = CheatPanelState::default();
        assert!(add_code_by_str(&mut state, "SXIOPO"));
        let codes =
            |nes: &Nes| -> Vec<String> { nes.genie_codes().map(|c| c.code().to_owned()).collect() };
        let pass = |state: &mut CheatPanelState, nes: &mut Nes, held| {
            let ctx = egui::Context::default();
            let mut drawn = ctx.run_ui(egui::RawInput::default(), |ui| {
                let mut open = true;
                let detached = &mut std::collections::HashSet::new();
                show(ui.ctx(), detached, &mut open, state, nes, None, &[], held);
            });
            drawn.textures_delta.clear(); // or egui asserts
        };
        pass(&mut state, &mut nes, false);
        assert_eq!(codes(&nes), ["SXIOPO"], "free");
        // As the session may have its own: a movie's, here none.
        nes.clear_genie_codes();
        pass(&mut state, &mut nes, true);
        assert!(codes(&nes).is_empty(), "held");
        assert!(!state.codes_wait(), "nothing was edited");
        assert!(add_code_by_str(&mut state, "GOSSIP"));
        state.sync(&mut nes, true, true);
        pass(&mut state, &mut nes, true);
        assert!(codes(&nes).is_empty() && state.codes_wait());
        state.reapply_to_nes(&mut nes);
        assert_eq!(codes(&nes).len(), 2);
        assert!(!state.codes_wait());
    }

    /// v3.8.2 — a cheat list that could not be saved is said in the panel of its game,
    /// with the window closed too, and not in that of the game loaded since.
    #[test]
    fn a_failed_save_is_told_to_its_own_game() {
        use crate::debugger::PanelStates;
        let dir = tempfile::tempdir().unwrap();
        let blocker = dir.path().join("no-folder");
        std::fs::write(&blocker, b"").unwrap();
        for same in [true, false] {
            let mut panels = PanelStates::default();
            panels.after_the_pass(None);
            let mut nes = PanelStates::game(0xEA);
            let persist = CheatPersist {
                data_dir: blocker.clone(),
                rom_sha256: *nes.rom_sha256(),
            };
            persist_cheats(&panels.cheats, Some(&persist));
            if !same {
                nes = PanelStates::game(0x4C);
                panels.cheats.set_cheats(Vec::new(), Vec::new());
            }
            panels.after_the_pass(Some(&mut nes));
            assert_eq!(!panels.cheats.save_error.is_empty(), same);
        }
    }
}
