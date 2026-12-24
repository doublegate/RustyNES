//! In-app per-game ROM-database editor (v1.2.0 Workstream B, B4).
//!
//! Surfaced from **Tools -> ROM Database**. Shows the loaded ROM's effective
//! per-game database entry (user overlay merged over the vendored base, keyed on
//! the ROM CRC32) and lets the user edit the corrections, persisting them to the
//! user overlay (`<data-dir>/game_db_user.txt`) via [`crate::game_db`].
//!
//! The **mirroring** override applies live, where the board takes it
//! ([`crate::game_db::set_player_mirroring`]); the region / mapper /
//! submapper overrides are applied by rewriting the iNES header at ROM load, so
//! they take effect the next time the ROM is opened. This is all frontend-side —
//! the deterministic core / test suites never consult the DB.

use rustynes_core::Nes;
use rustynes_core::rustynes_mappers::{Mirroring, Region};

use crate::game_db::{self, GameDbEntry};

/// Editor UI state: the edit buffers + which CRC they were loaded for.
#[derive(Default)]
pub struct GameDbPanelState {
    /// CRC the buffers currently reflect (so we reload when the ROM changes).
    loaded_crc: Option<u32>,
    mirroring: Option<Mirroring>,
    region: Option<Region>,
    /// Mapper-id override as text (empty = no override).
    mapper: String,
    /// Submapper override as text (empty = no override).
    submapper: String,
    title: String,
    /// Last action result, shown under the buttons.
    status: Option<String>,
    /// The edit of the user table behind it, once it is in the file (v3.8.2).
    #[cfg(not(target_arch = "wasm32"))]
    table_edited: crate::after_ui::Reply<Edited>,
    /// The browser build has no file to wait for.
    #[cfg(target_arch = "wasm32")]
    table_edited: Option<Edited>,
    /// v1.7.0 "Forge" Workstream H4 — whether a per-game DIP override is set for
    /// this ROM (loaded from the `<rom>.json` overlay; `false` = follow the
    /// global `[vs] dip` / per-game-DB precedence).
    dip_override: bool,
    /// v1.7.0 H4 — the 8 DIP-switch bits being edited (switch 1 = index 0).
    dip_bits: [bool; 8],
    /// v1.7.0 H4 — last per-game-overlay (DIP) action result.
    per_game_status: Option<String>,
    /// The write behind it (v3.8.2).
    #[cfg(not(target_arch = "wasm32"))]
    per_game_saved: crate::after_ui::Reply<String>,
}

/// An edit of the user table.
#[derive(Clone, Debug)]
enum TableEdit {
    /// Save this row.
    Save(GameDbEntry),
    /// Remove the row of the game with this CRC.
    Reset(u32),
}

impl TableEdit {
    const fn crc(&self) -> u32 {
        match self {
            Self::Save(entry) => entry.crc,
            Self::Reset(crc) => *crc,
        }
    }

    /// Change the file, then the table in memory ([`game_db::upsert_user_entry`]).
    fn write(&self) -> std::io::Result<()> {
        #[cfg(not(target_arch = "wasm32"))]
        crate::after_ui::not_in_a_pass("the ROM database was written");
        match self {
            Self::Save(entry) => game_db::upsert_user_entry(entry.clone()),
            Self::Reset(crc) => game_db::remove_user_entry(*crc),
        }
    }
}

/// An edit, and how writing it went.
type Edited = (TableEdit, Result<(), String>);

/// Have `edit` written by `write` once the interface pass is over (v3.8.2: the pass
/// holds the emulator lock while this panel is open). [`settle_table_edit`] does the
/// rest.
// The browser build stores the outcome in `state`; the native one only borrows it.
#[cfg_attr(not(target_arch = "wasm32"), allow(clippy::needless_pass_by_ref_mut))]
fn edit_table(
    state: &mut GameDbPanelState,
    edit: TableEdit,
    write: fn(&TableEdit) -> std::io::Result<()>,
) {
    let job = move || {
        let outcome = write(&edit).map_err(|e| e.to_string());
        (edit, outcome)
    };
    #[cfg(not(target_arch = "wasm32"))]
    state.table_edited.write(job);
    #[cfg(target_arch = "wasm32")]
    {
        state.table_edited = Some(job());
    }
}

/// Bring the running game in line with an edit of the table that has been written,
/// and say how it went. An edit that was refused changes nothing in the game; one of
/// a game that has been replaced since is in the file, and is not this game's.
fn settle_table_edit(state: &mut GameDbPanelState, nes: &mut Nes, crc: u32) {
    let Some((edit, outcome)) = state.table_edited.take() else {
        return;
    };
    if edit.crc() != crc {
        return;
    }
    state.status = Some(match (edit, outcome) {
        (TableEdit::Save(entry), Ok(())) => apply_saved_mirroring(nes, entry.mirroring),
        (TableEdit::Save(_), Err(e)) => format!("Save failed: {e}"),
        (TableEdit::Reset(_), Ok(())) => {
            state.load_from_db(nes, crc);
            // What loading the game without the entry would do.
            nes.set_mirroring_override(None);
            game_db::correct_console(nes, crc);
            "Reverted to the vendored default.".to_string()
        }
        (TableEdit::Reset(_), Err(e)) => format!("Reset failed: {e}"),
    });
}

/// Pack the 8 edited DIP bits (switch 1 = index 0 = bit 0) into a byte.
fn dip_byte(bits: [bool; 8]) -> u8 {
    let mut v = 0u8;
    for (i, &on) in bits.iter().enumerate() {
        if on {
            v |= 1 << i;
        }
    }
    v
}

/// Unpack a DIP byte into the 8 edited bits (switch 1 = index 0 = bit 0).
// Only the native load path reads a persisted DIP from the `<rom>.json` overlay;
// the wasm build has no filesystem overlay (the editor applies DIPs live only),
// so this unpacker is unused there.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
fn dip_bits_from(byte: u8) -> [bool; 8] {
    let mut bits = [false; 8];
    for (i, b) in bits.iter_mut().enumerate() {
        *b = byte & (1 << i) != 0;
    }
    bits
}

impl GameDbPanelState {
    /// Load the edit buffers from the effective DB entry for `crc` (or blank
    /// defaults if the ROM is not listed).
    fn load_from_db(&mut self, nes: &Nes, crc: u32) {
        let entry = game_db::entry_for_crc(crc);
        // A mirroring the table lists and this board does not take is not shown as
        // a setting: saving another field would turn it into the player's choice
        // (v3.8.0).
        self.mirroring = game_db::user_entry(crc)
            .map_or_else(|| game_db::database_mirroring(nes, crc), |e| e.mirroring);
        self.region = entry.as_ref().and_then(|e| e.region);
        self.mapper = entry
            .as_ref()
            .and_then(|e| e.mapper)
            .map_or_default(|m| m.to_string());
        self.submapper = entry
            .as_ref()
            .and_then(|e| e.submapper)
            .map_or_default(|s| s.to_string());
        self.title = entry.map_or_default(|e| e.title);
        // v1.7.0 "Forge" Workstream H4 — load the per-game DIP override (if any)
        // from the `<rom>.json` overlay. No sibling path here (the editor only
        // ever reads/writes the config-dir overlay), so pass `None`.
        #[cfg(not(target_arch = "wasm32"))]
        {
            let dip = crate::per_game::resolve(crc, None).and_then(|c| c.dip_switches);
            self.dip_override = dip.is_some();
            self.dip_bits = dip_bits_from(dip.unwrap_or(0));
        }
        self.loaded_crc = Some(crc);
        self.status = None;
        self.per_game_status = None;
    }

    /// Build a [`GameDbEntry`] from the current edit buffers.
    fn to_entry(&self, crc: u32) -> GameDbEntry {
        GameDbEntry {
            crc,
            region: self.region,
            mapper: self.mapper.trim().parse::<u16>().ok(),
            submapper: self.submapper.trim().parse::<u8>().ok(),
            mirroring: self.mirroring,
            title: self.title.trim().to_string(),
        }
    }
}

const MIRRORINGS: &[(Option<Mirroring>, &str)] = &[
    (None, "(no override)"),
    (Some(Mirroring::Horizontal), "Horizontal"),
    (Some(Mirroring::Vertical), "Vertical"),
    (Some(Mirroring::FourScreen), "FourScreen"),
    (Some(Mirroring::SingleScreenA), "SingleScreenA"),
    (Some(Mirroring::SingleScreenB), "SingleScreenB"),
];

const REGIONS: &[(Option<Region>, &str)] = &[
    (None, "(no override)"),
    (Some(Region::Ntsc), "NTSC"),
    (Some(Region::Pal), "PAL"),
    (Some(Region::Dendy), "Dendy"),
];

fn mirroring_label(m: Option<Mirroring>) -> &'static str {
    MIRRORINGS
        .iter()
        .find(|(v, _)| *v == m)
        .map_or("(no override)", |(_, l)| l)
}

fn region_label(r: Option<Region>) -> &'static str {
    REGIONS
        .iter()
        .find(|(v, _)| *v == r)
        .map_or("(no override)", |(_, l)| l)
}

/// Apply a saved entry's mirroring to the running game, and say what came of it.
///
/// The old value is dropped only where the new one is refused, as a reload would
/// drop it. Clearing it first would empty the RAM behind four screens whenever the
/// player saves another field.
fn apply_saved_mirroring(nes: &mut Nes, mirroring: Option<Mirroring>) -> String {
    match game_db::set_player_mirroring(nes, mirroring) {
        Ok(()) => "Saved to user overrides.".to_string(),
        Err(why) => {
            nes.set_mirroring_override(None);
            format!("Saved. Mirroring not applied: {why}.")
        }
    }
}

/// Render the ROM-database editor window.
pub fn show(
    ctx: &egui::Context,
    detached: &mut std::collections::HashSet<&'static str>,
    open: &mut bool,
    state: &mut GameDbPanelState,
    nes: &mut Nes,
    crc: Option<u32>,
) {
    super::detachable_window(
        ctx,
        detached,
        "game_db",
        "ROM Database",
        super::WindowCfg {
            resizable: Some(false),
            ..Default::default()
        },
        open,
        |ui| {
            let Some(crc) = crc else {
                ui.label("No cartridge loaded (FDS / NSF images have no CRC entry).");
                return;
            };
            // Reload the buffers when the loaded ROM changes.
            if state.loaded_crc != Some(crc) {
                state.load_from_db(nes, crc);
            }

            ui.label(format!("ROM CRC32: {crc:08X}"));
            ui.separator();

            egui::Grid::new("game_db_edit")
                .num_columns(2)
                .show(ui, |ui| {
                    ui.label("Title");
                    ui.text_edit_singleline(&mut state.title);
                    ui.end_row();

                    ui.label("Mirroring");
                    egui::ComboBox::from_id_salt("gdb_mirroring")
                        .selected_text(mirroring_label(state.mirroring))
                        .show_ui(ui, |ui| {
                            for (val, label) in MIRRORINGS {
                                ui.selectable_value(&mut state.mirroring, *val, *label);
                            }
                        });
                    ui.end_row();

                    ui.label("Region");
                    egui::ComboBox::from_id_salt("gdb_region")
                        .selected_text(region_label(state.region))
                        .show_ui(ui, |ui| {
                            for (val, label) in REGIONS {
                                ui.selectable_value(&mut state.region, *val, *label);
                            }
                        });
                    ui.end_row();

                    ui.label("Mapper");
                    ui.text_edit_singleline(&mut state.mapper);
                    ui.end_row();

                    ui.label("Submapper");
                    ui.text_edit_singleline(&mut state.submapper);
                    ui.end_row();
                });

            ui.separator();
            ui.label(
                egui::RichText::new(
                    "Try FourScreen when walls or scenery from another screen show up: \
                 the cartridge may have memory for four screens that its file does not \
                 mention. Cartridges with their own screen memory ignore it. The other \
                 values work only where the cartridge does not switch mirroring itself.",
                )
                .small()
                .weak(),
            );
            ui.label(
                egui::RichText::new(
                    "Mirroring applies immediately. Region / mapper / submapper apply \
                 on the next ROM load (reopen the ROM).",
                )
                .small()
                .weak(),
            );

            ui.horizontal(|ui| {
                if ui.button("Save & Apply").clicked() {
                    let row = state.to_entry(crc);
                    edit_table(state, TableEdit::Save(row), TableEdit::write);
                }
                if ui.button("Reset to Default").clicked() {
                    edit_table(state, TableEdit::Reset(crc), TableEdit::write);
                }
            });
            settle_table_edit(state, nes, crc);

            if let Some(msg) = &state.status {
                ui.label(egui::RichText::new(msg).small());
            }

            // v1.7.0 "Forge" Workstream H4 — Vs. System / arcade DIP-switch
            // editor. Only meaningful for a Vs. cart; for a normal NES game the
            // section is hidden (DIPs read through `$4016`/`$4017`'s upper bits
            // are inert on a standard controller). Edits persist into the
            // per-game `<rom>.json` overlay (config-dir, keyed by CRC) and apply
            // live via the same `set_vs_dip` core setter the load path uses.
            dip_switch_section(ui, state, nes, crc);
        },
    );
}

/// Render the Vs. System DIP-switch editor for the loaded ROM (no-op for a
/// non-Vs. cart). v1.7.0 "Forge" Workstream H4.
fn dip_switch_section(ui: &mut egui::Ui, state: &mut GameDbPanelState, nes: &mut Nes, crc: u32) {
    if !nes.is_vs_system() {
        return;
    }
    ui.separator();
    ui.heading("Vs. System DIP Switches");
    ui.label(
        egui::RichText::new(
            "Per-game DIP switches (difficulty / lives / coinage / free-play — \
             see the game's manual). Saved into this ROM's per-game overlay and \
             applied immediately.",
        )
        .small()
        .weak(),
    );

    let mut changed = false;
    let was_override = state.dip_override;
    changed |= ui
        .checkbox(
            &mut state.dip_override,
            "Override DIP switches for this game",
        )
        .changed();
    // On the OFF -> ON transition, seed the edit bits from the currently-effective
    // DIP byte so enabling the override is a no-op until the user edits a switch.
    // Without this, `dip_bits` may be stale/zeroed (no prior overlay), so merely
    // ticking the box would force the DIP byte to its uninitialized value and
    // perturb behaviour before any actual edit.
    if state.dip_override && !was_override {
        state.dip_bits = dip_bits_from(nes.vs_dip());
    }

    ui.add_enabled_ui(state.dip_override, |ui| {
        egui::Grid::new("vs_dip_grid")
            .num_columns(2)
            .show(ui, |ui| {
                for (i, bit) in state.dip_bits.iter_mut().enumerate() {
                    // Per-game DB labels are not modeled yet, so show numbered
                    // switches (switch 1 = least-significant DIP bit). A known-label
                    // table can replace this `format!` when one is vendored.
                    changed |= ui.checkbox(bit, format!("Switch {}", i + 1)).changed();
                    if i % 2 == 1 {
                        ui.end_row();
                    }
                }
            });
        ui.label(
            egui::RichText::new(format!("DIP byte: {:02X}", dip_byte(state.dip_bits)))
                .small()
                .weak(),
        );
    });

    // Apply live whenever the edited value changes (cheap; `set_vs_dip` is a
    // no-op for a non-Vs. cart). When the override is off we still push the
    // edited byte so toggling "off" reverts to the global precedence on the
    // next reload, but leave the running value as-is to avoid a surprise jump.
    if changed && state.dip_override {
        nes.set_vs_dip(dip_byte(state.dip_bits));
    }

    ui.horizontal(|ui| {
        if ui.button("Save DIP to Per-Game File").clicked() {
            persist_dip(crc, state);
        }
        if ui.button("Clear Per-Game DIP").clicked() {
            state.dip_override = false;
            persist_dip(crc, state);
        }
    });
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(said) = state.per_game_saved.take() {
        state.per_game_status = Some(said);
    }
    if let Some(msg) = &state.per_game_status {
        ui.label(egui::RichText::new(msg).small());
    }
}

/// Persist the edited DIP into this ROM's per-game `<rom>.json` overlay (merging
/// with any existing overrides so saving the DIP never drops them), once the
/// interface pass is over (v3.8.2). The outcome is a short user-facing line.
/// v1.7.0 "Forge" Workstream H4.
#[cfg(not(target_arch = "wasm32"))]
fn persist_dip(crc: u32, state: &GameDbPanelState) {
    let dip = state.dip_override.then(|| dip_byte(state.dip_bits));
    state.per_game_saved.write(move || {
        // An edit of what the file holds then, so nothing else in it is lost.
        match crate::per_game::edit_overlay(crc, |cfg| cfg.dip_switches = dip) {
            Ok(()) if dip.is_some() => "Saved DIP to the per-game overlay.".to_string(),
            Ok(()) => "Cleared the per-game DIP override.".to_string(),
            Err(e) => format!("Save failed: {e}"),
        }
    });
}

/// On wasm there is no filesystem overlay; the edit applies live only.
#[cfg(target_arch = "wasm32")]
fn persist_dip(_crc: u32, state: &mut GameDbPanelState) {
    state.per_game_status = Some(
        "Per-game files are unavailable in the browser build (applied live only).".to_string(),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    /// v3.8.2 — an edit is written after the pass, and the game follows it then: not
    /// before, not where it was refused, and not where the game is another by now.
    #[test]
    #[cfg(not(target_arch = "wasm32"))]
    fn the_game_follows_an_edit_once_it_is_written() {
        let mut rom = vec![0u8; 16 + 2 * 0x4000 + 0x2000];
        rom[..8].copy_from_slice(&[b'N', b'E', b'S', 0x1A, 2, 1, 0, 0]);
        let run = |write: fn(&TableEdit) -> std::io::Result<()>, shown: u32| {
            // The queue is the thread's: nothing of another test's may be in it.
            crate::after_ui::run(|| Ok(()), || {});
            let mut nes = Nes::from_rom(&rom).unwrap();
            let mut state = GameDbPanelState {
                mirroring: Some(Mirroring::Vertical),
                ..Default::default()
            };
            let row = state.to_entry(7);
            {
                let _pass = crate::after_ui::UiPass::enter();
                edit_table(&mut state, TableEdit::Save(row), write);
                settle_table_edit(&mut state, &mut nes, 7);
            }
            assert_eq!((nes.mirroring_override(), &state.status), (None, &None));
            crate::after_ui::run(|| panic!("no settings were saved"), || {});
            settle_table_edit(&mut state, &mut nes, shown);
            (nes.mirroring_override(), state.status)
        };
        let written = |_: &TableEdit| {
            crate::after_ui::not_in_a_pass("the ROM database was written");
            Ok(())
        };
        let (now, said) = run(written, 7);
        assert_eq!(now, Some(Mirroring::Vertical));
        assert_eq!(said.as_deref(), Some("Saved to user overrides."));
        assert_eq!(run(written, 8), (None, None), "another game");
        let (now, said) = run(|_| Err(std::io::Error::other("disk full")), 7);
        assert_eq!(now, None);
        assert_eq!(said.as_deref(), Some("Save failed: disk full"));
    }

    /// Saving another field keeps what the game drew on the other two screens; a
    /// value the board refuses ends the old one.
    #[test]
    fn saving_another_field_keeps_the_four_screens() {
        let mut rom = vec![0u8; 16 + 2 * 0x4000 + 0x2000];
        rom[..8].copy_from_slice(&[b'N', b'E', b'S', 0x1A, 2, 1, 0x40, 0]);
        let mut nes = Nes::from_rom(&rom).unwrap();
        apply_saved_mirroring(&mut nes, Some(Mirroring::FourScreen));
        nes.four_screen_ram_mut().unwrap()[0x10] = 7;
        apply_saved_mirroring(&mut nes, Some(Mirroring::FourScreen));
        assert_eq!(nes.four_screen_ram_mut().unwrap()[0x10], 7);

        let status = apply_saved_mirroring(&mut nes, Some(Mirroring::Vertical));
        assert!(status.contains("not applied"), "{status}");
        assert_eq!(nes.mirroring_override(), None);
    }
}
