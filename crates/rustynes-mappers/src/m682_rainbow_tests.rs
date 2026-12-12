// SPDX-License-Identifier: GPL-3.0-or-later
//! Unit tests for mapper 682 (Rainbow), one or more per documented register
//! and IRQ rule of `rainbow-net` `NES/mapper-doc.md`. Each names the rule it
//! pins; the mutant that each one catches is listed in the v3.7.4 PR.

// Test fixtures write page indices and register halves as bytes on purpose.
#![allow(clippy::cast_possible_truncation)]

use super::*;

/// 1 MiB of PRG-ROM whose every 4 KiB page opens with its page index (low
/// byte, then high byte), so a read names the page it came from.
fn prg(pages_4k: usize) -> Box<[u8]> {
    let mut v = vec![0u8; pages_4k * 0x1000];
    for p in 0..pages_4k {
        v[p * 0x1000] = p as u8;
        v[p * 0x1000 + 1] = (p >> 8) as u8;
    }
    v.into_boxed_slice()
}

/// CHR-ROM whose every 512-byte page opens with its page index.
fn chr(pages_512: usize) -> Box<[u8]> {
    let mut v = vec![0u8; pages_512 * 0x200];
    for p in 0..pages_512 {
        v[p * 0x200] = p as u8;
        v[p * 0x200 + 1] = (p >> 8) as u8;
    }
    v.into_boxed_slice()
}

fn board() -> Rainbow {
    Rainbow::new(prg(256), chr(1024), 0x6000, 0x2000, 0x8000).expect("board")
}

/// The 4 KiB page a read at `addr` came from.
fn page(m: &mut Rainbow, addr: u16) -> usize {
    usize::from(m.cpu_read(addr)) | (usize::from(m.cpu_read(addr + 1)) << 8)
}

/// The 512-byte CHR page a PPU read at `addr` came from.
fn chr_page(m: &mut Rainbow, addr: u16) -> usize {
    usize::from(m.ppu_read(addr)) | (usize::from(m.ppu_read(addr + 1)) << 8)
}

fn set_prg(m: &mut Rainbow, r: u16, bank: u16) {
    m.cpu_write(0x4108 + r, (bank >> 8) as u8);
    m.cpu_write(0x4118 + r, bank as u8);
}

// ----------------------------------------------------------------------
// Power-up and reset table
// ----------------------------------------------------------------------

#[test]
fn power_on_takes_the_reset_table() {
    let mut m = board();
    // "$4100 $00 Set PRG-ROM mode 0 (32K banks)", banks 0.
    assert_eq!(m.cpu_read(0x4100), 0x00);
    assert_eq!(page(&mut m, 0x8000), 0);
    assert_eq!(page(&mut m, 0xF000), 7);
    // "$4153 $87": the default offset, and the nametables horizontal.
    assert_eq!(m.scan_offset, 0x87);
    assert_eq!(m.current_mirroring(), Mirroring::Horizontal);
    // "$412F $80": the window nametable on FPGA-RAM.
    assert_eq!(m.nt_ctrl[4], 0x80);
}

#[test]
fn reset_restores_the_table_registers_and_keeps_the_others() {
    let mut m = board();
    m.cpu_write(0x4100, 0x04);
    set_prg(&mut m, 0, 5);
    set_prg(&mut m, 3, 9);
    m.cpu_write(0x4153, 20);
    m.cpu_write(0x4158, 0x12);
    m.cpu_write(0x415A, 0x01);
    m.cpu_write(0x416B, 0x03);
    m.reset();
    assert_eq!(m.cpu_read(0x4100), 0x00, "$4100 reset");
    assert_eq!(page(&mut m, 0x8000), 0, "$4108/$4118 reset");
    assert_eq!(m.scan_offset, 0x87, "$4153 reset");
    assert!(!m.cpu_e, "$415A reset");
    assert_eq!(m.vec_ctrl, 0, "$416B reset");
    // Not in the table: kept.
    assert_eq!(m.prg_lo[3], 9);
    assert_eq!(m.cpu_latch, 0x1200);
}

// ----------------------------------------------------------------------
// PRG-ROM banking ($4100, $4108-$411F)
// ----------------------------------------------------------------------

#[test]
fn prg_mode_0_is_one_32k_bank() {
    let mut m = board();
    set_prg(&mut m, 0, 3);
    for (i, a) in (0x8000..=0xF000).step_by(0x1000).enumerate() {
        assert_eq!(page(&mut m, a), 3 * 8 + i);
    }
}

#[test]
fn prg_mode_1_is_two_16k_banks_from_4108_and_410c() {
    let mut m = board();
    m.cpu_write(0x4100, 0x01);
    set_prg(&mut m, 0, 5);
    set_prg(&mut m, 4, 9);
    assert_eq!(page(&mut m, 0x8000), 20);
    assert_eq!(page(&mut m, 0xB000), 23);
    assert_eq!(page(&mut m, 0xC000), 36);
    assert_eq!(page(&mut m, 0xF000), 39);
}

#[test]
fn prg_mode_2_is_16k_8k_8k() {
    let mut m = board();
    m.cpu_write(0x4100, 0x02);
    set_prg(&mut m, 0, 2);
    set_prg(&mut m, 4, 7);
    set_prg(&mut m, 6, 11);
    assert_eq!(page(&mut m, 0x8000), 8);
    assert_eq!(page(&mut m, 0xB000), 11);
    assert_eq!(page(&mut m, 0xC000), 14);
    assert_eq!(page(&mut m, 0xD000), 15);
    assert_eq!(page(&mut m, 0xE000), 22);
    assert_eq!(page(&mut m, 0xF000), 23);
}

#[test]
fn prg_mode_3_is_four_8k_banks() {
    let mut m = board();
    m.cpu_write(0x4100, 0x03);
    for (r, b) in [(0u16, 1u16), (2, 3), (4, 5), (6, 7)] {
        set_prg(&mut m, r, b * 10);
    }
    assert_eq!(page(&mut m, 0x8000), 20);
    assert_eq!(page(&mut m, 0xA000), 60);
    assert_eq!(page(&mut m, 0xC000), 100);
    assert_eq!(page(&mut m, 0xE000), 140);
    assert_eq!(page(&mut m, 0xF000), 141);
}

#[test]
fn prg_mode_4_is_eight_4k_banks_and_1xx_decodes_as_mode_4() {
    for mode in [0x04u8, 0x05, 0x06, 0x07] {
        let mut m = Rainbow::new(prg(2048), chr(16), 0, 0, 0).unwrap();
        m.cpu_write(0x4100, mode);
        for r in 0..8u16 {
            set_prg(&mut m, r, 0x100 + r * 3);
        }
        for r in 0..8u16 {
            let a = 0x8000 + r * 0x1000;
            assert_eq!(
                page(&mut m, a),
                usize::from(0x100 + r * 3),
                "mode {mode:#x} slot {r}"
            );
        }
    }
}

#[test]
fn prg_bank_upper_bits_reach_past_256_banks() {
    // 4 KiB mode on an 8 MiB image: the 11-bit bank $7FF is the last page.
    let mut m = Rainbow::new(prg(2048), chr(16), 0, 0, 0).unwrap();
    m.cpu_write(0x4100, 0x04);
    set_prg(&mut m, 0, 0x7FF);
    assert_eq!(page(&mut m, 0x8000), 0x7FF);
}

#[test]
fn prg_chip_selector_maps_prg_ram_into_8000() {
    let mut m = board();
    m.cpu_write(0x4100, 0x03);
    // "C... .UUU  Chip selector 1: PRG-RAM".
    m.cpu_write(0x410A, 0x80);
    m.cpu_write(0x411A, 0x01);
    m.cpu_write(0xA005, 0x5A);
    assert_eq!(m.cpu_read(0xA005), 0x5A);
    assert_eq!(m.prg_ram[0x2005], 0x5A, "bank 1 of 8 KiB");
    // ROM in the other windows ignores the write.
    m.cpu_write(0x8000, 0xEE);
    assert_eq!(page(&mut m, 0x8000), 0);
}

#[test]
fn prg_ram_at_8000_floats_without_prg_ram() {
    let mut m = Rainbow::new(prg(8), chr(16), 0, 0, 0).unwrap();
    m.cpu_write(0x4108, 0x80);
    assert!(m.cpu_read_unmapped(0x8000));
    m.cpu_write(0x4108, 0x00);
    assert!(!m.cpu_read_unmapped(0x8000));
}

// ----------------------------------------------------------------------
// PRG-RAM window ($4106-$4107, $4116-$4117) and FPGA-RAM ($4115)
// ----------------------------------------------------------------------

#[test]
fn prg_ram_window_powers_on_as_prg_ram_bank_0() {
    let mut m = board();
    m.cpu_write(0x6000, 0x11);
    m.cpu_write(0x7FFF, 0x22);
    assert_eq!(m.prg_ram[0], 0x11);
    assert_eq!(m.prg_ram[0x1FFF], 0x22);
    assert_eq!(m.sram_cpu_window(), (0x6000, 0x2000));
}

#[test]
fn prg_ram_mode_0_selects_8k_of_rom_ram_or_fpga() {
    let mut m = board();
    // CC = 0x: PRG-ROM, 8 KiB bank 3.
    m.cpu_write(0x4106, 0x00);
    m.cpu_write(0x4116, 0x03);
    assert_eq!(page(&mut m, 0x6000), 6);
    assert_eq!(page(&mut m, 0x7000), 7);
    // CC = 10: PRG-RAM bank 2.
    m.cpu_write(0x4106, 0x80);
    m.cpu_write(0x4116, 0x02);
    m.cpu_write(0x6001, 0x33);
    assert_eq!(m.prg_ram[0x4001], 0x33);
    // CC = 11: FPGA-RAM, "bank number is ignored".
    m.cpu_write(0x4106, 0xC0);
    m.cpu_write(0x4116, 0x05);
    m.cpu_write(0x7002, 0x44);
    assert_eq!(m.fpga[0x1002], 0x44);
}

#[test]
fn prg_ram_mode_1_is_two_4k_windows() {
    let mut m = board();
    m.cpu_write(0x4100, 0x80);
    m.cpu_write(0x4106, 0x00);
    m.cpu_write(0x4116, 0x09);
    m.cpu_write(0x4107, 0x00);
    m.cpu_write(0x4117, 0x21);
    assert_eq!(page(&mut m, 0x6000), 9);
    assert_eq!(page(&mut m, 0x7000), 0x21);
    // FPGA-RAM in 4K mode: "only the bank number lower bit is used".
    m.cpu_write(0x4107, 0xC0);
    m.cpu_write(0x4117, 0x03);
    m.cpu_write(0x7004, 0x55);
    assert_eq!(m.fpga[0x1004], 0x55);
    m.cpu_write(0x4117, 0x02);
    m.cpu_write(0x7004, 0x66);
    assert_eq!(m.fpga[0x0004], 0x66);
}

#[test]
fn fpga_ram_windows_at_4800_and_5000() {
    let mut m = board();
    // "$4800-$4FFF: last 2K of the FPGA-RAM".
    m.cpu_write(0x4800, 0x12);
    assert_eq!(m.fpga[0x1800], 0x12);
    // "$5000-$5FFF: 4K switchable FPGA-RAM bank".
    m.cpu_write(0x5003, 0x34);
    assert_eq!(m.fpga[0x0003], 0x34);
    m.cpu_write(0x4115, 0x01);
    m.cpu_write(0x5003, 0x56);
    assert_eq!(m.fpga[0x1003], 0x56);
    assert_eq!(m.cpu_read(0x5003), 0x56);
    assert!(!m.cpu_read_unmapped(0x4FFF));
}

// ----------------------------------------------------------------------
// CHR banking ($4120, $4130-$414F)
// ----------------------------------------------------------------------

fn set_chr(m: &mut Rainbow, r: u16, bank: u16) {
    m.cpu_write(0x4130 + r, (bank >> 8) as u8);
    m.cpu_write(0x4140 + r, bank as u8);
}

#[test]
fn chr_mode_0_is_one_8k_bank() {
    let mut m = board();
    set_chr(&mut m, 0, 3);
    assert_eq!(chr_page(&mut m, 0x0000), 48);
    assert_eq!(chr_page(&mut m, 0x1E00), 63);
}

#[test]
fn chr_modes_1_to_3_bank_4k_2k_1k() {
    let mut m = board();
    m.cpu_write(0x4120, 0x01);
    set_chr(&mut m, 0, 2);
    set_chr(&mut m, 1, 5);
    assert_eq!(chr_page(&mut m, 0x0000), 16);
    assert_eq!(chr_page(&mut m, 0x1000), 40);
    m.cpu_write(0x4120, 0x02);
    for r in 0..4 {
        set_chr(&mut m, r, 10 + r);
    }
    assert_eq!(chr_page(&mut m, 0x0800), 44);
    assert_eq!(chr_page(&mut m, 0x1800), 52);
    m.cpu_write(0x4120, 0x03);
    for r in 0..8 {
        set_chr(&mut m, r, 100 + r);
    }
    assert_eq!(chr_page(&mut m, 0x0400), 202);
    assert_eq!(chr_page(&mut m, 0x1C00), 214);
}

#[test]
fn chr_mode_4_is_sixteen_512_byte_banks_with_upper_bits() {
    let mut m = Rainbow::new(prg(8), chr(0x4000), 0, 0, 0).unwrap();
    m.cpu_write(0x4120, 0x04);
    for r in 0..16 {
        set_chr(&mut m, r, 0x100 * (r % 4) + r);
    }
    for r in 0..16u16 {
        assert_eq!(
            chr_page(&mut m, r * 0x200),
            usize::from(0x100 * (r % 4) + r)
        );
    }
}

#[test]
fn chr_source_selects_rom_ram_or_fixed_fpga() {
    let mut m = board();
    // "01: CHR-RAM".
    m.cpu_write(0x4120, 0x40);
    m.ppu_write(0x0010, 0x77);
    assert_eq!(m.chr_ram[0x0010], 0x77);
    assert_eq!(m.ppu_read(0x0010), 0x77);
    // "10: FPGA-RAM (fixed 4K mapping; $0000-$0FFF mirrored at $1000-$1FFF".
    m.cpu_write(0x4120, 0x80);
    m.cpu_write(0x5123, 0x99);
    assert_eq!(m.ppu_read(0x0123), 0x99);
    assert_eq!(m.ppu_read(0x1123), 0x99);
    // ROM ignores a write.
    m.cpu_write(0x4120, 0x00);
    m.ppu_write(0x0000, 0xFF);
    assert_eq!(m.chr_rom[0], 0);
}

// ----------------------------------------------------------------------
// Nametables ($4126-$412D)
// ----------------------------------------------------------------------

#[test]
fn ciram_nametables_use_the_bank_low_bit() {
    let mut m = board();
    // Vertical: $4126 = $4128 = 0, $4127 = $4129 = 1.
    for (r, v) in [(0x4126, 0), (0x4127, 1), (0x4128, 0), (0x4129, 3)] {
        m.cpu_write(r, v);
    }
    assert_eq!(m.current_mirroring(), Mirroring::Vertical);
    assert_eq!(m.nametable_address(0x2C05), 0x405);
    assert_eq!(m.nametable_address(0x2805), 0x005);
    assert_eq!(m.nametable_fetch(0x2000), None);
    assert!(!m.nametable_write(0x2000, 1));
}

#[test]
fn nametables_map_to_chr_ram_fpga_ram_and_chr_rom() {
    let mut m = board();
    // $2000 -> CHR-RAM bank 2, $2400 -> FPGA-RAM block 3, $2800 -> CHR-ROM bank 5.
    m.cpu_write(0x412A, 0x40);
    m.cpu_write(0x4126, 0x02);
    m.cpu_write(0x412B, 0x80);
    m.cpu_write(0x4127, 0x07);
    m.cpu_write(0x412C, 0xC0);
    m.cpu_write(0x4128, 0x05);
    assert!(m.nametable_write(0x2001, 0xA1));
    assert_eq!(m.chr_ram[0x801], 0xA1);
    assert!(m.nametable_write(0x2402, 0xB2));
    assert_eq!(m.fpga[0xC02], 0xB2, "only the two low bank bits");
    assert_eq!(m.nametable_fetch(0x2402), Some(0xB2));
    assert!(
        m.nametable_write(0x2800, 0xC3),
        "CHR-ROM swallows the write"
    );
    assert_eq!(m.nametable_fetch(0x2800), Some(10), "CHR-ROM 1K bank 5");
    assert_eq!(m.current_mirroring(), Mirroring::MapperControlled);
}

// ----------------------------------------------------------------------
// Scanline IRQ ($4150-$4154)
// ----------------------------------------------------------------------

/// Drive one rendered scanline's 170 PPU reads, three CPU cycles per two
/// reads or so, the way the PPU reads during rendering: the dot-337/339
/// pair and the dot-1 read of the next line fetch the same nametable
/// address, which is the detector's trigger.
fn render_line(m: &mut Rainbow, nt: u16) {
    for i in 0..170u16 {
        let addr = match i {
            // Dots 2..256: NT, AT, lo, hi per tile.
            0..=127 => match i % 4 {
                0 => {
                    if i == 0 {
                        nt
                    } else {
                        0x2000 + i
                    }
                }
                1 => 0x23C0,
                _ => i,
            },
            // Sprite fetches: two garbage NT reads, two pattern reads.
            128..=159 => {
                if (i - 128) % 4 < 2 {
                    0x2000 + i
                } else {
                    0x1000
                }
            }
            // Next line's first two tiles.
            160..=167 => 0x2100 + i,
            // Dots 337 and 339.
            _ => nt,
        };
        m.notify_ppu_read(addr);
        if i % 2 == 0 {
            m.notify_cpu_cycle();
        }
    }
}

/// Render `lines` lines, the first of which is the pre-render line.
fn render_frame_lines(m: &mut Rainbow, lines: usize) {
    for _ in 0..lines {
        render_line(m, 0x2000);
    }
}

fn idle(m: &mut Rainbow, cycles: usize) {
    for _ in 0..cycles {
        m.notify_cpu_cycle();
    }
}

#[test]
fn first_detection_is_line_0_and_sets_in_frame() {
    let mut m = board();
    assert_eq!(m.cpu_read(0x4150), 0xFF, "out of frame reads $FF");
    assert_eq!(m.cpu_read(0x4151) & 0x40, 0);
    // The pre-render line ends with the pair; line 0's first read detects.
    render_frame_lines(&mut m, 2);
    assert!(m.in_frame);
    assert_eq!(
        m.cpu_read(0x4150),
        0,
        "pre-render + line 0: line 0 detected"
    );
    assert_eq!(m.cpu_read(0x4151) & 0x40, 0x40);
}

#[test]
fn in_frame_clears_after_three_idle_cycles_with_pending() {
    let mut m = board();
    m.cpu_write(0x4150, 1);
    m.cpu_write(0x4153, 1);
    render_frame_lines(&mut m, 3);
    assert!(m.scan_pending);
    // The first idle cycle still saw the line's last read.
    idle(&mut m, 3);
    assert!(m.in_frame);
    idle(&mut m, 1);
    assert!(!m.in_frame);
    // "A pending scanline IRQ is therefore not retained through vertical
    // blank."
    assert!(!m.scan_pending);
    assert_eq!(m.cpu_read(0x4150), 0xFF);
}

#[test]
fn compare_happens_offset_reads_after_detection() {
    // Offset 1: at the detection read itself.
    let mut m = board();
    m.cpu_write(0x4150, 0);
    m.cpu_write(0x4153, 1);
    render_line(&mut m, 0x2000); // pre-render
    m.notify_ppu_read(0x2000); // line 0, dot 2: third match
    assert!(!m.scan_pending);
    m.notify_ppu_read(0x23C0); // dot 4: detection
    assert!(m.scan_pending, "offset 1 compares at detection");

    // Offset 3: two reads later.
    let mut m = board();
    m.cpu_write(0x4150, 0);
    m.cpu_write(0x4153, 3);
    render_line(&mut m, 0x2000);
    m.notify_ppu_read(0x2000);
    m.notify_ppu_read(0x23C0);
    m.notify_ppu_read(0x0002);
    assert!(!m.scan_pending);
    m.notify_ppu_read(0x0003);
    assert!(m.scan_pending, "offset 3 = detection + 2 reads");
}

#[test]
fn latch_selects_the_line_and_zero_is_a_real_target() {
    for target in [0u8, 1, 5] {
        let mut m = board();
        m.cpu_write(0x4150, target);
        m.cpu_write(0x4153, 100);
        // Pre-render, then lines 0..target-1: no pending yet.
        render_frame_lines(&mut m, 1 + usize::from(target));
        assert!(!m.scan_pending, "target {target} fired early");
        render_line(&mut m, 0x2000);
        assert!(m.scan_pending, "target {target} missed");
    }
}

#[test]
fn latch_242_and_above_never_pends() {
    let mut m = board();
    m.cpu_write(0x4153, 1);
    m.cpu_write(0x4150, 242);
    // Force the counter onto 242 (a frame the PPU keeps reading through).
    render_frame_lines(&mut m, 2);
    m.scanline = 241;
    render_line(&mut m, 0x2000);
    assert_eq!(m.scanline, 242);
    assert!(!m.scan_pending);
    // 241 does.
    let mut m = board();
    m.cpu_write(0x4153, 1);
    m.cpu_write(0x4150, 241);
    render_frame_lines(&mut m, 2);
    m.scanline = 240;
    render_line(&mut m, 0x2000);
    assert!(m.scan_pending);
}

#[test]
fn irq_line_needs_enable_and_4161_reports_it() {
    let mut m = board();
    m.cpu_write(0x4150, 0);
    m.cpu_write(0x4153, 1);
    render_frame_lines(&mut m, 2);
    assert!(m.scan_pending);
    assert!(!m.irq_pending(), "disabled: the line stays high");
    assert_eq!(m.cpu_read(0x4161) & 0x80, 0, "disabled sources read 0");
    m.cpu_write(0x4151, 0x00);
    assert!(m.irq_pending());
    assert_eq!(m.cpu_read(0x4161) & 0x80, 0x80);
    // "Reading this register does not acknowledge any IRQ."
    assert!(m.irq_pending());
}

#[test]
fn reading_4151_acknowledges_and_4152_disables_and_acknowledges() {
    let mut m = board();
    m.cpu_write(0x4150, 0);
    m.cpu_write(0x4153, 1);
    m.cpu_write(0x4151, 0);
    render_frame_lines(&mut m, 2);
    assert!(m.irq_pending());
    let _ = m.cpu_peek(0x4151);
    assert!(m.irq_pending(), "a debugger peek acknowledges nothing");
    let _ = m.cpu_read(0x4151);
    assert!(!m.irq_pending(), "$4151 read acknowledges");
    assert!(m.scan_enabled);

    let mut m = board();
    m.cpu_write(0x4150, 0);
    m.cpu_write(0x4153, 1);
    m.cpu_write(0x4151, 0);
    render_frame_lines(&mut m, 2);
    m.cpu_write(0x4152, 0);
    assert!(!m.scan_pending && !m.scan_enabled);
}

#[test]
fn status_4151_is_hblank_and_in_frame_without_pending() {
    // Reading B (module docs): bit 7 is HBlank, not pending.
    let mut m = board();
    m.cpu_write(0x4150, 0);
    m.cpu_write(0x4153, 1);
    render_line(&mut m, 0x2000);
    m.notify_ppu_read(0x2000);
    m.notify_ppu_read(0x23C0);
    assert!(m.scan_pending);
    assert_eq!(m.cpu_peek(0x4151), 0x40, "pending does not show in bit 7");
    // Reads 2..127 after detection: not yet HBlank; read 128: HBlank.
    for i in 2..128u16 {
        m.notify_ppu_read(i);
    }
    assert_eq!(m.cpu_peek(0x4151) & 0x80, 0);
    m.notify_ppu_read(0x2000);
    assert_eq!(m.cpu_peek(0x4151), 0xC0);
}

#[test]
fn in_frame_bit_follows_the_frame_not_the_irq() {
    let mut m = board();
    m.cpu_write(0x4150, 200);
    render_frame_lines(&mut m, 3);
    assert!(!m.scan_pending);
    assert_eq!(m.cpu_peek(0x4151) & 0x40, 0x40, "in frame, nothing pending");
    idle(&mut m, 4);
    assert_eq!(m.cpu_peek(0x4151) & 0x40, 0x00, "out of frame");
}

#[test]
fn offset_register_clamps_to_1_and_170() {
    let mut m = board();
    m.cpu_write(0x4153, 0);
    assert_eq!(m.scan_offset, 1);
    m.cpu_write(0x4153, 171);
    assert_eq!(m.scan_offset, 170);
    m.cpu_write(0x4153, 0xFF);
    assert_eq!(m.scan_offset, 170);
    m.cpu_write(0x4153, 42);
    assert_eq!(m.scan_offset, 42);
}

#[test]
fn jitter_counts_m2_while_pending_and_resets_on_acknowledge() {
    let mut m = board();
    m.cpu_write(0x4150, 0);
    m.cpu_write(0x4153, 1);
    render_line(&mut m, 0x2000);
    m.notify_ppu_read(0x2000);
    m.notify_ppu_read(0x23C0);
    assert!(m.scan_pending);
    assert_eq!(m.cpu_read(0x4154), 0);
    for _ in 0..5 {
        m.notify_ppu_read(0x0000);
        m.notify_cpu_cycle();
    }
    assert_eq!(m.cpu_read(0x4154), 5);
    let _ = m.cpu_read(0x4151);
    assert_eq!(m.cpu_read(0x4154), 0);
    m.scan_pending = true;
    m.scan_jitter = 255;
    m.notify_ppu_read(0x0000);
    m.notify_cpu_cycle();
    assert_eq!(m.scan_jitter, 0, "wraps after 255");
}

// ----------------------------------------------------------------------
// CPU-cycle IRQ ($4157-$415B) and the $4011 acknowledge
// ----------------------------------------------------------------------

fn arm_cpu_irq(m: &mut Rainbow, latch: u16, control: u8) {
    m.cpu_write(0x4158, (latch >> 8) as u8);
    m.cpu_write(0x4159, latch as u8);
    m.cpu_write(0x415A, control);
}

#[test]
fn parity_toggles_every_m2_and_a_write_clears_it() {
    let mut m = board();
    assert_eq!(m.cpu_read(0x4157), 0x00);
    m.notify_cpu_cycle();
    assert_eq!(m.cpu_read(0x4157), 0x80);
    m.notify_cpu_cycle();
    assert_eq!(m.cpu_read(0x4157), 0x00);
    m.notify_cpu_cycle();
    m.cpu_write(0x4157, 0x55);
    assert_eq!(m.cpu_read(0x4157), 0x00);
}

#[test]
fn latch_n_pends_after_n_cycles_and_reloads() {
    let mut m = board();
    arm_cpu_irq(&mut m, 3, 0x03);
    idle(&mut m, 2);
    assert!(!m.irq_pending());
    idle(&mut m, 1);
    assert!(m.irq_pending());
    assert_eq!(m.cpu_counter, 3, "reloaded immediately");
    // Latch 1: one counted cycle.
    let mut m = board();
    arm_cpu_irq(&mut m, 1, 0x01);
    idle(&mut m, 1);
    assert!(m.irq_pending());
}

#[test]
fn latch_zero_never_fires() {
    let mut m = board();
    arm_cpu_irq(&mut m, 0, 0x01);
    idle(&mut m, 100_000);
    assert!(!m.irq_pending());
}

#[test]
fn writing_the_latch_leaves_the_counter_alone() {
    let mut m = board();
    arm_cpu_irq(&mut m, 10, 0x01);
    idle(&mut m, 4);
    m.cpu_write(0x4158, 0x12);
    m.cpu_write(0x4159, 0x34);
    assert_eq!(m.cpu_counter, 6);
    idle(&mut m, 6);
    assert!(m.irq_pending());
    assert_eq!(m.cpu_counter, 0x1234, "reload takes the new latch");
}

#[test]
fn control_write_clears_pending_and_reloads_only_with_e() {
    let mut m = board();
    arm_cpu_irq(&mut m, 2, 0x01);
    idle(&mut m, 2);
    assert!(m.cpu_pending);
    idle(&mut m, 1);
    // E = 0: pending cleared, counting stops, and no reload.
    let held = m.cpu_counter;
    m.cpu_write(0x415A, 0x00);
    assert!(!m.cpu_pending);
    assert_eq!(m.cpu_counter, held, "E = 0 does not reload");
    idle(&mut m, 10);
    assert_eq!(m.cpu_counter, held);
    // E = 1 reloads.
    m.cpu_write(0x4159, 7);
    m.cpu_write(0x415A, 0x01);
    assert_eq!(m.cpu_counter, 7);
}

#[test]
fn line_is_e_and_pending() {
    let mut m = board();
    arm_cpu_irq(&mut m, 1, 0x01);
    idle(&mut m, 1);
    assert!(m.irq_pending());
    assert_eq!(m.cpu_read(0x4161), 0x40);
    // Clear E without touching pending: the line drops.
    m.cpu_e = false;
    assert!(!m.irq_pending());
    assert_eq!(m.cpu_read(0x4161), 0x00);
}

#[test]
fn acknowledge_copies_a_into_e_without_reloading() {
    // One-shot: A = 0.
    let mut m = board();
    arm_cpu_irq(&mut m, 4, 0x01);
    idle(&mut m, 4);
    m.cpu_write(0x415B, 0);
    assert!(!m.irq_pending());
    assert!(!m.cpu_e, "A=0 disables the generator");
    idle(&mut m, 100);
    assert!(!m.irq_pending());
    // Periodic: A = 1, counting continues uninterrupted.
    let mut m = board();
    arm_cpu_irq(&mut m, 4, 0x03);
    idle(&mut m, 5);
    assert_eq!(m.cpu_counter, 3);
    m.cpu_write(0x415B, 0);
    assert!(m.cpu_e);
    assert_eq!(m.cpu_counter, 3, "no reload on acknowledge");
    idle(&mut m, 3);
    assert!(m.irq_pending());
}

#[test]
fn reading_4011_acknowledges_only_with_i() {
    let mut m = board();
    assert!(m.drives_apu_window_reads());
    arm_cpu_irq(&mut m, 1, 0x03);
    idle(&mut m, 1);
    assert_eq!(m.apu_window_read(0x4011), None, "IPCM off: nothing driven");
    assert!(m.irq_pending(), "I = 0: a $4011 read acknowledges nothing");
    arm_cpu_irq(&mut m, 1, 0x07);
    idle(&mut m, 1);
    let _ = m.apu_window_peek(0x4011);
    assert!(m.irq_pending(), "a peek acknowledges nothing");
    let _ = m.apu_window_read(0x4010);
    assert!(m.irq_pending(), "only $4011");
    let _ = m.apu_window_read(0x4011);
    assert!(!m.irq_pending());
    assert!(m.cpu_e, "A = 1 copied into E");
}

// ----------------------------------------------------------------------
// FPGA-RAM auto reader/writer, version, vectors, Wi-Fi stub
// ----------------------------------------------------------------------

#[test]
fn auto_reader_writer_steps_by_the_increment_and_wraps_at_8k() {
    let mut m = board();
    m.cpu_write(0x415C, 0xFF); // only five bits: $1F
    m.cpu_write(0x415D, 0xFE);
    m.cpu_write(0x415E, 0x01);
    m.cpu_write(0x415F, 0xA0);
    m.cpu_write(0x415F, 0xA1);
    m.cpu_write(0x415F, 0xA2);
    assert_eq!(m.fpga[0x1FFE], 0xA0);
    assert_eq!(m.fpga[0x1FFF], 0xA1);
    assert_eq!(m.fpga[0x0000], 0xA2, "wraps within 8 KiB");
    m.cpu_write(0x415C, 0x1F);
    m.cpu_write(0x415D, 0xFE);
    m.cpu_write(0x415E, 0x02);
    assert_eq!(m.cpu_peek(0x415F), 0xA0);
    assert_eq!(m.cpu_peek(0x415F), 0xA0, "a peek does not step");
    assert_eq!(m.cpu_read(0x415F), 0xA0);
    assert_eq!(m.cpu_read(0x415F), 0xA2);
}

#[test]
fn version_register_reports_emulator_version_1() {
    let mut m = board();
    assert_eq!(m.cpu_read(0x4160), 0x21);
}

#[test]
fn vector_redirection_replaces_nmi_and_irq_vectors() {
    let mut m = board();
    let nmi = (m.cpu_read(0xFFFA), m.cpu_read(0xFFFB));
    m.cpu_write(0x416C, 0x12);
    m.cpu_write(0x416D, 0x34);
    m.cpu_write(0x416E, 0x56);
    m.cpu_write(0x416F, 0x78);
    assert_eq!(
        (m.cpu_read(0xFFFA), m.cpu_read(0xFFFB)),
        nmi,
        "off by default"
    );
    m.cpu_write(0x416B, 0x01);
    assert_eq!((m.cpu_read(0xFFFA), m.cpu_read(0xFFFB)), (0x34, 0x12));
    assert_ne!((m.cpu_read(0xFFFE), m.cpu_read(0xFFFF)), (0x78, 0x56));
    m.cpu_write(0x416B, 0x02);
    assert_eq!((m.cpu_read(0xFFFA), m.cpu_read(0xFFFB)), nmi);
    assert_eq!((m.cpu_read(0xFFFE), m.cpu_read(0xFFFF)), (0x78, 0x56));
}

#[test]
fn wifi_stub_reads_idle_and_never_interrupts() {
    let mut m = board();
    m.cpu_write(0x4190, 0xFF);
    assert_eq!(m.cpu_read(0x4190), 0x03);
    m.cpu_write(0x4191, 0x00);
    m.cpu_write(0x4192, 0x00);
    assert_eq!(m.cpu_read(0x4191), 0x00, "no message received");
    assert_eq!(m.cpu_read(0x4192), 0x80, "nothing pending");
    assert_eq!(m.cpu_read(0x4161) & 0x01, 0);
    assert!(!m.irq_pending());
}

#[test]
fn undocumented_register_reads_float() {
    let m = board();
    for a in [
        0x4101u16, 0x4108, 0x4126, 0x4152, 0x4155, 0x415A, 0x4162, 0x41FF,
    ] {
        assert!(m.cpu_read_unmapped(a), "${a:04X}");
    }
    for a in [
        0x4100u16, 0x4120, 0x4150, 0x4151, 0x4154, 0x4157, 0x415F, 0x4160, 0x4161, 0x4190, 0x4191,
        0x4192,
    ] {
        assert!(!m.cpu_read_unmapped(a), "${a:04X}");
    }
    assert!(m.cpu_read_unmapped(0x4020));
}

// ----------------------------------------------------------------------
// Save state
// ----------------------------------------------------------------------

#[test]
fn save_state_round_trips() {
    let mut m = board();
    m.cpu_write(0x4100, 0x83);
    set_prg(&mut m, 2, 0x1AB);
    m.cpu_write(0x4120, 0x43);
    set_chr(&mut m, 5, 0x3FFF);
    m.cpu_write(0x412B, 0x80);
    m.cpu_write(0x4150, 7);
    arm_cpu_irq(&mut m, 0x1234, 0x07);
    idle(&mut m, 5);
    m.cpu_write(0x6000, 0x99);
    m.cpu_write(0x4900, 0x88);
    render_frame_lines(&mut m, 3);
    let blob = m.save_state();
    let mut n = board();
    n.load_state(&blob).expect("loads");
    assert_eq!(n.save_state(), blob);
    assert_eq!(page(&mut n, 0xA000), page(&mut m, 0xA000));
    assert_eq!(n.cpu_read(0x6000), 0x99);
}

#[test]
fn load_state_refuses_bad_blobs_atomically() {
    let m = board();
    let blob = m.save_state();
    let mut n = board();
    n.cpu_write(0x4153, 9);
    let before = n.save_state();
    assert!(matches!(
        n.load_state(&blob[..blob.len() - 1]),
        Err(MapperError::WrongLength { .. })
    ));
    let mut bad = blob.clone();
    bad[0] = 9;
    assert!(matches!(
        n.load_state(&bad),
        Err(MapperError::UnsupportedVersion(9))
    ));
    let mut bad = blob.clone();
    bad[1] = 0x08; // $4100 bit 3 is never stored
    assert!(n.load_state(&bad).is_err());
    assert_eq!(n.save_state(), before, "nothing changed");
}

#[test]
fn constructor_bounds() {
    assert!(Rainbow::new(Box::default(), chr(1), 0, 0, 0).is_err());
    let mut m = Rainbow::new(prg(8), Box::default(), 0, 0, 0).unwrap();
    assert!(m.chr_ram.is_empty(), "no CHR declared: none invented");
    m.cpu_write(0x4120, 0x40);
    m.ppu_write(0x0010, 0x77);
    assert_eq!(m.ppu_read(0x0010), 0x00, "CHR-RAM is an absent chip");
    let m = Rainbow::new(prg(8), chr(16), 0, 0, 0x8000).unwrap();
    assert_eq!((m.chr_rom.len(), m.chr_ram.len()), (0x2000, 0x8000), "both");
}

#[test]
fn a_chr_ram_only_image_starts_on_the_absent_chr_rom() {
    // "$4120 $00 Set CHR mode 0 (8K banks), CHR-ROM as pattern table": with
    // no CHR-ROM the pattern tables read `$00` and take no write until
    // `$4120` selects CHR-RAM.
    let mut m = Rainbow::new(prg(8), Box::default(), 0, 0, 0x8000).unwrap();
    m.ppu_write(0x0123, 0x77);
    assert_eq!(m.ppu_read(0x0123), 0x00);
    assert_eq!(m.chr_ram[0x0123], 0x00);
    m.cpu_write(0x4120, 0x40);
    m.ppu_write(0x0123, 0x77);
    assert_eq!(m.ppu_read(0x0123), 0x77);
}

#[test]
fn small_chips_mirror_through_a_larger_window() {
    // 2 KiB of PRG-RAM in the 8 KiB `$6000` window, and 6 KiB (not a
    // power of two): every byte of the window reaches the chip.
    for size in [0x0800usize, 0x1800] {
        let mut m = Rainbow::new(prg(8), chr(16), size, 0, 0).unwrap();
        m.cpu_write(0x7FFF, 0x5A);
        assert_eq!(m.prg_ram[0x1FFF % size], 0x5A, "{size}");
        assert!(!m.cpu_read_unmapped(0x7FFF));
        assert_eq!(m.cpu_read(0x7FFF), 0x5A);
    }
    // 768 bytes of CHR-RAM (not a multiple of a 512-byte slot) under an
    // 8 KiB bank: `$03FF` is byte $3FF mod $300 = $FF.
    let mut m = Rainbow::new(prg(8), Box::default(), 0, 0, 0x300).unwrap();
    m.cpu_write(0x4120, 0x40);
    m.ppu_write(0x03FF, 0x66);
    assert_eq!(m.chr_ram[0xFF], 0x66);
    assert_eq!(m.ppu_read(0x03FF), 0x66);
    assert_eq!(m.ppu_read(0x00FF), 0x66, "the same byte");
}

#[test]
fn chr_phys_names_only_real_chr_rom() {
    let m = Rainbow::new(prg(8), Box::default(), 0, 0, 0x8000).unwrap();
    assert_eq!(m.chr_phys(0x0010), None, "no CHR-ROM on this image");
    let mut m = board();
    set_chr(&mut m, 0, 3);
    assert_eq!(m.chr_phys(0x0010), Some(3 * 0x2000 + 0x10));
    m.cpu_write(0x4120, 0x40);
    assert_eq!(m.chr_phys(0x0010), None, "CHR-RAM is not CHR-ROM");
}

#[test]
fn chr_control_bit_3_is_unused() {
    let mut m = board();
    m.cpu_write(0x4120, 0xFF);
    assert_eq!(m.cpu_read(0x4120), 0xF7);
}

#[test]
fn reset_restarts_the_scanline_tracking() {
    let mut m = board();
    render_frame_lines(&mut m, 3);
    assert!(m.in_frame);
    m.reset();
    assert!(!m.in_frame);
    assert_eq!(m.cpu_read(0x4150), 0xFF);
    assert_eq!((m.det_match_count, m.det_armed), (0, false));
}

#[test]
fn idle_cycles_forget_the_detector_history_out_of_frame_too() {
    let mut m = board();
    m.notify_ppu_read(0x2000);
    m.notify_ppu_read(0x2000);
    assert_eq!(m.det_match_count, 1);
    idle(&mut m, 4);
    assert_eq!(m.det_match_count, 0);
    assert_eq!(m.det_last_addr, DET_NO_ADDR);
}

#[test]
fn ram_sizes_past_the_board_are_refused() {
    assert!(Rainbow::new(prg(8), chr(16), 256 * 1024, 0, 0).is_ok());
    assert!(Rainbow::new(prg(8), chr(16), 512 * 1024, 0, 0).is_err());
    assert!(Rainbow::new(prg(8), chr(16), 0, 0, 512 * 1024).is_err());
}

#[test]
fn load_state_refuses_unreachable_scanline_combinations() {
    let m = board();
    let blob = m.save_state();
    // The flags word is the last two bytes of the fixed block (bit 1
    // pending, bit 2 In-Frame); the jitter byte is found by changing it.
    let flags = FIXED_STATE_LEN - 2;
    let find = |set: fn(&mut Rainbow)| {
        let mut marked = board();
        set(&mut marked);
        let b = marked.save_state();
        (0..blob.len())
            .find(|&i| b[i] != blob[i])
            .expect("the field is in the state")
    };
    let jitter = find(|m| m.scan_jitter = 0xA5);
    let reads = find(|m| m.reads_since_detect = 0xA5);
    let mut n = board();
    let mut bad = blob.clone();
    bad[flags] |= 0b010;
    assert!(n.load_state(&bad).is_err(), "pending out of frame");
    let in_frame = |b: &mut Vec<u8>| {
        b[flags] |= 0b100;
        // In frame, the detection read counts as 1.
        b[reads] = 1;
    };
    let mut bad = blob.clone();
    in_frame(&mut bad);
    bad[jitter] = 3;
    assert!(n.load_state(&bad).is_err(), "jitter with nothing pending");
    let mut bad = blob.clone();
    bad[flags] |= 0b100;
    assert!(
        n.load_state(&bad).is_err(),
        "in frame with no detection read"
    );
    let mut ok = blob;
    in_frame(&mut ok);
    ok[jitter] = 3;
    ok[flags] |= 0b010;
    assert!(n.load_state(&ok).is_ok(), "pending in frame, counting");
}

#[test]
fn reset_clears_the_detector_idle_count() {
    let mut m = board();
    idle(&mut m, 2);
    m.det_read_this_cycle = true;
    m.reset();
    assert_eq!((m.det_idle_cycles, m.det_read_this_cycle), (0, false));
}

#[test]
fn chr_mode_bits_1xx_all_decode_as_512_byte_banks() {
    for mode in [0x04u8, 0x05, 0x06, 0x07] {
        let mut m = Rainbow::new(prg(8), chr(0x100), 0, 0, 0).unwrap();
        m.cpu_write(0x4120, mode);
        set_chr(&mut m, 15, 0x33);
        assert_eq!(chr_page(&mut m, 0x1E00), 0x33, "mode {mode:#x}");
    }
}

#[test]
fn leaving_the_frame_forgets_the_line() {
    let mut m = board();
    render_frame_lines(&mut m, 5);
    assert_eq!(m.scanline, 3);
    idle(&mut m, 4);
    assert_eq!((m.in_frame, m.scanline), (false, 0));
}

#[test]
fn only_the_prg_nvram_is_the_save() {
    // 8 KiB volatile + 8 KiB non-volatile: the save is the first 8 KiB,
    // PRG-RAM bank 0, which the power-on `$6000` window shows.
    let mut m = Rainbow::new(prg(8), chr(16), 0x2000, 0x2000, 0).unwrap();
    assert_eq!((m.sram().len(), m.save_data().len()), (0x4000, 0x2000));
    m.cpu_write(0x6000, 0x5A);
    assert_eq!(m.save_data()[0], 0x5A);
    m.cpu_write(0x4116, 0x01); // bank 1: the volatile part
    m.cpu_write(0x6000, 0xA5);
    assert_eq!(m.save_data()[0], 0x5A, "volatile writes are not saved");
    let m = Rainbow::new(prg(8), chr(16), 0x2000, 0, 0).unwrap();
    assert!(m.save_data().is_empty(), "no NVRAM, no save");
}

#[test]
fn chr_nvram_is_refused_and_prg_nvram_becomes_the_save() {
    let image = |byte10: u8, byte11: u8| {
        let mut rom = vec![
            b'N', b'E', b'S', 0x1A, 2, 0, 0xA2, 0xA8, 0x02, 0, byte10, byte11, 0, 0, 0, 0,
        ];
        rom.resize(16 + 0x8000, 0);
        rom
    };
    // Byte 11 = $90: 32 KiB of CHR-NVRAM, which has no save path.
    assert!(crate::parse(&image(0x00, 0x90)).is_err());
    // Byte 10 = $77: 8 KiB volatile + 8 KiB non-volatile PRG-RAM.
    let (_cart, m) = crate::parse(&image(0x77, 0x07)).expect("parses");
    assert_eq!((m.sram().len(), m.save_data().len()), (0x4000, 0x2000));
}
