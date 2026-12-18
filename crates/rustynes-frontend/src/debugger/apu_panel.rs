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
//! v3.7.5 adds, for EPSM cartridges only, an **EPSM (YMF288)** section: the
//! chip's mode, flags and rhythm ROM, one row per voice (six FM channels,
//! three SSG channels, six drums) with what its registers say and whether it is
//! sounding, a checkbox per voice to mute it, and the two register banks. The
//! mutes are the chip's own (`Nes::set_epsm_muted`): they change only what is
//! heard, and the checkboxes read them back from the machine every frame, so
//! they cannot drift from it. The board sits on the same `$4016` port block as
//! the controllers, which is why it shares this window.
//!
//! The two v3.7.4 sections are rendered from [`rustynes_core::DmcDebugView`] /
//! [`rustynes_core::ControllerDebugView`] through the pure `dmc_rows` /
//! `controller_rows` formatters, so the tests pin the text against a real
//! machine's snapshot without an egui context. Taking either view reads
//! `const` getters only; the determinism contract is untouched.

use rustynes_core::rustynes_apu::ymf288::{Bank, VOICE_NAMES, VOICES, Ymf288};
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
    let epsm = nes.epsm().map(EpsmView::of);
    let mut muted = epsm.as_ref().map_or(0, |view| view.muted);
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
            // Wide enough for the longest voice row on an EPSM cartridge.
            default_size: Some(if epsm.is_some() {
                [620.0, 560.0]
            } else {
                [420.0, 360.0]
            }),
            // The EPSM section's voices and register banks outgrow a screen.
            vscroll: true,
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
            if let Some(view) = &epsm {
                epsm_section(ui, view, &mut muted);
            }
        },
    );
    if epsm.as_ref().is_some_and(|view| view.muted != muted) {
        nes.set_epsm_muted(muted);
    }
}

/// What the panel shows of the EPSM, taken before the window is drawn.
struct EpsmView {
    status: String,
    voices: [String; VOICES],
    /// The two banks, formatted only while the register grid is open.
    registers: [[u8; 256]; 2],
    muted: u16,
}

impl EpsmView {
    fn of(chip: &Ymf288) -> Self {
        Self {
            status: epsm_status(chip),
            voices: epsm_voices(chip),
            registers: [Bank::A, Bank::B]
                .map(|bank| core::array::from_fn(|r| chip.register(bank, r as u8))),
            muted: chip.muted(),
        }
    }
}

/// The EPSM section. A checkbox edits `muted`; the caller applies it.
fn epsm_section(ui: &mut egui::Ui, view: &EpsmView, muted: &mut u16) {
    egui::CollapsingHeader::new("EPSM (YMF288)")
        .default_open(true)
        .show(ui, |ui| {
            ui.monospace(&view.status);
            for (voice, row) in view.voices.iter().enumerate() {
                ui.horizontal(|ui| {
                    let mut heard = *muted >> voice & 1 == 0;
                    let toggle = ui
                        .checkbox(&mut heard, "")
                        .on_hover_text("Heard / muted (only what you hear changes)");
                    // The row names the voice, for a screen reader too.
                    let name = ui.monospace(row);
                    if toggle.labelled_by(name.id).changed() {
                        *muted ^= 1 << voice;
                    }
                });
            }
            if *muted != 0 && ui.button("Hear every voice").clicked() {
                *muted = 0;
            }
            egui::CollapsingHeader::new("Registers")
                .default_open(false)
                .show(ui, |ui| {
                    for (name, bank) in ["A", "B"].iter().zip(&view.registers) {
                        ui.label(format!("Bank {name}"));
                        for row in register_rows(bank) {
                            ui.monospace(row);
                        }
                    }
                });
        });
}

/// The chip's mode, flags and rhythm ROM. Pure, for the tests.
fn epsm_status(chip: &Ymf288) -> String {
    use rustynes_core::rustynes_apu::ymf288::{STATUS_TIMER_A, STATUS_TIMER_B};
    let status = chip.status();
    let flag = |bit: u8, name: &'static str| if status & bit != 0 { name } else { "--" };
    format!(
        "{}  flags {} {}  /IRQ {}  rhythm ROM {}, total level {:2}",
        if chip.is_ymf288_mode() {
            "YMF288 mode"
        } else {
            "YM2608 mode"
        },
        flag(STATUS_TIMER_A, "TA"),
        flag(STATUS_TIMER_B, "TB"),
        if chip.irq() { "LOW" } else { "high" },
        if chip.has_rhythm_rom() {
            "loaded"
        } else {
            "missing"
        },
        // `$11` scales every drum: at 0 a playing drum is nearly silent.
        chip.register(Bank::A, 0x11) & 0x3F,
    )
}

/// One row per voice, in [`VOICE_NAMES`] order: what its registers say and
/// whether it is sounding. Pure, for the tests.
fn epsm_voices(chip: &Ymf288) -> [String; VOICES] {
    let a = |r: u8| chip.register(Bank::A, r);
    let pan = |v: u8| match v >> 6 {
        3 => "LR",
        2 => "L ",
        1 => " R",
        _ => "--",
    };
    let six_channels = a(0x29) & 0x80 != 0;
    core::array::from_fn(|voice| {
        let name = VOICE_NAMES[voice];
        match voice {
            0..6 => {
                let bank = if voice < 3 { Bank::A } else { Bank::B };
                let r = |reg: u8| chip.register(bank, reg + (voice % 3) as u8);
                let keyed: String = chip
                    .fm_keyed(voice)
                    .unwrap_or_default()
                    .iter()
                    .zip(['1', '2', '3', '4'])
                    .map(|(&on, digit)| if on { digit } else { '-' })
                    .collect();
                let fnum = u16::from(r(0xA4) & 7) << 8 | u16::from(r(0xA0));
                let note = if voice >= 3 && !six_channels {
                    "  off ($29 D7)"
                } else if voice == 2 && a(0x27) & 0x40 != 0 {
                    // S1-S3 then take their pitch from `$A8-$AE`; the row's is
                    // S4's.
                    "  3-slot ($27)"
                } else {
                    ""
                };
                format!(
                    "{name:<10} keyed {keyed}  block {} F {fnum:4}  alg {} fb {}  {}{note}",
                    r(0xA4) >> 3 & 7,
                    r(0xB0) & 7,
                    r(0xB0) >> 3 & 7,
                    pan(r(0xB4)),
                )
            }
            6..9 => {
                let channel = (voice - 6) as u8;
                let period = u16::from(a(channel * 2 + 1) & 0x0F) << 8 | u16::from(a(channel * 2));
                let volume = a(0x08 + channel);
                let level = if volume & 0x10 != 0 {
                    "env".to_owned()
                } else {
                    format!("{:3}", volume & 0x0F)
                };
                let on = |bit: u8| {
                    if a(0x07) >> bit & 1 == 0 {
                        "on "
                    } else {
                        "off"
                    }
                };
                format!(
                    "{name:<10} period {period:4}  level {level}  tone {}  noise {}",
                    on(channel),
                    on(channel + 3),
                )
            }
            _ => {
                let drum = (voice - 9) as u8;
                let control = a(0x18 + drum);
                format!(
                    "{name:<10} {}  level {:2}  {}",
                    if chip.drum_playing(usize::from(drum)) == Some(true) {
                        "PLAYING"
                    } else {
                        "idle   "
                    },
                    control & 0x1F,
                    pan(control),
                )
            }
        }
    })
}

/// One bank as sixteen rows of sixteen bytes. Pure, for the tests.
fn register_rows(bank: &[u8; 256]) -> Vec<String> {
    bank.as_chunks::<16>()
        .0
        .iter()
        .enumerate()
        .map(|(row, bytes)| {
            let bytes: Vec<String> = bytes.iter().map(|b| format!("{b:02X}")).collect();
            format!("${row:X}0  {}", bytes.join(" "))
        })
        .collect()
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

    /// A bare chip, written as a game would: `(bank B, register, data)`.
    fn epsm(writes: &[(bool, u8, u8)]) -> Ymf288 {
        use rustynes_core::rustynes_apu::ymf288::EPSM_CLOCK_HZ;
        let mut chip = Ymf288::new(EPSM_CLOCK_HZ);
        for &(bank_b, register, data) in writes {
            chip.write(bank_b, false, register);
            chip.write(bank_b, true, data);
            chip.run(1000);
        }
        chip
    }

    /// v3.7.5 (D8) — `$28` bits 4-7 key S1-S4, and the row shows them in that
    /// order: each alone, so that two swapped operators would show.
    #[test]
    fn each_operator_shows_in_its_own_place() {
        for (bit, want) in [(4, "1---"), (5, "-2--"), (6, "--3-"), (7, "---4")] {
            let chip = epsm(&[(false, 0x28, 1 << bit)]);
            let row = &epsm_voices(&chip)[0];
            assert!(row.contains(&format!("keyed {want}")), "{row}");
        }
    }

    /// v3.7.5 (D8) — the states the first test leaves out: a timer flag and its
    /// interrupt, a rhythm ROM, a sounding drum and a fixed SSG level.
    #[test]
    fn epsm_rows_show_flags_drums_and_levels() {
        let mut chip = epsm(&[
            // Timer A at its shortest, loaded, its flag and interrupt enabled.
            (false, 0x24, 0xFF),
            (false, 0x25, 0x03),
            (false, 0x29, 0x81),
            (false, 0x27, 0x45),
            (false, 0x08, 0x0C),
        ]);
        chip.set_rhythm_rom(Some(std::sync::Arc::new([0x5A; 8192])));
        for (register, data) in [(0x11, 0x3F), (0x18, 0xDF), (0x10, 0x01)] {
            chip.write(false, false, register);
            chip.write(false, true, data);
        }
        chip.run(144 * 10);
        let status = epsm_status(&chip);
        assert!(status.contains("flags TA --"), "{status}");
        assert!(status.contains("/IRQ LOW"), "{status}");
        assert!(
            status.ends_with("rhythm ROM loaded, total level 63"),
            "{status}"
        );
        let rows = epsm_voices(&chip);
        assert!(rows[9].contains("PLAYING  level 31  LR"), "{}", rows[9]);
        assert!(rows[10].contains("idle"), "{}", rows[10]);
        assert!(rows[2].ends_with("3-slot ($27)"), "{}", rows[2]);
        assert!(rows[6].contains("level  12"), "{}", rows[6]);
    }

    /// v3.7.5 (D8) — only `$27` D6 splits FM3's operators, as in the chip; D7
    /// alone was the YM2608's CSM mode, which the YMF288 does not have.
    #[test]
    fn only_d6_marks_the_three_slot_mode() {
        for (mode, want) in [(0x00, false), (0x40, true), (0x80, false), (0xC0, true)] {
            let row = &epsm_voices(&epsm(&[(false, 0x27, mode)]))[2];
            assert_eq!(row.contains("3-slot"), want, "{mode:02X}: {row}");
        }
    }

    /// v3.7.5 (D8) — clicking a voice's checkbox flips that voice's mute and no
    /// other, and clicking again hears it again.
    #[test]
    fn clicking_a_voice_mutes_it() {
        let view = EpsmView::of(&epsm(&[]));
        let ctx = egui::Context::default();
        let mut muted = 0;
        let draw = |events: Vec<egui::Event>, muted: &mut u16| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(900.0, 4000.0),
                )),
                events,
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| epsm_section(ui, &view, muted));
            output.textures_delta.clear();
            output
                .shapes
                .iter()
                .filter_map(|clipped| match &clipped.shape {
                    egui::Shape::Text(t) => {
                        Some((t.galley.text().to_owned(), t.visual_bounding_rect()))
                    }
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        for voice in [0, 7, 14] {
            let row = draw(vec![], &mut muted)
                .into_iter()
                .find(|(text, _)| text.starts_with(VOICE_NAMES[voice]))
                .unwrap()
                .1;
            // The checkbox sits just left of its row.
            let at = egui::pos2(row.left() - 14.0, row.center().y);
            for want in [1 << voice, 0] {
                for pressed in [true, false] {
                    let button = egui::Event::PointerButton {
                        pos: at,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::default(),
                    };
                    draw(vec![egui::Event::PointerMoved(at), button], &mut muted);
                }
                assert_eq!(muted, want, "{}", VOICE_NAMES[voice]);
            }
        }
    }

    /// v3.7.5 (D8) — each voice's row reads its own registers.
    #[test]
    fn epsm_rows_read_each_voices_registers() {
        let chip = epsm(&[
            (false, 0x29, 0x80),
            // FM5 (bank B, second channel): block 4, F 0x26D, algorithm 7,
            // feedback 3, left only; all four operators keyed.
            (true, 0xA5, 0x22),
            (true, 0xA1, 0x6D),
            (true, 0xB1, 0x1F),
            (true, 0xB5, 0x80),
            (false, 0x28, 0xF5),
            // SSG B: period 0x123, envelope, tone on, noise off.
            (false, 0x02, 0x23),
            (false, 0x03, 0x01),
            (false, 0x09, 0x10),
            (false, 0x07, 0x3D),
            // Tom: level 9, right only.
            (false, 0x1C, 0x49),
        ]);
        let rows = epsm_voices(&chip);
        assert_eq!(
            rows[4],
            "FM5        keyed 1234  block 4 F  621  alg 7 fb 3  L "
        );
        assert!(rows[1].starts_with("FM2        keyed ----"), "{}", rows[1]);
        assert_eq!(
            rows[7],
            "SSG B      period  291  level env  tone on   noise off"
        );
        assert_eq!(rows[13], "Tom        idle     level  9   R");
        assert_eq!(
            epsm_status(&chip),
            "YM2608 mode  flags -- --  /IRQ high  rhythm ROM missing, total level  0"
        );
        assert!(epsm_status(&epsm(&[(false, 0x20, 0x02)])).starts_with("YMF288 mode"));
        // With $29 D7 clear, FM4-FM6 are said to be off.
        let compatible = epsm(&[(false, 0x29, 0x00)]);
        assert!(epsm_voices(&compatible)[3].ends_with("off ($29 D7)"));
        let grid = register_rows(&EpsmView::of(&chip).registers[1]);
        assert_eq!(grid.len(), 16);
        assert!(
            grid[0xA].starts_with("$A0  00 6D 00 00 00 22"),
            "{}",
            grid[0xA]
        );
    }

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
