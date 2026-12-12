// SPDX-License-Identifier: GPL-3.0-or-later
//! Mapper 682: Broke Studio's Rainbow board (v3.7.4, `BestEffort`).
//!
//! # Source
//!
//! Written from one document only, as decision MD-5 of the v3.7.4 plan
//! requires: `NES/mapper-doc.md` in the `BrokeStudio/rainbow-net` repository
//! (<https://github.com/BrokeStudio/rainbow-net/blob/master/NES/mapper-doc.md>,
//! read at commit `b624abb9fba9`, last changed 2026-12-03; SHA-256 of the file
//! `291562e5bb8a…4211e`). The repository's README was read as metadata; the
//! repository has no top-level licence file and its API reports none. No
//! other file of that repository (firmware, FPGA design, emulator forks) and
//! no reference-emulator source was opened. The `NESdev` page
//! `NES_2.0_Mapper_682` in the local mirror is a stub that points at the same
//! document. Every quotation below is from `mapper-doc.md`.
//!
//! The board is an FPGA mapper with an ESP8266 Wi-Fi chip. MD-1 scopes it as
//! `BestEffort`, built in tiers: (1) PRG/CHR banking and both IRQs, (2) the
//! expansion audio, (3) the extended video modes. The Wi-Fi side is a stub:
//! nothing here touches a network.
//!
//! # Memory map (tier 1)
//!
//! ```text
//!   CPU $4100-$41FF  registers (below)
//!   CPU $4800-$4FFF  "last 2K of the FPGA-RAM"            (FPGA-RAM $1800)
//!   CPU $5000-$5FFF  "4K switchable FPGA-RAM bank" ($4115 bit 0)
//!   CPU $6000-$7FFF  8K or 4K+4K of PRG-ROM, PRG-RAM or FPGA-RAM ($4100 bit 7)
//!   CPU $8000-$FFFF  32K / 16K+16K / 16K+8K+8K / 4x8K / 8x4K of PRG-ROM or
//!                    PRG-RAM ($4100 bits 2-0, mode 4 = 1xx)
//!   PPU $0000-$1FFF  8K / 4K / 2K / 1K / 512B CHR banks of CHR-ROM or
//!                    CHR-RAM, or the first 4K of FPGA-RAM ($4120)
//!   PPU $2000-$2FFF  four nametables, each CIRAM / CHR-RAM / FPGA-RAM /
//!                    CHR-ROM with its own bank ($4126-$412D)
//! ```
//!
//! A bank register pair is an "upper bits and chip selector" byte and a
//! "lower bits" byte; the bank number is `upper << 8 | lower`, counted in
//! units of the window it fills, and wraps modulo the chip's size as every
//! window in this crate does, so no register value can index out of bounds.
//!
//! # The two IRQs
//!
//! **Scanline IRQ (`$4150-$4154`).** "Scanline IRQ is very close to MMC5's",
//! so the line detector is the MMC5 one this crate already has
//! (`m005_mmc5.rs`, from `nesdev_wiki/MMC5.xhtml`): three consecutive reads of
//! one nametable address, detected on the read after the third. The first
//! detection of a frame sets In-Frame and calls that line 0; each later one
//! counts up. Unlike the MMC5, the compare is not made at detection but
//! `$4153` reads later: "increasing the offset by 1 delays the IRQ by two
//! PPU dots. Offset 1 corresponds to the mapper's detection of the start of
//! the scanline." The PPU reads once every two dots while it renders, so the
//! model counts PPU reads after detection: offset 1 compares at the
//! detection read, offset `n` at the `(n-1)`th read after it. Latch values
//! `$00-$F1` select a line (`$00` included, unlike the MMC5's `$5203`), and
//! "Values 242–255 do not generate a new pending condition." In-Frame clears
//! as the MMC5's does (three M2 cycles with no PPU read), and "The scanline
//! IRQ pending flag is also cleared when the mapper's In-Frame flag clears."
//! The `HBlank` flag is set from "pixel 256+": the 128th read after detection
//! (PPU dot 258), until the next detection.
//!
//! **CPU-cycle IRQ (`$4157-$415B`).** A 16-bit down counter clocked once per
//! M2 while enabled and non-zero; at zero it sets pending and reloads from
//! the latch. Writing the latch never touches the counter; `$415A` always
//! clears pending and, with `E` set, reloads; `$415B` clears pending and
//! copies `A` into `E`; with `I` set a `$4011` read acknowledges too. The IRQ
//! line is "asserted only while both the enable and pending flags are set".
//! `$4157` bit 7 toggles on every M2.
//!
//! # The `$4151` / `$4161` pending-flag contradiction
//!
//! The document disagrees with itself about where the scanline IRQ's pending
//! flag is read, and the v3.7.4 plan (MP-8) requires both readings to be
//! written down rather than one being guessed silently:
//!
//! - **Reading A (MMC5-like).** "Scanline IRQ is very close to MMC5's" and
//!   points at the MMC5 page, where `$5204` bit 7 is the pending flag and
//!   bit 6 In-Frame. A game written for version 0 of the mapper would poll
//!   `$4151` bit 7 for pending.
//! - **Reading B (version 1).** The `$4151` read diagram is `HF.. ....`,
//!   bit 7 `HBlank` and bit 6 In-Frame, and the version table says version 1
//!   "updated register `$4151` to remove the IRQ pending flag (now read from
//!   `$4161`)", where bit 7 reports the scanline IRQ only when it is "both
//!   enabled and pending".
//!
//! **Implemented: reading B.** `$4160` reports version 1 (platform 1,
//! "Emulator"), so a game that checks the version is told it is talking to
//! the version-1 register layout, and B is what version 1 specifies field by
//! field. Reading A is recorded in `docs/accuracy-ledger.md`. Both readings
//! agree that any `$4151` read acknowledges the pending IRQ.
//!
//! # The Wi-Fi stub
//!
//! `$4190` (configuration) holds its two bits and reads them back. The ESP is
//! never present: `$4191` reads `$00` ("Data received" 0: no message;
//! "Data ready" 0) and `$4192` reads `$80` ("Data sent" 1: nothing pending),
//! a write to either changes nothing, `$4193` / `$4194` are held but unused,
//! and the Wi-Fi IRQ (`$4161` bit 0) never asserts. No network access is
//! made by this module or anything it calls.
//!
//! # Choices the document leaves open, each pinned by a test
//!
//! - **Power-on values.** The reset table's registers take its values at
//!   power-on and on a console reset ("System reset detection — resets main
//!   registers"). Registers the table does not list "have no guaranteed reset
//!   value"; this model powers them on at `$00`, except the PRG-RAM window
//!   (`$4106` / `$4107` = `$80`, PRG-RAM bank 0 and 1) so that `$6000` shows
//!   the start of the board's RAM, as `Mapper::sram_cpu_window` assumes.
//! - **An absent chip** (PRG-RAM selected on a board without any) leaves the
//!   CPU bus floating; an absent CHR chip reads `$00`.
//! - **Readable registers** drive all eight data bits, unused bits as 0.
//! - **Saves.** The header's PRG-NVRAM is the save; the PRG-RAM chip holds
//!   it first (bank 0) and the volatile PRG-RAM after it. A header declaring
//!   CHR-NVRAM is refused at load (`lib.rs`): it would have no save path.
//! - **The sprite-fetch window.** The scanline compare counts PPU reads, and
//!   this PPU issues a sprite slot's two pattern reads together with its
//!   second garbage nametable read (dot 260 + 8k), so an offset landing in
//!   dots 258-320 can assert up to four dots early (`docs/accuracy-ledger.md`).
//! - **Flash.** The board's PRG-ROM and CHR-ROM are "self-flashable", but the
//!   document puts "manufacturer bootrom and maintenance modes … outside its
//!   scope" and gives no command protocol, so writes to ROM are ignored and a
//!   flash save is not modelled.
//!
//! Tier 3 (extended modes) and tier 2 (audio) registers are accepted and
//! ignored by this tier; `docs/mappers.md` lists what each tier covers.

use crate::cartridge::Mirroring;
use crate::mapper::{Mapper, MapperCaps, MapperDebugInfo, MapperError};
use alloc::{boxed::Box, format, string::String, vec, vec::Vec};

const SAVE_STATE_VERSION: u8 = 1;

/// FPGA-RAM is 8 KiB: "first 4K are shared between CPU and PPU", the next 2K
/// general purpose, the "last 2K" the ESP mailbox, mapped at `$4800`.
const FPGA_RAM_SIZE: usize = 0x2000;
/// `$4160`: platform 1 ("Emulator") in bits 7-5, version 1 in bits 4-0.
const VERSION_BYTE: u8 = (1 << 5) | 1;
/// `$4153`: "The minimum value is 1", "The maximum value is 170", and "The
/// default value set on power-up and reset is 135 (`$87`)".
const SCAN_OFFSET_MIN: u8 = 1;
const SCAN_OFFSET_MAX: u8 = 170;
const SCAN_OFFSET_DEFAULT: u8 = 0x87;
/// "Values 0–241 select the target scanline."
const SCAN_LATCH_MAX: u8 = 241;
/// PPU reads after detection at which "pixel 256+" begins: the detection
/// read is the attribute fetch at dot 4 (count 1), and the PPU reads every
/// second dot, so count 128 is dot 258.
const HBLANK_READ_COUNT: u8 = 128;
/// No address seen yet by the line detector.
const DET_NO_ADDR: u16 = 0xFFFF;

/// Where one CPU or PPU window reads from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Src {
    /// Offset into PRG-ROM / CHR-ROM.
    Rom(usize),
    /// Offset into PRG-RAM / CHR-RAM.
    Ram(usize),
    /// Offset into the 8 KiB FPGA-RAM.
    Fpga(usize),
    /// Nothing drives the bus (the selected chip is absent).
    None,
}

/// Mapper 682 (Rainbow).
// The flags are independent bits of independent registers and detector
// state (`$4151` enable, pending, In-Frame, the CPU IRQ's E / A / I, ...); a
// bitflags type would hide the one-to-one mapping to the document.
#[allow(clippy::struct_excessive_bools)]
pub struct Rainbow {
    prg_rom: Box<[u8]>,
    chr_rom: Box<[u8]>,
    prg_ram: Box<[u8]>,
    chr_ram: Box<[u8]>,
    fpga: Box<[u8]>,
    /// Bytes of `prg_ram`, from its start, that are non-volatile (the
    /// header's PRG-NVRAM): the battery save.
    save_len: usize,

    // --- PRG ---
    /// `$4100`: `A....OOO`.
    prg_mode: u8,
    /// `$4108-$410F`: `C....UUU`.
    prg_hi: [u8; 8],
    /// `$4118-$411F`.
    prg_lo: [u8; 8],
    /// `$4106-$4107`: `CC...UUU`.
    wram_hi: [u8; 2],
    /// `$4116-$4117`.
    wram_lo: [u8; 2],
    /// `$4115` bit 0.
    fpga_bank: u8,

    // --- CHR / nametables ---
    /// `$4120`: `CCSW.BBB`.
    chr_ctrl: u8,
    /// `$4130-$413F` (6 bits).
    chr_hi: [u8; 16],
    /// `$4140-$414F`.
    chr_lo: [u8; 16],
    /// `$4126-$4129`, then `$412E` (window) at index 4.
    nt_bank: [u8; 5],
    /// `$412A-$412D`, then `$412F` (window) at index 4.
    nt_ctrl: [u8; 5],

    // --- Scanline IRQ ---
    scan_latch: u8,
    scan_enabled: bool,
    scan_pending: bool,
    scan_offset: u8,
    scan_jitter: u8,
    in_frame: bool,
    scanline: u8,
    /// PPU reads since the last detection (1 = the detection read itself),
    /// saturating.
    reads_since_detect: u8,
    det_last_addr: u16,
    det_match_count: u8,
    det_armed: bool,
    det_read_this_cycle: bool,
    det_idle_cycles: u8,

    // --- CPU-cycle IRQ ---
    parity: bool,
    cpu_latch: u16,
    cpu_counter: u16,
    cpu_e: bool,
    cpu_a: bool,
    cpu_i: bool,
    cpu_pending: bool,

    // --- FPGA-RAM auto reader / writer ---
    auto_addr: u16,
    auto_inc: u8,

    // --- Vector redirection ---
    /// `$416B`: bit 0 NMI, bit 1 IRQ.
    vec_ctrl: u8,
    /// `$416C` / `$416D`.
    nmi_vec: u16,
    /// `$416E` / `$416F`.
    irq_vec: u16,

    // --- Wi-Fi (stub) ---
    /// `$4190`: bit 0 ESP enable, bit 1 IRQ enable.
    wifi_cfg: u8,
    /// `$4193` / `$4194`.
    wifi_rx_page: u8,
    wifi_tx_page: u8,

    /// Resolved `$8000-$FFFF` in 4 KiB slots.
    prg_slots: [Src; 8],
    /// Resolved `$6000-$7FFF` in 4 KiB slots.
    wram_slots: [Src; 2],
    /// Resolved PPU `$0000-$1FFF` in 512-byte slots.
    chr_slots: [Src; 16],
}

/// `x % len`, or 0 for an empty chip (callers check for one first).
#[inline]
const fn wrap(x: usize, len: usize) -> usize {
    if len == 0 { 0 } else { x % len }
}

impl Rainbow {
    /// Build the board.
    ///
    /// `prg_ram_size` and `prg_nvram_size` are the header's volatile and
    /// non-volatile PRG-RAM; the board's PRG-RAM chip holds both, the
    /// non-volatile part first, so PRG-RAM bank 0 at `$6000` is the battery
    /// RAM, and only that part is the save (`Mapper::save_data`).
    /// `chr_ram_size` is the header's (volatile) CHR-RAM. The board carries CHR-ROM,
    /// CHR-RAM or both ("Pattern tables can be mapped to
    /// CHR-ROM/CHR-RAM/FPGA-RAM/CIRAM"). The sizes are the header's: an
    /// iNES 1.0 image without CHR-ROM already reports a nominal 8 KiB of
    /// CHR-RAM (`Header::chr_ram_size`), and an NES 2.0 image that declares
    /// none has none, so `$4120` chip `01` is then an absent chip.
    ///
    /// # Errors
    ///
    /// Refuses an image with no PRG-ROM, or one larger than the board's
    /// "Up to 8 MiB" of PRG-ROM or CHR-ROM.
    pub fn new(
        prg_rom: Box<[u8]>,
        chr_rom: Box<[u8]>,
        prg_ram_size: usize,
        prg_nvram_size: usize,
        chr_ram_size: usize,
    ) -> Result<Self, MapperError> {
        const MAX_ROM: usize = 8 * 1024 * 1024;
        const MAX_RAM: usize = 256 * 1024;
        if prg_rom.is_empty() || prg_rom.len() > MAX_ROM {
            return Err(MapperError::Invalid(format!(
                "mapper 682 PRG-ROM size {} is outside 1 byte..8 MiB",
                prg_rom.len()
            )));
        }
        if chr_rom.len() > MAX_ROM {
            return Err(MapperError::Invalid(format!(
                "mapper 682 CHR-ROM size {} is larger than 8 MiB",
                chr_rom.len()
            )));
        }
        // "32 KiB, 128 KiB or 256 KiB of PRG-RAM" and of CHR-RAM.
        let prg_ram_size = prg_ram_size.saturating_add(prg_nvram_size);
        if prg_ram_size > MAX_RAM || chr_ram_size > MAX_RAM {
            return Err(MapperError::Invalid(format!(
                "mapper 682 PRG-RAM {prg_ram_size} / CHR-RAM {chr_ram_size} bytes: the board has at most 256 KiB of each"
            )));
        }
        let mut m = Self {
            prg_rom,
            chr_rom,
            prg_ram: vec![0u8; prg_ram_size].into_boxed_slice(),
            chr_ram: vec![0u8; chr_ram_size].into_boxed_slice(),
            fpga: vec![0u8; FPGA_RAM_SIZE].into_boxed_slice(),
            save_len: prg_nvram_size,
            prg_mode: 0,
            prg_hi: [0; 8],
            prg_lo: [0; 8],
            // Not in the reset table: chosen so `$6000` shows PRG-RAM bank 0
            // at power-on (module docs).
            wram_hi: [0x80; 2],
            wram_lo: [0, 1],
            fpga_bank: 0,
            chr_ctrl: 0,
            chr_hi: [0; 16],
            chr_lo: [0; 16],
            nt_bank: [0; 5],
            nt_ctrl: [0; 5],
            scan_latch: 0,
            scan_enabled: false,
            scan_pending: false,
            scan_offset: SCAN_OFFSET_DEFAULT,
            scan_jitter: 0,
            in_frame: false,
            scanline: 0,
            reads_since_detect: 0,
            det_last_addr: DET_NO_ADDR,
            det_match_count: 0,
            det_armed: false,
            det_read_this_cycle: false,
            det_idle_cycles: 0,
            parity: false,
            cpu_latch: 0,
            cpu_counter: 0,
            cpu_e: false,
            cpu_a: false,
            cpu_i: false,
            cpu_pending: false,
            auto_addr: 0,
            auto_inc: 0,
            vec_ctrl: 0,
            nmi_vec: 0,
            irq_vec: 0,
            wifi_cfg: 0,
            wifi_rx_page: 0,
            wifi_tx_page: 0,
            prg_slots: [Src::None; 8],
            wram_slots: [Src::None; 2],
            chr_slots: [Src::None; 16],
        };
        m.apply_reset_table();
        Ok(m)
    }

    /// "Power-up and reset register status": the table's registers and
    /// nothing else.
    fn apply_reset_table(&mut self) {
        // PRG settings.
        self.prg_mode = 0x00;
        self.prg_hi[0] = 0x00;
        self.prg_lo[0] = 0x00;
        // CHR settings.
        self.chr_ctrl = 0x00;
        self.chr_hi[0] = 0x00;
        self.chr_lo[0] = 0x00;
        // Nametables: "horizontal mirroring using CIRAM".
        self.nt_bank = [0x00, 0x00, 0x01, 0x01, 0x00];
        self.nt_ctrl = [0x00, 0x00, 0x00, 0x00, 0x80];
        // Scanline IRQ: "$4152 $00 Disable scanline IRQ (IRQ cleared if
        // pending)", "$4153 $87".
        self.scan_enabled = false;
        self.clear_scan_pending();
        self.scan_offset = SCAN_OFFSET_DEFAULT;
        // CPU-cycle IRQ: "$415A $00".
        self.write_cpu_irq_control(0x00);
        // Vector redirection off; Wi-Fi off.
        self.vec_ctrl = 0x00;
        self.wifi_cfg = 0x00;
        self.rebuild_prg();
        self.rebuild_chr();
    }

    // ------------------------------------------------------------------
    // Banking
    // ------------------------------------------------------------------

    /// Resolve one `$8000-$FFFF` window: register `r` (0..8), window size
    /// `size` bytes, `inner` bytes into it.
    fn resolve_prg(&self, r: usize, size: usize, inner: usize) -> Src {
        let hi = self.prg_hi[r];
        let bank = (usize::from(hi & 0x07) << 8) | usize::from(self.prg_lo[r]);
        let raw = bank * size + inner;
        // PRG-ROM is never empty (`Rainbow::new` refuses that); an absent
        // PRG-RAM floats the bus and takes no write.
        if hi & 0x80 == 0 {
            Src::Rom(wrap(raw, self.prg_rom.len()))
        } else if self.prg_ram.is_empty() {
            Src::None
        } else {
            Src::Ram(wrap(raw, self.prg_ram.len()))
        }
    }

    /// Resolve one `$6000-$7FFF` window from `$4106+r` / `$4116+r`.
    fn resolve_wram(&self, r: usize, size: usize, inner: usize) -> Src {
        let hi = self.wram_hi[r];
        let bank = (usize::from(hi & 0x07) << 8) | usize::from(self.wram_lo[r]);
        let raw = bank * size + inner;
        match hi >> 6 {
            0 | 1 => Src::Rom(wrap(raw, self.prg_rom.len())),
            2 if self.prg_ram.is_empty() => Src::None,
            2 => Src::Ram(wrap(raw, self.prg_ram.len())),
            // "If using PRG-RAM 8K mode, then bank number is ignored since
            // FPGA-RAM is only 8K. If using PRG-RAM 4K mode, then only the
            // bank number lower bit is used to select the 4K page."
            _ if size == 0x2000 => Src::Fpga(inner),
            _ => Src::Fpga((bank & 1) * 0x1000 + inner),
        }
    }

    fn rebuild_prg(&mut self) {
        let mode = self.prg_mode & 0x07;
        for s in 0..8 {
            let inner4k = |first: usize| (s - first) * 0x1000;
            self.prg_slots[s] = match mode {
                0 => self.resolve_prg(0, 0x8000, inner4k(0)),
                // The first 16K of modes 1 and 2 is `$4108`.
                1 | 2 if s < 4 => self.resolve_prg(0, 0x4000, inner4k(0)),
                1 => self.resolve_prg(4, 0x4000, inner4k(4)),
                // 8K windows: mode 2's upper half and all of mode 3.
                2 | 3 => {
                    let first = s & !1;
                    self.resolve_prg(first, 0x2000, inner4k(first))
                }
                // 1xx: mode 4.
                _ => self.resolve_prg(s, 0x1000, 0),
            };
        }
        if self.prg_mode & 0x80 == 0 {
            // PRG-RAM mode 0: one 8K window from `$4106` / `$4116`.
            self.wram_slots = [
                self.resolve_wram(0, 0x2000, 0),
                self.resolve_wram(0, 0x2000, 0x1000),
            ];
        } else {
            // Mode 1: `$4106` at `$6000`, `$4107` at `$7000`.
            self.wram_slots = [
                self.resolve_wram(0, 0x1000, 0),
                self.resolve_wram(1, 0x1000, 0),
            ];
        }
    }

    fn chr_bank(&self, r: usize) -> usize {
        (usize::from(self.chr_hi[r] & 0x3F) << 8) | usize::from(self.chr_lo[r])
    }

    fn rebuild_chr(&mut self) {
        let chip = self.chr_ctrl >> 6;
        let mode = self.chr_ctrl & 0x07;
        for s in 0..16 {
            let (r, size, inner) = match mode {
                0 => (0, 0x2000, s * 0x200),
                1 => (s / 8, 0x1000, (s % 8) * 0x200),
                2 => (s / 4, 0x0800, (s % 4) * 0x200),
                3 => (s / 2, 0x0400, (s % 2) * 0x200),
                // "1xx: 512B CHR mode 4", as the `$4120` diagram gives it.
                _ => (s, 0x0200, 0),
            };
            let raw = self.chr_bank(r) * size + inner;
            self.chr_slots[s] = match chip {
                // An absent chip reads `$00` and takes no write (and is not a
                // CHR-ROM offset for `chr_phys`).
                0 if self.chr_rom.is_empty() => Src::None,
                0 => Src::Rom(wrap(raw, self.chr_rom.len())),
                1 if self.chr_ram.is_empty() => Src::None,
                1 => Src::Ram(wrap(raw, self.chr_ram.len())),
                // "fixed 4K mapping; $0000-$0FFF mirrored at $1000-$1FFF,
                // banking settings are ignored".
                2 => Src::Fpga((s % 8) * 0x200),
                // CIRAM pattern tables are tier 3.
                _ => Src::None,
            };
        }
    }

    #[inline]
    fn read_src(&self, src: Src, low: usize) -> Option<u8> {
        match src {
            // Every offset wraps modulo its chip, so a chip smaller than the
            // window, or not a multiple of it, mirrors rather than floats.
            Src::Rom(o) => Some(self.prg_rom[wrap(o + low, self.prg_rom.len())]),
            Src::Ram(o) => Some(self.prg_ram[wrap(o + low, self.prg_ram.len())]),
            Src::Fpga(o) => Some(self.fpga[(o + low) & (FPGA_RAM_SIZE - 1)]),
            Src::None => None,
        }
    }

    #[inline]
    fn chr_byte(&self, addr: u16) -> u8 {
        let a = usize::from(addr & 0x1FFF);
        let low = a & 0x1FF;
        match self.chr_slots[a >> 9] {
            Src::Rom(o) => self.chr_rom[wrap(o + low, self.chr_rom.len())],
            Src::Ram(o) => self.chr_ram[wrap(o + low, self.chr_ram.len())],
            Src::Fpga(o) => self.fpga[(o + low) & 0x0FFF],
            Src::None => 0,
        }
    }

    // ------------------------------------------------------------------
    // Nametables
    // ------------------------------------------------------------------

    /// The nametable's chip selector (`$412A-$412D` bits 7-6) and bank.
    fn nt_target(&self, addr: u16) -> (u8, u8) {
        let table = usize::from((addr >> 10) & 0x03);
        (self.nt_ctrl[table] >> 6, self.nt_bank[table])
    }

    /// The byte a non-CIRAM nametable holds at `addr`; `None` for CIRAM.
    fn nt_byte(&self, addr: u16) -> Option<u8> {
        let local = usize::from(addr & 0x03FF);
        let (chip, bank) = self.nt_target(addr);
        let block = usize::from(bank) * 0x400 + local;
        match chip {
            0 => None,
            1 => Some(if self.chr_ram.is_empty() {
                0
            } else {
                self.chr_ram[wrap(block, self.chr_ram.len())]
            }),
            // "Only the two lower bits of the corresponding nametable bank
            // register are used to address one of the four 1K blocks".
            2 => Some(self.fpga[usize::from(bank & 0x03) * 0x400 + local]),
            _ => Some(if self.chr_rom.is_empty() {
                0
            } else {
                self.chr_rom[wrap(block, self.chr_rom.len())]
            }),
        }
    }

    /// A summary of the four nametables for [`Mapper::current_mirroring`].
    fn mirroring_summary(&self) -> Mirroring {
        if self.nt_ctrl[..4].iter().any(|c| c >> 6 != 0) {
            return Mirroring::MapperControlled;
        }
        match [
            self.nt_bank[0] & 1,
            self.nt_bank[1] & 1,
            self.nt_bank[2] & 1,
            self.nt_bank[3] & 1,
        ] {
            [0, 0, 1, 1] => Mirroring::Horizontal,
            [0, 1, 0, 1] => Mirroring::Vertical,
            [0, 0, 0, 0] => Mirroring::SingleScreenA,
            [1, 1, 1, 1] => Mirroring::SingleScreenB,
            _ => Mirroring::MapperControlled,
        }
    }

    // ------------------------------------------------------------------
    // IRQs
    // ------------------------------------------------------------------

    const fn clear_scan_pending(&mut self) {
        self.scan_pending = false;
        // "It resets to zero shortly after the pending flag is cleared."
        self.scan_jitter = 0;
    }

    /// `$415A`: "always clears the CPU IRQ pending flag and updates all
    /// three control flags. If E is set, the current counter is reloaded
    /// from the 16-bit latch and counting starts."
    const fn write_cpu_irq_control(&mut self, value: u8) {
        self.cpu_pending = false;
        self.cpu_e = value & 0x01 != 0;
        self.cpu_a = value & 0x02 != 0;
        self.cpu_i = value & 0x04 != 0;
        if self.cpu_e {
            self.cpu_counter = self.cpu_latch;
        }
    }

    /// `$415B`, or a `$4011` read with `I` set: "clears the pending flag
    /// and copies A to E … Acknowledging an IRQ does not reload the counter."
    const fn acknowledge_cpu_irq(&mut self) {
        self.cpu_pending = false;
        self.cpu_e = self.cpu_a;
    }

    const fn scan_irq_active(&self) -> bool {
        self.scan_enabled && self.scan_pending
    }

    const fn cpu_irq_active(&self) -> bool {
        self.cpu_e && self.cpu_pending
    }

    const fn scan_compare(&mut self) {
        if self.scan_latch <= SCAN_LATCH_MAX && self.scanline == self.scan_latch {
            self.scan_pending = true;
        }
    }

    const fn scanline_detected(&mut self) {
        if self.in_frame {
            self.scanline = self.scanline.saturating_add(1);
        } else {
            self.in_frame = true;
            self.scanline = 0;
        }
        self.reads_since_detect = 1;
        if self.scan_offset == 1 {
            self.scan_compare();
        }
    }

    const fn leave_frame(&mut self) {
        self.in_frame = false;
        self.scanline = 0;
        self.reads_since_detect = 0;
        self.clear_scan_pending();
        self.det_last_addr = DET_NO_ADDR;
        self.det_match_count = 0;
        self.det_armed = false;
    }

    const fn hblank(&self) -> bool {
        self.in_frame && self.reads_since_detect >= HBLANK_READ_COUNT
    }

    fn status_4151(&self) -> u8 {
        (u8::from(self.hblank()) << 7) | (u8::from(self.in_frame) << 6)
    }

    fn status_4161(&self) -> u8 {
        (u8::from(self.scan_irq_active()) << 7) | (u8::from(self.cpu_irq_active()) << 6)
    }

    /// A register read in `$4100-$41FF`, side-effect free; `None` where the
    /// board drives nothing.
    fn peek_register(&self, addr: u16) -> Option<u8> {
        Some(match addr {
            0x4100 => self.prg_mode,
            0x4120 => self.chr_ctrl,
            0x4150 => {
                if self.in_frame {
                    self.scanline
                } else {
                    0xFF
                }
            }
            0x4151 => self.status_4151(),
            0x4154 => self.scan_jitter,
            0x4157 => u8::from(self.parity) << 7,
            0x415F => self.fpga[self.auto_index()],
            0x4160 => VERSION_BYTE,
            0x4161 => self.status_4161(),
            0x4190 => self.wifi_cfg,
            // No message received, none waiting on the ESP side.
            0x4191 => 0x00,
            // "Data sent": nothing is ever pending.
            0x4192 => 0x80,
            _ => return None,
        })
    }

    fn fpga_window(&self, addr: u16) -> usize {
        match addr {
            0x4800..=0x4FFF => 0x1800 + usize::from(addr & 0x07FF),
            _ => usize::from(self.fpga_bank & 1) * 0x1000 + usize::from(addr & 0x0FFF),
        }
    }

    /// The byte at `$6000-$FFFF` with vector redirection applied; `None`
    /// when nothing drives the bus.
    fn peek_prg(&self, addr: u16) -> Option<u8> {
        match addr {
            0xFFFA if self.vec_ctrl & 0x01 != 0 => return Some(self.nmi_vec.to_le_bytes()[0]),
            0xFFFB if self.vec_ctrl & 0x01 != 0 => return Some(self.nmi_vec.to_le_bytes()[1]),
            0xFFFE if self.vec_ctrl & 0x02 != 0 => return Some(self.irq_vec.to_le_bytes()[0]),
            0xFFFF if self.vec_ctrl & 0x02 != 0 => return Some(self.irq_vec.to_le_bytes()[1]),
            _ => {}
        }
        let low = usize::from(addr & 0x0FFF);
        if addr >= 0x8000 {
            self.read_src(self.prg_slots[usize::from((addr - 0x8000) >> 12)], low)
        } else {
            self.read_src(self.wram_slots[usize::from((addr - 0x6000) >> 12)], low)
        }
    }

    fn write_src(&mut self, src: Src, low: usize, value: u8) {
        match src {
            Src::Ram(o) => {
                let i = wrap(o + low, self.prg_ram.len());
                self.prg_ram[i] = value;
            }
            Src::Fpga(o) => self.fpga[(o + low) & (FPGA_RAM_SIZE - 1)] = value,
            // ROM writes would be flash commands, which the document does
            // not describe; an absent chip takes nothing.
            Src::Rom(_) | Src::None => {}
        }
    }

    fn write_register(&mut self, addr: u16, value: u8) {
        match addr {
            0x4100 => {
                self.prg_mode = value & 0x87;
                self.rebuild_prg();
            }
            0x4106..=0x4107 => {
                self.wram_hi[usize::from(addr - 0x4106)] = value & 0xC7;
                self.rebuild_prg();
            }
            0x4108..=0x410F => {
                self.prg_hi[usize::from(addr - 0x4108)] = value & 0x87;
                self.rebuild_prg();
            }
            0x4115 => self.fpga_bank = value & 0x01,
            0x4116..=0x4117 => {
                self.wram_lo[usize::from(addr - 0x4116)] = value;
                self.rebuild_prg();
            }
            0x4118..=0x411F => {
                self.prg_lo[usize::from(addr - 0x4118)] = value;
                self.rebuild_prg();
            }
            0x4120 => {
                // `CCSW.BBB`: bit 3 is unused and reads back 0.
                self.chr_ctrl = value & 0xF7;
                self.rebuild_chr();
            }
            0x4126..=0x4129 => self.nt_bank[usize::from(addr - 0x4126)] = value,
            0x412A..=0x412D => self.nt_ctrl[usize::from(addr - 0x412A)] = value & 0xEF,
            0x412E => self.nt_bank[4] = value,
            // "Chip selector (forced to FPGA-RAM for $412F)".
            0x412F => self.nt_ctrl[4] = (value & 0x2F) | 0x80,
            0x4130..=0x413F => {
                self.chr_hi[usize::from(addr - 0x4130)] = value & 0x3F;
                self.rebuild_chr();
            }
            0x4140..=0x414F => {
                self.chr_lo[usize::from(addr - 0x4140)] = value;
                self.rebuild_chr();
            }
            0x4150 => self.scan_latch = value,
            // "Writing any value to this register will enable scanline IRQ."
            0x4151 => self.scan_enabled = true,
            // "disable scanline IRQ AND acknowledge any pending IRQ".
            0x4152 => {
                self.scan_enabled = false;
                self.clear_scan_pending();
            }
            // "offset will be set to 1 if you try to set it to 0", "value
            // will be capped to 170 if you try to set it to a higher value".
            0x4153 => self.scan_offset = value.clamp(SCAN_OFFSET_MIN, SCAN_OFFSET_MAX),
            // "Any write to this register will reset the parity bit to 0."
            0x4157 => self.parity = false,
            0x4158 => self.cpu_latch = (self.cpu_latch & 0x00FF) | (u16::from(value) << 8),
            0x4159 => self.cpu_latch = (self.cpu_latch & 0xFF00) | u16::from(value),
            0x415A => self.write_cpu_irq_control(value),
            0x415B => self.acknowledge_cpu_irq(),
            0x415C => self.auto_addr = (self.auto_addr & 0x00FF) | (u16::from(value & 0x1F) << 8),
            0x415D => self.auto_addr = (self.auto_addr & 0x1F00) | u16::from(value),
            0x415E => self.auto_inc = value,
            0x415F => {
                self.fpga[self.auto_index()] = value;
                self.step_auto_addr();
            }
            0x416B => self.vec_ctrl = value & 0x03,
            0x416C => self.nmi_vec = (self.nmi_vec & 0x00FF) | (u16::from(value) << 8),
            0x416D => self.nmi_vec = (self.nmi_vec & 0xFF00) | u16::from(value),
            0x416E => self.irq_vec = (self.irq_vec & 0x00FF) | (u16::from(value) << 8),
            0x416F => self.irq_vec = (self.irq_vec & 0xFF00) | u16::from(value),
            0x4190 => self.wifi_cfg = value & 0x03,
            0x4193 => self.wifi_rx_page = value & 0x07,
            0x4194 => self.wifi_tx_page = value & 0x07,
            // `$4191` / `$4192` writes (acknowledge, send) find no ESP;
            // `$41FF` "must not be written by application software"; tier 2
            // and 3 registers are not decoded by this tier.
            _ => {}
        }
    }

    /// The FPGA-RAM byte the auto reader/writer points at.
    fn auto_index(&self) -> usize {
        usize::from(self.auto_addr) & (FPGA_RAM_SIZE - 1)
    }

    /// "The auto reader/writer address should be in the $0000-$1FFF range":
    /// the address is 13 bits and wraps.
    fn step_auto_addr(&mut self) {
        self.auto_addr = self.auto_addr.wrapping_add(u16::from(self.auto_inc)) & 0x1FFF;
    }

    fn ram_tail_len(&self) -> usize {
        self.prg_ram.len() + self.chr_ram.len() + FPGA_RAM_SIZE
    }
}

impl Mapper for Rainbow {
    fn debug_prg_rom_mut(&mut self) -> Option<&mut [u8]> {
        Some(&mut self.prg_rom)
    }

    fn debug_chr_rom_mut(&mut self) -> Option<&mut [u8]> {
        if self.chr_rom.is_empty() {
            None
        } else {
            Some(&mut self.chr_rom)
        }
    }

    fn sram(&self) -> &[u8] {
        &self.prg_ram
    }

    fn sram_mut(&mut self) -> &mut [u8] {
        &mut self.prg_ram
    }

    fn save_data(&self) -> &[u8] {
        &self.prg_ram[..self.save_len]
    }

    fn save_data_mut(&mut self) -> &mut [u8] {
        &mut self.prg_ram[..self.save_len]
    }

    fn caps(&self) -> MapperCaps {
        MapperCaps::CYCLE_IRQ
    }

    fn cpu_read_unmapped(&self, addr: u16) -> bool {
        match addr {
            0x4100..=0x41FF => self.peek_register(addr).is_none(),
            0x4800..=0x5FFF => false,
            0x6000..=0xFFFF => self.peek_prg(addr).is_none(),
            _ => true,
        }
    }

    fn may_unmap_prg_rom(&self) -> bool {
        // PRG-RAM selected at `$8000` on a board without PRG-RAM floats.
        true
    }

    fn cpu_read(&mut self, addr: u16) -> u8 {
        match addr {
            0x4151 => {
                let v = self.status_4151();
                // "Any time this register is read, the Scanline IRQ Pending
                // flag is cleared".
                self.clear_scan_pending();
                v
            }
            0x415F => {
                let v = self.fpga[self.auto_index()];
                self.step_auto_addr();
                v
            }
            _ => self.cpu_peek(addr),
        }
    }

    fn cpu_peek(&mut self, addr: u16) -> u8 {
        match addr {
            0x4100..=0x41FF => self.peek_register(addr).unwrap_or(0),
            0x4800..=0x5FFF => self.fpga[self.fpga_window(addr)],
            0x6000..=0xFFFF => self.peek_prg(addr).unwrap_or(0),
            _ => 0,
        }
    }

    fn cpu_write(&mut self, addr: u16, value: u8) {
        match addr {
            0x4100..=0x41FF => self.write_register(addr, value),
            0x4800..=0x5FFF => {
                let i = self.fpga_window(addr);
                self.fpga[i] = value;
            }
            0x6000..=0x7FFF => {
                let src = self.wram_slots[usize::from((addr - 0x6000) >> 12)];
                self.write_src(src, usize::from(addr & 0x0FFF), value);
            }
            0x8000..=0xFFFF => {
                let src = self.prg_slots[usize::from((addr - 0x8000) >> 12)];
                self.write_src(src, usize::from(addr & 0x0FFF), value);
            }
            _ => {}
        }
    }

    fn drives_apu_window_reads(&self) -> bool {
        true
    }

    fn apu_window_read(&mut self, addr: u16) -> Option<u8> {
        if addr == 0x4011 && self.cpu_i {
            // "If automatic CPU IRQ acknowledgement is enabled through bit 2
            // of $415A, reading $4011 also acknowledges the CPU cycle IRQ,
            // independently of whether IPCM output is enabled."
            self.acknowledge_cpu_irq();
        }
        self.apu_window_peek(addr)
    }

    fn apu_window_peek(&self, _addr: u16) -> Option<u8> {
        // The IPCM sample (`$41A9` bit 2) is tier 2; until then the board
        // drives nothing at `$4011`.
        None
    }

    fn ppu_read(&mut self, addr: u16) -> u8 {
        self.ppu_peek(addr)
    }

    fn ppu_peek(&self, addr: u16) -> u8 {
        match addr & 0x3FFF {
            0x0000..=0x1FFF => self.chr_byte(addr),
            a => self.nt_byte(0x2000 | (a & 0x0FFF)).unwrap_or(0),
        }
    }

    fn chr_phys(&self, addr: u16) -> Option<u32> {
        let a = usize::from(addr & 0x1FFF);
        match self.chr_slots[a >> 9] {
            // CHR-ROM is at most 8 MiB (`Rainbow::new`), so the offset fits.
            Src::Rom(o) => u32::try_from(wrap(o + (a & 0x1FF), self.chr_rom.len())).ok(),
            _ => None,
        }
    }

    fn ppu_write(&mut self, addr: u16, value: u8) {
        if addr & 0x3FFF >= 0x2000 {
            let _ = self.nametable_write(0x2000 | (addr & 0x0FFF), value);
            return;
        }
        let a = usize::from(addr & 0x1FFF);
        let low = a & 0x1FF;
        match self.chr_slots[a >> 9] {
            Src::Ram(o) => {
                let i = wrap(o + low, self.chr_ram.len());
                self.chr_ram[i] = value;
            }
            Src::Fpga(o) => self.fpga[(o + low) & 0x0FFF] = value,
            Src::Rom(_) | Src::None => {}
        }
    }

    fn nametable_address(&self, addr: u16) -> u16 {
        // CIRAM: "Only the lower bit of the corresponding nametable bank
        // register is used". Other chips are served by `nametable_fetch`.
        let (_, bank) = self.nt_target(addr);
        u16::from(bank & 1) * 0x400 + (addr & 0x03FF)
    }

    fn nametable_fetch(&mut self, addr: u16) -> Option<u8> {
        self.nt_byte(addr)
    }

    fn nametable_write(&mut self, addr: u16, value: u8) -> bool {
        let local = usize::from(addr & 0x03FF);
        let (chip, bank) = self.nt_target(addr);
        let block = usize::from(bank) * 0x400 + local;
        match chip {
            0 => false,
            1 => {
                if !self.chr_ram.is_empty() {
                    let i = wrap(block, self.chr_ram.len());
                    self.chr_ram[i] = value;
                }
                true
            }
            2 => {
                self.fpga[usize::from(bank & 0x03) * 0x400 + local] = value;
                true
            }
            // CHR-ROM: the write goes nowhere.
            _ => true,
        }
    }

    fn snoops_ppu_reads(&self) -> bool {
        true
    }

    fn notify_ppu_read(&mut self, addr: u16) {
        self.det_read_this_cycle = true;
        if self.det_armed {
            self.det_armed = false;
            self.scanline_detected();
        } else if self.in_frame && self.reads_since_detect != 0 {
            self.reads_since_detect = self.reads_since_detect.saturating_add(1);
            if self.reads_since_detect == self.scan_offset {
                self.scan_compare();
            }
        }
        if (0x2000..=0x2FFF).contains(&addr) && addr == self.det_last_addr {
            if self.det_match_count < 2 {
                self.det_match_count += 1;
                if self.det_match_count == 2 {
                    self.det_armed = true;
                }
            }
        } else {
            self.det_match_count = 0;
        }
        self.det_last_addr = addr;
    }

    fn notify_cpu_cycle(&mut self) {
        // In-Frame: cleared after three M2 cycles with no PPU read, as the
        // MMC5's (the scanline IRQ "is very close to MMC5's").
        if self.det_read_this_cycle {
            self.det_idle_cycles = 0;
        } else if self.det_idle_cycles < 3 {
            self.det_idle_cycles += 1;
            if self.det_idle_cycles == 3 {
                // Out of frame this only forgets the detector's history.
                self.leave_frame();
            }
        }
        self.det_read_this_cycle = false;

        // "While the scanline IRQ pending flag is set, this counter
        // increments once per detected falling edge of M2 and wraps after 255."
        if self.scan_pending {
            self.scan_jitter = self.scan_jitter.wrapping_add(1);
        }
        // "This bit is toggled on every falling edge of M2."
        self.parity = !self.parity;
        // "While enabled, a non-zero counter is decremented once per CPU
        // cycle. When it counts down to zero, an IRQ is generated and the
        // counter is immediately reloaded from the latch."
        if self.cpu_e && self.cpu_counter != 0 {
            self.cpu_counter -= 1;
            if self.cpu_counter == 0 {
                self.cpu_pending = true;
                self.cpu_counter = self.cpu_latch;
            }
        }
    }

    fn reset(&mut self) {
        // The scanline tracking restarts with the registers, idle count
        // included, so the state after a reset does not depend on where in
        // a CPU cycle it landed.
        self.leave_frame();
        self.det_read_this_cycle = false;
        self.det_idle_cycles = 0;
        self.apply_reset_table();
    }

    fn irq_pending(&self) -> bool {
        self.scan_irq_active() || self.cpu_irq_active()
    }

    fn current_mirroring(&self) -> Mirroring {
        self.mirroring_summary()
    }

    fn debug_info(&self) -> MapperDebugInfo {
        let hex = |v: u32| format!("{v:#06x}");
        let mut prg_banks = Vec::new();
        prg_banks.push((String::from("$4100 mode"), hex(u32::from(self.prg_mode))));
        for i in 0..8 {
            prg_banks.push((
                format!("${:04X}/${:04X}", 0x4108 + i, 0x4118 + i),
                hex((u32::from(self.prg_hi[i]) << 8) | u32::from(self.prg_lo[i])),
            ));
        }
        for i in 0..2 {
            prg_banks.push((
                format!("${:04X}/${:04X}", 0x4106 + i, 0x4116 + i),
                hex((u32::from(self.wram_hi[i]) << 8) | u32::from(self.wram_lo[i])),
            ));
        }
        prg_banks.push((
            String::from("$4115 FPGA-RAM"),
            hex(u32::from(self.fpga_bank)),
        ));
        let mut chr_banks = Vec::new();
        chr_banks.push((String::from("$4120 ctrl"), hex(u32::from(self.chr_ctrl))));
        for i in 0..16 {
            chr_banks.push((
                format!("${:04X}/${:04X}", 0x4130 + i, 0x4140 + i),
                hex((u32::from(self.chr_hi[i]) << 8) | u32::from(self.chr_lo[i])),
            ));
        }
        MapperDebugInfo {
            mapper_id: 682,
            name: "Rainbow (682)".into(),
            mirroring: crate::mapper::mirroring_name(self.mirroring_summary()),
            prg_banks,
            chr_banks,
            irq_state: vec![
                ("scanline latch".into(), format!("{}", self.scan_latch)),
                ("scanline offset".into(), format!("{}", self.scan_offset)),
                ("jitter".into(), format!("{}", self.scan_jitter)),
                ("scanline".into(), format!("{}", self.scanline)),
                ("in frame".into(), format!("{}", self.in_frame)),
                ("scanline pending".into(), format!("{}", self.scan_pending)),
                ("scanline enabled".into(), format!("{}", self.scan_enabled)),
                ("cpu counter".into(), hex(u32::from(self.cpu_counter))),
                ("cpu latch".into(), hex(u32::from(self.cpu_latch))),
                (
                    "cpu E/A/I".into(),
                    format!("{}/{}/{}", self.cpu_e, self.cpu_a, self.cpu_i),
                ),
                ("cpu pending".into(), format!("{}", self.cpu_pending)),
            ],
            extra: vec![
                ("Wi-Fi".into(), "stubbed (no ESP)".into()),
                (
                    "nametables $412A-$412D".into(),
                    format!(
                        "{:02X?} banks {:02X?}",
                        &self.nt_ctrl[..4],
                        &self.nt_bank[..4]
                    ),
                ),
                (
                    "vectors $416B".into(),
                    format!(
                        "{:#04x} NMI {:#06x} IRQ {:#06x}",
                        self.vec_ctrl, self.nmi_vec, self.irq_vec
                    ),
                ),
            ],
            irq_kind: "PPU scanline + CPU cycle (Rainbow)",
            ..MapperDebugInfo::default()
        }
    }

    fn save_state(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(FIXED_STATE_LEN + self.ram_tail_len());
        out.push(SAVE_STATE_VERSION);
        out.push(self.prg_mode);
        out.extend_from_slice(&self.prg_hi);
        out.extend_from_slice(&self.prg_lo);
        out.extend_from_slice(&self.wram_hi);
        out.extend_from_slice(&self.wram_lo);
        out.push(self.fpga_bank);
        out.push(self.chr_ctrl);
        out.extend_from_slice(&self.chr_hi);
        out.extend_from_slice(&self.chr_lo);
        out.extend_from_slice(&self.nt_bank);
        out.extend_from_slice(&self.nt_ctrl);
        out.push(self.scan_latch);
        out.push(self.scan_offset);
        out.push(self.scan_jitter);
        out.push(self.scanline);
        out.push(self.reads_since_detect);
        out.extend_from_slice(&self.det_last_addr.to_le_bytes());
        out.push(self.det_match_count);
        out.push(self.det_idle_cycles);
        out.extend_from_slice(&self.cpu_latch.to_le_bytes());
        out.extend_from_slice(&self.cpu_counter.to_le_bytes());
        out.extend_from_slice(&self.auto_addr.to_le_bytes());
        out.push(self.auto_inc);
        out.push(self.vec_ctrl);
        out.extend_from_slice(&self.nmi_vec.to_le_bytes());
        out.extend_from_slice(&self.irq_vec.to_le_bytes());
        out.push(self.wifi_cfg);
        out.push(self.wifi_rx_page);
        out.push(self.wifi_tx_page);
        let flags = [
            self.scan_enabled,
            self.scan_pending,
            self.in_frame,
            self.det_armed,
            self.det_read_this_cycle,
            self.parity,
            self.cpu_e,
            self.cpu_a,
            self.cpu_i,
            self.cpu_pending,
        ];
        let mut bits = 0u16;
        for (i, f) in flags.iter().enumerate() {
            bits |= u16::from(*f) << i;
        }
        out.extend_from_slice(&bits.to_le_bytes());
        debug_assert_eq!(out.len(), FIXED_STATE_LEN);
        out.extend_from_slice(&self.prg_ram);
        out.extend_from_slice(&self.chr_ram);
        out.extend_from_slice(&self.fpga);
        out
    }

    // One flat decode-validate-assign sequence over every field; splitting it
    // would only scatter the atomicity the refusal depends on.
    #[allow(clippy::too_many_lines)]
    fn load_state(&mut self, data: &[u8]) -> Result<(), MapperError> {
        let expected = FIXED_STATE_LEN + self.ram_tail_len();
        if data.len() != expected {
            return Err(MapperError::WrongLength {
                expected,
                got: data.len(),
            });
        }
        if data[0] != SAVE_STATE_VERSION {
            return Err(MapperError::UnsupportedVersion(data[0]));
        }
        let mut r = Reader { data, pos: 1 };
        let prg_mode = r.u8();
        let prg_hi: [u8; 8] = r.arr();
        let prg_lo: [u8; 8] = r.arr();
        let wram_hi: [u8; 2] = r.arr();
        let wram_lo: [u8; 2] = r.arr();
        let fpga_bank = r.u8();
        let chr_ctrl = r.u8();
        let chr_hi: [u8; 16] = r.arr();
        let chr_lo: [u8; 16] = r.arr();
        let nt_bank: [u8; 5] = r.arr();
        let nt_ctrl: [u8; 5] = r.arr();
        let scan_latch = r.u8();
        let scan_offset = r.u8();
        let scan_jitter = r.u8();
        let scanline = r.u8();
        let reads_since_detect = r.u8();
        let det_last_addr = r.u16();
        let det_match_count = r.u8();
        let det_idle_cycles = r.u8();
        let cpu_latch = r.u16();
        let cpu_counter = r.u16();
        let auto_addr = r.u16();
        let auto_inc = r.u8();
        let vec_ctrl = r.u8();
        let nmi_vec = r.u16();
        let irq_vec = r.u16();
        let wifi_cfg = r.u8();
        let wifi_rx_page = r.u8();
        let wifi_tx_page = r.u8();
        let bits = r.u16();
        debug_assert_eq!(r.pos, FIXED_STATE_LEN);

        // Refuse anything a write could not have produced, before changing
        // a single field.
        let bad = prg_mode & !0x87 != 0
            || prg_hi.iter().any(|v| v & !0x87 != 0)
            || wram_hi.iter().any(|v| v & !0xC7 != 0)
            || fpga_bank > 1
            || chr_ctrl & 0x08 != 0
            || chr_hi.iter().any(|v| v & !0x3F != 0)
            || nt_ctrl[..4].iter().any(|v| v & 0x10 != 0)
            || nt_ctrl[4] & 0xD0 != 0x80
            || !(SCAN_OFFSET_MIN..=SCAN_OFFSET_MAX).contains(&scan_offset)
            || det_match_count > 2
            // Out of frame nothing is counted or pending; nothing pending
            // means a zero jitter count.
            || (bits & 0b100 == 0 && (reads_since_detect != 0 || scanline != 0 || bits & 0b10 != 0))
            // In frame, the detection read already counts as 1; an armed
            // detector has seen its two matches.
            || (bits & 0b100 != 0 && reads_since_detect == 0)
            || (bits & 0b1000 != 0 && det_match_count != 2)
            || (bits & 0b10 == 0 && scan_jitter != 0)
            || det_idle_cycles > 3
            || auto_addr > 0x1FFF
            || vec_ctrl > 3
            || wifi_cfg > 3
            || wifi_rx_page > 7
            || wifi_tx_page > 7
            || bits >> 10 != 0;
        if bad {
            return Err(MapperError::Invalid(
                "mapper 682 state holds a register value no write produces".into(),
            ));
        }

        self.prg_mode = prg_mode;
        self.prg_hi = prg_hi;
        self.prg_lo = prg_lo;
        self.wram_hi = wram_hi;
        self.wram_lo = wram_lo;
        self.fpga_bank = fpga_bank;
        self.chr_ctrl = chr_ctrl;
        self.chr_hi = chr_hi;
        self.chr_lo = chr_lo;
        self.nt_bank = nt_bank;
        self.nt_ctrl = nt_ctrl;
        self.scan_latch = scan_latch;
        self.scan_offset = scan_offset;
        self.scan_jitter = scan_jitter;
        self.scanline = scanline;
        self.reads_since_detect = reads_since_detect;
        self.det_last_addr = det_last_addr;
        self.det_match_count = det_match_count;
        self.det_idle_cycles = det_idle_cycles;
        self.cpu_latch = cpu_latch;
        self.cpu_counter = cpu_counter;
        self.auto_addr = auto_addr;
        self.auto_inc = auto_inc;
        self.vec_ctrl = vec_ctrl;
        self.nmi_vec = nmi_vec;
        self.irq_vec = irq_vec;
        self.wifi_cfg = wifi_cfg;
        self.wifi_rx_page = wifi_rx_page;
        self.wifi_tx_page = wifi_tx_page;
        let bit = |i: u16| bits >> i & 1 != 0;
        self.scan_enabled = bit(0);
        self.scan_pending = bit(1);
        self.in_frame = bit(2);
        self.det_armed = bit(3);
        self.det_read_this_cycle = bit(4);
        self.parity = bit(5);
        self.cpu_e = bit(6);
        self.cpu_a = bit(7);
        self.cpu_i = bit(8);
        self.cpu_pending = bit(9);
        let mut pos = FIXED_STATE_LEN;
        let n = self.prg_ram.len();
        self.prg_ram.copy_from_slice(&data[pos..pos + n]);
        pos += n;
        let n = self.chr_ram.len();
        self.chr_ram.copy_from_slice(&data[pos..pos + n]);
        pos += n;
        self.fpga.copy_from_slice(&data[pos..pos + FPGA_RAM_SIZE]);
        self.rebuild_prg();
        self.rebuild_chr();
        Ok(())
    }
}

/// Bytes before the RAM tail in [`Rainbow::save_state`].
const FIXED_STATE_LEN: usize = 1 // version
    + 1 + 8 + 8 + 2 + 2 + 1 // PRG
    + 1 + 16 + 16 + 5 + 5 // CHR / nametables
    + 5 + 2 + 2 // scanline IRQ + detector
    + 2 + 2 // CPU IRQ
    + 2 + 1 // auto reader/writer
    + 1 + 2 + 2 // vectors
    + 3 // Wi-Fi
    + 2; // flags

/// A cursor over a length-checked save-state blob.
struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl Reader<'_> {
    const fn u8(&mut self) -> u8 {
        let v = self.data[self.pos];
        self.pos += 1;
        v
    }

    const fn u16(&mut self) -> u16 {
        let v = u16::from_le_bytes([self.data[self.pos], self.data[self.pos + 1]]);
        self.pos += 2;
        v
    }

    fn arr<const N: usize>(&mut self) -> [u8; N] {
        let mut a = [0u8; N];
        a.copy_from_slice(&self.data[self.pos..self.pos + N]);
        self.pos += N;
        a
    }
}

#[cfg(test)]
#[path = "m682_rainbow_tests.rs"]
mod tests;
