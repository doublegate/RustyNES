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
    // Since tier 3 the board holds CIRAM itself (it can also be a pattern
    // table), so it serves the read and takes the write.
    assert!(m.nametable_write(0x2C05, 0x3E));
    assert_eq!(m.ciram[0x405], 0x3E);
    assert_eq!(m.nametable_fetch(0x2405), Some(0x3E), "same page 1");
    assert_eq!(m.nametable_fetch(0x2005), Some(0x00), "page 0");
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

// ----------------------------------------------------------------------
// Tier 2: audio ($41A0-$41AA) and the IPCM sample
// ----------------------------------------------------------------------

/// Pulse 1 and 2 at full volume with "ignore duty", so each outputs 15.
fn two_loud_pulses(m: &mut Rainbow) {
    m.cpu_write(0x41A0, 0x8F);
    m.cpu_write(0x41A2, 0x80);
    m.cpu_write(0x41A3, 0x8F);
    m.cpu_write(0x41A5, 0x80);
}

#[test]
fn audio_registers_drive_the_vrc6_channels() {
    let mut m = board();
    two_loud_pulses(&mut m);
    assert_eq!(m.audio_sum(), 30);
    m.cpu_write(0x41A1, 0x34);
    m.cpu_write(0x41A2, 0x82);
    assert_eq!(m.pulse1.period, 0x234);
    m.cpu_write(0x41A6, 0xFF);
    assert_eq!(m.saw.rate, 0x3F, "six bits");
    m.cpu_write(0x41A7, 0x56);
    m.cpu_write(0x41A8, 0x87);
    assert_eq!((m.saw.period, m.saw.enabled), (0x756, true));
    // "Enable (0: channel disabled)": the channel falls silent.
    m.pulse1.step = 9;
    m.cpu_write(0x41A2, 0x02);
    assert_eq!(m.pulse1.output(), 0);
    assert_eq!(m.pulse1.step, 0, "a disabled pulse restarts its duty");
}

#[test]
fn ipcm_returns_the_sum_doubled_without_the_master_volume() {
    let mut m = board();
    two_loud_pulses(&mut m);
    assert_eq!(m.apu_window_peek(0x4011), None, "IPCM off after reset");
    m.cpu_write(0x41A9, 0x04);
    assert_eq!(m.apu_window_peek(0x4011), Some(60));
    m.cpu_write(0x41AA, 0x00);
    assert_eq!(m.apu_window_read(0x4011), Some(60), "$41AA does not apply");
    assert_eq!(m.apu_window_peek(0x4010), None, "only $4011");
    m.cpu_write(0x41A0, 0x83);
    assert_eq!(
        m.apu_window_peek(0x4011),
        Some(36),
        "per-channel volume applies"
    );
}

#[test]
fn reset_silences_the_outputs_and_restores_the_master_volume() {
    let mut m = board();
    m.cpu_write(0x41A9, 0x07);
    m.cpu_write(0x41AA, 0x03);
    m.reset();
    assert_eq!((m.audio_out, m.master_vol), (0x00, 0x0F));
}

#[cfg(feature = "mapper-audio")]
#[test]
fn mix_needs_exp6_or_exp9_and_follows_the_master_volume() {
    let mut m = board();
    assert!(m.caps().audio);
    two_loud_pulses(&mut m);
    m.cpu_write(0x41A0, 0x80); // pulse 1 at volume 0: sum 15
    assert_eq!(m.mix_audio(), 0, "EXP6 and EXP9 off");
    m.cpu_write(0x41A9, 0x04);
    assert_eq!(m.mix_audio(), 0, "IPCM alone is not the cartridge output");
    for out in [0x01u8, 0x02] {
        m.cpu_write(0x41A9, out);
        assert_eq!(m.mix_audio(), 15 * 650, "{out:#04x}: the VRC6 level");
    }
    m.cpu_write(0x41AA, 0x05);
    assert_eq!(m.mix_audio(), 15 * 650 * 5 / 15, "the master volume");
    // Silence is 0 at any master volume: enabling steps nothing.
    m.cpu_write(0x41A3, 0x80);
    assert_eq!(m.mix_audio(), 0);
}

// Not feature-gated: the IPCM sample is CPU-visible, so the channels run
// in every build.
#[test]
fn channels_clock_once_per_m2() {
    let mut m = board();
    m.cpu_write(0x41A0, 0x0F);
    m.cpu_write(0x41A1, 0x00);
    m.cpu_write(0x41A2, 0x80);
    // Period 0: the duty step advances every cycle.
    idle(&mut m, 3);
    assert_eq!(m.pulse1.step, 3);
}

// ----------------------------------------------------------------------
// Tier 3: fill mode, CIRAM, extended modes, window, sprites, OAM routines
// ----------------------------------------------------------------------

/// Put the board in a rendered line: rendering on, inside the PPU's
/// fetch window.
fn rendering(m: &mut Rainbow) {
    m.notify_ppu_register_write(0x2001, 0x18);
    m.notify_scanline_start();
}

#[test]
fn fill_mode_applies_only_while_rendering() {
    let mut m = board();
    m.cpu_write(0x412A, 0x20);
    m.cpu_write(0x4124, 0x55);
    m.cpu_write(0x4125, 0xFE);
    assert!(m.nametable_write(0x2005, 0x11), "CIRAM is the board's");
    assert_eq!(m.nametable_fetch(0x2005), Some(0x11), "not rendering");
    rendering(&mut m);
    assert_eq!(m.nametable_fetch(0x2005), Some(0x55));
    assert_eq!(
        m.nametable_fetch(0x23C1),
        Some(0xAA),
        "palette 2 in all four"
    );
    assert_eq!(
        m.nametable_fetch(0x2805),
        Some(0x00),
        "other tables unaffected"
    );
    m.notify_vblank();
    assert_eq!(m.nametable_fetch(0x2005), Some(0x11));
    m.notify_ppu_register_write(0x2001, 0x00);
    m.notify_scanline_start();
    assert_eq!(m.nametable_fetch(0x2005), Some(0x11), "rendering disabled");
    // Either `$2001` enable bit (3: background, 4: sprites) means rendering.
    for mask in [0x08u8, 0x10] {
        m.notify_ppu_register_write(0x2001, mask);
        assert_eq!(m.nametable_fetch(0x2005), Some(0x55), "{mask:#04x}");
    }
}

#[test]
fn ciram_serves_nametables_and_pattern_tables_alike() {
    let mut m = board();
    // $2400 on CIRAM page 1 (the reset table puts $2800 there).
    m.cpu_write(0x4127, 0x01);
    assert!(m.nametable_write(0x2406, 0x5C));
    assert_eq!(m.ciram[0x406], 0x5C);
    // "11: CIRAM (fixed 2K mapping; $0000–$07FF is mirrored …)".
    m.cpu_write(0x4120, 0xC3);
    assert_eq!(m.ppu_read(0x0406), 0x5C);
    assert_eq!(m.ppu_read(0x1C06), 0x5C, "mirrored, banking ignored");
    m.ppu_write(0x0007, 0xA7);
    assert_eq!(m.nametable_fetch(0x2007), Some(0xA7), "and the other way");
}

/// Tile `idx` of nametable `table`, as the PPU's `v` would hold it.
fn v_of(table: u16, idx: u16) -> u16 {
    (table << 10) | idx
}

#[test]
fn attribute_extended_mode_replaces_the_palette() {
    let mut m = board();
    // $2400: CIRAM, Attribute Extended Mode, data in the 3rd 1K.
    m.cpu_write(0x412B, 0x01 | (2 << 2));
    m.cpu_write(0x5000 + 0x800 + 37, 0xC5);
    let ex = m.peek_ex_attribute(v_of(1, 37)).expect("attribute mode");
    assert_eq!(ex.palette, 3);
    assert_eq!(m.bg_ext_latch, NO_BG_EXT, "no CHR change in 01");
    assert_eq!(m.peek_ex_attribute(v_of(0, 37)), None, "$2000 has none");
}

#[test]
fn background_extended_mode_banks_each_tile_by_4k() {
    let mut m = Rainbow::new(prg(8), chr(0x4000), 0, 0, 0).unwrap();
    // $2000: Background Extended Mode only, data in the 1st 1K.
    m.cpu_write(0x412A, 0x02);
    m.cpu_write(0x4121, 0x21); // five bits: 1
    m.cpu_write(0x5000 + 64, 0x45); // palette bits are not CHR: bank 5
    rendering(&mut m);
    assert_eq!(
        m.peek_ex_attribute(v_of(0, 64)),
        None,
        "palette from AT in 10"
    );
    // Bank = 5 | 1 << 6 = 69: 4K bank 69 is 512-byte page 552.
    assert_eq!(chr_page(&mut m, 0x0000), 69 * 8);
    assert_eq!(
        chr_page(&mut m, 0x1E00),
        69 * 8 + 7,
        "$1000 reads the same 4K"
    );
    // Both modes: the palette and the bank.
    m.cpu_write(0x412A, 0x03);
    let ex = m.peek_ex_attribute(v_of(0, 64)).expect("11");
    assert_eq!((ex.palette, ex.chr_bank), (1, 69));
    // Outside rendering the CHR banking registers apply again.
    m.notify_vblank();
    assert_eq!(chr_page(&mut m, 0x0000), 0);
}

/// Drive one line's 34 `bg_split_state` queries and collect the answers.
fn split_line(m: &mut Rainbow, y: u16) -> Vec<Option<BgSplitState>> {
    m.notify_scanline_start();
    (0..34).map(|_| m.bg_split_state(y, 0)).collect()
}

#[test]
fn window_split_covers_its_columns_and_lines() {
    let mut m = board();
    m.cpu_write(0x4120, 0x10);
    m.cpu_write(0x4170, 4);
    m.cpu_write(0x4171, 6);
    m.cpu_write(0x4172, 10);
    m.cpu_write(0x4173, 20);
    let tiles = split_line(&mut m, 15);
    // Fetch k is screen column k + 2: columns 4..=6 are fetches 2..=4.
    let inside: Vec<usize> = (0..34).filter(|&k| tiles[k].is_some()).collect();
    assert_eq!(inside, vec![2, 3, 4]);
    assert!(split_line(&mut m, 9).iter().all(Option::is_none), "above");
    assert!(split_line(&mut m, 21).iter().all(Option::is_none), "below");
    // Off: nothing.
    m.cpu_write(0x4120, 0x00);
    assert!(split_line(&mut m, 15).iter().all(Option::is_none));
}

#[test]
fn window_start_after_stop_wraps_and_prefetch_is_the_next_line() {
    let mut m = board();
    m.cpu_write(0x4120, 0x10);
    m.cpu_write(0x4170, 30);
    m.cpu_write(0x4171, 1);
    m.cpu_write(0x4172, 0);
    m.cpu_write(0x4173, 239);
    let tiles = split_line(&mut m, 50);
    // Columns 30, 31 (fetches 28, 29), the right-edge partial column 32
    // (fetch 30), which goes with column 31, and the next line's columns 0
    // and 1 (fetches 32, 33). Column 33 (fetch 31) is never on screen.
    let inside: Vec<usize> = (0..34).filter(|&k| tiles[k].is_some()).collect();
    assert_eq!(inside, vec![28, 29, 30, 32, 33]);
    // Lines wrap too: start 200, stop 5 covers line 3 but not 100.
    m.cpu_write(0x4172, 200);
    m.cpu_write(0x4173, 5);
    m.cpu_write(0x4170, 0);
    m.cpu_write(0x4171, 31);
    assert!(split_line(&mut m, 3)[0].is_some());
    assert!(split_line(&mut m, 100)[0].is_none());
    // The prefetch of the line after the window's last is outside it.
    m.in_frame = true;
    m.scanline = 5;
    let t = split_line(&mut m, 5);
    assert!(t[0].is_some() && t[32].is_none(), "line 6's prefetch");
}

#[test]
fn window_scroll_and_nametable_come_from_its_registers() {
    let mut m = board();
    m.cpu_write(0x4120, 0x10);
    m.cpu_write(0x4171, 31);
    m.cpu_write(0x4173, 239);
    m.cpu_write(0x4174, 3); // coarse X
    m.cpu_write(0x4175, 0xFF); // "clamped to 239"
    assert_eq!(m.win[5], 239);
    m.cpu_write(0x4175, 18);
    m.cpu_write(0x412E, 0x02); // window nametable: FPGA-RAM 1K block 2
    rendering(&mut m);
    let tiles: Vec<_> = (0..34).map(|_| m.bg_split_state(100, 0)).collect();
    // Fetch 0 is column 2; source column 2 + 3 = 5. Source row
    // (100 + 18) % 240 = 118: coarse 14, fine 6.
    let s = tiles[0].expect("inside");
    assert_eq!(s.nt_addr, 0x2000 | (14 << 5) | 5);
    assert_eq!(s.at_addr, 0x23C0 | (3 << 3) | 1);
    assert_eq!(s.fine_y, 6);
    // Its nametable byte is FPGA-RAM block 2, whatever $412A says.
    m.cpu_write(0x5000 + 0x800 + (14 * 32 + 5), 0x9D);
    let tiles: Vec<_> = split_line(&mut m, 100);
    let s = tiles[0].expect("inside");
    assert_eq!(m.nametable_fetch(s.nt_addr), Some(0x9D));
    // Source rows wrap at 240.
    let s = split_line(&mut m, 230)[0].expect("inside");
    assert_eq!(s.fine_y, ((230 + 18) % 240 % 8) as u8);
}

#[test]
fn window_has_its_own_fill_and_attribute_mode() {
    let mut m = board();
    m.cpu_write(0x4120, 0x10);
    m.cpu_write(0x4171, 31);
    m.cpu_write(0x4173, 239);
    // Window: Attribute Extended Mode, data in the 4th 1K.
    m.cpu_write(0x412F, 0x01 | (3 << 2));
    assert_eq!(m.nt_ctrl[4] >> 6, 2, "forced to FPGA-RAM");
    m.cpu_write(0x5000 + 0xC00 + 2, 0x80); // source tile (0, 2): palette 2
    rendering(&mut m);
    let s = m.bg_split_state(0, 0).expect("inside");
    assert_eq!(m.nametable_fetch(s.at_addr), Some(0xAA));
    // Fill.
    m.cpu_write(0x412F, 0x20);
    m.cpu_write(0x4124, 0x31);
    rendering(&mut m);
    let s = m.bg_split_state(0, 0).expect("inside");
    assert_eq!(m.nametable_fetch(s.nt_addr), Some(0x31));
}

/// Write OAM entry `i` through `$2003` / `$2004`.
fn put_sprite(m: &mut Rainbow, i: u8, y: u8) {
    m.notify_ppu_register_write(0x2003, i * 4);
    for b in [y, 0, 0, 0] {
        m.notify_ppu_register_write(0x2004, b);
    }
}

#[test]
fn sprite_extended_mode_banks_each_sprite() {
    let mut m = Rainbow::new(prg(8), chr(0x4000), 0, 0, 0).unwrap();
    m.cpu_write(0x4120, 0x20);
    for i in 0..64 {
        put_sprite(&mut m, i, 0xF0);
    }
    put_sprite(&mut m, 3, 9);
    put_sprite(&mut m, 7, 10);
    m.cpu_write(0x4203, 5);
    m.cpu_write(0x4207, 6);
    m.cpu_write(0x4240, 0x09); // three bits: 1
    m.in_frame = true;
    m.scanline = 12;
    rendering(&mut m);
    // Slot 0 is sprite 3: 4K bank 5 | 1 << 8 = 261, page 261 * 8.
    assert_eq!(usize::from(m.ppu_read_sprite(0x0000)), (261 * 8) & 0xFF);
    assert_eq!(usize::from(m.ppu_read_sprite(0x0001)), (261 * 8) >> 8);
    // Slot 1 is sprite 7: bank 262.
    assert_eq!(usize::from(m.ppu_read_sprite(0x1000)), (262 * 8) & 0xFF);
    let _ = m.ppu_read_sprite(0x1001);
    // v3.8.3: asked after the fetch, the peek and the tile's place are that sprite's, for
    // any row, and say so again.
    for _ in 0..2 {
        assert_eq!(usize::from(m.ppu_peek_sprite(0x1000)), (262 * 8) & 0xFF);
        assert_eq!(usize::from(m.ppu_peek_sprite(0x1001)), (262 * 8) >> 8);
        assert_eq!(m.chr_phys_sprite(0x1010), Some(262 * 0x1000 + 0x10));
    }
    // Slot 2 has no sprite: the normal banking.
    assert_eq!(m.ppu_read_sprite(0x0200), 1);
    assert_eq!(m.ppu_peek_sprite(0x0200), 1);
    assert_eq!(m.chr_phys_sprite(0x0200), m.chr_phys(0x0200));
    // Sprite Extended Mode off (`$4120` bit 5): every slot banks normally.
    m.cpu_write(0x4120, 0x00);
    rendering(&mut m);
    assert_eq!(m.ppu_read_sprite(0x0000), 0, "page 0 of bank 0");
    assert_eq!(m.chr_phys_sprite(0x0010), Some(0x10));
    m.cpu_write(0x4120, 0x20);
    // 8x16: 8K banks, upper bits 0-1.
    m.notify_ppu_register_write(0x2000, 0x20);
    m.cpu_write(0x4240, 0x06);
    rendering(&mut m);
    // Sprites 3 (rows 9-24) and 7 (10-25) still cover line 12.
    let bank = 5 | (2 << 8);
    assert_eq!(
        usize::from(m.ppu_read_sprite(0x1000)),
        (bank * 16 + 8) & 0xFF
    );
}

#[test]
fn sprite_tracking_takes_the_first_eight_in_oam_order() {
    let mut m = board();
    for i in 0..64 {
        put_sprite(&mut m, i, if i % 2 == 0 { 40 } else { 0xF0 });
    }
    m.in_frame = true;
    m.scanline = 44;
    m.evaluate_sprites();
    assert_eq!(m.spr_count, 8);
    assert_eq!(m.spr_list, [0, 2, 4, 6, 8, 10, 12, 14]);
    m.scanline = 48;
    m.evaluate_sprites();
    assert_eq!(m.spr_count, 0, "an 8x8 sprite at 40 covers 40..=47");
    m.in_frame = false;
    m.scanline = 44;
    m.evaluate_sprites();
    assert_eq!(m.spr_count, 0, "the pre-render line has none");
}

#[test]
fn oam_dma_lands_from_oamaddr() {
    let mut m = board();
    assert!(m.snoops_oam_dma());
    m.notify_ppu_register_write(0x2003, 0x10);
    let mut page = [0u8; 256];
    for (i, b) in page.iter_mut().enumerate() {
        *b = i as u8;
    }
    m.notify_oam_dma(&page);
    assert_eq!(m.shadow_oam[0x10], 0);
    assert_eq!(m.shadow_oam[0x0F], 0xFF, "wraps");
    // Mirrors of $2004 count, as the PPU decodes them.
    m.notify_ppu_register_write(0x3FF3, 0x00);
    m.notify_ppu_register_write(0x200C, 0x77);
    assert_eq!(m.shadow_oam[0], 0x77);
}

#[test]
fn oam_slow_update_streams_lda_sta_2004_from_the_shadow_page() {
    let mut m = board();
    m.cpu_write(0x4243, 0); // sprite 0 only: four bytes
    for i in 0..4u16 {
        m.cpu_write(0x4F00 + i, 0x10 + i as u8); // "$4241 $07": $4F00
    }
    assert!(m.cpu_read_unmapped(0x4281), "not inside a routine");
    assert_eq!(m.cpu_peek(0x4280), 0xA9);
    let mut code = Vec::new();
    let mut a = 0x4280u16;
    loop {
        assert!(!m.cpu_read_unmapped(a));
        let b = m.cpu_read(a);
        code.push(b);
        a += 1;
        if b == 0x60 {
            break;
        }
    }
    let mut want = Vec::new();
    for i in 0..4u8 {
        want.extend_from_slice(&[0xA9, 0x10 + i, 0x8D, 0x04, 0x20]);
    }
    want.push(0x60);
    assert_eq!(code, want);
    assert!(m.cpu_read_unmapped(a), "the routine has ended");
}

#[test]
fn oam_ext_update_stores_every_fourth_byte_to_42xx() {
    let mut m = board();
    m.cpu_write(0x4243, 1);
    m.cpu_write(0x4242, 0x02); // $4A00
    m.cpu_write(0x4A00, 0xB0);
    m.cpu_write(0x4A04, 0xB1);
    let code: Vec<u8> = (0..11).map(|i| m.cpu_read(0x4282 + i)).collect();
    assert_eq!(
        code,
        vec![
            0xA9, 0xB0, 0x8D, 0x00, 0x42, 0xA9, 0xB1, 0x8D, 0x01, 0x42, 0x60
        ]
    );
}

#[test]
fn oam_routines_cost_what_the_document_says() {
    // LDA #imm is 2 cycles and STA abs 4; JSR and RTS are 6 each. The walk
    // steps by instruction, so shadow bytes that look like opcodes ($60,
    // $8D) are operands, as the CPU sees them.
    let mut m = board();
    m.cpu_write(0x4243, 63);
    for i in 0..0x100u16 {
        let v = if i % 2 == 0 { 0x60 } else { 0x8D };
        m.cpu_write(0x4F00 + i, v);
        m.cpu_write(0x4E00 + i, v);
    }
    let cost = |m: &mut Rainbow, entry: u16| {
        let mut cycles = 12;
        let mut a = entry;
        loop {
            match m.cpu_read(a) {
                0xA9 => {
                    cycles += 2;
                    a += 2;
                }
                0x8D => {
                    cycles += 4;
                    a += 3;
                }
                0x60 => {
                    m.notify_floating_read(a + 1, 0);
                    return cycles;
                }
                op => panic!("unexpected opcode ${op:02X} at ${a:04X}"),
            }
        }
    };
    assert_eq!(cost(&mut m, 0x4280), 1548, "OAM slow update");
    assert_eq!(cost(&mut m, 0x4282), 396, "OAM ext update");
}

#[test]
fn a_routine_continues_through_the_other_entry_point() {
    let mut m = board();
    m.cpu_write(0x4243, 0);
    assert_eq!(m.cpu_read(0x4280), 0xA9);
    assert_eq!(m.cpu_read(0x4281), m.fpga[0x1F00]);
    // $4282 is the slow update's third byte here, not the ext entry.
    assert_eq!(m.cpu_read(0x4282), 0x8D);
    assert_eq!(m.cpu_peek(0x4283), 0x04);
    assert_eq!(m.cpu_peek(0x4283), 0x04, "a peek does not advance");
}

#[test]
fn tier_2_3_state_round_trips_and_bad_values_are_refused() {
    let mut m = board();
    two_loud_pulses(&mut m);
    m.cpu_write(0x41A9, 0x05);
    m.cpu_write(0x4120, 0x30);
    m.cpu_write(0x4171, 9);
    m.cpu_write(0x4203, 0x44);
    put_sprite(&mut m, 2, 30);
    m.nametable_write(0x2001, 0x66);
    let _ = m.cpu_read(0x4280);
    let blob = m.save_state();
    let mut n = board();
    n.load_state(&blob).expect("loads");
    assert_eq!(n.save_state(), blob);
    assert_eq!(n.ciram[1], 0x66);
    assert_eq!(n.routine, 1);
    // `$41A9` holds three bits: a fourth is refused, and nothing changes.
    let mut bad = blob.clone();
    let at = FIXED_STATE_LEN + 22;
    assert_eq!(bad[at], 0x05, "the audio_out byte");
    bad[at] = 0x08;
    let mut k = board();
    let before = k.save_state();
    assert!(k.load_state(&bad).is_err());
    assert_eq!(k.save_state(), before);
}

#[test]
fn both_irq_sources_are_independent() {
    let mut m = board();
    m.cpu_write(0x4150, 0);
    m.cpu_write(0x4153, 1);
    m.cpu_write(0x4151, 0);
    arm_cpu_irq(&mut m, 1, 0x01);
    render_line(&mut m, 0x2000);
    m.notify_ppu_read(0x2000);
    m.notify_ppu_read(0x23C0);
    assert!(m.scan_pending && m.cpu_pending);
    assert_eq!(m.cpu_peek(0x4161), 0xC0, "both active");
    m.cpu_write(0x415B, 0);
    assert_eq!(m.cpu_peek(0x4161), 0x80, "the scanline IRQ stays");
    assert!(m.irq_pending());
    arm_cpu_irq(&mut m, 1, 0x01);
    idle(&mut m, 1);
    let _ = m.cpu_read(0x4151);
    assert_eq!(m.cpu_peek(0x4161), 0x40, "the CPU-cycle IRQ stays");
    assert!(m.irq_pending());
}

#[test]
fn nametables_on_absent_chips_read_zero_and_take_nothing() {
    let mut m = Rainbow::new(prg(8), Box::default(), 0, 0, 0).unwrap();
    m.cpu_write(0x412A, 0x40); // CHR-RAM, none present
    m.cpu_write(0x412B, 0xC0); // CHR-ROM, none present
    assert!(m.nametable_write(0x2005, 0x11));
    assert!(m.nametable_write(0x2405, 0x22));
    assert_eq!(m.nametable_fetch(0x2005), Some(0));
    assert_eq!(m.nametable_fetch(0x2405), Some(0));
}

#[test]
fn load_state_refuses_impossible_detector_addresses() {
    let m = board();
    let blob = m.save_state();
    let mut marked = board();
    marked.det_last_addr = 0x1234;
    let b = marked.save_state();
    let at = (0..blob.len())
        .find(|&i| b[i] != blob[i])
        .expect("in the state");
    let mut n = board();
    let mut bad = blob.clone();
    bad[at..at + 2].copy_from_slice(&0x4000u16.to_le_bytes());
    assert!(n.load_state(&bad).is_err(), "not a PPU address");
    let mut bad = blob;
    bad[at..at + 2].copy_from_slice(&0x0123u16.to_le_bytes());
    bad[at + 2] = 1; // a match counted on a pattern address
    assert!(n.load_state(&bad).is_err());
}

#[test]
fn offset_170_compares_at_the_next_lines_first_read() {
    // Read 170 counting the detection read is the next line's dot-2 fetch,
    // the third matching read, one read before that line's detection.
    let mut m = board();
    m.cpu_write(0x4150, 0);
    m.cpu_write(0x4153, 170);
    render_line(&mut m, 0x2000); // pre-render
    render_line(&mut m, 0x2000); // line 0: detection at its read 1
    assert!(!m.scan_pending, "reads 1-169 of line 0");
    m.notify_ppu_read(0x2000); // line 1, dot 2: read 170 of line 0
    assert!(m.scan_pending);
    assert_eq!(m.scanline, 0, "before line 1's detection");
}

#[test]
fn nametables_mirror_through_3000() {
    let mut m = board();
    m.cpu_write(0x412A, 0x80); // $2000 on FPGA-RAM block 0
    m.cpu_write(0x5005, 0x6B);
    assert_eq!(m.ppu_peek(0x3005), 0x6B);
    assert_eq!(m.ppu_peek(0x3005), m.ppu_peek(0x2005));
    m.ppu_write(0x3006, 0x1C);
    assert_eq!(m.fpga[0x006], 0x1C);
}

#[test]
fn load_state_refuses_window_control_bits_no_write_sets() {
    let m = board();
    let blob = m.save_state();
    let mut marked = board();
    marked.nt_ctrl[4] = 0x81;
    let b = marked.save_state();
    let at = (0..blob.len())
        .find(|&i| b[i] != blob[i])
        .expect("in the state");
    let mut n = board();
    let mut bad = blob.clone();
    bad[at] = 0x00; // not FPGA-RAM: "forced to FPGA-RAM for $412F"
    assert!(n.load_state(&bad).is_err());
    let mut bad = blob;
    bad[at] = 0x90; // bit 4 is unused
    assert!(n.load_state(&bad).is_err());
}

#[test]
fn the_right_edge_column_goes_with_column_31() {
    let mut m = board();
    m.cpu_write(0x4120, 0x10);
    m.cpu_write(0x4173, 239);
    for (stop, edge) in [(30u8, false), (31, true)] {
        m.cpu_write(0x4170, 0);
        m.cpu_write(0x4171, stop);
        let t = split_line(&mut m, 10);
        assert_eq!(t[30].is_some(), edge, "stop {stop}");
        assert!(t[31].is_none(), "column 33 is never on screen");
    }
}

#[test]
fn the_prerender_prefetch_is_line_0_and_line_0_prefetches_line_1() {
    let mut m = board();
    m.cpu_write(0x4120, 0x10);
    m.cpu_write(0x4171, 31);
    m.cpu_write(0x4172, 1);
    m.cpu_write(0x4173, 1); // the window is line 1 only
    // Pre-render: the PPU passes 0, nothing is in frame yet.
    assert!(split_line(&mut m, 0)[32].is_none(), "line 0's tiles");
    // Line 0: in frame, so its prefetch is line 1's.
    m.in_frame = true;
    m.scanline = 0;
    let t = split_line(&mut m, 0);
    assert!(t[0].is_none() && t[32].is_some());
}

#[test]
fn reset_drops_the_per_fetch_state() {
    let mut m = board();
    m.cpu_write(0x4120, 0x30);
    m.cpu_write(0x4171, 31);
    m.cpu_write(0x4173, 239);
    m.notify_ppu_register_write(0x2000, 0x20);
    rendering(&mut m);
    assert!(m.bg_split_state(10, 0).is_some());
    let _ = m.cpu_read(0x4280);
    m.reset();
    assert!(!m.rendering() && !m.sprite_16 && !m.split_active);
    assert_eq!((m.routine, m.bg_ext_latch), (0, NO_BG_EXT));
    assert!(m.cpu_read_unmapped(0x4281), "the routine was abandoned");
    // `$2001` was cleared too: the next line is not a rendering line until
    // the game writes it again.
    m.notify_scanline_start();
    assert!(!m.rendering());
}

#[test]
fn fill_mode_takes_precedence_over_the_extended_modes() {
    let mut m = board();
    m.cpu_write(0x412A, 0x20 | 0x03);
    m.cpu_write(0x5000, 0xFF);
    rendering(&mut m);
    assert_eq!(m.peek_ex_attribute(v_of(0, 0)), None);
    assert_eq!(m.bg_ext_latch, NO_BG_EXT);
}

#[test]
fn load_state_refuses_bad_booleans_and_routine_positions() {
    let m = board();
    let blob = m.save_state();
    let mut n = board();
    // The pulse 1 enable byte: FIXED_STATE_LEN + ctrl(1) + period(2).
    let mut bad = blob.clone();
    bad[FIXED_STATE_LEN + 3] = 2;
    assert!(n.load_state(&bad).is_err(), "an enable of 2");
    // The routine kind is the block's last byte: 0, 1 or 2.
    let mut bad = blob;
    bad[FIXED_STATE_LEN + T23_STATE_LEN - 1] = 3;
    assert!(n.load_state(&bad).is_err(), "no routine 3");
}

#[test]
fn a_state_saved_after_a_routine_finishes_loads() {
    let mut m = board();
    m.cpu_write(0x4243, 0);
    let mut a = 0x4280u16;
    while m.cpu_read(a) != 0x60 {
        a += 1;
    }
    // The `RTS`'s second cycle reads the byte after it, which floats.
    assert!(m.cpu_read_unmapped(a + 1));
    m.notify_floating_read(a + 1, 0);
    assert_eq!(m.routine, 0);
    let blob = m.save_state();
    let mut n = board();
    n.load_state(&blob)
        .expect("a finished routine leaves a loadable state");
    // Mid-routine states load too, at either entry point.
    let _ = m.cpu_read(0x4282);
    let _ = m.cpu_read(0x4283);
    let blob = m.save_state();
    n.load_state(&blob).expect("mid ext update");
}

#[test]
fn window_fill_suppresses_both_extended_modes() {
    let mut m = board();
    m.cpu_write(0x4120, 0x10);
    m.cpu_write(0x4171, 31);
    m.cpu_write(0x4173, 239);
    m.cpu_write(0x412F, 0x20 | 0x03);
    m.cpu_write(0x5000, 0xFF);
    rendering(&mut m);
    let s = m.bg_split_state(0, 0).expect("inside");
    assert_eq!(m.bg_ext_latch, NO_BG_EXT);
    assert_eq!(m.split_attr, 0);
    assert_eq!(m.nametable_fetch(s.at_addr), Some(0x00), "the fill palette");
}

#[test]
fn the_right_edge_column_reads_the_next_source_column() {
    let mut m = board();
    m.cpu_write(0x4120, 0x10);
    m.cpu_write(0x4171, 31);
    m.cpu_write(0x4173, 239);
    m.cpu_write(0x4174, 3);
    let t = split_line(&mut m, 0);
    // Fetch 29 is column 31 (source 2), fetch 30 column 32 (source 3).
    assert_eq!(t[29].expect("31").nt_addr & 0x1F, 2);
    assert_eq!(t[30].expect("32").nt_addr & 0x1F, 3);
}

#[test]
fn oamaddr_restarts_with_each_rendered_line() {
    let mut m = board();
    m.notify_ppu_register_write(0x2003, 0x40);
    m.notify_scanline_start();
    assert_eq!(m.oam_addr, 0x40, "not rendering: kept");
    m.notify_ppu_register_write(0x2001, 0x18);
    m.notify_scanline_start();
    assert_eq!(m.oam_addr, 0, "rendering: held at 0 through dots 257-320");
}

#[test]
fn a_window_over_the_first_fetch_does_not_hide_the_line() {
    // A full-width window: the line's first nametable fetch (dot 1, screen
    // column 2) reads the window's address, but the bus carries the same
    // address as the two fetches before it, so the line is still detected.
    let mut m = board();
    m.cpu_write(0x4120, 0x10);
    m.cpu_write(0x4171, 31);
    m.cpu_write(0x4173, 239);
    m.cpu_write(0x4174, 7);
    rendering(&mut m);
    render_line(&mut m, 0x2000); // ends with the dot-337/339 pair
    m.notify_scanline_start();
    let s = m.bg_split_state(0, 0).expect("the window covers column 2");
    assert_ne!(s.nt_addr, 0x2000);
    m.notify_ppu_read(s.nt_addr);
    m.notify_ppu_read(0x23C0);
    assert!(m.in_frame, "line 0 detected through the window");
    // Only the first fetch is translated.
    assert_eq!(m.split_first_nt, NO_SPLIT_NT);
}

#[test]
fn a_new_line_forgets_the_last_lines_sprites() {
    let mut m = board();
    m.spr_count = 3;
    m.notify_scanline_start();
    assert_eq!(m.spr_count, 0);
}

#[test]
fn the_fetch_window_closes_when_the_ppu_stops_fetching() {
    let mut m = board();
    rendering(&mut m);
    assert!(m.rendering());
    m.notify_ppu_read(0x2000);
    idle(&mut m, 4);
    assert!(
        !m.rendering(),
        "line 240: idle, so no longer rendering fetches"
    );
}

#[test]
fn an_interrupt_inside_a_routine_resumes_it() {
    // An interrupt at an instruction boundary inside the routine re-reads
    // the opcode there (twice), pushes, runs elsewhere, and `RTI` returns
    // to the same address: every one of those reads must see the same byte.
    let mut m = board();
    m.cpu_write(0x4243, 0);
    for i in 0..4u16 {
        m.cpu_write(0x4F00 + i, 0x30 + i as u8);
    }
    for a in 0x4280..0x4285u16 {
        let _ = m.cpu_read(a);
    }
    let at = 0x4285; // the second LDA
    assert_eq!(m.cpu_read(at), 0xA9);
    assert_eq!(m.cpu_read(at), 0xA9, "the interrupt's dummy fetch");
    let _ = m.cpu_read(0xFFFE); // the vector, outside the routine
    let _ = m.cpu_read(0x0100);
    assert_eq!(m.cpu_read(at), 0xA9, "RTI resumes the routine");
    assert_eq!(m.cpu_read(at + 1), 0x31);
    // A DMC DMA repeating a halted read sees the same byte too.
    assert_eq!(m.cpu_read(at + 1), 0x31);
    assert_eq!(m.routine, 1);
}

#[test]
fn an_abandoned_ext_update_does_not_shut_the_slow_entry() {
    let mut m = board();
    m.cpu_write(0x4243, 0);
    assert_eq!(m.cpu_read(0x4282), 0xA9);
    assert_eq!(m.routine, 2);
    // Never returned; later the game calls the slow update.
    assert!(!m.cpu_read_unmapped(0x4280));
    assert_eq!(m.cpu_read(0x4280), 0xA9);
    assert_eq!(m.routine, 1);
}

#[test]
fn a_window_tile_fetches_its_patterns_from_its_extended_bank() {
    let mut m = Rainbow::new(prg(8), chr(0x4000), 0, 0, 0).unwrap();
    m.cpu_write(0x4120, 0x10);
    m.cpu_write(0x4171, 31);
    m.cpu_write(0x4173, 239);
    m.cpu_write(0x412F, 0x02 | (1 << 2)); // window BG extended, data in 2nd 1K
    m.cpu_write(0x5000 + 0x400 + 2, 0x07); // source tile (0, 2): 4K bank 7
    rendering(&mut m);
    assert!(m.bg_split_state(0, 0).is_some());
    assert_eq!(chr_page(&mut m, 0x0000), 7 * 8);
}

#[test]
fn a_forced_blank_inside_a_line_keeps_its_window() {
    // Fill mode shows whether the board takes PPU fetches as rendering.
    let mut m = board();
    m.cpu_write(0x412A, 0x20);
    m.cpu_write(0x4124, 0x55);
    assert!(m.nametable_write(0x2005, 0x11));
    rendering(&mut m);
    assert_eq!(m.nametable_fetch(0x2005), Some(0x55));
    // Rendering off for a few M2 cycles, then back on, on the same line.
    m.notify_ppu_register_write(0x2001, 0x00);
    idle(&mut m, 4);
    m.notify_ppu_register_write(0x2001, 0x18);
    assert_eq!(m.nametable_fetch(0x2005), Some(0x55), "the window survives");
    // With rendering on, the PPU fetches again; then an idle run (line
    // 240) closes the window.
    m.notify_ppu_read(0x2005);
    idle(&mut m, 4);
    assert_eq!(m.nametable_fetch(0x2005), Some(0x11), "the PPU stopped");
}

#[test]
fn chr_reads_are_impure_only_in_sprite_extended_mode() {
    let mut m = board();
    assert!(m.chr_reads_are_pure());
    let before = m.save_state();
    rendering(&mut m);
    let rendered = m.save_state();
    for a in 0..16u16 {
        let _ = m.ppu_read_sprite(a * 16);
    }
    assert_eq!(
        m.save_state(),
        rendered,
        "ordinary sprite reads change nothing"
    );
    assert_ne!(before, rendered);
    m.cpu_write(0x4120, 0x20);
    assert!(!m.chr_reads_are_pure());
    let _ = m.ppu_read_sprite(0);
    assert_eq!(m.spr_fetch, 1, "extended mode counts the fetch");
}

#[test]
fn an_interrupt_handler_reading_past_the_routine_does_not_end_it() {
    let mut m = board();
    m.cpu_write(0x4243, 0);
    let len = 4 * 5 + 1;
    let after = 0x4280 + len;
    for a in 0x4280..0x4285u16 {
        let _ = m.cpu_read(a);
    }
    // An IRQ: its vector fetch reaches the board, then the handler reads
    // the address one past the routine (floating).
    let _ = m.cpu_read(0xFFFE);
    assert!(m.cpu_read_unmapped(after));
    m.notify_floating_read(after, 0);
    assert_eq!(m.routine, 1, "still under way");
    assert_eq!(m.cpu_read(0x4285), 0xA9, "RTI resumes it");
    for a in 0x4286..after - 1 {
        let _ = m.cpu_read(a);
    }
    // An IRQ just before the `RTS`: its dummy fetch reads the `RTS` opcode,
    // then the vector, then the handler reads past the routine.
    assert_eq!(m.cpu_read(after - 1), 0x60);
    let _ = m.cpu_read(0xFFFE);
    m.notify_floating_read(after, 0);
    assert_eq!(m.routine, 1, "the vector fetch disarmed the end");
    // The real RTS: its opcode, a DMC sample fetch that lands between its
    // two cycles (it reaches the board but disarms nothing), then the read
    // after it.
    assert_eq!(m.cpu_read(after - 1), 0x60);
    let _ = m.cpu_read(0xC000);
    m.notify_floating_read(after, 0);
    assert_eq!(m.routine, 0);
}

#[test]
fn load_state_refuses_a_saw_accumulator_at_step_0() {
    let mut m = board();
    m.cpu_write(0x41A8, 0x80); // saw on
    let blob = m.save_state();
    // The saw block: FIXED_STATE_LEN + two pulses (7 each) + rate, then
    // enabled, step, acc.
    let mut bad = blob.clone();
    let saw = FIXED_STATE_LEN + 14;
    assert!(m.load_state(&blob).is_ok());
    bad[saw + 7] = 0xF8;
    assert!(m.load_state(&bad).is_err());
}

#[test]
fn a_running_saw_round_trips_through_save_state_at_every_step() {
    // load_state refuses a saw with a non-zero accumulator at step 0; the
    // saw must never save such a state while running.
    let mut m = board();
    m.cpu_write(0x41A6, 0x2F); // saw rate
    m.cpu_write(0x41A7, 0x01); // period low
    m.cpu_write(0x41A8, 0x80); // saw on
    for cycle in 0..4000 {
        m.notify_cpu_cycle();
        let blob = m.save_state();
        let mut n = board();
        n.load_state(&blob)
            .unwrap_or_else(|e| panic!("cycle {cycle}: {e:?}"));
    }
}

#[test]
fn load_state_bounds_the_early_saw_accumulator() {
    let mut m = board();
    m.cpu_write(0x41A8, 0x80);
    let blob = m.save_state();
    // Two pulses (7 bytes each), then the saw: rate, period (2), enabled,
    // timer (2), step, acc.
    let step_at = FIXED_STATE_LEN + 14 + 6;
    let acc_at = step_at + 1;
    let with = |step: u8, acc: u8| {
        let mut b = blob.clone();
        b[step_at] = step;
        b[acc_at] = acc;
        b
    };
    assert!(
        m.load_state(&with(1, 63)).is_ok(),
        "step 1 after one add of 63"
    );
    assert!(m.load_state(&with(1, 64)).is_err(), "more than one add");
    assert!(m.load_state(&with(3, 126)).is_ok());
    assert!(m.load_state(&with(3, 127)).is_err());
    assert!(m.load_state(&with(9, 0xF8)).is_ok(), "may have wrapped");
}
