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
//! APU panel — per-channel waveform scope (T-53-005).
//!
//! Each redraw appends the current per-channel output samples into a
//! rolling ring buffer; the scope plots the last N samples per channel.
//! The tap is lightweight (5 `u8` reads per polled frame) and only runs
//! when the panel is visible.
//!
//! v3.7.4 adds two read-only sections below the scopes:
//!
//! - **DMC internals** (DB-1): the output unit's shift register and bits
//!   remaining, the sample buffer, the memory reader's current address and
//!   bytes remaining, and whether a DMA request is pending — the state the
//!   channel's 7-bit output does not show (nesdev *APU DMC*).
//! - **Controller ports** (DB-5): for `$4016` and `$4017`, the strobe latch,
//!   the 4021 shift register, the owed clock edge and the next bit a read
//!   returns (nesdev *Standard controller*). The ports sit in the same 2A03
//!   register block as the APU, which is why they share this window.
//!
//! Both are rendered from [`rustynes_core::DmcDebugView`] /
//! [`rustynes_core::ControllerDebugView`] through the pure `dmc_rows` /
//! `controller_rows` formatters, so the tests pin the text against a real
//! machine's snapshot without an egui context. Taking either view reads
//! `const` getters only; the determinism contract is untouched.

use rustynes_core::{ControllerDebugView, DmcDebugView, Nes};

const SCOPE_LEN: usize = 256;

/// Persistent state of the APU panel.
#[derive(Debug, Default)]
pub struct ApuPanelState {
    /// Rolling per-channel sample histories.
    pulse1: ScopeRing,
    pulse2: ScopeRing,
    triangle: ScopeRing,
    noise: ScopeRing,
    dmc: ScopeRing,
}

#[derive(Debug)]
struct ScopeRing {
    buf: [f32; SCOPE_LEN],
    head: usize,
}

impl Default for ScopeRing {
    fn default() -> Self {
        Self {
            buf: [0.0; SCOPE_LEN],
            head: 0,
        }
    }
}

impl ScopeRing {
    fn push(&mut self, v: f32) {
        self.buf[self.head] = v;
        self.head = (self.head + 1) % SCOPE_LEN;
    }
    /// Returns samples in chronological order (oldest first).
    fn snapshot(&self) -> Vec<f32> {
        let mut out = Vec::with_capacity(SCOPE_LEN);
        for i in 0..SCOPE_LEN {
            out.push(self.buf[(self.head + i) % SCOPE_LEN]);
        }
        out
    }
}

pub fn show(
    ctx: &egui::Context,
    detached: &mut std::collections::HashSet<&'static str>,
    open: &mut bool,
    state: &mut ApuPanelState,
    nes: &mut Nes,
) {
    let apu = nes.apu_snapshot();
    let dmc = nes.dmc_snapshot();
    let ports = [nes.controller_snapshot(0), nes.controller_snapshot(1)];
    state.pulse1.push(f32::from(apu.pulse1) / 15.0);
    state.pulse2.push(f32::from(apu.pulse2) / 15.0);
    state.triangle.push(f32::from(apu.triangle) / 15.0);
    state.noise.push(f32::from(apu.noise) / 15.0);
    state.dmc.push(f32::from(apu.dmc) / 127.0);

    super::detachable_window(
        ctx,
        detached,
        "apu",
        "APU",
        super::WindowCfg {
            default_pos: Some([560.0, 480.0]),
            default_size: Some([420.0, 360.0]),
            ..Default::default()
        },
        open,
        |ui| {
            ui.horizontal(|ui| {
                ui.monospace(format!(
                    "P1 {:>2}  P2 {:>2}  TRI {:>2}  NSE {:>2}  DMC {:>3}",
                    apu.pulse1, apu.pulse2, apu.triangle, apu.noise, apu.dmc
                ));
                if apu.frame_irq {
                    ui.colored_label(egui::Color32::YELLOW, "FRAME-IRQ");
                }
                if apu.dmc_irq {
                    ui.colored_label(egui::Color32::ORANGE, "DMC-IRQ");
                }
            });
            ui.separator();
            scope(ui, "Pulse 1", &state.pulse1, egui::Color32::LIGHT_BLUE);
            scope(ui, "Pulse 2", &state.pulse2, egui::Color32::LIGHT_GREEN);
            scope(ui, "Triangle", &state.triangle, egui::Color32::LIGHT_YELLOW);
            scope(ui, "Noise", &state.noise, egui::Color32::LIGHT_RED);
            scope(ui, "DMC", &state.dmc, egui::Color32::WHITE);
            ui.separator();
            egui::CollapsingHeader::new("DMC internals")
                .default_open(true)
                .show(ui, |ui| {
                    for row in dmc_rows(&dmc) {
                        ui.monospace(row);
                    }
                });
            egui::CollapsingHeader::new("Controller ports ($4016 / $4017)")
                .default_open(false)
                .show(ui, |ui| {
                    for (port, view) in ports.iter().enumerate() {
                        if let Some(view) = view {
                            ui.monospace(controller_rows(port, *view));
                        } else {
                            ui.weak(format!(
                                "${:04X}  Four Score or another device: see Input Display",
                                0x4016 + port
                            ));
                        }
                    }
                });
        },
    );
}

/// The DMC internals as panel rows (v3.7.4 DB-1). Pure, so the tests pin the
/// exact text against a snapshot of a running machine.
fn dmc_rows(d: &DmcDebugView) -> [String; 4] {
    let buffer = d
        .sample_buffer
        .map_or_else(|| "empty".to_owned(), |b| format!("${b:02X}"));
    [
        format!(
            "shifter {:08b}  bits left {}  {}",
            d.shift_register,
            d.bits_remaining,
            if d.silence { "silent" } else { "playing" }
        ),
        format!("buffer  {buffer:<5}  DAC {:>3}", d.dac),
        format!(
            "reader  addr ${:04X}  bytes left {}",
            d.current_addr, d.bytes_remaining
        ),
        format!(
            "DMA {}  IRQ {}  loop {}",
            if d.dma_pending { "PENDING" } else { "idle" },
            if d.irq_enable { "on" } else { "off" },
            if d.loop_flag { "on" } else { "off" }
        ),
    ]
}

/// One controller port as a panel row (v3.7.4 DB-5). Pure, for the tests.
fn controller_rows(port: usize, c: ControllerDebugView) -> String {
    format!(
        "${:04X}  strobe {}  shift {:08b}{}  next bit {}  held {:08b}",
        0x4016 + port,
        u8::from(c.strobe),
        c.shift_register,
        if c.pending_shift { " (shift owed)" } else { "" },
        c.next_bit,
        c.buttons
    )
}

fn scope(ui: &mut egui::Ui, label: &str, ring: &ScopeRing, color: egui::Color32) {
    ui.label(label);
    let samples = ring.snapshot();
    let (rect, _) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 40.0), egui::Sense::hover());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 2.0, egui::Color32::from_black_alpha(180));
    let width = rect.width();
    let height = rect.height();
    let mut points = Vec::with_capacity(samples.len());
    for (i, &s) in samples.iter().enumerate() {
        let x = rect.min.x + (i as f32 / samples.len() as f32) * width;
        // Sample is 0..=1; we plot it as the inverted Y axis.
        let y = rect.max.y - s.clamp(0.0, 1.0) * height;
        points.push(egui::pos2(x, y));
    }
    painter.add(egui::Shape::line(points, egui::Stroke::new(1.0, color)));
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustynes_core::Buttons;

    /// An NROM-128 image whose code is `program` at `$C000`, RESET at `$C000`
    /// and NMI / IRQ at an `RTI`; the rest of PRG is zero. Planted here, never
    /// a dump.
    fn nrom(program: &[u8]) -> Vec<u8> {
        let mut prg = vec![0u8; 16 * 1024];
        prg[..program.len()].copy_from_slice(program);
        prg[0x3FF0] = 0x40; // RTI at $FFF0
        prg[0x3FFA..0x3FFC].copy_from_slice(&[0xF0, 0xFF]);
        prg[0x3FFC..0x3FFE].copy_from_slice(&[0x00, 0xC0]);
        prg[0x3FFE..0x4000].copy_from_slice(&[0xF0, 0xFF]);
        let mut rom = b"NES\x1A".to_vec();
        rom.extend_from_slice(&[1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        rom.extend_from_slice(&prg);
        rom
    }

    /// Run past power-on: the first `run_frame` returns at once (the PPU powers
    /// on at the end of a frame), so three calls give two whole frames.
    fn run_two_frames(nes: &mut Nes) {
        for _ in 0..3 {
            nes.run_frame();
        }
        assert!(nes.cpu().cycles > 50_000, "two frames ran");
    }

    /// Play a 17-byte all-zero sample from `$FFC0` at the fastest rate, from
    /// a DAC of 64, then spin. Every sample bit is 0, so each output clock
    /// steps the DAC down by 2 until it floors at 0.
    const DMC_PROGRAM: &[u8] = &[
        0xA9, 0x40, 0x8D, 0x11, 0x40, // lda #$40; sta $4011 (DAC 64)
        0xA9, 0x0F, 0x8D, 0x10, 0x40, // lda #$0F; sta $4010 (rate 15, no IRQ, no loop)
        0xA9, 0xFF, 0x8D, 0x12, 0x40, // lda #$FF; sta $4012 (address $FFC0)
        0xA9, 0x01, 0x8D, 0x13, 0x40, // lda #$01; sta $4013 (17 bytes)
        0xA9, 0x10, 0x8D, 0x15, 0x40, // lda #$10; sta $4015 (start)
        0x4C, 0x19, 0xC0, // jmp $C019
    ];

    #[test]
    fn dmc_rows_mid_sample_keep_the_reader_invariant() {
        let mut nes = Nes::from_rom(&nrom(DMC_PROGRAM)).expect("rom");
        // Run until the sample has started: the five stores, then a few
        // hundred cycles, well short of the ~7,300 the sample lasts.
        for _ in 0..80 {
            nes.step_instruction();
        }
        let d = nes.dmc_snapshot();
        // The memory reader advances the address once per byte it fetches,
        // so address and count stay in step mid-sample (nesdev APU DMC,
        // "Memory reader").
        assert!((1..17).contains(&d.bytes_remaining), "mid-sample: {d:?}");
        assert_eq!(
            u32::from(d.current_addr) - 0xFFC0,
            17 - u32::from(d.bytes_remaining),
            "address and count out of step: {d:?}"
        );
        let rows = dmc_rows(&d);
        assert_eq!(
            rows[2],
            format!(
                "reader  addr ${:04X}  bytes left {}",
                d.current_addr, d.bytes_remaining
            )
        );
        assert!(rows[3].ends_with("IRQ off  loop off"), "{rows:?}");
    }

    #[test]
    fn dmc_shifter_tracks_bits_remaining_on_an_all_ones_sample() {
        // The same player, but the 17 bytes at `$C040` are all `$FF` and the
        // DAC starts at 0. A loaded byte is `$FF` and the output unit shifts
        // right once per bit, so while playing the shifter must read
        // `$FF >> (8 - bits_remaining)` (nesdev APU DMC, "Output unit").
        let mut program = DMC_PROGRAM.to_vec();
        program[1] = 0x00; // DAC 0
        program[11] = 0x01; // address $C040
        let mut rom = nrom(&program);
        rom[16 + 0x40..16 + 0x51].fill(0xFF);
        let mut nes = Nes::from_rom(&rom).expect("rom");
        let mut checked = 0;
        for _ in 0..1_500 {
            nes.step_instruction();
            let d = nes.dmc_snapshot();
            if d.silence || d.bits_remaining == 0 {
                continue;
            }
            assert_eq!(
                d.shift_register,
                0xFF >> (8 - d.bits_remaining),
                "shifter out of step: {d:?}"
            );
            assert!(
                dmc_rows(&d)[0].starts_with(&format!("shifter {:08b}", d.shift_register)),
                "{d:?}"
            );
            checked += 1;
        }
        assert!(checked > 100, "the sample played ({checked} checks)");
    }

    #[test]
    fn dmc_rows_after_the_sample_match_the_hand_derived_state() {
        let mut nes = Nes::from_rom(&nrom(DMC_PROGRAM)).expect("rom");
        // Two frames is ~59,000 cycles; the sample is 17 x 8 x 54 = 7,344.
        run_two_frames(&mut nes);
        let d = nes.dmc_snapshot();
        let rows = dmc_rows(&d);
        // 136 zero bits from 64 floor the DAC at 0; the reader stopped one
        // past the 17th byte; the buffer drained; no DMA is owed.
        assert!(
            rows[0].starts_with("shifter 00000000  bits left "),
            "{rows:?}"
        );
        assert!(rows[0].ends_with("silent"), "{rows:?}");
        assert_eq!(rows[1], "buffer  empty  DAC   0");
        assert_eq!(rows[2], "reader  addr $FFD1  bytes left 0");
        assert_eq!(rows[3], "DMA idle  IRQ off  loop off");
    }

    /// Hold A + Start, strobe `$4016` high then low, read `$4016` three
    /// times, then spin.
    const PAD_PROGRAM: &[u8] = &[
        0xA9, 0x01, 0x8D, 0x16, 0x40, // lda #$01; sta $4016 (strobe high)
        0xA9, 0x00, 0x8D, 0x16, 0x40, // lda #$00; sta $4016 (strobe low: latch)
        0xAD, 0x16, 0x40, // lda $4016 (A)
        0xAD, 0x16, 0x40, // lda $4016 (B)
        0xAD, 0x16, 0x40, // lda $4016 (Select)
        0x4C, 0x13, 0xC0, // jmp $C013
    ];

    #[test]
    fn controller_rows_after_three_reads_match_the_hand_derived_state() {
        let mut nes = Nes::from_rom(&nrom(PAD_PROGRAM)).expect("rom");
        nes.set_buttons(0, Buttons::A | Buttons::START);
        run_two_frames(&mut nes);
        let p1 = nes.controller_snapshot(0).expect("port 0");
        // Latched 0000_1001; three reads, each run's end shifting a 1 in from
        // the left: the first read leaves a shift owed, the next two apply
        // one each and owe one more. 1001 -> 1000_0100 -> 1100_0010, and the
        // owed edge makes the next bit Start's.
        assert_eq!(
            controller_rows(0, p1),
            "$4016  strobe 0  shift 11000010 (shift owed)  next bit 1  held 00001001"
        );
        // Port 2 latched nothing and was never read.
        let p2 = nes.controller_snapshot(1).expect("port 1");
        assert_eq!(
            controller_rows(1, p2),
            "$4017  strobe 0  shift 00000000  next bit 0  held 00000000"
        );
        assert!(nes.controller_snapshot(2).is_none());
        // With the Four Score on, reads follow the adapter's sequence, not
        // the pad's register, so the view declines rather than mislead.
        nes.set_four_score(true);
        assert!(nes.controller_snapshot(0).is_none());
        assert!(nes.controller_snapshot(1).is_none());
    }

    #[test]
    fn controller_rows_while_strobe_is_high_show_the_a_button() {
        // Strobe high and leave it there.
        let program = [
            0xA9, 0x01, 0x8D, 0x16, 0x40, // lda #$01; sta $4016
            0x4C, 0x05, 0xC0, // jmp $C005
        ];
        let mut nes = Nes::from_rom(&nrom(&program)).expect("rom");
        nes.set_buttons(0, Buttons::A);
        run_two_frames(&mut nes);
        let p1 = nes.controller_snapshot(0).expect("port 0");
        assert_eq!(
            controller_rows(0, p1),
            "$4016  strobe 1  shift 00000001  next bit 1  held 00000001"
        );
    }

    #[test]
    fn taking_the_views_changes_no_state() {
        let mut nes = Nes::from_rom(&nrom(PAD_PROGRAM)).expect("rom");
        nes.set_buttons(0, Buttons::A | Buttons::START);
        run_two_frames(&mut nes);
        let before = nes.snapshot();
        for _ in 0..3 {
            let _ = nes.apu_snapshot();
            let _ = nes.dmc_snapshot();
            let _ = nes.controller_snapshot(0);
            let _ = nes.controller_snapshot(1);
        }
        assert_eq!(before, nes.snapshot());
    }
}
