// SPDX-License-Identifier: GPL-3.0-or-later
//
// Provenance: attributed on uncertainty to FCEUX (GPL-2.0-or-later): the editor's feature set, which the module doc credits as "Source inspiration: FCEUX `iNesHeaderEditor.cpp`". The v1.7.0 research report that proposed it (`to-dos/archive/plans/research/v1.7.0-research-bizhawk-fceux.md`, item D1) was mined from FCEUX source and names that file. The editor decodes and re-encodes through the core's own `parse_header` / `serialize_header`; whether any of its code followed FCEUX's is not recorded. Recorded v3.7.4 (T-PROV-OPEN-QUESTIONS, maintainer's approval 2026-12-12); the in-source citations are kept as written. See docs/originality-and-provenance.md (Section 1)
// and NOTICE for the complete, audited derivation record.
#![allow(
    clippy::cast_lossless,
    clippy::cast_possible_truncation,
    clippy::too_many_lines
)]
//! v1.7.0 "Forge" Workstream A2 — iNES / NES 2.0 header editor + read-only
//! "Cartridge Info" pane.
//!
//! Inspects (and optionally edits) the 16-byte iNES / NES 2.0 header of a ROM
//! file **on disk** — NOT the running core. The read-only Cartridge Info pane
//! (the small subset: mapper, submapper, mirroring, PRG/CHR sizes, battery,
//! region, console type, RAM sizes) is the default; an explicit "Edit header"
//! toggle reveals the editors and a "Write to file..." action.
//!
//! Decoding reuses the core's [`rustynes_core::rustynes_mappers::parse_header`],
//! so the editor can never drift from the loader. Writing uses
//! [`rustynes_core::rustynes_mappers::serialize_header_preserving`] over the
//! bytes the file held: only the fields you changed are rewritten, and every
//! bit the parser does not model (reserved bits, reserved Vs. PPU nibbles,
//! exponent-notation sizes you did not edit, iNES 1.0 padding) is kept. Until
//! v2.9.3 it wrote the canonical encoding, which zeroed all of those; since
//! v2.9.8 every header field is modelled and editable here. Source
//! inspiration: FCEUX `iNesHeaderEditor.cpp`. See `docs/cartridge-format.md`.
//!
//! Native-only: editing a file on disk needs `std::fs` + the `rfd` picker,
//! both native-only deps. The whole module is `cfg`-gated out of the wasm
//! build (no filesystem there).

use std::io::{Read, Seek, SeekFrom, Write};

use rustynes_core::rustynes_mappers::{
    ConsoleType, ExpansionDevice, ExtendedConsoleType, Header, Mirroring, Region, VsHardwareType,
    VsPpuType, parse_header, serialize_header_preserving,
};

/// Length of the iNES / NES 2.0 header in bytes.
const HEADER_LEN: usize = 16;

/// Persistent state of the header editor / Cartridge Info panel.
#[derive(Default)]
pub struct HeaderEditorState {
    /// The currently-loaded ROM path + its parsed header. `None` until a file
    /// is opened.
    loaded: Option<Loaded>,
    /// Master edit toggle. Off by default → the pane is read-only.
    editing: bool,
    /// Last status / error line.
    status: String,
    /// The chooser for the file to open (v3.8.2).
    open: crate::after_ui::Chooser,
}

/// The file chosen, and its header bytes or why they could not be read.
type Opened = (std::path::PathBuf, std::io::Result<[u8; HEADER_LEN]>);

struct Loaded {
    path: std::path::PathBuf,
    /// The parsed (and editable) header.
    header: Header,
    /// The 16 bytes the file held when `header` was parsed (or last written).
    /// Edits are written over these, so bits the parser does not model survive.
    original: [u8; HEADER_LEN],
    /// Raw PRG/CHR unit counts shown for editing (16 KiB / 8 KiB units). Only
    /// meaningful when the size is expressible in the standard notation (which
    /// the editor restricts to: at most `$EFF` units, since a byte-9 nibble of
    /// `$F` selects the exponent notation instead).
    prg_units: u16,
    chr_units: u16,
}

/// Render the Cartridge Info / header-editor window.
pub fn show(
    ctx: &egui::Context,
    detached: &mut std::collections::HashSet<&'static str>,
    open: &mut bool,
    state: &mut HeaderEditorState,
) {
    super::detachable_window(
        ctx,
        detached,
        "header_editor",
        crate::t!(HdrTitle),
        super::WindowCfg {
            default_pos: Some([120.0, 80.0]),
            default_size: Some([420.0, 460.0]),
            resizable: Some(true),
            ..Default::default()
        },
        open,
        |ui| {
            if ui.button(crate::t!(HdrOpenRomFile)).clicked() {
                let open = || {
                    let path = crate::after_ui::choose_file("NES ROM", &["nes", "unf", "unif"])?;
                    // Read only the 16-byte header rather than the whole ROM file.
                    let read = read_header_bytes(&path);
                    Some((path, read))
                };
                state
                    .open
                    .ask(crate::after_ui::For::Program, open, |opened, panels| {
                        if let Some(opened) = opened {
                            show_opened(panels.header, opened);
                        }
                    });
            }
            // What is chosen replaces what is here, edits and all: none can be made
            // until it is.
            if state.open.is_open() {
                ui.disable();
            }
            let Some(loaded) = state.loaded.as_mut() else {
                ui.separator();
                ui.weak(crate::t!(HdrOpenHint));
                return;
            };
            ui.monospace(crate::tf!(HdrFile, loaded.path.display()));
            ui.separator();
            ui.checkbox(&mut state.editing, crate::t!(HdrEditToggle));
            ui.separator();
            if state.editing {
                editor(ui, loaded);
                ui.separator();
                if ui.button(crate::t!(HdrWriteToFile)).clicked() {
                    let path = loaded.path.clone();
                    let header = serialize_header_preserving(&loaded.header, &loaded.original);
                    crate::after_ui::write(
                        crate::after_ui::For::Program,
                        move || match overwrite_header(&path, &header) {
                            Ok(()) => Ok((path, header)),
                            Err(e) => Err(e.to_string()),
                        },
                        |written, panels| show_written(panels.header, written),
                    );
                }
            } else {
                info_pane(ui, &loaded.header);
            }
            if !state.status.is_empty() {
                ui.separator();
                ui.weak(&state.status);
            }
        },
    );
}

/// The read-only Cartridge Info pane (the small subset, shipped first).
fn info_pane(ui: &mut egui::Ui, h: &Header) {
    egui::Grid::new("cart-info")
        .num_columns(2)
        .striped(true)
        .show(ui, |ui| {
            row(
                ui,
                crate::t!(HdrFormat),
                if h.is_nes2 { "NES 2.0" } else { "iNES 1.0" },
            );
            row(ui, "Mapper", &format!("{}", h.mapper_id));
            row(ui, "Submapper", &format!("{}", h.submapper));
            row(ui, crate::t!(HdrMirroring), &format!("{:?}", h.mirroring));
            row(
                ui,
                "PRG-ROM",
                &crate::tf!(HdrBytesKib, h.prg_size, h.prg_size / 1024),
            );
            row(
                ui,
                "CHR-ROM",
                &crate::tf!(HdrBytesKib, h.chr_size, h.chr_size / 1024),
            );
            row(ui, "PRG-RAM", &crate::tf!(HdrBytes, h.prg_ram_size));
            row(ui, "PRG-NVRAM", &crate::tf!(HdrBytes, h.prg_nvram_size));
            row(ui, "CHR-RAM", &crate::tf!(HdrBytes, h.chr_ram_size));
            row(ui, "CHR-NVRAM", &crate::tf!(HdrBytes, h.chr_nvram_size));
            row(
                ui,
                crate::t!(HdrBattery),
                if h.has_battery {
                    crate::t!(HdrYes)
                } else {
                    crate::t!(HdrNo)
                },
            );
            row(
                ui,
                "Trainer",
                if h.has_trainer {
                    crate::t!(HdrYes)
                } else {
                    crate::t!(HdrNo)
                },
            );
            row(ui, crate::t!(HdrRegion), &format!("{:?}", h.region));
            row(ui, crate::t!(HdrConsole), &format!("{:?}", h.console_type));
            if h.console_type == ConsoleType::VsSystem {
                row(ui, "Vs. PPU", &format!("{:?}", h.vs_ppu_type));
                if let Some(hw) = h.vs_hardware_type {
                    row(ui, "Vs. hardware", &format!("{hw:?}"));
                }
                row(
                    ui,
                    crate::t!(HdrVsDualBoard),
                    if h.is_vs_dual_system() {
                        crate::t!(HdrYes)
                    } else {
                        crate::t!(HdrNo)
                    },
                );
            }
            if let Some(ext) = h.extended_console_type {
                row(ui, "Extended console", &format!("{ext:?}"));
            }
            if h.is_nes2 {
                row(ui, "Misc. ROMs", &format!("{}", h.misc_rom_count));
                row(
                    ui,
                    "Expansion device",
                    &format!("{:?}", h.default_expansion_device),
                );
            }
            ui.end_row();
        });
}

fn row(ui: &mut egui::Ui, label: &str, value: &str) {
    ui.label(label);
    ui.monospace(value);
    ui.end_row();
}

/// A field for a size of up to `max` units. A larger one, which a file has in the other
/// notation, stays until it is changed.
fn units(value: &mut u16, max: u16) -> egui::DragValue<'_> {
    egui::DragValue::new(value)
        .range(0..=max)
        .clamp_existing_to_range(false)
}

/// The editor: combo boxes + numeric fields over the directly-bit-mapped
/// header fields. Sizes are edited in their unit counts (16 KiB / 8 KiB) so
/// the re-serialization stays in the standard (non-exponent) notation.
fn editor(ui: &mut egui::Ui, loaded: &mut Loaded) {
    let h = &mut loaded.header;
    ui.checkbox(&mut h.is_nes2, crate::t!(HdrNes2Toggle));
    let (max_mapper, max_units) = if h.is_nes2 {
        (4095, 0xEFF)
    } else {
        // iNES 1.0 has eight bits for the mapper and for each size. A larger number was
        // offered and written as its low byte, another mapper or no ROM (v3.8.3).
        h.mapper_id = h.mapper_id.min(255);
        if loaded.prg_units > 0xFF {
            loaded.prg_units = 0xFF;
            h.prg_size = 0xFF * 16 * 1024;
        }
        if loaded.chr_units > 0xFF {
            loaded.chr_units = 0xFF;
            h.chr_size = 0xFF * 8 * 1024;
        }
        (255, 0xFF)
    };
    ui.horizontal(|ui| {
        ui.label("Mapper:");
        ui.add(egui::DragValue::new(&mut h.mapper_id).range(0..=max_mapper));
        if h.is_nes2 {
            ui.label("Submapper:");
            ui.add(egui::DragValue::new(&mut h.submapper).range(0..=15));
        }
    });

    egui::ComboBox::from_label(crate::t!(HdrMirroring))
        .selected_text(format!("{:?}", h.mirroring))
        .show_ui(ui, |ui| {
            ui.selectable_value(&mut h.mirroring, Mirroring::Horizontal, "Horizontal");
            ui.selectable_value(&mut h.mirroring, Mirroring::Vertical, "Vertical");
            ui.selectable_value(&mut h.mirroring, Mirroring::FourScreen, "FourScreen");
        });
    // Keep the four-screen flag consistent with the mirroring choice (the
    // serializer reads both).
    h.four_screen = matches!(h.mirroring, Mirroring::FourScreen);

    ui.horizontal(|ui| {
        ui.label(crate::t!(HdrPrgUnits));
        if ui.add(units(&mut loaded.prg_units, max_units)).changed() {
            h.prg_size = usize::from(loaded.prg_units) * 16 * 1024;
        }
    });
    ui.horizontal(|ui| {
        ui.label(crate::t!(HdrChrUnits));
        if ui.add(units(&mut loaded.chr_units, max_units)).changed() {
            h.chr_size = usize::from(loaded.chr_units) * 8 * 1024;
        }
    });

    ui.checkbox(&mut h.has_battery, crate::t!(HdrBatteryRam));
    ui.checkbox(&mut h.has_trainer, crate::t!(HdrTrainerPresent));

    if h.is_nes2 {
        egui::ComboBox::from_label(crate::t!(HdrRegion))
            .selected_text(format!("{:?}", h.region))
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut h.region, Region::Ntsc, "NTSC");
                ui.selectable_value(&mut h.region, Region::Pal, "PAL");
                ui.selectable_value(&mut h.region, Region::Multi, "Multi");
                ui.selectable_value(&mut h.region, Region::Dendy, "Dendy");
            });
        egui::ComboBox::from_label(crate::t!(HdrConsole))
            .selected_text(format!("{:?}", h.console_type))
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut h.console_type, ConsoleType::Nes, "NES/Famicom");
                ui.selectable_value(&mut h.console_type, ConsoleType::VsSystem, "Vs. System");
                ui.selectable_value(
                    &mut h.console_type,
                    ConsoleType::Playchoice10,
                    "PlayChoice-10",
                );
                ui.selectable_value(&mut h.console_type, ConsoleType::Extended, "Extended");
            });
        // Byte 13 means something different per console type: keep only the
        // field the chosen console type has, as `parse_header` would.
        if h.console_type == ConsoleType::VsSystem {
            let hw = h.vs_hardware_type.get_or_insert(VsHardwareType::UniSystem);
            egui::ComboBox::from_label("Vs. hardware")
                .selected_text(format!("{hw:?}"))
                .show_ui(ui, |ui| {
                    for code in 0..=6 {
                        let t = VsHardwareType::from_nibble(code);
                        ui.selectable_value(hw, t, format!("{t:?}"));
                    }
                });
            egui::ComboBox::from_label("Vs. PPU")
                .selected_text(format!("{:?}", h.vs_ppu_type))
                .show_ui(ui, |ui| {
                    for code in 0..=0xF {
                        let t = VsPpuType::from_byte13_low_nibble(code);
                        // Several codes are reserved and read as the first one.
                        if code == 0 || t != VsPpuType::from_byte13_low_nibble(0) {
                            ui.selectable_value(&mut h.vs_ppu_type, t, format!("{t:?}"));
                        }
                    }
                });
        } else {
            h.vs_ppu_type = VsPpuType::None;
            h.vs_hardware_type = None;
        }
        if h.console_type == ConsoleType::Extended {
            let ext = h
                .extended_console_type
                .get_or_insert(ExtendedConsoleType::Regular);
            egui::ComboBox::from_label("Extended console")
                .selected_text(format!("{ext:?}"))
                .show_ui(ui, |ui| {
                    for code in 0..=0xC {
                        let t = ExtendedConsoleType::from_nibble(code);
                        ui.selectable_value(ext, t, format!("{t:?}"));
                    }
                });
        } else {
            h.extended_console_type = None;
        }
        for (label, size) in [
            ("PRG-RAM (bytes)", &mut h.prg_ram_size),
            ("PRG-NVRAM (bytes)", &mut h.prg_nvram_size),
            ("CHR-RAM (bytes)", &mut h.chr_ram_size),
            ("CHR-NVRAM (bytes)", &mut h.chr_nvram_size),
        ] {
            // The sizes a header can state (v3.8.3); any number could be typed, and
            // most were written as another.
            egui::ComboBox::from_label(label)
                .selected_text(size.to_string())
                .show_ui(ui, |ui| {
                    for shift in 0..=15 {
                        let bytes = if shift == 0 { 0 } else { 64u32 << shift };
                        ui.selectable_value(size, bytes, bytes.to_string());
                    }
                });
        }
        ui.horizontal(|ui| {
            ui.label("Misc. ROMs:");
            ui.add(egui::DragValue::new(&mut h.misc_rom_count).range(0..=3));
        });
        ui.horizontal(|ui| {
            // Edited as the raw 7-bit byte-15 code (`$00-$7F`); the decoded
            // device name is shown beside it.
            ui.label("Expansion device code:");
            let mut code = h.default_expansion_device.code();
            if ui
                .add(
                    egui::DragValue::new(&mut code)
                        .range(0..=0x7F)
                        .hexadecimal(2, false, true),
                )
                .changed()
            {
                h.default_expansion_device = ExpansionDevice::from_code(code);
            }
            ui.weak(format!("{:?}", h.default_expansion_device));
        });
    }

    ui.weak(crate::t!(HdrEditNote));
}

/// `size` in units of `kib` KiB, as far as the number goes.
fn units_of(size: usize, kib: usize) -> u16 {
    u16::try_from(size / (kib * 1024)).unwrap_or(u16::MAX)
}

/// Parse the header of the file that was opened, and seed the editor state.
fn show_opened(state: &mut HeaderEditorState, (path, read): Opened) {
    match read {
        Ok(bytes) => match parse_header(&bytes) {
            Ok(header) => {
                state.loaded = Some(Loaded {
                    path,
                    header,
                    original: bytes,
                    prg_units: units_of(header.prg_size, 16),
                    chr_units: units_of(header.chr_size, 8),
                });
                state.status = crate::t!(HdrStatusLoaded).into();
            }
            Err(e) => state.status = crate::tf!(HdrStatusInvalid, format!("{e:?}")),
        },
        Err(e) => state.status = crate::tf!(HdrStatusReadFailed, e),
    }
}

/// Read just the first [`HEADER_LEN`] bytes of a ROM file (the header).
fn read_header_bytes(path: &std::path::Path) -> std::io::Result<[u8; HEADER_LEN]> {
    // A FIFO would block `open` on the window thread (Antigravity on #630).
    crate::bounded_read::regular_file_metadata(path)?;
    let mut file = std::fs::File::open(path)?;
    let mut buf = [0u8; HEADER_LEN];
    file.read_exact(&mut buf)?;
    Ok(buf)
}

/// Say how a write went.
fn show_written(
    state: &mut HeaderEditorState,
    written: Result<(std::path::PathBuf, [u8; HEADER_LEN]), String>,
) {
    state.status = match written {
        Ok((path, header)) => {
            // The file now holds these bytes; the next write diffs against them.
            if let Some(loaded) = state.loaded.as_mut().filter(|l| l.path == path) {
                loaded.original = header;
            }
            crate::t!(HdrStatusWritten).into()
        }
        Err(e) => crate::tf!(HdrStatusWriteFailed, e),
    };
}

/// Overwrite the first [`HEADER_LEN`] bytes of the file in place via a seek +
/// partial write, leaving the ROM body untouched.
fn overwrite_header(path: &std::path::Path, header: &[u8; HEADER_LEN]) -> std::io::Result<()> {
    crate::after_ui::not_in_a_pass("a ROM's header was written");
    // Opening a FIFO for writing blocks until a reader appears, on the window
    // thread; the read half checks this, and the path may have been swapped
    // since (Antigravity on #630; the closed-PR review sweep).
    crate::bounded_read::regular_file_metadata(path)?;
    let mut file = std::fs::OpenOptions::new().write(true).open(path)?;
    let meta = file.metadata()?;
    // The pre-open check above keeps a FIFO from blocking `open`; this one, on
    // the opened descriptor, refuses a non-blocking device or directory
    // swapped in between the two (#654 review).
    if !meta.is_file() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "not a regular file",
        ));
    }
    // Guard against truncated files: the body after the header must exist.
    if meta.len() < HEADER_LEN as u64 {
        return Err(std::io::Error::new(
            std::io::ErrorKind::UnexpectedEof,
            "file too short to hold a header",
        ));
    }
    file.seek(SeekFrom::Start(0))?;
    file.write_all(header)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Draw the editor for `header`, twice; what it is then, and its unit counts.
    fn drawn(header: [u8; HEADER_LEN], ines: bool) -> (Header, u16, u16) {
        let mut state = HeaderEditorState::default();
        show_opened(&mut state, ("x.nes".into(), Ok(header)));
        let mut loaded = state.loaded.expect("a header");
        if ines {
            loaded.header.is_nes2 = false;
        }
        let ctx = egui::Context::default();
        for _ in 0..2 {
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| editor(ui, &mut loaded));
            out.textures_delta.clear();
        }
        (loaded.header, loaded.prg_units, loaded.chr_units)
    }

    /// Opening a file changes nothing in it. A size over the 0xEFF units that the plain
    /// notation has was cut to that when the editor was first drawn (review on #859).
    #[test]
    fn a_header_that_is_only_looked_at_stays_as_it_is() {
        let mut header = [0u8; HEADER_LEN];
        header[..8].copy_from_slice(b"NES\x1A\0\0\0\x08");
        // PRG 2^26 bytes and CHR 2^25, "exponent-multiplier notation".
        (header[4], header[5], header[9]) = (26 << 2, 25 << 2, 0xFF);
        let (h, prg, chr) = drawn(header, false);
        assert_eq!((h.prg_size, h.chr_size), (1 << 26, 1 << 25));
        assert_eq!((prg, chr), (4096, 4096));
        assert_eq!(serialize_header_preserving(&h, &header), header);
        // iNES 1.0 cannot say it, and its two bytes are not cut off (v3.8.3).
        let (h, prg, chr) = drawn(header, true);
        assert_eq!((h.prg_size, h.chr_size), (0xFF << 14, 0xFF << 13));
        assert_eq!((prg, chr), (0xFF, 0xFF));
    }

    /// A FIFO would block `open` on the window thread until a writer
    /// appears; it is refused before `open` is reached (Antigravity on #630).
    /// A hang here, not a failure, is what the missing check looks like.
    #[cfg(unix)]
    #[test]
    fn a_fifo_is_refused_without_blocking() {
        let dir = tempfile::tempdir().unwrap();
        let fifo = dir.path().join("pipe.nes");
        let made = std::process::Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .expect("mkfifo runs");
        assert!(made.success(), "mkfifo {}", fifo.display());
        let e = read_header_bytes(&fifo).unwrap_err();
        assert_eq!(e.kind(), std::io::ErrorKind::InvalidInput, "{e}");
    }

    /// The write half: `overwrite_header` opened the path for writing with no
    /// check, so a FIFO swapped in after the read blocked `open` until a
    /// reader appeared (Antigravity on #630, three rounds; the closed-PR
    /// review sweep). Run on a thread, so a regression fails on the timeout
    /// instead of hanging the suite (the blocked thread dies with the test
    /// process).
    #[cfg(unix)]
    #[test]
    fn a_fifo_is_refused_by_the_writer_without_blocking() {
        let dir = tempfile::tempdir().unwrap();
        let fifo = dir.path().join("pipe.nes");
        let made = std::process::Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .expect("mkfifo runs");
        assert!(made.success(), "mkfifo {}", fifo.display());
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(overwrite_header(&fifo, &[0u8; HEADER_LEN]));
        });
        let e = rx
            .recv_timeout(std::time::Duration::from_secs(10))
            .expect("opening a FIFO for writing must not block")
            .unwrap_err();
        assert_eq!(e.kind(), std::io::ErrorKind::InvalidInput, "{e}");
    }
}
