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
//! # Memory map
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
//! Two boundaries follow from counting reads, and are the model's, not the
//! document's: `HBlank` stays set through dots 1-3 of the next line, until
//! that line's detection read; and offset 170, the line's last read, falls
//! on the next line's first fetch, so on line 239 (followed by line 240,
//! which fetches nothing) offsets above 169 never compare.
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
//! # Tier 2: audio (`$41A0-$41AA`)
//!
//! "Channels registers work exactly like VRC6 audio expansion minus the
//! frequency scaling register", so the two pulses and the saw are this
//! crate's VRC6 channels (`m024_vrc6.rs`), clocked once per M2, at the VRC6's
//! level. They reach the cartridge audio path only while `$41A9` enables
//! EXP6 or EXP9 (both off after reset), scaled by the `$41AA` master volume.
//! With `$41A9` bit 2 (IPCM) set, a CPU `$4011` read returns the three
//! channels' sum shifted left one bit (`$00-$7A`), per-channel volumes
//! applied and the master volume not; the game copies it to the DAC itself.
//! EPSM (`$401C-$401F`) needs an external module and is v3.7.5's subject.
//!
//! # Tier 3: extended modes
//!
//! - **Fill mode** (`$412A-$412F` bit 5, `$4124` / `$4125`): while the PPU
//!   renders, the nametable reads the fill tile and palette; outside
//!   rendering the memory reads normally.
//! - **Attribute and Background Extended Modes** (bits 1-0, the extended
//!   bytes in the 1K of FPGA-RAM bits 3-2 name): the palette replaces the
//!   attribute (`Mapper::peek_ex_attribute`), and the background pattern
//!   fetches of the tile use a 4K bank from the byte's bits 0-5 and `$4121`
//!   bits 0-4, ignoring the CHR banking registers.
//! - **Window Split** (`$4120` bit 4, `$4170-$4175`): the PPU's
//!   `bg_split_state` query is answered from the board's own count of the
//!   line's 34 tile fetches (the "absolute screen position"), the window's
//!   coarse X and fine Y scroll, and the window nametable (always FPGA-RAM,
//!   `$412E` / `$412F`, with its own fill and extended modes).
//! - **Sprite Extended Mode** (`$4120` bit 5, `$4200-$4240`): the board keeps
//!   its own OAM copy from `$2003` / `$2004` writes and OAM DMA
//!   (`Mapper::notify_oam_dma`), finds the first eight sprites on each line
//!   in OAM order, and serves each sprite's pattern fetches from its own 4K
//!   (8x8) or 8K (8x16) bank.
//! - **Auto-generated OAM procedures** (`$4241-$4243`, `$4280` / `$4282`): a
//!   CPU read at an entry point starts a generated `LDA #imm` / `STA abs`
//!   stream ending in `RTS`, served by offset from the entry point (so an
//!   interrupt or a DMC DMA inside it re-reads the same bytes) until the
//!   `RTS` reads the byte after it; the document's cycle counts (1548 and 396 for 64
//!   sprites) are exactly what that sequence costs.
//! - **CIRAM pattern tables** (`$4120` = `11xxxxxx`): the board holds the
//!   console's 2 KiB CIRAM itself, so the nametables and the pattern tables
//!   see one memory. It powers on zeroed.
//!
//! Each tier-3 rule is a model of prose, not of a timing diagram: where the
//! document gives no cycle (the window's fetch count, the sprite tracking,
//! the routine bytes), the choice is named above and pinned by a test.

use crate::cartridge::Mirroring;
#[cfg(feature = "mapper-audio")]
use crate::m024_vrc6::VRC6_MIX_SCALE;
use crate::m024_vrc6::{Vrc6Pulse, Vrc6Saw};
use crate::mapper::{BgSplitState, ExAttribute, Mapper, MapperCaps, MapperDebugInfo, MapperError};
use alloc::{boxed::Box, format, string::String, vec, vec::Vec};

const SAVE_STATE_VERSION: u8 = 2;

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
/// CIRAM, the console's 2 KiB of nametable RAM. Since tier 3 the board model
/// holds it (`Rainbow::ciram`): the Rainbow can map it as pattern tables too,
/// so one copy must serve both windows.
const CIRAM_SIZE: usize = 0x0800;
/// No background extended-mode bank latched for the current tile.
const NO_BG_EXT: u16 = 0xFFFF;
/// No window tile is the line's first fetch.
const NO_SPLIT_NT: u16 = 0xFFFF;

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

    // --- Tier 2: audio (`$41A0-$41AA`) ---
    pulse1: Vrc6Pulse,
    pulse2: Vrc6Pulse,
    saw: Vrc6Saw,
    /// `$41A9`: bit 0 EXP6, bit 1 EXP9, bit 2 IPCM.
    audio_out: u8,
    /// `$41AA`: master volume of the EXP6/EXP9 outputs.
    master_vol: u8,

    // --- Tier 3: extended modes ---
    /// `$4121` (5 bits): Background Extended Mode 256K CHR offset.
    bg_ext_hi: u8,
    /// `$4124` / `$4125`: fill-mode tile and palette.
    fill_tile: u8,
    fill_attr: u8,
    /// `$4170-$4175`: window start/stop column, start/stop line, coarse X
    /// and fine Y scroll.
    win: [u8; 6],
    /// `$4200-$423F` and `$4240`: Sprite Extended Mode banks.
    spr_lo: Box<[u8]>,
    spr_hi: u8,
    /// `$4241` / `$4242` / `$4243`: OAM routine pages and sprite limit.
    oam_slow_page: u8,
    oam_ext_page: u8,
    oam_limit: u8,
    /// The console's 2 KiB CIRAM, owned here (see [`CIRAM_SIZE`]).
    ciram: Box<[u8]>,
    /// The mapper's copy of OAM, tracked from `$2003` / `$2004` writes and
    /// OAM DMA, for Sprite Extended Mode.
    shadow_oam: Box<[u8]>,
    oam_addr: u8,
    /// `$2000` bit 5 (8x16 sprites), snooped.
    sprite_16: bool,
    /// `$2001` bits 3-4 (rendering enabled), snooped.
    mask_render: bool,
    /// Set at the start of each PPU line, cleared at vertical blank: while
    /// set and `mask_render` is on, PPU fetches are rendering fetches.
    render_window: bool,
    /// The 4 KiB bank (11 bits) Background Extended Mode chose for the tile
    /// being fetched, or [`NO_BG_EXT`].
    bg_ext_latch: u16,
    /// The current tile is inside the window: its nametable and attribute
    /// fetches come from the window nametable.
    split_active: bool,
    /// The window tile's Attribute Extended Mode palette, plus one (0 = none).
    split_attr: u8,
    /// `bg_split_state` calls since the line began (0..34).
    split_col: u8,
    /// The window address the line's first nametable fetch will read, if
    /// the window covers it ([`NO_SPLIT_NT`] otherwise): see
    /// `notify_ppu_read`.
    split_first_nt: u16,
    /// Sprite pattern reads since the line began, and the sprites (OAM
    /// indices) this line's fetches are for.
    spr_fetch: u8,
    spr_count: u8,
    spr_list: [u8; 8],
    /// The auto-generated OAM routine under way: 0 none, 1 slow, 2 ext. Its
    /// bytes are served by offset from its entry point (`routine_at`).
    routine: u8,
    /// The board's last CPU read was the routine's `RTS` opcode: only the
    /// read right after it (the `RTS`'s second cycle) ends the routine.
    rts_fetched: bool,

    /// Resolved `$8000-$FFFF` in 4 KiB slots.
    prg_slots: [Src; 8],
    /// Resolved `$6000-$7FFF` in 4 KiB slots.
    wram_slots: [Src; 2],
    /// Resolved PPU `$0000-$1FFF` in 512-byte slots.
    chr_slots: [Src; 16],
}

/// `$41A2` / `$41A5`: "E... FFFF", the period's high bits and the enable;
/// a disabled channel's duty step restarts, as on the VRC6.
fn write_pulse_hi(p: &mut Vrc6Pulse, value: u8) {
    p.period = (p.period & 0x00FF) | (u16::from(value & 0x0F) << 8);
    p.enabled = value & 0x80 != 0;
    if !p.enabled {
        p.step = 0;
    }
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
    /// CHR-ROM/CHR-RAM/FPGA-RAM/CIRAM"). The sizes are the NES 2.0 header's
    /// (682 cannot be encoded in iNES 1.0): an image that declares no CHR-RAM
    /// has none, so `$4120` chip `01` is then an absent chip.
    ///
    /// # Errors
    ///
    /// Refuses an image with no PRG-ROM, or one larger than the board's
    /// "Up to 8 MiB" of PRG-ROM or CHR-ROM.
    // One flat initialiser of every register and memory; the bounds checks
    // above it are the only logic.
    #[allow(clippy::too_many_lines)]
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
        let total_prg_ram = prg_ram_size.saturating_add(prg_nvram_size);
        if total_prg_ram > MAX_RAM || chr_ram_size > MAX_RAM {
            return Err(MapperError::Invalid(format!(
                "mapper 682 PRG-RAM {total_prg_ram} / CHR-RAM {chr_ram_size} bytes: the board has at most 256 KiB of each"
            )));
        }
        let mut m = Self {
            prg_rom,
            chr_rom,
            prg_ram: vec![0u8; total_prg_ram].into_boxed_slice(),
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
            pulse1: Vrc6Pulse::default(),
            pulse2: Vrc6Pulse::default(),
            saw: Vrc6Saw::default(),
            audio_out: 0,
            master_vol: 0x0F,
            bg_ext_hi: 0,
            fill_tile: 0,
            fill_attr: 0,
            win: [0; 6],
            spr_lo: vec![0u8; 64].into_boxed_slice(),
            spr_hi: 0,
            oam_slow_page: 7,
            oam_ext_page: 6,
            oam_limit: 0,
            ciram: vec![0u8; CIRAM_SIZE].into_boxed_slice(),
            shadow_oam: vec![0u8; 256].into_boxed_slice(),
            oam_addr: 0,
            sprite_16: false,
            mask_render: false,
            render_window: false,
            bg_ext_latch: NO_BG_EXT,
            split_active: false,
            split_attr: 0,
            split_col: 0,
            split_first_nt: NO_SPLIT_NT,
            spr_fetch: 0,
            spr_count: 0,
            spr_list: [0; 8],
            routine: 0,
            rts_fetched: false,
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
        // Auto-generated OAM procedures: "$4241 $07", "$4242 $06".
        self.oam_slow_page = 0x07;
        self.oam_ext_page = 0x06;
        // Audio: "$41A9 $00 Disable EXP6/EXP9 outputs and disable IPCM",
        // "$41AA $0F Set default master volume".
        self.audio_out = 0x00;
        self.master_vol = 0x0F;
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
                // CIRAM: served by `chr_byte` from `self.ciram` ("fixed 2K
                // mapping … CHR banking mode and bank registers are
                // ignored").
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
            Src::None if self.chr_ctrl >> 6 == 3 => self.ciram[a & (CIRAM_SIZE - 1)],
            Src::None => 0,
        }
    }

    /// In the extended sprite mode: the CHR bank and its size for the sprite in `slot` of
    /// this line. `None` for a slot without one, which reads the ordinary banks.
    ///
    /// "CHR bank size is fixed in this mode (4K or 8K depending on sprite size)": 8x8
    /// takes `$4240` bits 0-2 (1M steps), 8x16 bits 0-1 (2M steps).
    fn sprite_bank(&self, slot: u8) -> Option<(usize, usize)> {
        if !self.rendering() || slot >= self.spr_count {
            return None;
        }
        let i = usize::from(self.spr_list[usize::from(slot)]);
        let (high, size) = if self.sprite_16 {
            (0x03, 0x2000)
        } else {
            (0x07, 0x1000)
        };
        let bank = usize::from(self.spr_lo[i]) | (usize::from(self.spr_hi & high) << 8);
        Some((bank, size))
    }

    /// The same for the sprite whose pattern was fetched last, by both its reads.
    fn fetched_sprite_bank(&self) -> Option<(usize, usize)> {
        let slot = self.spr_fetch.checked_sub(1)? / 2;
        (self.chr_ctrl & 0x20 != 0)
            .then(|| self.sprite_bank(slot))
            .flatten()
    }

    /// A pattern byte from a `size`-byte bank (4 KiB, or 8 KiB for 8x16
    /// sprites) of the `$4120` chip, ignoring the
    /// CHR banking registers (Background and Sprite Extended Modes): CHR-ROM
    /// and CHR-RAM by `bank`, FPGA-RAM and CIRAM at their fixed mapping.
    fn chr_banked(&self, bank: usize, size: usize, addr: u16) -> u8 {
        let off = bank * size + usize::from(addr) % size;
        match self.chr_ctrl >> 6 {
            0 if self.chr_rom.is_empty() => 0,
            0 => self.chr_rom[off % self.chr_rom.len()],
            1 if self.chr_ram.is_empty() => 0,
            1 => self.chr_ram[off % self.chr_ram.len()],
            2 => self.fpga[usize::from(addr) & 0x0FFF],
            _ => self.ciram[usize::from(addr) & (CIRAM_SIZE - 1)],
        }
    }

    /// The pattern byte a background fetch reads at `addr`: the tile's
    /// Background Extended Mode bank when one is latched ("CHR banks are
    /// always 4K in this mode", the bank from the extended byte bits 0-5 and
    /// `$4121` bits 0-4), the normal banking otherwise.
    fn bg_pattern(&self, addr: u16) -> u8 {
        if self.bg_ext_latch != NO_BG_EXT && self.rendering() {
            self.chr_banked(usize::from(self.bg_ext_latch), 0x1000, addr & 0x0FFF)
        } else {
            self.chr_byte(addr)
        }
    }

    /// PPU fetches are rendering fetches.
    const fn rendering(&self) -> bool {
        self.render_window && self.mask_render
    }

    /// A fill-mode nametable byte: "the same tile index ($4124) and
    /// background palette ($4125) at every position".
    const fn fill_byte(&self, local: usize) -> u8 {
        if local < 0x03C0 {
            self.fill_tile
        } else {
            (self.fill_attr & 0x03) * 0x55
        }
    }

    /// A nametable byte while the current tile is inside the window: the
    /// window nametable is always FPGA-RAM ("forced to FPGA-RAM for $412F"),
    /// with its own fill and Attribute Extended Mode.
    fn window_byte(&self, addr: u16) -> u8 {
        let local = usize::from(addr & 0x03FF);
        let ctrl = self.nt_ctrl[4];
        if ctrl & 0x20 != 0 {
            return self.fill_byte(local);
        }
        if local >= 0x03C0 && self.split_attr != 0 {
            return (self.split_attr - 1) * 0x55;
        }
        self.fpga[usize::from(self.nt_bank[4] & 0x03) * 0x400 + local]
    }

    /// The nametable byte the PPU sees at `addr`, side-effect free.
    fn nt_view(&self, addr: u16) -> u8 {
        if self.rendering() {
            if self.split_active && self.chr_ctrl & 0x10 != 0 {
                return self.window_byte(addr);
            }
            let table = usize::from((addr >> 10) & 0x03);
            if self.nt_ctrl[table] & 0x20 != 0 {
                return self.fill_byte(usize::from(addr & 0x03FF));
            }
        }
        self.nt_byte(addr)
    }

    /// The extended byte for tile `idx` (0..960) of a nametable whose
    /// control is `ctrl`: "1K destination in 4K FPGA-RAM" (`DD`).
    fn ext_byte(&self, ctrl: u8, idx: usize) -> u8 {
        self.fpga[usize::from((ctrl >> 2) & 0x03) * 0x400 + (idx & 0x03FF)]
    }

    /// The Background Extended Mode bank for an extended byte: bits 0-5 a
    /// 4K bank, `$4121` bits 0-4 the 256K offset.
    fn bg_ext_bank(&self, ext: u8) -> u16 {
        u16::from(ext & 0x3F) | (u16::from(self.bg_ext_hi & 0x1F) << 6)
    }

    /// The first eight sprites, in OAM order, whose rows cover the current
    /// line, from the mapper's own OAM copy ("Sprite Extended Mode requires
    /// the mapper to track each sprite's Y position").
    fn evaluate_sprites(&mut self) {
        self.spr_count = 0;
        if !self.in_frame {
            return;
        }
        let height: i16 = if self.sprite_16 { 16 } else { 8 };
        let line = i16::from(self.scanline);
        for i in 0..64u8 {
            let y = i16::from(self.shadow_oam[usize::from(i) * 4]);
            if (0..height).contains(&(line - y)) {
                self.spr_list[usize::from(self.spr_count)] = i;
                self.spr_count += 1;
                if self.spr_count == 8 {
                    break;
                }
            }
        }
    }

    /// The routine and byte index a CPU read at `addr` gets from the
    /// auto-generated OAM procedures, if any.
    ///
    /// While a routine is under way its bytes are served by their offset
    /// from its entry point, so a read is idempotent: an interrupt's dummy
    /// opcode fetch, or a DMC DMA repeating the halted read, returns the same
    /// byte again and `RTI` resumes where it left off. Otherwise a read at an
    /// entry point (`$4280` slow, `$4282` ext) is the routine's first byte.
    fn routine_at(&self, addr: u16) -> Option<(u8, u16)> {
        if self.routine != 0 {
            let pos = addr.wrapping_sub(Self::routine_base(self.routine));
            if pos < self.routine_len(self.routine) {
                return Some((self.routine, pos));
            }
        }
        // Outside a routine under way, an entry point starts one: so a
        // routine abandoned without its `RTS` (a handler that never returns)
        // does not latch the other entry point shut. (Inside the slow
        // update's range, `$4282` stays its third byte.)
        match addr {
            0x4280 => Some((1, 0)),
            0x4282 => Some((2, 0)),
            _ => None,
        }
    }

    /// The entry point of routine `kind`.
    const fn routine_base(kind: u8) -> u16 {
        if kind == 1 { 0x4280 } else { 0x4282 }
    }

    /// Bytes in routine `kind`, its `RTS` included.
    fn routine_len(&self, kind: u8) -> u16 {
        let sprites = u16::from(self.oam_limit & 0x3F) + 1;
        let stores = if kind == 1 { sprites * 4 } else { sprites };
        stores * 5 + 1
    }

    /// Byte `pos` of routine `kind` (the last is its `RTS`).
    ///
    /// The document gives the entry points, the data layout and the cost
    /// ("1548 cycles including the initial jsr and the final rts" for 64
    /// sprites, "396 cycles" for the ext update), not the code. `LDA #imm`
    /// (2 cycles) and `STA abs` (4) per byte is the sequence that costs
    /// exactly that: 256 x 6 + 12 = 1548 and 64 x 6 + 12 = 396. The slow
    /// update stores each shadow byte to `$2004`; the ext update stores
    /// every fourth byte to `$4200 + i`.
    fn routine_byte(&self, kind: u8, pos: u16) -> u8 {
        let sprites = u16::from(self.oam_limit & 0x3F) + 1;
        let (n, page) = if kind == 1 {
            (sprites * 4, self.oam_slow_page)
        } else {
            (sprites, self.oam_ext_page)
        };
        if pos >= n * 5 {
            return 0x60;
        }
        let i = pos / 5;
        let src = if kind == 1 { i } else { i * 4 };
        let data = self.fpga[0x1800 + usize::from(page & 0x07) * 0x100 + usize::from(src)];
        match (pos % 5, kind) {
            (0, _) => 0xA9,
            (1, _) => data,
            (2, _) => 0x8D,
            (3, 1) => 0x04,
            (4, 1) => 0x20,
            // `$4200 + i`, `i` < 64.
            (3, _) => i.to_le_bytes()[0],
            _ => 0x42,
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

    /// The byte the nametable at `addr` holds, from whichever chip it is on.
    fn nt_byte(&self, addr: u16) -> u8 {
        let local = usize::from(addr & 0x03FF);
        let (chip, bank) = self.nt_target(addr);
        let block = usize::from(bank) * 0x400 + local;
        match chip {
            // "Only the lower bit of the corresponding nametable bank
            // register is used".
            0 => self.ciram[usize::from(bank & 1) * 0x400 + local],
            1 if self.chr_ram.is_empty() => 0,
            1 => self.chr_ram[wrap(block, self.chr_ram.len())],
            // "Only the two lower bits of the corresponding nametable bank
            // register are used to address one of the four 1K blocks".
            2 => self.fpga[usize::from(bank & 0x03) * 0x400 + local],
            _ if self.chr_rom.is_empty() => 0,
            _ => self.chr_rom[wrap(block, self.chr_rom.len())],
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
        debug_assert!((0x4800..=0x5FFF).contains(&addr), "${addr:04X}");
        match addr {
            0x4800..=0x4FFF => 0x1800 + usize::from(addr & 0x07FF),
            // `$5000-$5FFF` (callers pass nothing else).
            _ => usize::from(self.fpga_bank & 1) * 0x1000 + usize::from(addr & 0x0FFF),
        }
    }

    /// The byte at `$6000-$FFFF` with vector redirection applied; `None`
    /// when nothing drives the bus.
    fn peek_prg(&self, addr: u16) -> Option<u8> {
        debug_assert!(addr >= 0x6000, "${addr:04X}");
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
            0x4121 => self.bg_ext_hi = value & 0x1F,
            0x4124 => self.fill_tile = value,
            0x4125 => self.fill_attr = value & 0x03,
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
            0x4170 | 0x4171 | 0x4174 => self.win[usize::from(addr - 0x4170)] = value & 0x1F,
            0x4172 | 0x4173 => self.win[usize::from(addr - 0x4170)] = value,
            // "Values 240–255 are clamped to 239."
            0x4175 => self.win[5] = value.min(239),
            0x4190 => self.wifi_cfg = value & 0x03,
            0x4193 => self.wifi_rx_page = value & 0x07,
            0x4194 => self.wifi_tx_page = value & 0x07,
            0x41A0 => self.pulse1.ctrl = value,
            0x41A3 => self.pulse2.ctrl = value,
            0x41A1 => self.pulse1.period = (self.pulse1.period & 0x0F00) | u16::from(value),
            0x41A4 => self.pulse2.period = (self.pulse2.period & 0x0F00) | u16::from(value),
            0x41A7 => self.saw.period = (self.saw.period & 0x0F00) | u16::from(value),
            0x41A2 => write_pulse_hi(&mut self.pulse1, value),
            0x41A5 => write_pulse_hi(&mut self.pulse2, value),
            0x41A6 => self.saw.rate = value & 0x3F,
            0x41A8 => {
                self.saw.period = (self.saw.period & 0x00FF) | (u16::from(value & 0x0F) << 8);
                self.saw.enabled = value & 0x80 != 0;
                if !self.saw.enabled {
                    self.saw.step = 0;
                    self.saw.acc = 0;
                }
            }
            0x41A9 => self.audio_out = value & 0x07,
            0x41AA => self.master_vol = value & 0x0F,
            0x4200..=0x423F => self.spr_lo[usize::from(addr - 0x4200)] = value,
            0x4240 => self.spr_hi = value & 0x07,
            0x4241 => self.oam_slow_page = value & 0x07,
            0x4242 => self.oam_ext_page = value & 0x07,
            0x4243 => self.oam_limit = value & 0x3F,
            // `$4191` / `$4192` writes (acknowledge, send) find no ESP, and
            // `$41FF` "must not be written by application software".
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
        T23_STATE_LEN
            + self.prg_ram.len()
            + self.chr_ram.len()
            + FPGA_RAM_SIZE
            + CIRAM_SIZE
            + 256
            + 64
    }

    /// The three channels' summed output, 0..=61 (two 4-bit pulses and the
    /// saw's 5-bit accumulator), before the master volume.
    fn audio_sum(&self) -> u8 {
        self.pulse1.output() + self.pulse2.output() + self.saw.output()
    }

    /// The tier 2 and 3 state, in [`Rainbow::save_state`] order.
    fn push_t23(&self, out: &mut Vec<u8>) {
        for p in [&self.pulse1, &self.pulse2] {
            out.push(p.ctrl);
            out.extend_from_slice(&p.period.to_le_bytes());
            out.push(u8::from(p.enabled));
            out.extend_from_slice(&p.timer.to_le_bytes());
            out.push(p.step);
        }
        out.push(self.saw.rate);
        out.extend_from_slice(&self.saw.period.to_le_bytes());
        out.push(u8::from(self.saw.enabled));
        out.extend_from_slice(&self.saw.timer.to_le_bytes());
        out.push(self.saw.step);
        out.push(self.saw.acc);
        out.extend_from_slice(&[
            self.audio_out,
            self.master_vol,
            self.bg_ext_hi,
            self.fill_tile,
            self.fill_attr,
        ]);
        out.extend_from_slice(&self.win);
        out.extend_from_slice(&[
            self.spr_hi,
            self.oam_slow_page,
            self.oam_ext_page,
            self.oam_limit,
            self.oam_addr,
            u8::from(self.sprite_16)
                | (u8::from(self.mask_render) << 1)
                | (u8::from(self.render_window) << 2)
                | (u8::from(self.split_active) << 3),
        ]);
        out.extend_from_slice(&self.bg_ext_latch.to_le_bytes());
        out.extend_from_slice(&self.split_first_nt.to_le_bytes());
        out.extend_from_slice(&[
            self.split_attr,
            self.split_col,
            self.spr_fetch,
            self.spr_count,
        ]);
        out.extend_from_slice(&self.spr_list);
        out.push(self.routine | (u8::from(self.rts_fetched) << 7));
    }

    /// Decode and check the block [`Self::push_t23`] wrote into a scratch
    /// copy; [`Rainbow::load_state`] assigns it only once every field of
    /// the blob has passed.
    fn decode_t23(r: &mut Reader<'_>) -> Result<T23, MapperError> {
        let mut pulses = [Vrc6Pulse::default(), Vrc6Pulse::default()];
        let mut enables = [0u8; 3];
        for (p, en) in pulses.iter_mut().zip(enables.iter_mut()) {
            p.ctrl = r.u8();
            p.period = r.u16();
            *en = r.u8();
            p.enabled = *en != 0;
            p.timer = r.u16();
            p.step = r.u8();
        }
        let mut saw = Vrc6Saw {
            rate: r.u8(),
            period: r.u16(),
            ..Vrc6Saw::default()
        };
        enables[2] = r.u8();
        saw.enabled = enables[2] != 0;
        saw.timer = r.u16();
        saw.step = r.u8();
        saw.acc = r.u8();
        let [audio_out, master_vol, bg_ext_hi, fill_tile, fill_attr] = r.arr::<5>();
        let win: [u8; 6] = r.arr();
        let [spr_hi, slow, ext, limit, oam_addr, flags] = r.arr::<6>();
        let bg_ext_latch = r.u16();
        let split_first_nt = r.u16();
        let [split_attr, split_col, spr_fetch, spr_count] = r.arr::<4>();
        let spr_list: [u8; 8] = r.arr();
        let routine_byte = r.u8();
        let routine = routine_byte & 0x7F;
        let rts_fetched = routine_byte & 0x80 != 0;
        let bad = pulses
            .iter()
            .any(|p| p.period > 0x0FFF || p.timer > 0x0FFF || p.step > 0x0F)
            || saw.rate > 0x3F
            || saw.period > 0x0FFF
            || saw.timer > 0x0FFF
            || saw.step > 13
            || audio_out > 7
            || master_vol > 15
            || bg_ext_hi > 0x1F
            || fill_attr > 3
            || win[0] > 31
            || win[1] > 31
            || win[4] > 31
            || win[5] > 239
            || spr_hi > 7
            || slow > 7
            || ext > 7
            || limit > 63
            || flags > 0x0F
            || (bg_ext_latch != NO_BG_EXT && bg_ext_latch > 0x07FF)
            || (split_first_nt != NO_SPLIT_NT && !(0x2000..=0x23BF).contains(&split_first_nt))
            || split_attr > 4
            || spr_count > 8
            || spr_list.iter().any(|&i| i > 63)
            || routine > 2
            || (rts_fetched && routine == 0)
            // The saw's accumulator is cleared with its step at 0.
            // The accumulator gains the rate (at most 63) on each odd step
            // from 0, so before it can wrap (steps 0-7) it is bounded.
            || (saw.step < 8 && u16::from(saw.acc) > 63 * u16::from(saw.step.div_ceil(2)))
            || enables.iter().any(|&e| e > 1)
            // A disabled channel's duty step (and the saw's accumulator) is
            // held at 0 by the `$41A2` / `$41A5` / `$41A8` write.
            || pulses.iter().any(|p| !p.enabled && p.step != 0)
            || (!saw.enabled && (saw.step != 0 || saw.acc != 0));
        if bad {
            return Err(MapperError::Invalid(
                "mapper 682 audio or extended-mode state holds a value no write produces".into(),
            ));
        }
        Ok(T23 {
            pulses,
            saw,
            regs: [audio_out, master_vol, bg_ext_hi, fill_tile, fill_attr],
            win,
            oam: [spr_hi, slow, ext, limit, oam_addr, flags],
            bg_ext_latch,
            split_first_nt,
            counters: [split_attr, split_col, spr_fetch, spr_count],
            spr_list,
            routine,
            rts_fetched,
        })
    }

    const fn apply_t23(&mut self, t: T23) {
        let T23 {
            pulses,
            saw,
            regs: [audio_out, master_vol, bg_ext_hi, fill_tile, fill_attr],
            win,
            oam: [spr_hi, slow, ext, limit, oam_addr, flags],
            bg_ext_latch,
            split_first_nt,
            counters: [split_attr, split_col, spr_fetch, spr_count],
            spr_list,
            routine,
            rts_fetched,
        } = t;
        [self.pulse1, self.pulse2] = pulses;
        self.saw = saw;
        self.audio_out = audio_out;
        self.master_vol = master_vol;
        self.bg_ext_hi = bg_ext_hi;
        self.fill_tile = fill_tile;
        self.fill_attr = fill_attr;
        self.win = win;
        self.spr_hi = spr_hi;
        self.oam_slow_page = slow;
        self.oam_ext_page = ext;
        self.oam_limit = limit;
        self.oam_addr = oam_addr;
        self.sprite_16 = flags & 1 != 0;
        self.mask_render = flags & 2 != 0;
        self.render_window = flags & 4 != 0;
        self.split_active = flags & 8 != 0;
        self.bg_ext_latch = bg_ext_latch;
        self.split_first_nt = split_first_nt;
        self.split_attr = split_attr;
        self.split_col = split_col;
        self.spr_fetch = spr_fetch;
        self.spr_count = spr_count;
        self.spr_list = spr_list;
        self.routine = routine;
        self.rts_fetched = rts_fetched;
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
        MapperCaps {
            audio: cfg!(feature = "mapper-audio"),
            ..MapperCaps::CYCLE_IRQ
        }
    }

    fn cpu_read_unmapped(&self, addr: u16) -> bool {
        match addr {
            0x4100..=0x41FF => self.peek_register(addr).is_none(),
            0x4200..=0x47FF => self.routine_at(addr).is_none(),
            0x4800..=0x5FFF => false,
            0x6000..=0xFFFF => self.peek_prg(addr).is_none(),
            _ => true,
        }
    }

    fn notify_floating_read(&mut self, addr: u16, _value: u8) {
        // `RTS` reads the byte after its opcode on its second cycle: that
        // read, one past the routine, is how the board knows it returned.
        // An interrupt handler reading the same address does not end it:
        // its vector fetch went through the board after the last routine
        // byte and disarmed `rts_fetched`.
        if self.rts_fetched
            && addr == Self::routine_base(self.routine).wrapping_add(self.routine_len(self.routine))
        {
            self.routine = 0;
        }
        self.rts_fetched = false;
    }

    fn may_unmap_prg_rom(&self) -> bool {
        // PRG-RAM selected at `$8000` on a board without PRG-RAM floats.
        true
    }

    fn cpu_read(&mut self, addr: u16) -> u8 {
        // An interrupt's vector fetch after the `RTS` opcode disarms the
        // routine's end (the handler's later read past the routine is not
        // the `RTS`'s). A DMC sample fetch reaches the board too, but it
        // can fall between the `RTS`'s two cycles without ending anything,
        // so only the vector reads disarm.
        if addr >= 0xFFFA {
            self.rts_fetched = false;
        }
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
            0x4200..=0x47FF => match self.routine_at(addr) {
                Some((kind, pos)) => {
                    // The first read at an entry point starts the routine;
                    // it ends at the `RTS`'s second-cycle read of the byte
                    // after it (`notify_floating_read`).
                    self.routine = kind;
                    self.rts_fetched = pos + 1 == self.routine_len(kind);
                    self.routine_byte(kind, pos)
                }
                None => 0,
            },
            _ => self.cpu_peek(addr),
        }
    }

    fn cpu_peek(&mut self, addr: u16) -> u8 {
        match addr {
            0x4100..=0x41FF => self.peek_register(addr).unwrap_or(0),
            0x4200..=0x47FF => self
                .routine_at(addr)
                .map_or(0, |(kind, pos)| self.routine_byte(kind, pos)),
            0x4800..=0x5FFF => self.fpga[self.fpga_window(addr)],
            0x6000..=0xFFFF => self.peek_prg(addr).unwrap_or(0),
            _ => 0,
        }
    }

    fn cpu_write(&mut self, addr: u16, value: u8) {
        match addr {
            0x4100..=0x4243 => self.write_register(addr, value),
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

    fn apu_window_peek(&self, addr: u16) -> Option<u8> {
        // "When IPCM is enabled through bit 2 of $41A9, reading $4011
        // returns the sum of Rainbow's three internal audio channels …
        // shifted left by one bit, producing an even value between 0 and
        // 122." Per-channel volumes apply; `$41AA` does not.
        (addr == 0x4011 && self.audio_out & 0x04 != 0).then(|| self.audio_sum() << 1)
    }

    fn ppu_peek(&self, addr: u16) -> u8 {
        match addr & 0x3FFF {
            0x0000..=0x1FFF => self.bg_pattern(addr),
            a => self.nt_view(0x2000 | (a & 0x0FFF)),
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
            Src::None if self.chr_ctrl >> 6 == 3 => self.ciram[a & (CIRAM_SIZE - 1)] = value,
            Src::Rom(_) | Src::None => {}
        }
    }

    fn nametable_address(&self, addr: u16) -> u16 {
        // CIRAM: "Only the lower bit of the corresponding nametable bank
        // register is used". Other chips are served by `nametable_fetch`.
        let (_, bank) = self.nt_target(addr);
        u16::from(bank & 1) * 0x400 + (addr & 0x03FF)
    }

    fn serves_nametables(&self) -> bool {
        true
    }

    fn nametable_fetch(&mut self, addr: u16) -> Option<u8> {
        Some(self.nt_view(addr))
    }

    fn nametable_write(&mut self, addr: u16, value: u8) -> bool {
        let local = usize::from(addr & 0x03FF);
        let (chip, bank) = self.nt_target(addr);
        let block = usize::from(bank) * 0x400 + local;
        match chip {
            0 => {
                self.ciram[usize::from(bank & 1) * 0x400 + local] = value;
                true
            }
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
        // The board watches the PPU's address bus, where the line's first
        // nametable fetch carries the same address as the two before it,
        // whatever data the window then substitutes. This PPU model fetches
        // a window tile at the window's own address instead, so that one
        // read is matched as the address the bus would have shown.
        let addr = if addr == self.split_first_nt {
            self.split_first_nt = NO_SPLIT_NT;
            self.det_last_addr
        } else {
            addr
        };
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

    fn chr_reads_are_pure(&self) -> bool {
        // In Sprite Extended Mode a sprite pattern read advances the fetch
        // count (`spr_fetch`), which is part of the save state; out of it a
        // sprite read is a plain CHR read, so the PPU's extra-sprite pass
        // (the sprite-limit removal option) stays available.
        self.chr_ctrl & 0x20 == 0
    }

    fn ppu_read_sprite(&mut self, addr: u16) -> u8 {
        if self.chr_ctrl & 0x20 == 0 {
            return self.chr_byte(addr);
        }
        if self.spr_fetch == 0 {
            self.evaluate_sprites();
        }
        let own = self.sprite_bank(self.spr_fetch / 2);
        self.spr_fetch = self.spr_fetch.saturating_add(1);
        own.map_or_else(
            || self.chr_byte(addr),
            |(bank, size)| self.chr_banked(bank, size, addr & 0x1FFF),
        )
    }

    fn ppu_peek_sprite(&self, addr: u16) -> u8 {
        self.fetched_sprite_bank().map_or_else(
            || self.chr_byte(addr),
            |(bank, size)| self.chr_banked(bank, size, addr & 0x1FFF),
        )
    }

    fn chr_phys_sprite(&self, addr: u16) -> Option<u32> {
        let Some((bank, size)) = self.fetched_sprite_bank() else {
            return self.chr_phys(addr);
        };
        if self.chr_ctrl >> 6 != 0 || self.chr_rom.is_empty() {
            return None;
        }
        let off = bank * size + usize::from(addr) % size;
        u32::try_from(off % self.chr_rom.len()).ok()
    }

    fn peek_ex_attribute(&mut self, v: u16) -> Option<ExAttribute> {
        let ctrl = self.nt_ctrl[usize::from((v >> 10) & 0x03)];
        // Fill mode supplies the tile and the palette itself ("the same tile
        // index ($4124) and background palette ($4125) at every position"),
        // so it takes precedence over the extended modes, as in the window.
        if ctrl & 0x20 != 0 {
            self.bg_ext_latch = NO_BG_EXT;
            return None;
        }
        let ext = self.ext_byte(ctrl, usize::from(v & 0x03FF));
        // "10: Background Extended Mode": the tile's pattern fetches use the
        // per-tile 4K bank; "01: Attribute Extended Mode": its palette.
        self.bg_ext_latch = if ctrl & 0x02 != 0 {
            self.bg_ext_bank(ext)
        } else {
            NO_BG_EXT
        };
        (ctrl & 0x01 != 0).then_some(ExAttribute {
            palette: ext >> 6,
            chr_bank: if self.bg_ext_latch == NO_BG_EXT {
                0
            } else {
                self.bg_ext_latch
            },
        })
    }

    fn bg_split_state(&mut self, scanline_y: u16, _coarse_x: u16) -> Option<BgSplitState> {
        // "34 background tiles are fetched per scanline", counted from the
        // line's start: fetches 0-31 are screen columns 2-33 of this line,
        // 32-33 columns 0-1 of the next ("according to the absolute screen
        // position of the tile", so the coarse scroll the PPU passes is not
        // used). Columns wrap at 32.
        let k = self.split_col;
        self.split_col = self.split_col.saturating_add(1);
        self.split_active = false;
        self.split_attr = 0;
        self.bg_ext_latch = NO_BG_EXT;
        if k == 0 {
            self.split_first_nt = NO_SPLIT_NT;
        }
        if self.chr_ctrl & 0x10 == 0 || k >= 34 {
            return None;
        }
        // One vertical coordinate for the whole line: the PPU's own line
        // number, and the next line for the two prefetched tiles. The PPU
        // passes 0 on the pre-render line too; its prefetch is line 0's, and
        // In-Frame (set at line 0's detection, clear through vblank) tells
        // the two apart.
        let (col, y) = if k < 32 {
            (k + 2, scanline_y)
        } else if scanline_y == 0 && !self.in_frame {
            (k - 32, 0)
        } else {
            (k - 32, scanline_y + 1)
        };
        // Column 32 is the partial tile at the right edge (seen with a fine X
        // scroll): it belongs to the window when column 31 does, so a window
        // reaching the right edge reaches it, and a window starting at column
        // 0 does not wrap onto it. Column 33 is never on screen.
        // The bounds test takes column 32 as 31; its source column is still
        // 32 + the coarse scroll, the tile after column 31's.
        let bounds_col = match col {
            32 => 31,
            33 => return None,
            c => c,
        };
        let within = |v: u16, start: u16, stop: u16| {
            if start <= stop {
                (start..=stop).contains(&v)
            } else {
                v >= start || v <= stop
            }
        };
        if y >= 240
            || !within(
                u16::from(bounds_col),
                u16::from(self.win[0]),
                u16::from(self.win[1]),
            )
            || !within(y, u16::from(self.win[2]), u16::from(self.win[3]))
        {
            return None;
        }
        // "$4174 … The source column wraps modulo 32"; "$4175 … The source
        // position wraps modulo 240".
        let src_col = u16::from((col + self.win[4]) & 0x1F);
        let src_row = (y + u16::from(self.win[5])) % 240;
        let ctrl = self.nt_ctrl[4];
        let ext = self.ext_byte(ctrl, usize::from((src_row / 8) * 32 + src_col));
        self.split_active = true;
        // Fill mode supplies the tile and palette, so it suppresses both
        // extended modes here as on the four nametables.
        let fill = ctrl & 0x20 != 0;
        if ctrl & 0x01 != 0 && !fill {
            self.split_attr = (ext >> 6) + 1;
        }
        self.bg_ext_latch = if ctrl & 0x02 != 0 && !fill {
            self.bg_ext_bank(ext)
        } else {
            NO_BG_EXT
        };
        let nt_addr = 0x2000 | ((src_row / 8) << 5) | src_col;
        if k == 0 {
            self.split_first_nt = nt_addr;
        }
        Some(BgSplitState {
            nt_addr,
            at_addr: 0x23C0 | ((src_row / 32) << 3) | (src_col >> 2),
            fine_y: (src_row & 0x07).to_le_bytes()[0],
            chr_bank: 0,
        })
    }

    fn notify_scanline_start(&mut self) {
        self.render_window = true;
        self.split_col = 0;
        self.spr_fetch = 0;
        self.spr_count = 0;
        // The PPU holds OAMADDR at 0 through dots 257-320 of every rendered
        // line (`nesdev_wiki` "PPU registers", OAMADDR), so the board's copy
        // of it restarts with each rendered line too.
        if self.mask_render {
            self.oam_addr = 0;
        }
    }

    fn notify_vblank(&mut self) {
        self.render_window = false;
        self.split_first_nt = NO_SPLIT_NT;
        self.split_active = false;
        self.split_attr = 0;
        self.bg_ext_latch = NO_BG_EXT;
    }

    fn notify_ppu_register_write(&mut self, addr: u16, value: u8) {
        // "The mapper tracks OAM updates by observing CPU writes to $2003
        // and $2004." The PPU decodes three address bits, so mirrors count.
        match addr & 0x2007 {
            0x2000 => self.sprite_16 = value & 0x20 != 0,
            0x2001 => self.mask_render = value & 0x18 != 0,
            0x2003 => self.oam_addr = value,
            0x2004 => {
                self.shadow_oam[usize::from(self.oam_addr)] = value;
                self.oam_addr = self.oam_addr.wrapping_add(1);
            }
            _ => {}
        }
    }

    fn snoops_oam_dma(&self) -> bool {
        true
    }

    fn notify_oam_dma(&mut self, page: &[u8; 256]) {
        // "On original NES/Famicom hardware, this also supports OAM DMA
        // through $4014": the DMA's 256 writes land from OAMADDR on.
        for (i, &b) in (0..=u8::MAX).zip(page.iter()) {
            self.shadow_oam[usize::from(self.oam_addr.wrapping_add(i))] = b;
        }
    }

    #[cfg(feature = "mapper-audio")]
    fn mix_audio(&mut self) -> i32 {
        // "Channels registers work exactly like VRC6 audio expansion": the
        // VRC6 level (`VRC6_MIX_SCALE`), scaled by the `$41AA` master volume,
        // on the cartridge audio path when EXP6 or EXP9 is enabled (`$41A9`
        // bits 0-1; both off after reset, so a game hears nothing until it
        // turns one on).
        // Not centred: silence is 0 whatever `$41A9` and `$41AA` say, so
        // turning an output on or changing the master volume with the
        // channels quiet steps nothing.
        if self.audio_out & 0x03 != 0 {
            i32::from(self.audio_sum()) * i32::from(VRC6_MIX_SCALE) * i32::from(self.master_vol)
                / 15
        } else {
            0
        }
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
                // With rendering on, an idle run means the PPU stopped
                // fetching (line 240 or vblank): its accesses from here on
                // are not rendering fetches. With rendering forced off it
                // means only that, and the line's window resumes if the game
                // turns rendering back on before the line ends (vblank
                // still closes it, in `notify_vblank`).
                if self.mask_render {
                    self.render_window = false;
                }
            }
        }
        self.det_read_this_cycle = false;

        // "While the scanline IRQ pending flag is set, this counter
        // increments once per detected falling edge of M2 and wraps after 255."
        if self.scan_pending {
            self.scan_jitter = self.scan_jitter.wrapping_add(1);
        }
        // The channels run whether or not `mapper-audio` mixes them: the
        // IPCM sample is CPU-visible at `$4011`, so it must not depend on a
        // build feature (only `mix_audio` does).
        self.pulse1.clock();
        self.pulse2.clock();
        self.saw.clock();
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
        // A console reset clears the PPU's `$2000` / `$2001` without a CPU
        // write the board could see, so the snooped copies and every
        // per-fetch latch restart too, and a routine under way is
        // abandoned.
        self.sprite_16 = false;
        self.mask_render = false;
        self.render_window = false;
        self.split_active = false;
        self.split_attr = 0;
        self.split_col = 0;
        self.split_first_nt = NO_SPLIT_NT;
        self.bg_ext_latch = NO_BG_EXT;
        self.spr_fetch = 0;
        self.spr_count = 0;
        self.routine = 0;
        self.rts_fetched = false;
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
        let hex8 = |v: u8| format!("{v:#04x}");
        prg_banks.push((String::from("$4100 mode"), hex8(self.prg_mode)));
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
        prg_banks.push((String::from("$4115 FPGA-RAM"), hex8(self.fpga_bank)));
        let mut chr_banks = Vec::new();
        chr_banks.push((String::from("$4120 ctrl"), hex8(self.chr_ctrl)));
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
            expansion_audio: Some("Rainbow (VRC6-like + IPCM)"),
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
        self.push_t23(&mut out);
        debug_assert_eq!(out.len(), FIXED_STATE_LEN + T23_STATE_LEN);
        out.extend_from_slice(&self.prg_ram);
        out.extend_from_slice(&self.chr_ram);
        out.extend_from_slice(&self.fpga);
        out.extend_from_slice(&self.ciram);
        out.extend_from_slice(&self.shadow_oam);
        out.extend_from_slice(&self.spr_lo);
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
        let t23 = Self::decode_t23(&mut r)?;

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
            // The detector remembers a PPU address or nothing, and a match
            // is only ever counted on a nametable address.
            || (det_last_addr > 0x3FFF && det_last_addr != DET_NO_ADDR)
            || (det_match_count != 0 && !(0x2000..=0x2FFF).contains(&det_last_addr))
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
        self.apply_t23(t23);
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
        // The tier 2-3 block was checked with the rest above.
        let mut pos = FIXED_STATE_LEN + T23_STATE_LEN;
        let n = self.prg_ram.len();
        self.prg_ram.copy_from_slice(&data[pos..pos + n]);
        pos += n;
        let n = self.chr_ram.len();
        self.chr_ram.copy_from_slice(&data[pos..pos + n]);
        pos += n;
        self.fpga.copy_from_slice(&data[pos..pos + FPGA_RAM_SIZE]);
        pos += FPGA_RAM_SIZE;
        self.ciram.copy_from_slice(&data[pos..pos + CIRAM_SIZE]);
        pos += CIRAM_SIZE;
        self.shadow_oam.copy_from_slice(&data[pos..pos + 256]);
        pos += 256;
        self.spr_lo.copy_from_slice(&data[pos..pos + 64]);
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

/// The tier 2-3 save-state block, decoded and checked.
struct T23 {
    pulses: [Vrc6Pulse; 2],
    saw: Vrc6Saw,
    regs: [u8; 5],
    win: [u8; 6],
    oam: [u8; 6],
    bg_ext_latch: u16,
    split_first_nt: u16,
    counters: [u8; 4],
    spr_list: [u8; 8],
    routine: u8,
    rts_fetched: bool,
}

/// Bytes of the tier 2-3 block ([`Rainbow::push_t23`]).
const T23_STATE_LEN: usize = 2 * 7 + 8 // pulses, saw
    + 5 + 6 + 6 // audio / fill, window, sprite + OAM
    + 2 + 2 + 4 + 8 // ext latch, first window fetch, counters, sprite list
    + 1; // OAM routine, bit 7 its `RTS` fetched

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
