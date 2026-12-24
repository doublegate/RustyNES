//! Cycle trace logger panel (v1.1.0 beta.2, Workstream C, T-110-C2).
//!
//! Toggles the core's `debug-hooks` cycle-trace ring (`Nes::set_trace_enabled`),
//! shows the most-recent instructions (CPU register file + a disassembly of the
//! instruction at each recorded PC), and exports the full ring to a text file.
//! Read-only inspection; the ring is output-only in the core, so determinism is
//! unaffected.

use rustynes_core::{Nes, TraceRec};

use crate::symbols::SymbolMap;

/// How many tail records the live view renders (the ring holds far more; the
/// full set is written by Export).
const TAIL_ROWS: usize = 128;

/// Trace panel state.
#[derive(Debug, Default)]
pub struct TracePanelState {
    /// Last export result (path written, or an error), shown under the toolbar.
    pub export_status: Option<String>,
    /// An export being written (v3.8.2).
    #[cfg(not(target_arch = "wasm32"))]
    export: crate::after_ui::Reply<String>,
}

/// Disassemble the single instruction at `rec.pc` into `"MNE operand"` (peeking
/// the current bus — accurate for ROM code, the usual trace target).
fn disasm_one(nes: &mut Nes, pc: u16) -> String {
    let mut w = [0u8; 3];
    for (i, slot) in w.iter_mut().enumerate() {
        *slot = nes.cpu_bus_peek(pc.wrapping_add(i as u16));
    }
    // `w` holds only 3 bytes; a 3-byte instruction's disassembler may peek
    // `pc+3` (or wrap to `pc-1`), so use the safe `.get().unwrap_or(0)` pattern
    // — `& 3` would index past the array and panic (gemini/Copilot #42).
    let lines = rustynes_core::rustynes_cpu::disassemble_at(
        |a| {
            let off = a.wrapping_sub(pc) as usize;
            w.get(off).copied().unwrap_or(0)
        },
        pc,
        1,
    );
    lines.first().map_or_else(
        || "???".to_string(),
        |l| format!("{} {}", l.mnemonic, l.operand),
    )
}

/// Format one record as a fixed-width trace line. `label` (v1.4.0 D1) is the
/// loaded symbol for `r.pc`, appended in `<label>` form when present.
fn fmt_rec(disasm: &str, r: &TraceRec, label: Option<&str>) -> String {
    let label = label.map_or_else(String::new, |l| format!("  <{l}>"));
    format!(
        "{:04X}  A:{:02X} X:{:02X} Y:{:02X} S:{:02X} P:{:02X}  CYC:{:<12}  {}{}",
        r.pc, r.a, r.x, r.y, r.s, r.p, r.cycle, disasm, label
    )
}

/// Render the trace panel. `symbols` (v1.4.0 D1) annotates each record's PC
/// with its loaded label.
pub fn show(
    ctx: &egui::Context,
    detached: &mut std::collections::HashSet<&'static str>,
    open: &mut bool,
    state: &mut TracePanelState,
    nes: &mut Nes,
    symbols: &SymbolMap,
) {
    super::detachable_window(
        ctx,
        detached,
        "trace",
        "Trace",
        super::WindowCfg {
            default_size: Some([460.0, 360.0]),
            ..Default::default()
        },
        open,
        |ui| {
            ui.horizontal(|ui| {
                let mut on = nes.trace_enabled();
                if ui.checkbox(&mut on, "Record").changed() {
                    nes.set_trace_enabled(on);
                }
                if ui.button("Clear").clicked() {
                    nes.clear_trace();
                    state.export_status = None;
                }
                ui.label(format!("{} recs", nes.trace_len()));
                // Export the full ring to a text file (native only — no
                // filesystem on wasm). A one-shot debug dump.
                #[cfg(not(target_arch = "wasm32"))]
                if ui.button("Export…").clicked() {
                    let (records, text) = trace_text(nes, symbols);
                    state.export.write(move || export_trace(records, &text));
                }
                #[cfg(not(target_arch = "wasm32"))]
                if let Some(said) = state.export.take() {
                    state.export_status = Some(said);
                }
            });
            if let Some(s) = &state.export_status {
                ui.weak(s);
            }
            ui.separator();

            // Live tail: the most-recent TAIL_ROWS records, disassembled.
            let tail = nes.trace_tail_vec(TAIL_ROWS);
            let lines: Vec<String> = tail
                .iter()
                .map(|r| {
                    let d = disasm_one(nes, r.pc);
                    fmt_rec(&d, r, symbols.label(r.pc))
                })
                .collect();
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .stick_to_bottom(true)
                .show(ui, |ui| {
                    if lines.is_empty() {
                        ui.weak("(no records — enable Record and run a frame)");
                    }
                    for line in &lines {
                        ui.monospace(line);
                    }
                });
        },
    );
}

/// The entire trace ring, a line a record, and how many there are.
#[cfg(not(target_arch = "wasm32"))]
fn trace_text(nes: &mut Nes, symbols: &SymbolMap) -> (usize, String) {
    let recs = nes.trace_records();
    let mut out = String::with_capacity(recs.len() * 64);
    for r in &recs {
        let d = disasm_one(nes, r.pc);
        out.push_str(&fmt_rec(&d, r, symbols.label(r.pc)));
        out.push('\n');
    }
    (recs.len(), out)
}

/// Write the text to `<temp>/rustynes-trace.log`. Returns a status string (the
/// path on success, or the error). Runs after the interface pass, with the
/// console let go (v3.8.2).
#[cfg(not(target_arch = "wasm32"))]
fn export_trace(records: usize, text: &str) -> String {
    let path = std::env::temp_dir().join("rustynes-trace.log");
    match crate::atomic_write::write_atomic(&path, text.as_bytes()) {
        Ok(()) => format!("wrote {records} records to {}", path.display()),
        Err(e) => format!("export failed: {e}"),
    }
}
