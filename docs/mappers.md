# Mappers and cartridge

**References:** `ref-docs/research-report.md` §Cartridge format and mappers;
`ref-docs/nesdev-wiki-technical-report.md` §Common Mapper Families; Nesdev
[Mapper](https://www.nesdev.org/wiki/Mapper),
[Bus conflict](https://www.nesdev.org/wiki/Bus_conflict),
[MMC1](https://www.nesdev.org/wiki/MMC1),
[MMC3](https://www.nesdev.org/wiki/MMC3), and
[MMC5](https://www.nesdev.org/wiki/MMC5).

## Purpose

Implement the cartridge subsystem in `crates/rustynes-mappers`: a `Mapper` trait, a `Cartridge` struct that owns the ROM/RAM banks and a boxed `dyn Mapper`, and concrete implementations of the boards. The plan began with the top ~25 mappers (covering >95% of the licensed library); v3.8.0 implements **265 mapper families** (51 Core, 130 Curated, 84 BestEffort; "Mapper accuracy tiering" below).

![Blueprint of the mapper subsystem: the board as one Box<dyn Mapper> owned by the system bus, with its CPU-side hooks (cpu_read and cpu_write for $4020-$FFFF, notify_cpu_cycle) and PPU-side hooks (ppu_read and ppu_write for $0000-$1FFF, nametable_fetch and nametable_write for $2000-$2FFF), its outputs irq_pending and mix_audio, the five nametable arrangements, the four IRQ counter families, the tier split 51 / 130 / 84 and the bus-conflict AND](images/mappers/mapper-blueprint.png)

*The mapper subsystem at v3.8.0, as a blueprint. Drawn by the agy CLI from a fact
sheet written from this document and `crates/rustynes-mappers/src/mapper.rs`; source
and prompt in `images/mappers/src/`.*

How a board sits between the chips, hook by hook:

<!-- Diagram source: images/mappers/mapper-hooks.mmd (both versions: python3 docs/images/render_mermaid.py) -->
<picture><source media="(prefers-color-scheme: dark)" srcset="images/mappers/mapper-hooks-dark.svg"><img src="images/mappers/mapper-hooks-light.svg" alt="Mapper hooks: CPU bus accesses (read, write, every cycle) reach the board through cpu_read and cpu_write at $4020-$FFFF and notify_cpu_cycle every CPU cycle; PPU fetches (pattern, nametable, A12) reach it through ppu_read and ppu_write at $0000-$1FFF, nametable_fetch and nametable_write at $2000-$2FFF, and notify_a12 on every A12 change. The board, Box&lt;dyn Mapper&gt;, does banking, mirroring, the IRQ counter and audio. Its irq_pending joins /IRQ = mapper OR APU frame/DMC OR Vs. cabinet OR EPSM timer, which the CPU samples once per cycle and takes when I is clear; its mix_audio is added to the 2A03 mix before the filters"></picture>

The `/IRQ` line is the wired OR in `SystemBus::irq_level`
(`crates/rustynes-core/src/bus.rs`); the hooks are the `Mapper` trait's, every one
but the address decoders a default no-op.

## Interfaces

An abridged sketch. The trait in `crates/rustynes-mappers/src/mapper.rs` has many
more hooks than shown, each with a default: the nametable hooks of the diagram
above (`serves_nametables`, `nametable_fetch`, `nametable_write`), the
register-snooping ones (`notify_ppu_register_write`, `snoops_oam_dma`), the
Vs. DualSystem shared-RAM ones, the FDS disk, NSF and barcode-reader ones, and the
debugger's.

```rust
pub trait Mapper: Send {
    fn cpu_read(&mut self, addr: u16) -> u8;          // $4020-$FFFF
    fn cpu_write(&mut self, addr: u16, value: u8);
    fn ppu_read(&mut self, addr: u16) -> u8;          // $0000-$3FFF (CHR + nametable)
    fn ppu_write(&mut self, addr: u16, value: u8);

    fn notify_a12(&mut self, level: bool) {}          // for MMC3/MMC5
    fn notify_cpu_cycle(&mut self) {}                 // for CPU-cycle IRQ counters (VRC, FME-7)
    fn irq_pending(&self) -> bool { false }
    fn irq_acknowledge(&mut self) {}

    fn mix_audio(&mut self) -> i32 { 0 }              // VRC6/7, MMC5, Sunsoft 5B, Namco 163, FDS (i16 until v2.2.3)

    fn save_state(&self) -> Vec<u8>;
    fn load_state(&mut self, data: &[u8]) -> Result<(), MapperError>;

    // v3.1.0 (`T-SPRITE-LIMIT`): `false` when a CHR read changes the board.
    fn chr_reads_are_pure(&self) -> bool { true }

    // v3.5.0: every PPU read (address the PPU drives), for boards that watch
    // the PPU bus. Delivered only when `snoops_ppu_reads` is true (MMC5 only;
    // the bus caches the answer and skips the dispatch for every other board).
    fn snoops_ppu_reads(&self) -> bool { false }
    fn notify_ppu_read(&mut self, addr: u16) {}

    // v3.7.0 (`T-HACK-BPS-RECORDER`): the board's own ROM buffer, in image
    // order, for the debugger's live ROM editor; `None` = not supported.
    fn debug_prg_rom_mut(&mut self) -> Option<&mut [u8]> { None }
    fn debug_chr_rom_mut(&mut self) -> Option<&mut [u8]> { None }
}

// `#[non_exhaustive]` since v3.0.0: outside `rustynes-mappers`, build one with
// `rustynes_mappers::parse` or `Cartridge::synthetic`, never a struct literal.
#[non_exhaustive]
pub struct Cartridge {
    pub prg_rom: Box<[u8]>,
    pub chr_rom: Box<[u8]>,          // empty if cart uses CHR-RAM
    pub mapper_id: u16,
    pub submapper: u8,
    pub mirroring: Mirroring,
    pub region: Region,
    pub console_type: ConsoleType,
    pub vs_ppu_type: VsPpuType,
    pub vs_dual_system: bool,
    pub prg_ram_size: u32,
    pub chr_ram_size: u32,
    pub has_battery: bool,
    pub has_trainer: bool,
    pub is_nes2: bool,
    pub nametable_wiring_bits: u8,   // the header's raw nametable bits (v2.9.9)
}

pub enum Mirroring { Horizontal, Vertical, SingleScreenA, SingleScreenB, FourScreen, MapperControlled }
```

**`debug_prg_rom_mut` / `debug_chr_rom_mut` (v3.7.0).** The debugger's live
ROM editor (`Nes::debug_poke_rom`, `debug-hooks`) writes through these. An
override returns the buffer the board's `cpu_read` / `ppu_read` reads, equal to
the parsed cartridge's `prg_rom` / `chr_rom` byte for byte (no padding, no
mirrored copy), and only when it holds ROM: a CHR-RAM board, a self-flashing
board's PRG (GTROM, flashable UNROM 512) and the FFE copiers keep the default.
Boards share no ROM storage type, so each overrides them with a one-line
`debug_rom_slice(&mut self.<field>, <is ROM>)`; wrappers forward to their
inner board. **A new board with ROM in a plain buffer should override them.**
`every_rom_buffer_a_board_offers_is_the_image_and_the_live_one` (in
`mapper.rs`) checks both promises for every mapper number the parser accepts
and pins the numbers that do not offer each section (the list is in
`docs/live-patch-recorder.md` section 5). Nothing in the emulation calls
them.

**`chr_reads_are_pure` (v3.1.0).** The PPU's "disable sprite limit" option
makes extra, display-only pattern reads, and only on boards that report
`true`. Five report `false` because a CHR read changes them: MMC2 (9) and
MMC4 (10) switch a CHR latch on tiles `$FD` / `$FE`, the J.Y. ASIC (35, 90,
209, 211) clocks an IRQ counter on PPU reads and mapper 209 latches CHR,
Bandai 96 follows the last PPU address for its inner CHR bank, and Nanjing 163
latches PPU A13. **A new board whose `ppu_read` writes `self` must override
it.** `every_board_that_claims_pure_chr_reads_has_them` (in `mapper.rs`) reads
all of CHR on every constructible mapper id that claims purity and fails if
`save_state` moved; it also pins the impure set, so the list here and the code
cannot drift apart. The set came from a scan of every `ppu_read` body for
writes to `self`.

`rustynes_mappers::parse(&[u8]) -> Result<(Cartridge, Box<dyn Mapper>), RomError>`
parses an iNES or NES 2.0 file (see `cartridge-format.md`), constructs the
appropriate concrete mapper, and returns the metadata header together with
the boxed mapper as a **tuple**. The tuple shape is the pragmatic one: the
`Cartridge` is cheap-to-clone metadata (region, mirroring, mapper id, ROM
slices) that the bus, save-state path, and debugger all want to inspect
without disturbing the mapper, while the `Box<dyn Mapper>` is the live
mutable state. Keeping them as separate ownership roots lets the bus own
the mapper exclusively while metadata can be passed by `&` or cheaply
cloned for diagnostics.

## State

The `Cartridge` owns immutable PRG-ROM and CHR-ROM banks plus mutable PRG-RAM and CHR-RAM. The mapper holds:

- Bank-select registers (one per banking dimension).
- Mirroring control state (if mapper-controlled).
- IRQ counter state (latch, counter, enable, pending).
- For audio mappers: extra channel timers, DAC values, frame counter sub-state.

The mapper does *not* directly own the ROM bytes — it receives a reference to the cart-owned arrays via constructor. This avoids duplication and keeps the `dyn Mapper` boxed type small.

**Battery saves go through `sram()` / `sram_mut()`, and the default is empty.**
`Nes::sram()` is the one place a host can read battery memory from, and the
**libretro core** is what persists it today: it registers `sram_mut()` as
`RETRO_MEMORY_SAVE_RAM`, which RetroArch writes to the game's `.srm` file
(`crates/rustynes-libretro/src/lib.rs`). A board that holds save memory anywhere
else — its own `wram` field, an on-chip RAM, a serial EEPROM, a wrapped inner
mapper — must override the pair, or RetroArch saves an empty file. v2.7.1 found
six boards that did not (Bandai FCG's EEPROM, Taito X1-005's 128 bytes, TxSROM
and TQROM not forwarding to their MMC3, Multicart 15, and BMC-FK23C).

**Every host persists it now.** Libretro hands `sram()` to RetroArch (`.srm`);
the desktop keeps `<data_dir>/battery/<rom_sha256>.sav` since v2.7.3 (FE-01);
Android and iOS keep a `.sav` per ROM hash since v2.7.4 (MOB-05 / AND-09),
through the bridge's `battery_ram` / `load_battery_ram`. All of them persist
only a cartridge whose header sets the battery bit (`Nes::has_battery`), since
NROM, MMC1 and MMC3 expose work RAM whatever the header says. Before those
releases a game's in-cartridge save on the desktop and the phones survived
only inside a save state (the v2.7.1 finding).

**Since v2.9.6 the hosts persist `save_data()`, which was then `sram()` except on
a self-flashable board.** GTROM (111) and a flashable UNROM 512 (30) save by
rewriting their PRG flash, have no RAM at `$6000`, and return the flash image
from `Mapper::save_data`. Every host moved to it: the desktop `.sav`, the mobile
bridge, libretro's `SAVE_RAM`, a power cycle (which keeps it), and a power-on
movie, which calls `clear_save_data`, the ROM as loaded on a flash board.
`sram()` stays the `$6000` RAM: libretro's memory map, which RetroAchievements
reads, and the open-bus rule both depend on that meaning, so it was not stretched
to cover a 512 KiB ROM. More boards differ now: 595 saves its flash; 558's
YC-03-09 saves a 93C66 EEPROM and 529 a 93C56; 168 saves its second CHR-RAM chip; 682
saves the PRG-NVRAM part of its PRG-RAM; 55, 103, 106, 125, 167, 329, 346 and
522 save their work RAM only when the header declares a battery; 52 saves its
own unless the header makes it volatile; and 190 saves nothing. `parse` raises the battery flag
for GTROM (111) and flashable UNROM 512 (30), because GTROM headers do not set it.

`crates/rustynes-mappers/tests/battery_sram_exposed.rs` builds every NES 2.0
mapper number (0-4095) with a battery and 8 KiB of PRG-NVRAM, both with CHR-ROM
and with CHR-RAM, and fails any board whose `$6000-$7FFF` holds CPU writes while
`sram()` stays empty or unchanged — so a new mapper that forgets the override
fails by default. Boards whose save memory has no CPU window (the FCG EEPROM) or
needs an unlock sequence (X1-005) have their own tests in the same file. The
loop can only check boards whose RAM a blind write sweep reaches — 43 of 296
images at v2.7.1 — and prints the rest; RAM gated behind a board-specific enable
is not checked by it.

**A save state carries cartridge RAM only through the mapper's own blob.**
The `.rns` container has no SRAM section: the `MAP` section is the mapper's
`save_state` bytes and nothing else, so a board that leaves its PRG-RAM or CHR-RAM out of
that blob loses it on every save-state load, rewind step, run-ahead frame and
netplay rollback — the restored machine keeps the RAM the running game held.
Until v2.9.2 the Konami VRC2, VRC4, VRC6 and VRC7 boards (mappers 21-26 and 85)
did exactly that (core audit v2.9.2 AUD-02; VRC7's own version comment claimed
its v1 blob carried PRG-RAM, when it carried only the enable bit). They now
append the 8 KiB PRG-RAM, then the 8 KiB CHR-RAM on a board without CHR-ROM,
after every older field: VRC2 and VRC4 write section v2, VRC6 v3 (after its
audio tail), and VRC7 v3 without `mapper-audio` / v4 with it (after the
synthesizer tail, so the version still says whether that tail is present).
Every older version loaded and left the RAM as it was until v2.9.8, which
refuses them (see "Save-state versions" below).

A sweep of every mapper id with the same shape of test, run while triaging
AUD-02, found the same omission on boards beyond the VRC2/4/6/7 set it had
fixed, VRC1 among them: PRG-RAM on
**10** (MMC4), and CHR-RAM on **9**, **10**, **11**, **19**, **34**, **69**,
**75** and **151**. v2.9.2 fixes them the same way, a versioned tail after every
older field: MMC2 (9), MMC4 (10), Color Dreams (11), mapper 34 and VRC1 (75,
and 151, which forwards its section to the VRC1 core) write section v2, FME-7
(69) v3 (after its 5B audio tail) and Namco 163 (19) v4 (after its v3
`chr_ram_disable` / `ciram_owned` bytes). Every older version loaded and left
the RAM as it was until v2.9.8, which refuses them; a blob of the wrong length
is refused before any field is written.

The sweep is now a standing test,
`every_board_snapshot_carries_cartridge_ram` in
`crates/rustynes-core/src/nes.rs`, which replaces the two VRC-only pins. It
walks every mapper id 0-4095 that `parse` builds (NES 2.0 under all 16
submappers, and iNES 1.0 for 0-255), each with and without CHR-ROM, snapshots
a whole `Nes`, scribbles the RAM with its complement and restores. PRG-RAM is
checked through `sram()` on the whole buffer, or through the `$6000-$7FFF`
window when a board keeps RAM there without exposing it; CHR-RAM through PPU
`$0000-$1FFF`. It also asserts the boards above stay among those checked, so a
regression in the probes cannot pass by checking nothing. Two limits: RAM
behind a board-specific enable that `sram()` does not expose is not reached,
and CHR-RAM beyond the 8 KiB mapped at power-on is checked only on its visible
part.

**A board with nothing at `$6000-$7FFF` floats there (v2.7.2).** The CPU bus
keeps an open-bus latch, and a mapper reports an undriven address through
`cpu_read_unmapped`. The trait default now treats `$6000-$7FFF` as unmapped
exactly when `sram()` is empty. Before v2.7.2 the default treated all of
`$6000-$FFFF` as mapped, and 205 board variants read a made-up `$00` there. A
board with ROM or readable registers in that window but no save RAM must
override the hook for it: mappers 40, 42, 50, 212, 238, 305 and 306 do.
`crates/rustynes-mappers/tests/prg_ram_window_open_bus.rs` checks both
directions for every mapper number. Comparing the commercial-ROM suite before and after this
rule found five boards whose documented RAM the model lacked (156, 177, 227's
FW-01 variant, 241, 245); v2.7.2 gave them their 8 KiB
(`tests/documented_wram.rs`). A read that drives only some data bits,
like Sachen's 3-bit registers, reports the rest through `cpu_read_driven_mask`,
and the bus keeps its floating value on them.

**The Vs. System's own RAM (v3.8.0).** The cabinet's CPU board has 2 KiB at
`$6000-$7FFF`, mirrored, so every Vs. image has it, whatever its mapper. Until
v3.8.0 mappers 2, 67, 75, 151 and 206 read open bus there, and an MMC1 had the 8 KiB
of a home cartridge. Mapper 99 has it in its own model (`m099_vs_system.rs`). For the
others the bus answers (`SystemBus::vs_ram`): from the first 2 KiB of the board
model's RAM where it has any (the MMC1's 8 KiB), else from RAM of its own. The nesdev
wiki's "Vs. System" page:

- "In the DualSystem it can be swapped between CPUs; in the UniSystem it is either
  ignored or a special jumper "2A04" was installed to give dedicated access." No
  image says which of the two a UniSystem game expects, so RustyNES always gives it
  the RAM (BestEffort): a game that ignores it does not look. Mapper 99 gated it on
  `$4016` bit 1 before.
- **In a DualSystem one CPU has it at a time** (`T-VS-DUAL-RAM-OWNER`), by the main
  CPU's `$4016` bit 1: "When 1: the primary CPU has access and the secondary CPU
  sees open bus. When 0: the secondary CPU has access and the primary CPU sees open
  bus. The secondary CPU has no direct control over access." Until v3.8.0 both had
  it at all times. The RAM changes hands in the cycle after the write. The two
  consoles run in turns, a few cycles apart, so each access is judged by the level
  in its own cycle. A change main makes while a DMA holds the sub, or as main's
  frame ends, can reach the sub up to that stretch too late.
- "There's a holder for two AA batteries to provide battery backup for this RAM
  only." An image with the header's battery bit saves it. The save of an MMC1 image
  stays 8 KiB, so older files load and nothing in them is lost; only the first 2
  change.
- **Save states** carry it in a `VSR` section where it is the bus's own. A state
  from v3.7.6 or earlier has none, and the RAM starts at zero; the window was open
  bus there. Elsewhere the board's section holds it as before. A DualSystem state
  ends with main's last five bit-1 levels and their cycles; an older one takes the
  level its latch byte has always carried.

### Save-state versions

**Since v2.9.8 every mapper's `load_state` reads its current layout only**
(ADR 0042). Before then most boards that grew their blob kept reading the
older layouts: a lower version byte, or, where the version did not move, a
shorter length, loaded with the new fields at a default or the RAM left as it
was. All of those readers are gone. An older version byte is
`MapperError::UnsupportedVersion`, a short or long blob `MapperError::WrongLength`.
The boards that had them: MMC1, MMC3, MMC5, MMC2, MMC4, Color Dreams, Bandai
FCG, Namco 163, VRC2, VRC4, VRC6, VRC7, VRC1, mapper 34, FME-7, Namco 118, Vs.
System (layout 1), FK23C, COOLBOY, Sachen 9602, the MMC3 clones, mappers 156,
177 and 241, the mapper-15 and FW-01 multicarts, FDS and NSF (a v1 blob on an
expansion-audio NSF). Two layouts per board survive where both are current:
VRC7 writes v5 without `mapper-audio` and v6 with it (v3 and v4, from v3.7.6 and
earlier, load with their two swapped `$E000` flags put right), mapper 99 writes v2 with
the `DualSystem` shared RAM and v3 without, and an NSF writes v1 or v2 by its
expansion chips. Exceptions have been added since, each where a later
release appended state to a board's layout, so the older blob lacks only that
tail; it loads with the new fields at their power-on or reset values, and a
unit test pins each. In v3.7.4 the MMC3 core (`m004_mmc3.rs`) reads version 4
(v5 adds `c001_clocks`), MMC5 version 7, RAMBO-1 version 1 and FDS version 4
(v5 adds the watchdog state); mapper 116 (Somari) reads its v3.2.0 layout.
That list is not exhaustive: each board's rustdoc names the layouts its
`load_state` reads, and that is the authority (see also the MMC3 counter rule
and the FDS save-state note below). A `.rns` file from
v2.9.7 or earlier never reaches these readers: its container is refused at
the header.

## Behavior

### Banking pattern

Every mapper resolves a CPU/PPU address into a `(bank_index, offset)` pair on every access, then indexes into the cart-owned ROM/RAM. This is hot code — inline aggressively.

A board's CHR bank outputs drive the address lines of whatever chip sits on the CHR bus, so on a CHR-RAM image a PPU **write** resolves through the same banking as a PPU read. Until v3.3.0 seven boards read CHR-RAM banked and wrote it at `addr % len` (VRC2 and VRC4 on mappers 21-23 and 25, VRC6 on 24 and 26, Namco 163 on 19, FME-7 on 69, VRC1 on 75 and 151, and NINA-001 on 34 submapper 1), so a game could not read back the tiles it uploaded (`T-VRC4-CHRRAM-BANKING`, `EMULATION_EPOCH` 5). `crates/rustynes-mappers/tests/chr_ram_read_back.rs` holds every board to it: on every board and submapper that takes a CHR-RAM image, a byte written at a pattern-table address reads straight back at power-on, and after random register writes no write may change some other pattern byte while leaving its own unchanged. The boards whose pattern tables are not RAM at power-on are exempt by name: FFE mapper 6 submappers 4-7 and 12-15 and mapper 8 (write-protected) and TQROM (every bank on CHR-ROM).

### IRQ counter mechanisms (the four families)

1. **None** — NROM, UxROM, AxROM, MMC1, CNROM, MMC2/4, BNROM, GxROM, Color Dreams, CPROM. No IRQs.
2. **PPU A12 edge counter** — MMC3 (and clones, e.g., Namco 108 derivatives). Notify on every A12 transition; filter is *internal to the mapper*. Per `ref-docs/research-report.md` §MMC3, the filter requires A12 to remain low for 3 falling edges of M2 before the next rising edge counts.
3. **PPU scanline count** — MMC5. Detects scanlines from the PPU's reads, delivered by `Mapper::notify_ppu_read` (v3.5.0): three consecutive reads of one `$2000-$2FFF` address (a line's two dummy nametable reads and the next line's first nametable fetch), then the next read, the attribute fetch at PPU cycle 4, is the detection (`nesdev_wiki/MMC5.xhtml`, "Scanline Detection and Scanline IRQ"). The first detection of a frame (visible line 0) sets "in frame" and the counter to 0; each later one increments the counter, so visible line N reads N, and `$5203` = N raises the flag at line N, dot 4. "In frame" clears when three CPU cycles pass with no PPU read (early on line 240, or when rendering stops), on a `$2001` write with bits 3-4 clear, and on a `$FFFA` / `$FFFB` read (which also acknowledges the IRQ and resets the counter). With rendering off nothing is read, so nothing counts. **Changed in v3.5.0:** until then the counter ticked from `notify_scanline_start` at dot 0 of the pre-render line and of every visible line, rendering or not, so line N read N + 1 and a `$5203` = N IRQ rose at dot 0 of line N - 1, a whole line early (the MiSTer sibling's ledger 3.100; `EMULATION_EPOCH` 6). Where the page's prose, pseudocode and state diagram disagree, and what is not modelled, is in the rustdoc of `Mmc5` (`crates/rustynes-mappers/src/m005_mmc5.rs`, "Scanline detection").
4. **CPU cycle counter** — VRC2/4/6/7, Sunsoft FME-7, Namco 163, plus the BestEffort M2-counter pirate boards (NTDEC 2722 / mapper 40, Nitra / mapper 250). Tick on every CPU cycle (`notify_cpu_cycle`).

### Mirroring

Most mappers expose a register that selects horizontal, vertical, single-screen A, or single-screen B. For `$2000-$3EFF` the PPU asks `nametable_fetch` / `nametable_write` first, and when the board declines it uses its own 2 KiB of CIRAM at `nametable_address`, which applies the mirroring. It never calls `ppu_read` / `ppu_write` there. Four-screen mode requires extra cart-side VRAM (typically 2 KB) on top of the console's 2 KB, so a four-screen board either answers the two hooks itself (such as 30, 77, 111, 218, 262, 595, 682 and mode 1 of 512) or just reports `FourScreen`, and the bus adds the second 2 KiB for `$2800-$2FFF` (v3.8.0, next section).

<picture><source media="(prefers-color-scheme: dark)" srcset="images/mappers/nametables-dark.svg"><img src="images/mappers/nametables-light.svg" alt="Five 2 by 2 grids of the logical nametables $2000, $2400, $2800 and $2C00. Horizontal: page A, A, B, B. Vertical: A, B, A, B. Single-screen A: all A. Single-screen B: all B. Four screens: CIRAM pages A and B, then the first and second KiB of the four-screen RAM"></picture>

*Which 1 KiB page each logical nametable reaches, from `Mirroring::physical_bank`
(`crates/rustynes-mappers/src/cartridge.rs`) and, for four screens, the bus's
`four_screen_ram`. Drawn by `images/mappers/plots.py`.*

### Four-screen boards (v3.8.0)

From v1.0.0 to v3.7.6 a board that only reported `FourScreen` got two screens: the PPU's fallback has 2 KiB, so `$2800` was `$2000`. The MMC3 (TVROM, TR1ROM) and the Namco 118 (DRROM) kept four pages behind `ppu_read`, where the PPU never looks.

- **The RAM is the bus's** (`SystemBus::four_screen_ram`), the 2 KiB behind `$2800-$2FFF`. Rendering, `$2007` and the debugger go through it. TVROM disables the console's CIRAM and has 4 KiB of its own ("a 8 KB SRAM chip, but only 4 KB is actually used"); a game cannot tell the two apart. It is zero at power-on, like CIRAM here; what real RAM holds is not documented.
- **What asks for it,** in this order. A board that can answer the PPU itself (`Mapper::serves_nametables`: the MMC5, the Namco 163, the Sunsoft-4 and others) ignores an override to four screens. Elsewhere a per-game mirroring override decides next; the player may choose four screens on any such board, the game database on none (ADR 0031, addendum): four screens fit the RAM even in a running game, where the new tables start empty each time, and two screens hide the RAM of a machine that has it; CIRAM is not touched either way. Then the Vs. System, which "always provides 4 KiB of RAM for nametables, and all games always use 4-screen layout", whatever the mapper and the header say. Then the board, when it reports four screens: header bit 3 on most, except the MMC5, whose `$5105` decides, and the v3.8.0 boards with no such wiring. The VRC1 ignores `$9000` bit 0 when wired for four screens.
- **Mapper 88 with bit 3 is 154.** The bit meant "alternative nametables" before 154 had a number (`INES_Mapper_070` tells the same story of 152). The local image with that header shows its panel twice as 88 and once as 154. A mapper 70 image with the bit is left as it was: the local one needs vertical mirroring, not 152.
- **Save states** carry the RAM in an `NT4` section, written only by a machine that has it. A state without one is from v3.7.6 or earlier: each of the four tables gets the page it showed then, as the state's own override or board arrangement says, with the vertical layout standing in for four screens. States written by v3.7.6 for nine local images on mappers 2, 3, 4, 99 and 151 load with the picture they had, pixel for pixel. Refused, with a reason: a state with the section, on a machine without the RAM (the same game under a header without the bit); a mapper 88 or 154 image with header bit 3, whose state lacks the page the game had selected, and a mapper 75 cartridge with bit 3 after a `$9000` write.
- **Tests:** `four_screen_tests` in `crates/rustynes-core/src/bus.rs`. One builds every mapper number under a four-screen header; one crosses ten machines with every override, a new state, an older state and a power cycle.

**Per-game mirroring override (v1.1.0 beta.1, T-110-B4).** The bus carries an optional `nt_mirroring_override: Option<Mirroring>` (set via `Nes::set_mirroring_override`). When `Some`, the bus's `$2000-$3EFF` nametable translation uses it instead of the mapper's `nametable_address` — a load-time correction for ROMs with a wrong iNES mirroring flag, supplied by the frontend's CRC32-keyed game database (the `rustynes_frontend::game_db` module). It does **not** affect mapper-supplied VRAM (`nametable_fetch`, e.g. four-screen), is `None` by default (byte-identical; the core test suites never set it), and is persisted in the save-state. The database itself (its format, CRC keys and the load-time rules for when an entry may apply) is documented in the `rustynes-gamedb` crate docs (`crates/rustynes-gamedb/src/lib.rs`); the CHANGELOG has the rollout.

### Bus conflicts

Some early mappers (CNROM, AxROM, GxROM, Color Dreams) do not buffer writes to the bank-select range, so the value written collides with the value being *read* from PRG at the same address. Implementations should AND the written value with the PRG byte at that address (per NESdev wiki bus-conflict rules). Affects rare but real test cases.

Bus conflict behavior is board-specific. ASIC mappers usually disable PRG ROM
outputs during writes; many discrete mappers do not. NES 2.0 submappers can
distinguish some conflict-free homebrew or modified boards from original
conflict-prone boards. The mapper implementation should therefore decide
conflicts from mapper/submapper/board metadata, not only from mapper number.

### FDS medium model (Mapper 20, v2.2.0 "Capstone")

The Famicom Disk System RAM adapter (`crates/rustynes-mappers/src/fds.rs`) models
the disk **medium** as a synthesized byte-stream wire image, not just the raw
`.fds` payload:

- **Wire image**: each inserted side is expanded into the hardware wire format the
  RP2C33 controller scans — a lead-in gap (`$00` run), a `$80` start mark, the
  block bytes, and a **CRC-16/KERMIT** (reflected poly `0x8408`) per block, with
  inter-block gaps between them. Reads stream this wire image; the controller's
  gap-skip hides the gap + start mark from the CPU (first byte delivered is the
  block's first real byte).
- **Writing a block (v3.7.6).** A write goes to the wire image wherever the
  head is, as Brad Taylor's *FDS technical reference* describes the RP2C33:
  - **The gap.** In write mode with `$4025.D6` clear "a stream of 0's is written
    to the disk": the head moves and zeros land, with no transfer flag
    (`TransferState::WritingGap`). The motor must run and `$4025.D0` must be at
    "scan".
  - **The data.** Each byte from `$4024` also goes through the CRC register,
    which `$4025.D6` = 0 resets.
  - **The CRC.** While `$4025.D4` is set the controller sends the CRC register,
    low byte first, then zeros; `$4024` is ignored, even if it was written before
    D4 rose. The BIOS depends on that: `EndOfBlkWrite` writes `$4024` once more
    just before it sets D4. (v3.7.4 and v3.7.5 stored that extra byte;
    disk saves failed before them too, for want of the gap.)
  - **The gaps are as long as the ones the BIOS writes**, so a block it rewrites
    lands on the old one: 121 zero bytes between blocks (*FDS disk format*: 976
    bits, the start mark's byte included) and 4,902 before the first (408 ms).
    They were 100 and 200. A read that starts in a gap passes it at once, so
    only a transfer kept running through one sees the difference.
  - **A file can be appended**, up to the disk's end at 72,300 bytes: one scan
    "takes about 6 seconds" at 96.4 kHz (Brad Taylor). **BestEffort**, because
    the wiki gives "about 7 seconds" for "a complete cycle" and, elsewhere, only
    "more than 64KB". The longest of 40 retail sides needs 61,380.
  - **A save that could not be kept fails in the game's sight.** A block gets no
    CRC if the whole blocks on the disk, with it, would be more than the 65,500
    bytes of the `.fds` format (`Fds::store_byte`). Gaps, marks and CRCs are not
    in the file and do not count; blocks further on that are still whole do. Both
    ends raise "end of head" (`$4030.6`, `$4032.1`), which the BIOS reports as a
    full disk (errors 29 and 30).
  - **One write can still be refused after the BIOS called it good.** A file that
    grows over the start of the next one destroys it, as on a real disk. If the
    program does not write that file again too, the disk has a hole that a `.fds`
    image cannot show, and the last image stays.
  - **A disk change ends a write.** A disk put in while the motor runs takes no
    byte until the motor is stopped and started, which the BIOS does first
    (`WaitForRdy`). A program that writes on sees the end of the disk.
  - **The motor must run.** With it off in write mode the byte-transfer flag and
    its IRQ go on, as the wiki says, and nothing reaches the disk.
  - **A block is finished by the two bytes of its CRC** (`BlockWrite`), or by a
    CRC the program sends as data.
  - **The raw `.fds` side is read back from the wire** (`take_side`) after every
    written block, and when the motor stops or the side is taken out, not per
    byte: halfway through a write the medium has no valid block there. A write
    cut short therefore keeps the blocks finished before it. **Only a whole
    medium is taken**: every block complete with its CRC, in the documented order, side A with the
    `*NINTENDO-HVC*` signature without which the saved file would not load, with
    the files its count promises, and no write stopped inside a block. The packed
    side must also read back as exactly those blocks. Otherwise the last image
    stays, because one cut off at the damage would lose every file after it.
    Leftovers of a longer file under a shorter one are passed over.
    A refusal when the motor stops or the side comes out is recorded once for the
    host to log (`Nes::take_disk_save_refusal`; every host does since v3.8.2, the
    phones through `NesController::disk_save_refusal`). After a block it is not: a
    save passes through states that are not whole. A game closed with the motor
    still on never comes to either, so a host asks
    `Nes::take_last_disk_save_refusal` then (v3.8.2), which counts a write left half
    done. A session that begins (a movie, netplay) asks the same way, for it cuts
    such a write off. The report is no part of a save state, so a state that fails to load
    leaves it, and run-ahead carries it around the frames it takes back
    (`DiskRefusal`).
    A save file that is there and cannot be read (v3.8.2: no permission, an I/O
    error) is not taken for a missing one: the original disk boots, the host says
    so, and nothing is written over the file for that session, on every host. A
    damaged file was read, so the game's next write replaces it; every host copies
    it first, beside it, as `<file>.corrupt.bak` (then `.corrupt.2.bak`, up to nine,
    so that no copy is written over; the same bytes are kept once), and with no copy
    possible treats it as one that cannot be read (v3.8.2). So is a file far too large
    for a disk (over 16 MiB; 64 MiB on the desktop).
    A finished write marks the disk dirty again: a host that saved and cleared
    the mark halfway through has the image from before it.
  - **A side written with short gaps fits again.** The wire built from an image
    shortens its gaps in proportion when the usual ones would overrun the disk.
- **Continuous analog head-seek model** (opt-in, default-off — `set_analog_head_seek`):
  the belt-driven head's motor-restart rewind time is proportional to the
  distance it had travelled from the disk-start gap (a constant belt velocity,
  `HEAD_SEEK_BYTES_PER_CYCLE`, plus a fixed `HEAD_SEEK_SETTLE_CYCLES` settle),
  clamped to a cold `MOTOR_SPIN_UP_CYCLES` spin-up. This replaces the flat
  `HEAD_RESEEK_CYCLES` not-ready window with a position-dependent seek. **With the
  model disabled (the default) a non-writing `.fds` run is byte-identical** to
  prior releases; the model state round-trips the **v4** save-state tail.
- **The save state carries the wire (v3.7.6, FDS state version 6)** when it
  holds written bytes, in a region whose length never changes. v4 and v5 states
  load with the wire rebuilt and the head moved to the same place. Every
  position in a state is cut to the disk, and a wire longer than this disk's
  region is refused.
- **Synthetic write-verify oracle** (`medium_write_verify`): a BIOS-free walk of
  the wire image asserting every block's CRC-16 and gap/mark framing round-trips.
  This is the **CI-verifiable** half of the medium model; the real-BIOS write-CRC
  path needs a copyright FDS BIOS and is exercised only from a local, gitignored
  dump. See `docs/accuracy-ledger.md` for the CI-verifiable vs local-only split.

All FDS timing is deterministic cycle arithmetic (no wall-clock / analog jitter),
so the determinism contract and save-state round-trip hold.

**The save-state disk tail sizes itself with checked arithmetic (v2.9.2).** The
v3/v4 tail carries its own side count as a `u32`, and the loader validates the
blob's exact length as `count * 65500` plus the fixed fields. On a 64-bit host
that product cannot overflow, so a hostile count only fails the length check. On
the 32-bit targets RustyNES ships (`wasm32`, `armv7`, `i686`) it wrapped: a count
of `2^30` wraps the side region to zero bytes, so a crafted blob with no side
data passed the check and the restore loop sliced past its end, a panic in every
profile (core audit v2.9.2 AUD-01). The product and sum are now checked and a
count that overflows `usize` is rejected; no separate cap is needed, because a
count that fits must still match the blob's own length exactly. Pinned by
`fds::tests::load_state_rejects_a_side_count_whose_length_wraps_on_32_bit`,
which is red only when the mapper tests run on a 32-bit target — the host suite
and the host-run `save_state` fuzz target could not see this.

### FDS registers and audio against hardware (v3.7.6)

`T-FDS-WIKI-DIVERGENCE`. Each item names what settles it; the pages and their
revisions are in `docs/accuracy-ledger.md`, "The FDS batch".

- **Write-only addresses read open bus.** The device answers reads at
  `$4030-$4033`, `$4040-$407F` and `$4090-$4097` only.
- **`$4030.D3` is `$4025.D3`**, the nametable arrangement.
- **`$4023.D0` = 0 holds `$4025` at `$06` and `$4026` at `$7F`**: the motor stops
  and the arrangement bit clears. `$4024-$4026` ignore writes until D0 is set,
  and keep those values then.
- **The volume gain reaches the output at wave position 0** (`vol_out`), except
  that writing a gain of 0 mutes at once.
- **The master volume is an exact 2/3, 2/4 or 2/5**, with no rounding to a DAC
  step first.
- **`$4087.6` steps the mod table every CPU cycle**, with or without a mod pitch.
- **`$4089.7` holds the wave's sample** (`wave_out_latch`): the position moves on
  underneath. A halted wave's sample is held as well. The volume gain and the
  master volume still apply to it.
- **`$4040-$407F` read with bits 7-6 = 01**, the open bus; so do bits 7-3 of
  `$4032` (`$42` with a disk in and the motor off).
- **`$4030.D4` is the CRC register being non-zero.** A block that ends in its own
  CRC leaves 0. The register is live, so the bit is set inside a block too.
- **The sound unit's test registers are live**: `$4091` (wave accumulator),
  `$4093` (mod accumulator), `$4094` (counter times gain) and `$4095` (the next
  step of the mod counter). **BestEffort**: `$4094` shows the finished product,
  not the multiplier at work, and the unknown upper bits of `$4095` read 0.
- **`$4023.D1` = 0 resets the channel** (`FdsAudio::set_enabled`): silent, with
  the volume gain, the wave position and the mod counter forced to 0. The other
  sound registers still take writes. **BestEffort**: hardware lets a note
  survive a pause of up to about 1/20 s; here the volume is always lost.

### FDS DRAM-refresh watchdog (v3.7.4, ACC-05)

The 2C33 refreshes its DRAM rows on CPU cycles that do not access PRG-RAM, and a
watchdog raises an IRQ when too few such cycles happen. `fds.rs` models it from
the `NESdev` Wiki text only (*Family Computer Disk System* and
*User:TakuikaNinja/FDS Registers*, "DRAM Refresh Watchdog" and "Disk I/O
reset"):

- **Refresh counter**, 7 bits: held at 0 while `$4023.D0 = 0`; otherwise
  increments on every CPU cycle whose access is outside PRG-RAM (`$6000-$DFFF`)
  and pauses on cycles that access PRG-RAM. Internal RAM, PPU and APU
  registers, the FDS registers and the BIOS all count as refresh cycles.
- **Timer**, 12 bits: held at 4095 while `$4023.D0 = 0`; reloads with 3245 when
  the refresh counter overflows (127 -> 0), otherwise decrements every cycle.
- **IRQ**: an underflow (0 -> `$FFF`) with `$4023.D7 = 1` sets `$4030.D1` and
  asserts `/IRQ`. Both counters keep running while it is asserted.
- **Acknowledge**: clearing `$4023.D7` (counters untouched, further IRQs
  disabled); reading `$4030` (every FDS IRQ except the byte-transfer flag);
  clearing `$4023.D0` (disables the source and resets the counters).
- **Not modelled**: the analog DRAM decay when a program ignores the watchdog.
  It varies between RAM adapters and DRAM parts; PRG-RAM keeps its contents.

**Where the classification comes from.** The 2C33 decodes its own address
range, so the device marks a PRG-RAM cycle in its own `cpu_read` / `cpu_write`
(`cpu_peek` does not, a debugger read is not a bus cycle; since v3.7.4 a peek of
`$4030` or `$4031` also acknowledges nothing) and no `SystemBus`
change was needed: every access that never reaches the cartridge is a refresh
cycle by construction, and non-FDS boards run the unchanged path. Because the
bus calls `notify_cpu_cycle` at the start of a cycle, before its access, the
watchdog step consumes the previous cycle's classification: the watchdog runs
one CPU cycle behind the access stream, uniformly. No documented test resolves
the IRQ edge to one cycle.

**A peek is not a read.** `cpu_peek` is what the debugger, the disassembler and an
HD pack's watched memory look through, some of them every frame. A board whose reads
do something answers it without doing it: mapper 19 (`$4800` steps the sound
address), 303 (`$4030`), 234 (its two latches), an
NSF with a Namco 163, and the FFE boards. `peek_changes_nothing.rs` asks every board
(v3.8.3).

**Save state.** Version 5 of the FDS blob added a 4-byte watchdog tail (v6, the
wire tail, is above). A v4 blob still loads, with the watchdog counters initialised to their reset values (they
run from the next cycle if `$4023.D0` was set) and `$4023.D7` clear, so no
watchdog IRQ until the program next writes `$4023` (the BIOS writes `$83` on
reset). Values wider than 7 / 12 bits, or unknown flag bits, are refused
before anything is restored; cross-field combinations are not checked.

A `$4023` write can only clear IRQ sources, so it may lower `/IRQ` but never
raise it: the line is recomputed only while it is up. Before v3.7.4 a `$4023`
write with D0 = 0 recomputed it unconditionally, which could re-assert a
byte-transfer IRQ the CPU had already taken.

Pinned by the `fds::tests::watchdog_*` tests, each with a mutant that reverts
its rule, and by
`fds_4030d1_addr_with_real_bios`, which asserts that TakuikaNinja's probe
prints real PRG-RAM return addresses instead of `XXXX`.

## Rules of the boards' pages, epoch 16 (v3.8.3)

Each has a test in `crates/rustynes-mappers/tests/board_rules_v3_8_3.rs`.

- **Images between two powers of two.** The bank numbers of the MMC3, UxROM, CNROM and
  mapper 185 go through address lines, behind which such an image is several chips
  (`mirror_bank`). With `& (banks - 1)` some of its banks had no number: of 20 banks,
  4 to 15.
- **The VRC6's `$B003`** is followed whole: the three pattern layouts, the nametable
  registers and A10 rules of its 16 values, nametables from CHR-ROM, and bit 7, without
  which nothing drives `$6000-$7FFF`. The three licensed games use mode 0 alone, and
  enable the RAM they have. How the register starts is not documented: here mode 0, the
  header's mirroring, no RAM.
- **The Namco 163's `$F800`** protects its work RAM: writable only while the upper nybble
  is 4, less the 2 KiB windows whose bit in the lower one is set. It starts writable, by
  assumption. The same byte is the sound RAM's address.
- **The MMC3's `$A001` bit 7** clear, a read of `$6000-$7FFF` is open bus and not 0.
- **No RAM means none.** An NES 2.0 header that states no PRG-RAM and has no battery bit
  builds an MMC1 or VRC4 without any. A header the game database promotes to NES 2.0
  states what iNES 1.0 implied, so no game loses its RAM by it.
- **CHR-RAM of mappers 176 and 268** is behind the bank registers, all of it (256 KiB, or
  what an NES 2.0 header states). Only its first 8 KiB could be reached.
- **UNIF:** `MIRR` 3 is one screen, not four; the multicarts of mappers 12, 37, 45, 47,
  114, 121, 182, 197 and 215 are not given RAM where they have a register or nothing;
  `TKSROM` is mapper 118, and `NINA-001` and `-002`, also as `AVE-NINA-01` and `-02`,
  submapper 1 of mapper 34.
- **The MMC5's CHR bank registers** (`$5120-$512B`) are ten bits wide and put together
  at the write, by the CHR mode then active ("When writing to these registers, all 10 bits
  are written. The [...] source of the bits depends on the active CHR mode"). A later
  `$5101` finds them as they are; it used to give the written byte another size. The page
  has "?" for the bits below the larger banks: they are 0 here (`BestEffort`), and show
  only after a change to a mode of smaller banks. Save state v10; v7 to v9 load as if their
  banks had been written in the mode they are in.
- **The Namco 163's `$5800` bit 7** is the IRQ enable when written and pin 22 of the chip
  when read, which "all commercial boards" have on GND: it reads 0. It read back the
  enable from v2.9.8 to v3.8.2 (`docs/accuracy-ledger.md`).
- **The Namco 163's interrupt** is acknowledged by a write to `$5000-$5FFF`, "but not reads
  from these registers"; a read did too (`docs/accuracy-ledger.md`).
- **The two RAM chips of an MMC1 SOROM or SZROM** are told apart: the battery is on the
  second. See "MMC1 boards with two RAM chips" below.

## Mapper coverage matrix (Phase 4 status)

Sorted by number of commercial titles using each mapper.

| iNES | Submapper | Name | Phase | Audio | IRQ | Status | Notes |
|------|-----------|------|-------|-------|-----|--------|-------|
| 0 | — | NROM | 1 | — | — | landed (Phase 1) | 247 titles. Trivial; no banking. |
| 1 | 1-5 | MMC1 (SUROM, SXROM, etc.) | 2 | — | — | landed (Phase 2) | Serial 5-write protocol; consecutive-write bug. On boards with at most 8 KiB of CHR (v2.7.2, from `nesdev_wiki/MMC1.xhtml`), the CHR bank register's bit 4 selects the 256 KiB PRG half for the whole window, fixed bank included (SUROM / SXROM), and bits 3-2 select the 8 KiB PRG-RAM bank (SOROM: bit 3; SXROM: bit 3 = A14, bit 2 = A13). In 4 KiB CHR mode the driving register is the one the last CHR fetch selected. SNROM's bit-4 RAM enable applies only to <= 256 KiB PRG with <= 8 KiB RAM. holy_mapperel `M1_P512K_CR8K_S8K` / `_S32K` pass `0000`. SZROM (16 to 64 KiB of CHR, 16 KiB of RAM): bit 4 is the RAM bank (v3.8.3). Boards with two RAM chips save the second ("MMC1 boards with two RAM chips"). |
| 2 | 0-2 | UxROM | 2 | — | — | landed (Phase 2) | UNROM, UOROM, etc. CHR-RAM only. Bus conflicts with submapper 2 (v3.8.3). |
| 3 | 0-2 | CNROM | 2 | — | — | landed (Phase 2) | Bus conflicts, unless submapper 1 says there are none (v3.8.3). |
| 4 | 0-4 | MMC3 (and MMC6, sub 1) | 4 | — | A12 | landed (Phase 4 / S1) | Sharp vs NEC IRQ revision; default Sharp. v3.1.0: `Nes::set_mmc3_revision_override` selects the alternate (NEC) revision for any mapper-4 ROM, and its `$C001` reload to 0 now asserts as documented, so `mmc3_test_2/6-MMC3_alt` passes under it. The IRQ line is raised at the first per-cycle hook after the A12 rise (v2.9.9, pitfall 2). `mmc3_test/5-MMC3` and `mmc3_test_2/5-MMC3` pass; both `4-scanline_timing` ROMs pass all 13 sub-tests since T-MMC3-BG-A12, a PPU change (`docs/ppu-2c02.md` pitfall 4); they failed at sub-test 9 from v2.9.9. **The `$C001` double write (v3.7.4, AO-3), BestEffort (MD-8):** a `$C001` write exactly one counter clock after an ordinary `$C001` write (the clock that performed its reload) takes no reload request and ORs the counter with `$80` on the Sharp revision and `$FF` on the NEC one (forum t=26832: C001TEST, `$C000=$28`, gives `$A8` on Sharp MMC3B and MMC3C and `$FF` on NEC MMC3B and MMC3C; *Astyanax*, NEC, misses its status-bar IRQ at every level intro). Zero or two-plus clocks between the writes is an ordinary reload, and so is a write one clock after a quirked write (`$C001`, clock, `$C001`, clock, `$C001` quirks once; unmeasured, chosen in review of #713). Untested chips, not modelled: the **Sharp MMC3A** (ORs `$80`, but no IRQ on an automatic reload to 0), the **NEC MMC3C** beyond C001TEST, and the **MMC6B** (never measured; MMC6 follows the selected revision); the NEC MMC3A measured `$F8` (OR `$F0` or `$F8`) and is modelled as `$FF`. The `mmc3_test`, `mmc3_test_2` and `mmc3_irq_tests` ROMs give the same status and frames under both revisions with and without the quirk. |
| 5 | — | MMC5 | 4 | yes (landed) | scanline + PCM | v0+v1 landed (Phase 4 / S4) | Banking + scanline IRQ + ExRAM modes 10/11 + multiplier (v0). Fill mode (`$5106`/`$5107`), dual sprite/BG CHR registers used for sprite tile fetches, ExGrafix per-tile attribute + CHR override (mode 01) (v1). Vertical split-screen (`$5200-$5202`) via `bg_split_state` (Castlevania III J status bar) and the MMC5 audio extension (two pulse + raw PCM, `$5000-$5015`, behind the default-on `mapper-audio` feature) landed. Audio frame clock (v3.7.4, AO-1): the envelope and length counter both tick on the chip's own M2/7424 divider (about 241 Hz, from die images; phase 0 at power-on, MD-9; a console RESET leaves it running), never on the 2A03 frame sequencer, so the length runs twice as fast as the APU's and ignores `$4017`; save-state v8 carries the divider and still loads v7 (v9, v3.7.4 wave 5, adds the MMC5A timer). Optional MMC5A revision (v3.7.4, AO-12; default the letterless MMC5): `$5010` bit 0 and the `$5209` / `$520A` timer, see "v3.7.4 wave 5". PCM (v3.7.4, AO-2): `$5011` is 8 bits; a `$00` DAC input leaves the DAC and trips the PCM IRQ, any other clears it; read mode feeds the DAC from CPU reads of `$8000-$BFFF` instead of silencing it; `$5010` reads bit 7 = trip AND enable and acknowledges; the PCM IRQ shares the cartridge /IRQ line with the scanline IRQ and its trip is in the v8 tail. Read mode is probed against HeeminTV's `mmc5_pcmread_test` by `crates/rustynes-test-harness/tests/mmc5_pcmread.rs` (local only: the ROM states no licence and stays gitignored, so the test skips without it): every DAC change follows the sample, the trip rises at each `$00`, and playback restarts after the program's rewind. PRG-RAM banking (v2.7.2, `nesdev_wiki/MMC5.xhtml` §"PRG-RAM configurations"): `$5113` and RAM-mode `$5114-$5116` page the RAM by the bank value's low three bits over the wiki's 64 KiB "compatible superset for all games", because PRG-RAM sizes in headers are unreliable (*L'Empereur*'s NES 2.0 dump under-declares its ETROM board); a 16 KiB window takes A13 from the CPU. `sram()` is the battery-backed part of the header's declared RAM: all of it, except ETROM's 16 KiB, where only the first chip is saved. |
| 7 | 0-2 | AxROM | 2 | — | — | landed (Phase 2) | Single-screen mirroring control. Bus conflicts with submapper 2 (v3.8.3). |
| 9 | — | MMC2 | 4 | — | — | landed (Phase 4 / S2) | Punch-Out; latched CHR per fetch ($FD/$FE). |
| 10 | — | MMC4 | 4 | — | — | landed (Phase 4 / S2) | Like MMC2 with full PRG banking. |
| 11 | 0-2 | Color Dreams | 4 | — | — | landed (Phase 4 / S2) | Unlicensed; bus conflict. Submapper 1 (NES 2.0, v3.8.3) has none: "circuit board disables PRG-ROM when the CPU is writing", as on some prototypes. The page would give an image without a submapper none either, "for safety", and says as well that "all commercially-released games are subject to bus conflicts". Such images keep them here. |
| 13 | — | CPROM | 4 | — | — | landed (Phase 4 / S2) | Videomation. |
| 19 | — | Namco 163 | 4 | yes (landed) | CPU | banking+IRQ+audio landed (Phase 4 / S3 + Track C2 / Phase 2.2) | Mappy-Land, King of Kings, Final Lap, Rolling Thunder, Megami Tensei II.  1-8 wavetable channels playing 4-bit wavetables from 128 B mapper-internal sound RAM.  Address-port at `$F800-$FFFF` (bit 7 = auto-increment, bits 6-0 = 7-bit RAM address) + data-port at `$4800-$4FFF`; per-channel registers at the top of internal RAM (channel 8 at `$78-$7F`, channel 1 at `$40-$47`); 18-bit frequency + 24-bit phase + 6-bit wave-length + nibble-addressed wave start address + 4-bit volume per channel; `$E000` bit 6 = audio-disable.  Gated behind the `mapper-audio` cargo feature. Nametables and CIRAM-as-CHR (v2.7.2, `nesdev_wiki/INES_Mapper_019.xhtml`): `$C000/$C800/$D000/$D800` select each nametable quadrant (`< $E0` a read-only 1 KiB CHR-ROM page, `>= $E0` CIRAM A/B by the low bit), powering on as the header's layout; CHR values `>= $E0` map CIRAM as CHR-RAM unless `$E800` bit 6 (`$0000-$0FFF`) or bit 7 (`$1000-$1FFF`) disables it. Save state v3 carries the `$E800` bits; an older blob loads as both halves disabled, the pre-v2.7.2 behaviour. IRQ: a 15-bit up-counter at `$5000` (low) / `$5800` (`EHHH HHHH`, bit 7 = enable), clocked every CPU cycle while enabled, firing and stopping at `$7FFF`; a `$5800` write with bit 7 clear disables it, and the enable reads back in bit 7 (v2.9.8 -- before then every `$5800` write enabled the counter, which broke *Megami Tensei II*'s raster bands). |
| 21 | 1, 2 | VRC4a / VRC4c | 4 | — | CPU | landed (Phase 4 / S3) | Konami; Wai Wai World. The `$9000` group is decoded by chip register from v3.7.4 (see below the table). |
| 22 | — | VRC2a | 4 | — | — | landed (Phase 4 / S3) | Konami. `$6000-$6FFF` is the 1-bit latch unless the header declares PRG-RAM (v3.7.4; see "v3.7.4 corrections" below). |
| 23 | 1-3 | VRC4e / VRC4f / VRC2b | 4 | — | CPU | landed (Phase 4 / S3) | Konami. Submapper 3 (VRC2b) is built as the VRC2 from v3.2.0: no IRQ, and H/V mirroring only (the VRC2 ignores bit 1). |
| 24 | — | VRC6a | 4 | yes (landed) | CPU | banking+IRQ+audio landed (Phase 4 / S3 + Track C2) | Akumajou Densetsu.  3 extra audio channels (2 pulse + 1 sawtooth) gated behind the `mapper-audio` cargo feature.  **Power-on CHR = identity (ASSUMPTION, v2.9.8):** the eight 1 KiB CHR registers (`$D000-$E003`) start at 0-7. NESdev documents no VRC6 power-on state; *Pulsewave Invite* (PD) never writes them and draws its postcard only under this layout (all-zero, the old value, scattered its tiles). The other ten staged mapper 24/26 dumps boot to byte-identical frames either way. Power-on only: `Mapper::reset` keeps the registers, as a soft reset does on almost every board. PRG registers still start at 0 (no documentation or evidence for another value). Applies to mapper 26 as well. |
| 25 | 1-3 | VRC4b / VRC4d / VRC2c | 4 | — | CPU | landed (Phase 4 / S3) | Konami. Submapper 3 (VRC2c) is built as the VRC2 from v3.2.0, as for mapper 23. |
| 26 | — | VRC6b | 4 | yes (landed) | CPU | banking+IRQ+audio landed (Phase 4 / S3 + Track C2) | Madara, Esper Dream 2.  Same channels as VRC6a; A0/A1 swap.  Same identity power-on CHR assumption as mapper 24. |
| 34 | 0-2 | BNROM / NINA-001 | 4 | — | — | landed (Phase 4 / S2) | Submapper 1 selects NINA-001. Submapper 2 (BNROM) models the board's AND-type bus conflicts (v3.7.4). |
| 66 | — | GxROM | 2 | — | — | landed (Phase 2) | Bus conflict. |
| 69 | — | Sunsoft FME-7 | 4 | yes (5B, landed) | CPU | banking+IRQ+audio landed (Phase 4 / S3 + Track C2 / Phase 2.1) | Gimmick!  Sunsoft 5B = YM2149F clone: 3 squares + 32-step envelope generator + 17-bit LFSR noise.  Two-write protocol via `$C000-$DFFF` (address latch) and `$E000-$FFFF` (data); audio gated behind the `mapper-audio` cargo feature. |
| 71 | 0, 1 | Camerica BF9093 / BF9097 | 4 | — | — | landed (Phase 4 / S2) | Codemasters titles. The bank select answers only at `$C000-$FFFF` (from v3.3.0, `T-MAPPER71-DECODE`; it took `$8000-$BFFF` too before, which neither the NESdev page nor Kevin Horton's Camerica notes allow). Submapper 1 (*Fire Hawk*, BF9097) has the single-screen register at `$8000-$9FFF` from power-on; from v3.2.0 submapper 0 (every iNES 1.0 image) keeps its header mirroring until the first `$9000-$9FFF` write, then switches to it, per the NESdev page's compatibility advice (only *Fire Hawk* writes there). Other submappers ignore it. |
| 75 | — | VRC1 | 4 | — | — | landed (Phase 4 / S2) | Konami. |
| 85 | — | VRC7 | 5 | yes (FM, landed) | CPU | banking+IRQ+**OPLL FM audio landed** | Lagrange Point (JP). Banking + CPU-cycle IRQ identical to VRC6's. OPLL FM via the `emu2413` port (`crates/rustynes-apu/src/opll.rs`, MIT; ADR-0006 supersedes ADR-0004). `$E000` is `RS.. ..MM`: bit 7 enables the WRAM (clear: writes are ignored and reads are open bus, BestEffort for the reads, from `VRC7_pinout`'s single "PRG RAM /CE"), bit 6 silences the sound, clears its registers and ignores writes to `$9010` / `$9030` while set. **Up to v3.7.6 the two bits were the wrong way round**, so this game, which keeps `$E000` at `$80`, had no FM sound in any release before v3.8.0. |

### First long-tail batch (14 families, 25 → 39)

Spec-implemented from the nesdev wiki with register/IRQ/nametable unit tests +
boot-smoke (no redistributable behavioral fixtures exist for these boards,
except mapper 64, which since v3.7.4 is gated by six MIT hardware test ROMs:
see its row).

| iNES | Submapper | Name | Audio | IRQ | Notes |
|------|-----------|------|-------|-----|-------|
| 16 / 159 | 0,4,5 | Bandai FCG | — | CPU | DBZ, Famicom Jump II. +minimal I2C EEPROM (24C02/24C01); `$800D` bit 7 (read direction) releases SDA (v3.7.4). An NES 2.0 submapper-5 header with no PRG-NVRAM and no battery bit builds the board without the EEPROM (v3.8.0). The Datach is mapper 157 (v3.2.0, below). |
| 18 | — | Jaleco SS88006 | — (ADPCM decoded-not-emulated) | CPU | Goemon Gaiden, Doropie. Nibble-paired banking; selectable-width IRQ. |
| 64 | — | Tengen RAMBO-1 | — | A12 + CPU | Klax, Skull & Crossbones, Shinobi, Hard Drivin'. **Gated by the teaguecl hardware suite** (`tests/roms/rambo1/`, MIT, 65 of 65, v3.7.4), modelled from its measured findings: every IRQ event at an M2 fall; a 16-fall A12 filter, which a `$C001` written while it is full moves to a swallow state, so the next pulse is swallowed (first interrupt at pulse L+2; L+1 when the filter was not full); /IRQ one fall after the clocking fall, enable tested there; latch 0 expires once per `$C001` (refuting v2.9.8's "every clock"); CPU mode first expiry 4(L+1)+2, early by 4 after an A12-to-CPU switch with the filter low; no "+1 reload kick"; 5-bit PRG with `$E000` = `$1F`; the chip's power-on state (PRG `$1F`, K = 1, index F with P = 1, vertical, latch `$FF`, /IRQ asserted). `m064_rambo1.rs` module docs list the findings. |
| 65 | — | Irem H3001 | — | CPU | Daiku no Gen-san, Spartan X 2. 16-bit reload-latch down-counter. |
| 67 | — | Sunsoft-3 | — | CPU | Fantasy Zone 2. 16-bit write-twice-latch IRQ. |
| 68 | — | Sunsoft-4 | — | — | After Burner, Maharaja. CHR-ROM-as-nametable. |
| 70 | — | Bandai discrete | — | — | Kamen Rider Club, Family Trainer. UxROM-like. |
| 73 | — | Konami VRC3 | — | CPU | Salamander. Simplest VRC; 8K CHR-RAM. |
| 78 | 1,3 | Holy Diver / Cosmo Carrier | — | — | Submapper-selected mirroring: 3 = Holy Diver (H/V), 1 = Cosmo Carrier (1scA/1scB). Without one (iNES 1.0, or NES 2.0 submapper 0) the header's alternative-nametables bit decides, per `INES_Mapper_078`: set = Holy Diver, clear = Cosmo Carrier (v2.9.8; it was always Holy Diver). The GoodNES *Uchuusen - Cosmo Carrier (J) [!]* sets the bit, so its header names Holy Diver and it stalls on a blue screen; the NES 2.0 image of the same PRG/CHR (submapper 1) plays. |
| 88 / 206 | — | Namco 118 / DxROM | — | — | Dragon Spirit, Quinty, Family Circuit. MMC3 banking subset. |
| 118 | — | TxSROM / TLSROM | — | A12 | Armadillo, NES Play Action Football. MMC3 + per-slot NT mirroring. |
| 119 | — | TQROM | — | A12 | Pin\*Bot, High Speed. MMC3 + mixed CHR (64K CHR-ROM + 8K CHR-RAM; bank bit 6 = RAM select). |
| 210 | 1,2 | Namco 175 / 340 | — | — | Famista variants. Submapper-split banking/mirroring; no IRQ. |

### Second long-tail batch (4 families, 39 → 43)

Spec-implemented from the nesdev wiki with register/bank unit tests. Mapper 99
is the headline: it is the robust, mapper-driven Vs. System signal (no licensed
home game uses it), so detecting it forces `ConsoleType::VsSystem` + the 2C03
RGB PPU at parse time — finally enabling in-game RGB-PPU verification of the
RGB device.

| iNES | Submapper | Name | Audio | IRQ | Notes |
|------|-----------|------|-------|-----|-------|
| 33 | — | Taito TC0190 / TC0350 | — | — | Don Doko Don, Power Blazer. 2x8K PRG + 2x2K + 4x1K CHR; software mirroring. (mapper 48 = TC0690, the +A12-IRQ variant.) |
| 93 | — | Sunsoft-3R | — | — | Shanghai, Fantasy Zone. UxROM-like: PRG bits 4-6 + CHR-RAM-enable bit 0; 8K CHR-RAM. |
| 99 | — | **Nintendo Vs. System** | — | — | **Vs. Excitebike, Vs. Clu Clu Land.** Fixed PRG (8/16/32K) + 8K CHR bank from `$4016` bit 2. On a 40 KiB image (48 in iNES, whose last 8 are padding) the same bit puts the fifth 8 KiB bank at `$8000-$9FFF` (v3.8.0; nesdev "Vs. System" and "INES Mapper 099"). With 8 KiB of CHR the second socket is empty, so bit 2 set gives open bus, read as the low address byte (v3.8.0; the value is BestEffort). Fewer than four PRG banks still mirror: the page says an empty socket floats there too, but not which sockets such an image fills. A DualSystem image of 16 KiB CHR shares its tiles between both screens. Forces Vs. System + 2C03 RGB PPU (mapper-driven, immune to the byte-7 trap). A UniSystem cart also has the board's 2 KiB RAM at `$6000-$7FFF` (mirrored; v2.9.8), always since v3.8.0 ("The Vs. System's own RAM" above); save-state layout v3. *Vs. Super Mario Bros.* keeps its state there and never left its first frame without it. A DualSystem's two CPUs share it by `$4016` bit 1. The circulating `VS Super Mario Bros.nes` dump is headed mapper 3 with no Vs. flag, so it runs as CNROM and still cannot boot: its code banks CHR through `$4016` bit 2 and writes the `$4020` coin counter, so its board is mapper 99 (recorded, not forced). |
| 152 | — | Bandai 74161/161 (1-screen) | — | — | Arkanoid II, Pocket Zaurus. UxROM-like (PRG bits 4-6, CHR bits 0-3) + bit-7 software 1-screen select. |

### Third long-tail batch (5 families, 43 → 48)

Five more spec-implemented licensed boards (nesdev wiki), each with register/bank
unit tests and a commercial-ROM visual survey via `coverage_smoke`. Mapper 48 is
the headline of the batch: an MMC3-style A12 scanline IRQ grafted onto the
TC0190 banking shape.

| iNES | Submapper | Name | Audio | IRQ | Notes |
|------|-----------|------|-------|-----|-------|
| 32 | 1 = Major League | Irem G-101 | — | — | Image Fight, Major League, Kaiketsu Yancha Maru 2, Magical Pop's. 2x8K PRG with a `$9000` swap-mode bit + 8x1K CHR + software H/V mirroring. Submapper 1 (Major League) hard-wires single-screen A and ignores the `$9000` mirroring bit. |
| 48 | — | Taito TC0690 | — | **A12 scanline** | Don Doko Don 2, Flintstones 2, Jetsons, Bakushou!! Jinsei Gekijou 3. TC0190 banking + an MMC3-style A12 IRQ (`$C000` latch = `value ^ 0xFF`, `$C001` reload, `$C002`/`$C003` enable/disable) + `$E000` bit-6 mirroring. The TC0690 has a 1-CPU-cycle IRQ-assert delay vs MMC3 that is **not** modelled exactly (the MMC3 A12 counter is used as-is — close enough for every licensed game). |
| 87 | — | Jaleco/Konami CNROM-style | — | — | Argus, Choplifter, The Goonies, City Connection. Fixed PRG + one bit-swapped 8K CHR-bank register in the `$6000-$7FFF` window: `bank = ((v >> 1) & 1) \| ((v << 1) & 2)`. |
| 89 | — | Sunsoft-2 (Sunsoft-3 board) | — | — | Tenka no Goikenban: Mito Koumon. One `$8000-$FFFF` register: PRG bits 4-6, CHR `((v>>3)&1)<<3 \| (v&7)` (bit 3 = A16), bit 7 = one-screen A/B select; last 16K PRG fixed. Note: **Mito Koumon (the only iNES mapper-89 dump on hand) renders blank** — see `docs/compatibility.md`. |
| 184 | — | Sunsoft-1 | — | — | Atlantis no Nazo, The Wing of Madoola, Kid Niki. Fixed PRG + two 4K CHR banks from one `$6000-$7FFF` register: bits 0-2 @ `$0000`, bits 4-6 @ `$1000` with the MSB forced, so banks 4-7 (v3.7.4). |

### Fourth long-tail batch — Taito X1 + arcade RGB (3 families, 48 → 51)

Three more spec-implemented licensed boards (nesdev wiki), each with register/bank
unit tests and a commercial-ROM visual survey via `coverage_smoke`. This batch
pairs with the **clean-byte arcade detection** in `rustynes-mappers::parse` (see
`docs/compatibility.md` §PlayChoice-10): a clean iNES-1.0 dump whose byte 7 is
**exactly** `0x01` (Vs.) or `0x02` (PC10) is routed through the 2C03 RGB PPU, and
mapper 151 joins mapper 99 as a mapper-driven Vs. signal.

| iNES | Submapper | Name | Audio | IRQ | Notes |
|------|-----------|------|-------|-----|-------|
| 80 | — | Taito X1-005 | — | — | Kyonshiizu 2, Kyoto Ryuu no Tera Satsujin Jiken. A `$7EF0-$7EFF` register window, which answers at `$7E70-$7E7F` too because the chip ignores CPU A7 (v3.8.3; `Taito_X1_005`): two 2K CHR banks (`value & 0xFE`, each driving a pair of adjacent 1K slots) + four 1K CHR banks, **three** switchable 8K PRG banks (`$7EFA`→`$8000`, `$7EFC`→`$A000`, `$7EFE`→`$C000`; only `$E000` is fixed to the last bank), `$7EF6` bit-0 mirroring (0 = Horizontal, 1 = Vertical; not mirrored at `$7EF7`, v3.8.3), plus an on-cart 128-byte battery RAM at `$7F00-$7FFF` enabled only after writing `$A3` to **both** `$7EF8` and `$7EF9`. No IRQ. Kyonshiizu 2 renders its title screen (visually verified) — the earlier blank boot was a missing `$7EFE` `$C000` PRG register that stranded the reset bank (also: the `$7EF6` polarity was inverted). |
| 82 | — | Taito X1-017 | — | (decoded, unused) | Kyuukyoku Harikiri Koushien / Stadium III. Like the X1-005 plus a **CHR A12-inversion mode bit** (`$7EF6` bit 1 swaps the 2K/1K CHR halves between `$0000-$0FFF` and `$1000-$1FFF` — the non-linear X1-017 quirk), **value-shifted** registers (2K CHR banks `value >> 1`; PRG banks `$7EFA-$7EFC` `value >> 2`; the page says 82's reading cannot address more than 128 KiB on hardware, but the model applies `value >> 2` unmasked, so on a larger 82 image bits 7-6 reach further banks), and three independently-protected 8K PRG-RAM sub-regions (`$7EF7`=`$CA`, `$7EF8`=`$69`, `$7EF9`=`$84`). The IRQ surface (`$7EFD-$7EFF`) is decoded but never clocked (the licensed games do not use it). `$7EF6` bit 0: 0 = Horizontal, 1 = Vertical. NES 2.0 mapper 552 is the same chip with the PRG bank bits in wired order (v3.7.4; see the wave 2A section). |
| 151 | — | **Konami VS (VRC1 on Vs.)** | — | — | **Vs. Gradius, Vs. The Goonies.** Konami VRC1 silicon (banking byte-identical to mapper 75: three 8K PRG banks `$8000`/`$A000`/`$C000` + fixed last; two 4K CHR windows with `$9000`-driven MSB bits; `$9000` bit 0 = H/V) on a Vs. board. Like mapper 99 it forces `ConsoleType::VsSystem` + the 2C03 RGB PPU (mapper-driven, immune to the byte-7 trap). Verified in-game via Vs. Gradius / Vs. The Goonies (both mapper 151). The unpatched Goonies dump (`Goonies, The (VS).nes`) gained its own `vs_db` row in v2.9.8 (RP2C04-0003, DSW0 `$80`, as the hack row); before it drew its title on the 2C03 palette. **Mislabelled, recorded not forced:** the circulating *Vs. T.K.O. Boxing* dumps (`GVS VS. TKO Boxing.nes` and `VS. TKO Boxing (VS) [!].nes`, byte-identical, SHA-256 `a6332035…`) carry a mapper-151 header, but their code drives a Namco 108: the reset handler writes `$8000 = 6, $8001 = 8, $8000 = 7, $8001 = 9`, and nothing writes `$9000`-`$F000`. VRC1 decodes `$8001` as another PRG write, so the boot goes nowhere (a grey frame). NESdev "Vs. System" lists the Namco 108 (mapper 206) with an extra protection IC for three third-party Vs. games; NES 2.0 encodes T.K.O. Boxing's as Vs. hardware type 2, which RustyNES does not model. The patched `VS TKO Boxing Hack.nes` (mapper 4 header) plays. |

Mapper coverage was staged across Phases 1-4 (the matrix above) and extended
across the engine lineage in the long-tail batches above (all shipping in
RustyNES v1.0.0); see `to-dos/ROADMAP.md`. FDS audio shipped as the last
expansion-audio integration.

#### Expansion-audio levels (v2.1.6 "Expansion Audio")

The expansion synth cores (VRC6/VRC7/MMC5/N163/5B, above) are correct in
*shape*; v2.1.6 calibrated their **absolute level** vs the 2A03 pulse to the
bbbradsmith `db_*` decibel-comparison ROMs / Mesen2 mixer weights, verified by
the `crates/rustynes-test-harness/tests/audio_expansion.rs` `level_db_*` oracle.
Corrected scales (`mix_audio`): **VRC6** `256 → 979` (`VRC6_MIX_SCALE`, ≈1.51×),
**MMC5** `256/16 → 650/40` (≈1.0×, "equivalent to APU"), **Namco 163**
`64 → 261` (`NAMCO163_MIX_SCALE`, ≈6.0× for 1-channel mode — no reference
attenuates N163, ours was ~12 dB too quiet). The N163 change is bit-shared with
the NSF path (`nsf_expansion.rs`). The **Sunsoft 5B** level followed in v2.2.3 and
the **VRC7** level in v3.8.0 (`vrc7_mix`, +11.00 dB against the APU square). Full detail +
targets: `docs/apu-2a03.md` §Expansion-audio levels and
`docs/accuracy-ledger.md`.

### Fifth long-tail batch — v1.2.0 curated (9 families, 51 → 60)

Discrete-logic boards, each with register-decode unit tests. They now live in
per-board modules (`m038_bitcorp38.rs`, `m041_caltron41.rs`, `ave_nina.rs`,
`jaleco_discrete.rs`, `m232_camerica_bf9096.rs`, `cne240.rs`, `m241_bxrom241.rs`). All are **Tier-1 Curated** (see "Mapper accuracy tiering" below).

| iNES | Name | Audio | IRQ | Notes |
|------|------|-------|-----|-------|
| 38 | Bit Corp UNL-PCI556 | — | — | Crime Busters. PRG/CHR latch at `$7000-$7FFF`. |
| 41 | Caltron 6-in-1 | — | — | Outer register `$6000-$67FF` (PRG/mirroring/CHR-hi); inner CHR-low at `$8000-$FFFF` with a bus conflict, gated by the outer enable bit. |
| 79 | AVE NINA-03/06 | — | — | PRG+CHR bank via `$4100-$5FFF` (the `$4100`/`$5000` address mask). |
| 86 | Jaleco JF-13 | — | — | PRG/CHR latch in the `$6000-$7FFF` window. |
| 113 | NINA-006 / MB-91 | — | — | Like 79 plus a register-controlled mirroring bit (no header mirroring). |
| 140 | Jaleco JF-11/14 | — | — | PRG/CHR latch in the `$6000-$7FFF` window. |
| 232 | Camerica Quattro (BF9096) | — | — | Two-level (outer block + inner) 16 KiB PRG banking. |
| 240 | C&E multicart | — | — | PRG/CHR via `$4020-$5FFF` (write-only). |
| 241 | BxROM-like (pirate) | — | — | 32 KiB PRG bank via `$8000-$FFFF`; CHR-RAM. |

### Sixth long-tail batch — v1.2.0 best-effort sweep (27 families, 60 → 87)

**Licence: the files of this batch are GPL-3.0-only and credit GeraNES** ([ADR 0054](adr/0054-the-geranes-ports-and-gpl-version-3-only.md)).

The aggressive Tier-2 sweep, ported from the GeraNES / Mesen2 references (14 +
13 boards). Mostly multicart / Sachen
/ discrete boards with no redistributable test fixture; **register-decode
unit-tested only and not accuracy-gated** (see the tiering note below).

| first wave | second wave |
|---|---|
| 15 (K-1029 multicart), 36 (TXC 01-22000), 39 (Subor BNROM-like), 61, 62 (multicart), 72 / 92 (Jaleco JF-17/19), 77 (Irem, 4-screen CHR-RAM), 96 (Bandai Oeka Kids, PPU-bus CHR latch), 97 (Irem TAM-S1), 132 (TXC 22211), 133 / 145 / 146 (Sachen) | 147 (Sachen 3018), 148 / 149 (Sachen), 150 (Sachen SA-015, readable protection + custom mirroring), 180 (Nichibutsu UNROM-inverted), 185 (CNROM CHR-disable protection), 200 / 201 / 202 / 203 / 212 / 213 / 214 (multicart) |

**Mapper 212, *999-in-1* (v2.9.8 survey): not a board defect.** Its menu
shows `0` glyphs around the list because the nametable is never cleared. The
reset handler waits for one vblank, then sets `PPUADDR` and writes 960 `$24`
tiles; that `$2006` write lands about 27,400 CPU cycles after power-on, inside
the documented NTSC warm-up in which `PPUCTRL`/`PPUMASK`/`PPUSCROLL`/`PPUADDR`
writes are ignored (~29,658 cycles, NESdev "PPU power up state"), so the fill
goes to pattern space and the nametable keeps tile `$00`, the font's `0`. The
same page says a Famicom's PPU leaves reset about one frame before its CPU,
which such pirate carts assume; with the warm-up removed in a scratch run the
menu draws on a clean background. RustyNES emulates the front-loader here;
whether to model a Famicom power-on is a console-model decision, not a mapper
fix. The board itself matches `INES_Mapper_212`.

### Seventh long-tail batch — v1.3.0 "Bedrock" best-effort sweep (14 families, 87 → 101)

**Licence: the files of this batch are GPL-3.0-only and credit GeraNES** ([ADR 0054](adr/0054-the-geranes-ports-and-gpl-version-3-only.md)).

The v1.3.0 Workstream D1 Tier-2 sweep, ported from the GeraNES reference.
Simple discrete / homebrew / multicart boards with no IRQ, no
on-cart audio, and no per-cycle / A12 hook (`MapperCaps::NONE`); **register-decode
unit-tested only and not accuracy-gated** (see the tiering note below).

| iNES | Submapper | Name | Audio | IRQ | Status | Notes |
|------|-----------|------|-------|-----|--------|-------|
| 29 | — | Sealie RET-CUFROM | — | — | landed (v1.3.0 / S8) | Homebrew. 16K PRG (data bits 4-2) + 8K CHR-RAM bank (data bits 1-0); fixed last PRG bank at `$C000`. |
| 31 | — | INL NSF-style (2A03 Puritans) | — | — | landed (v1.3.0 / S8) | Eight 4K PRG slots latched at `$5FF8-$5FFF`; CHR-RAM; power-on fixes the `$F000` slot to the last bank. |
| 58 | — | Multicart | — | — | landed (v1.3.0 / S8) | Address-decoded PRG (16/32K mode) + CHR + mirroring bit; data byte ignored. |
| 60 | — | Reset-based 4-in-1 multicart | — | — | landed (v1.3.0 / S8) | Power-on bank only modelled (reset-latch game selection is host-driven, not exercised in the no_std core). |
| 94 | — | UN1ROM (Senjou no Ookami) | — | — | landed (v1.3.0 / S8) | 16K PRG bank (data bits 4-2, bus conflict) + fixed last bank at `$C000`; CHR-RAM. |
| 101 | — | Jaleco JF-10 CHR latch | — | — | landed (v1.3.0 / S8) | Fixed 32K PRG; 8K CHR bank latched via a write to the `$6000-$7FFF` window. |
| 107 | — | Magic Dragon | — | — | landed (v1.3.0 / S8) | One `$8000-$FFFF` latch: 32K PRG = data>>1, 8K CHR = data. |
| 111 | — | GTROM / Cheapocabra | — | — | landed (v1.3.0 / S8); rewritten and promoted to Curated v2.9.6 | Homebrew. 32K PRG + 16K CHR-RAM (two 8K banks) + two 8 KiB nametable pages, four-screen. See the v2.9.6 section below for the register window, bonus RAM and self-flashing. Since v2.9.0 (re-audit NC-02) a save state whose PRG, CHR or nametable bank is one the register cannot produce is refused; before, it loaded and the next fetch panicked. |
| 143 | — | Sachen TCA01 | — | — | landed (v1.3.0 / S8) | NROM-128 (mirrored) + a simple protection read at `$4020-$5FFF` returning `(~addr & 0x3F) \| 0x40`. |
| 177 | — | Hengedianzi | — | — | landed (v1.3.0 / S8) | 32K PRG + mirroring bit (bit 5) from one `$8000-$FFFF` latch; CHR-RAM. |
| 179 | — | Hengedianzi variant | — | — | landed (v1.3.0 / S8) | 32K PRG via `$5000-$5FFF` (data>>1) + mirroring bit (bit 0) via `$8000-$FFFF`; CHR-RAM. |
| 218 | — | Magic Floor | — | — | landed (v1.3.0 / S8); single-screen wirings fixed v2.9.8 | No PRG/CHR-ROM banking; the pattern tables and nametables are both the console's 2 KiB CIRAM. The header wires CIRAM A10 to one PPU address line (NESdev `INES_Mapper_218`): flags 6 `$A1` = A10, `$A0` = A11, `$A8` = A12 (1 KiB per pattern table, one screen in bank 0), `$A9` = A13 (all pattern space bank 0, the nametable bank 1). `parse` re-reads raw bit 0 when bit 3 is set, because the generic parser folds it into `FourScreen`; before v2.9.8 both single-screen wirings fell back to A10, and *Magic Floor* (`$A9`) drew its nametable over its own tiles. |
| 231 | — | 20-in-1 multicart | — | — | landed (v1.3.0 / S8) | Address-decoded dual 16K PRG banks + a mirroring bit; CHR-RAM. |
| 234 | — | Maxi 15 / BNROM-like multicart | — | — | landed (v1.3.0 / S8) | Two latch regs (`$FF80-$FF9F` / `$FFE8-$FFF8`) selecting 32K PRG + 8K CHR in NINA-style or CNROM-style sub-mode. |

### Eighth long-tail batch — v1.4.0 "Fidelity" best-effort sweep (12 families, 101 → 113)

**Licence: the files of this batch are GPL-3.0-only and credit GeraNES** ([ADR 0054](adr/0054-the-geranes-ports-and-gpl-version-3-only.md)).

The v1.4.0 Workstream G Tier-2 sweep, ported from the
concretely-documented nesdev decode tables (and the `Mesen2` / `GeraNES`
reference implementations). Simple discrete / homebrew / multicart boards with
no IRQ, no on-cart audio, and no per-cycle / A12 hook (`MapperCaps::NONE`);
**register-decode unit-tested only and not accuracy-gated** (see the tiering
note below).

| iNES | Submapper | Name | Audio | IRQ | Status | Notes |
|------|-----------|------|-------|-----|--------|-------|
| 28 | — | Action 53 homebrew multicart | — | — | landed (v1.4.0 / S9); rewritten v2.9.3 | `$5000-$5FFF` selects one of four registers (`$00` CHR bank, `$01` inner PRG, `$80` mode, `$81` outer PRG), written through `$8000-$FFFF` with no bus conflicts. PRG follows the wiki's 12-row mode × outer-size table (32 KiB, UNROM #180, UNROM #2; 32-256 KiB outer), the fixed UNROM half resolved as 32 KiB. 32 KiB CHR-RAM in four 8 KiB banks; D4 of a `$00`/`$01` write selects the 1-screen page. Powers on with the last 16 KiB at `$C000`. |
| 30 | — | UNROM-512 | — | — | landed (v1.4.0 / S9) | Homebrew. Latch `[N CC P PPPP]`: 16K PRG (bits 0-4) + 8K CHR-RAM/ROM (bits 5-6) + nametable bit (bit 7); fixed last bank at `$C000`. Bus-conflict / flash wiring keyed off submapper + battery (sub 0 w/o battery or sub 2 = bus conflicts on `$8000-$FFFF`; sub 0 w/ battery or sub 1/3/4 = no conflicts, latch only on `$C000-$FFFF`, `$8000-$BFFF` = flash window). Since v2.9.6 the flash window reaches a modelled SST39SF040 and the four-screen board maps the last 8 KiB of CHR-RAM over `$2000-$3EFF` (see the v2.9.6 section below). |
| 63 | — | NTDEC 0324 (Powerful 250-in-1) | — | — | landed (v1.4.0 / S9) | Address-decoded multicart: 16/32K PRG bank + mirroring bit; CHR-RAM. |
| 76 | — | NAMCOT-3446 (Namco 109) | — | — | landed (v1.4.0 / S9) | MMC3-style `$8000`/`$8001` register pairs select two 8K PRG banks (fixed last two) + four 2K CHR banks; header-fixed mirroring. |
| 174 | — | NTDEC 5-in-1 | — | — | landed (v1.4.0 / S9) | Address-decoded 16/32K PRG bank + 8K CHR bank + mirroring bit. |
| 225 | — | ColorDreams 72-in-1 | — | — | landed (v1.4.0 / S9) | Address-decoded `A~[.HMO PPPP PPCC CCCC]`: CHR A0-A5, PRG A6-A11, mode A12 (16/32K), mirror A13, high bit A14; plus a `$5800-$5FFF` 4-nibble scratch-RAM block. |
| 226 | — | 76-in-1 BMC | — | — | landed (v1.4.0 / S9) | Two `$8000-$FFFF` regs (even/odd): reg0 `[PMOP PPPP]` (bits 4-0 = PRG bits 4-0, bit 5 mode 0=32K/1=16K, bit 6 mirror 0=H/1=V, bit 7 = PRG bit 5), reg1 bit0 = PRG bit 6; CHR-RAM; RESET clears both registers. Before v2.9.8 bits 5-7 were read as PRG bit 5 / mode / mirroring, so *76-in-1* drew one repeated tile and *Super 42-in-1* opened on its second page under the wrong mirroring. |
| 227 | — | 1200-in-1 BMC | — | — | landed (v1.4.0 / S9) | Address-decoded 16/32K PRG + fixed-high-bank mode + mirroring bit; CHR-RAM. |
| 229 | — | 31-in-1 BMC | — | — | landed (v1.4.0 / S9) | Address-decoded: low bits zero = fixed NROM-32 menu bank, else a 16K bank pair + 8K CHR + mirroring bit. |
| 233 | — | 42-in-1 reset-based BMC | — | — | landed (v1.4.0 / S9) | DATA-driven `[MMOP PPPP]` (4-bit page, bit5 mode 0=16K/1=32K, bits6-7 mirroring); the reset-selected outer block is host-driven (fixed power-on `0`); CHR-RAM. **Not implementable from documentation (v2.9.8 survey):** `Unknown Multi Cart w-Galaxian [p1].nes` (512 KiB PRG + 256 KiB CHR) is solid blue at every capture point. It is the "Unknown Multicart 1" that `INES_Mapper_233` itself says "does *not* follow the description in this doc at all": 32 NROM-128 games, no menu, each game's CHR page eight below its PRG page, mirroring varying per game, "might even be assigned the wrong mapper number". No documented board fits it, so none is guessed. |
| 242 | — | Waixing 43-in-1 (Wai Xing Zhan Shi) | — | — | landed (v1.4.0 / S9) | `$8000-$FFFF` address-decoded 32K PRG (inner = A2-A4, outer = A5-A6) + mirror bit (A1); 8K work-RAM at `$6000-$7FFF`; CHR-RAM. |
| 246 | — | Fong Shen Bang / G0151-1 | — | — | landed (v1.4.0 / S9) | Four `$6000-$6003` PRG (8K) + four `$6004-$6007` CHR (2K) banking regs; 2K PRG-RAM at `$6800-$6FFF`; `$6003` powers on to `$FF` and `$FFE4-$FFFF`-family reads force PRG A17 high; CHR-ROM, header-fixed mirroring. |

These were boot-smoked against real unlicensed / pirate / multicart dumps (10 of
the 12 families have a library dump; 28 + 174 do not and are register-decode +
save-state tested only).

**Mapper 28 was wrong until v2.9.3.** It shifted the outer bank instead of
masking it, masked the inner bank to one bit, fixed the wrong half in both
UNROM modes, ignored the CHR bank register and the D4 mirroring write, and
powered on with bank 1 at `$C000` (a review thread on #97 reported the banking
half). It is now pinned by a unit test that checks every mode value, outer and
inner bank against the wiki table transcribed row for row, and by
`tests/roms/nes-test-roms/other/test28.nes`: the board passes that ROM's
power-on check, which it used to fail, and then stops at its check 2 exactly
where Mesen and Nestopia do (compared black-box, screen output only). The boot-smoke caught a shared `cpu_read_unmapped`
inversion (it had also been latent in the pre-existing m132 + m143) that
open-bused the whole PRG window so the board never booted, plus several decode
errors (m225/m226/m233/m242/m246) — all corrected. 7 of the 10 staged dumps now
render a real screen headless; the other 3 (30/63/233) boot + run real menu code
but are input-/reset-gated. See `screenshots/besteffort/README.md` for the full
matrix and the per-mapper fix log.

### Ninth long-tail batch — v1.5.0 "Lens" best-effort sweep (10 families, 113 → 123)

**Licence: the files of this batch are GPL-3.0-only and credit GeraNES** ([ADR 0054](adr/0054-the-geranes-ports-and-gpl-version-3-only.md)).

The v1.5.0 Workstream F Tier-2 sweep, ported from the
concretely-documented nesdev decode tables (and the `Mesen2` / `GeraNES` /
`puNES` reference implementations). Small pirate / unlicensed / multicart
boards; eight are hook-free (`MapperCaps::NONE`) and two carried a simple
CPU-cycle (M2) IRQ (`MapperCaps::CYCLE_IRQ`, m40 + m250 — no A12 hook). m250's
was corrected in v2.9.7 to the MMC3 scanline counter on A12 (its row below);
m40 keeps the M2 counter its page describes.
**Register-decode + save-state unit-tested only and not accuracy-gated** (see
the tiering note below).

| iNES | Submapper | Name | Audio | IRQ | Status | Notes |
|------|-----------|------|-------|-----|--------|-------|
| 40 | — | NTDEC 2722 (*SMB2J* pirate) | — | M2 cycle | landed (v1.5.0 / S10) | Fixed PRG layout (`$8000`/`$A000`/`$E000` = banks 4/5/7) with one switchable 8K window at `$C000`, selected by an `$E000` write (bits 0-2); 12-bit M2 IRQ that arms on `$A000`, asserts at 4096, and disables/acks on `$8000`; CHR-RAM. |
| 81 | — | NTDEC Super Gun | — | — | landed (v1.5.0 / S10) | CNROM-like single `$8000-$FFFF` register: 16K PRG (bits 2-3, `$C000` half fixed last) + 8K CHR (bits 0-1); header mirroring. |
| 95 | — | NAMCOT-3425 (*Dragon Buster*) | — | — | landed (v1.5.0 / S10) | MMC3-subset `$8000`/`$8001` register port (no A12 IRQ); CHR reg-0 bit 5 drives one-screen mirroring select; CHR-ROM. |
| 112 | — | NTDEC ASDER / Huang-1 | — | — | landed (v1.5.0 / S10) | Indexed `$8000`(idx)/`$A000`(data) port (no A12 IRQ) for two 8K PRG + 2K/1K CHR slots; `$E000` bit 0 = mirroring; `$C000`/`$E000` PRG fixed last two. |
| 137 | — | Sachen 8259D | — | — | landed (v1.5.0 / S10) | `$4100`(cmd)/`$4101`(data) protection board: 32K fixed PRG select (cmd 5) + four 2K CHR banks (cmds 0-3) + CHR outer (cmd 4) + mirroring (cmd 7). |
| 156 | — | DIS23C01 DAOU (Open Corp) | — | — | landed (v1.5.0 / S10; decode corrected in the coverage pass) | CHR-nibble registers `$C000-$C00F` decode the 1K slot as `(addr&0x03)+(addr>=0xC008?4:0)` with bit 2 selecting the high/low nibble array; `$C010` = 16K PRG; `$C014` = H/V mirroring from a single-screen-A power-on (Mesen2 `DaouInfosys`). |
| 162 | — | Waixing FS304 (*San Guo Zhi II*) | — | — | landed (v1.5.0 / S10; decode corrected in the coverage pass) | PRG bank composed from individual A15-A20 bits across `$5000`/`$5100`/`$5200` with a `$5300` mode selector (NESdev table; reset boots 32K bank #2); 8K battery PRG-RAM at `$6000-$7FFF`; 8K CHR-RAM; header mirroring. |
| 178 | — | Waixing educational series (FS305) | — | — | landed (v1.5.0 / S10; decode corrected in the coverage pass) | `$4800` bit 0 = mirroring, bits 1-2 = PRG mode (NROM-256/BNROM, UNROM, NROM-128, UNROM-variant); 16K bank = `(reg2<<3)\|(reg1&0x07)`; 8K work-RAM at `$6000`; CHR-RAM. |
| 244 | — | Decathlon (Mega Soft) | — | — | landed (v1.5.0 / S10; decode corrected in the coverage pass) | Data-decoded multicart: the written DATA byte selects through two scramble LUTs with bit 3 choosing CHR (`LUT_CHR[(v>>4)&7][v&7]`) vs PRG (`LUT_PRG[(v>>4)&3][v&3]`); CHR-ROM, header mirroring (Mesen2/puNES). |
| 250 | — | Nitra (*Time Diver Avenger*) | — | PPU A12 (MMC3) | landed (v1.5.0 / S10; decode corrected in the coverage pass; IRQ corrected v2.9.7) | MMC3-register-compatible, but the register data is carried in address bits A0-A7 and the even/odd line in **A10** (`addr & 0x0400`, Mesen2 `MMC3_250`); MMC3 banking subset + the MMC3 scanline IRQ counter (A12 through MMC3's filter). Until v2.9.7 the IRQ was an M2-clocked 8-bit reload counter, which the page does not support ("a regular MMC3 chip connected in [a] different way"); *Time Diver Avenger*'s splits landed at arbitrary points and its playfield drew from the wrong CHR banks (`T-COMMERCIAL-GARBLE`); CHR-ROM. |

These are register-decode + save-state unit-tested only (no redistributable
fixture is committed), and structurally excluded from the AccuracyCoin / oracle
gate by the BestEffort tier classifier.

### Per-mapper screenshot-coverage decode pass

A boot-coverage pass (the auto-discovering `external_coverage` harness +
per-mapper commercial dumps) surfaced a cluster of BestEffort boards that booted
to a blank/few-colour frame. Cross-checking each against puNES / Mesen2 / the
NESdev wiki corrected real decode bugs in **m143, m147, m150, m156, m162, m177,
m178, m185, m227, m233, m244, m250** (details in `CHANGELOG.md`); each now renders a
real screen for the staged dumps. All are BestEffort (off the AccuracyCoin
oracle), so AccuracyCoin holds 139/141 (the two newest upstream PPU tests are known gaps) and the `mapper_tier_honesty`
gate stays green. A handful of titles remain blank and are documented
follow-ups: 4 of the 5 m162 FS304 RPGs need the `$5000.7` CHR auto-switch (the
core decode is proven by *The Mummy* rendering); m036 TXC needs a proper TXC-
chip port (`$4000-$4FFF & 0x200` register window) rather than the flat decode;
m040 / m063 / m111 / m202; and 2 m227 pirate hacks need the m227-hack `$6000`
WRAM. Vs. System DualSystem games (Balloon Fight / Mahjong / Tennis / Wrecking
Crew) stay blank by design on this single-system core.

A later boot-coverage pass cleared three more blanks. **m030 UNROM-512** (Wampus,
PROTO DERE .NES) booted blank because the board unconditionally applied bus
conflicts; the self-flashing carts set the iNES battery bit, which on submapper
0 means *no* bus conflicts (and the banking latch responds only to
`$C000-$FFFF`, with `$8000-$BFFF` the flash window) — both now render gameplay.
**m080 Taito X1-005** (Kyonshiizu 2) was missing the `$7EFE` `$C000` PRG
register (only two of three switchable PRG banks were modelled), stranding the
reset bank; with all three banks it renders its title screen. **m185 Seicross**
(CRC `0F05FF0A`) is a CHR-disable copy-protection title that loops forever unless
CHR reads back as *disabled* for its protection latch (`$21`); its GoodNES dump
is iNES-1.0 mapper 185 submapper 0, but it is really submapper 4 (enabled iff
the latch low bits are `0`). The fix is a frontend per-game DB submapper
correction (`game_database.txt`, applied by `apply_header_overrides`, which now
promotes an iNES-1.0 header to NES 2.0 when a non-zero submapper override is
set) — the mapper's existing submapper-4 rule already matches FCEUX `Sync181` /
BizHawk's Seicross special-case, so the core is untouched. The `external_coverage`
boot-smoke used to feed raw bytes to `Nes::from_rom` and bypass the frontend DB,
so Seicross captured blank there — a harness limitation, not a decode bug. **As of
v2.3.4 the harness applies the database** (extracted into the `rustynes-gamedb`
crate so both consumers share one copy), and Seicross renders.

The three converted Waixing `(Wxn)` dumps staged under `mapper-030-` are Waixing
FS005 (iNES mapper 176 submapper 2) misdetected as mapper 30 by GoodNES. **As of
v2.3.4 they are routed by the loader**, on a rule that needs no database entry
because the header refutes itself: UNROM-512 is a CHR-RAM-only board, so a
mapper-30 image declaring CHR-ROM cannot be describing the board it claims. Two of
the three boot; `Chu Liu Xiang` renders no tiles and remains open.

#### Mapper 15 — K-1029 / K-1030P multicart

Two deliberate departures from the bare board, both v2.3.4, because the staged
corpus is dominated by single-game hacks rather than the multicarts the board
shipped as:

| | behaviour | why |
| --- | --- | --- |
| CPU `$6000-$7FFF` | 8 KiB PRG-RAM | The K-1029 has none. The mapper-15 hacks of `Doraemon`, `Dragon Ball`, `Z Gundam` and others are conversions of games that expect work RAM there, and several set the battery flag. Without it they read open bus and hang. Decoded *before* the bank latch, so it cannot shadow a register. |
| PPU `$0000-$1FFF` | CHR-RAM writable in every mode | The board is CHR-RAM-only; write-protecting it in some banking modes was modelling a restriction the hardware does not have, and it blanked four ROMs. |

The PRG-RAM is serialized, so it round-trips a save-state. Its arrival lengthened
the state blob without a version bump, so until v2.9.8 `load_state` accepted
**both** lengths and cleared the RAM on the shorter one. Since v2.9.8 (ADR 0042)
the shorter, pre-v2.3.4 length is `MapperError::WrongLength` (named `Truncated`
before v3.0.0).

#### Mapper 154 — NAMCOT-3453

Mapper 88 plus a single one-screen nametable bit, and nothing else. Implemented as
a third `Namco118Board` variant rather than a new type, because that is what the
hardware is: the CHR A16/A12 split, the bank registers, and the fixed PRG banks
are all mapper 88's.

| | |
| --- | --- |
| `$8000-$FFFF` bit 6 | nametable select — 0 = one-screen page A, 1 = page B |
| everything else | identical to mapper 88, including the CHR A16 ↔ PPU A12 split |

The bit is decoded across the **whole** `$8000-$FFFF` range, which is the one
thing easy to get wrong: it shares a byte with the bank-select register, but that
register is only decoded at `$8000-$9FFF` on the associated Namco 108. So the
nametable bit is read on every write in the range — odd addresses carrying bank
*data* included — and a test pins each of `$8001`, `$9FFF`, `$A000`, `$C001`,
`$FFFF`.

This makes mirroring **mutable state** on a board family where it had been
constant, so `SAVE_STATE_VERSION` moves to 2 to carry it. A v1 blob never held a
mirroring byte and would have restored the wrong CIRAM page; it is refused since
v2.9.8 (ADR 0042).

Used by exactly one game, *Devil Man*, whose dump is headered mapper 88 and
corrected to 154 by the per-game database.

#### Mapper 243 — Sachen SA-020A

The **same eight-register ASIC** as mapper 150, on the PCB it was designed for.
NESdev records this under mapper 243's Errata: the SA-150 board "connects the
same ASIC differently, changing the meaning of the CHR-bank-related register
bits". So this is a `Sa020aBoard` variant of the existing type, not a new one —
the `$4100`/`$4101` index/data protocol, the three-bit register file, the
readback, and the four mirroring modes are all shared, and only the bank decode
branches.

| register | SA-020A (243) | SA-150 (150) |
| --- | --- | --- |
| PRG 32 KiB bank | `R5[1:0]` (A16..A15) | `R5 \| R2[0]` |
| CHR 8 KiB bank | `R2[0]` (A13) ∥ `R4[0]` (A14) ∥ `R6[1:0]` (A16..A15) | `R2[0]<<3 \| R4[0]<<2 \| R6[1:0]` |

Note that both boards use the same three registers — R2 is the CHR **LSB** on the
SA-020A and the **MSB** on the SA-150. That inversion is the whole reason the two
need separate mapper numbers, and a test asserts one register setting lands on
different banks for the two boards.

Mirroring comes from `R7[2:1]`, including selector 0's S0-S0-S0-S1 layout (three
nametables sharing CIRAM page 0, only the fourth distinct) which the existing
`resolve_nametable` already implemented for mapper 150.

Used by exactly one game, 美女拳 *Honey Peach* (SA-006), headered mapper 150 and
corrected to 243 by the per-game database. Both maxima are reachable: 128 KiB PRG
(4 × 32 KiB from two bits) and 128 KiB CHR (16 × 8 KiB from four bits).

#### Mapper 176 submapper 2 — WAIXING-FS005/FS006

Mapper 176 is the 8025 enhanced-MMC3 ASIC, whose variants are **incompatible** and
split by NES 2.0 submapper. `m176_bmc_fk23c.rs` covers submapper 0/1 (BMC-FK23C)
and, since v2.3.4, submapper 2:

| area | FS005 behaviour |
| --- | --- |
| `$A001` | RAM Configuration Register once bit 5 is set; behaves as MMC3 `$A001` until then |
| `$A001.0-1` | 8 KiB WRAM bank at `$6000-$7FFF` (the board carries 32 KiB, not 8) |
| `$A001.2` | first 8 KiB of CHR space becomes CHR-RAM (mapper-195-like mixed memory) |
| `$A001.6` | clear ⇒ `$5000-$5FFF` is **not** a register window; it reads/writes the second 4 KiB of WRAM bank 2 |
| `$A000` | two mirroring bits; single-screen A/B only while the RAM Configuration Register is enabled |
| `$8000` | bank-select values `$46`/`$47` swap registers 6 and 7 — but `$06`/`$07` do not |
| `$5xx0.3/7`, `$5xx2.5/6/7` | PRG A21, A22, A25, A23, A24 |
| decode mask | `$E003`, not the stock MMC3 `$E001`, so `$9FFF` does not alias `$8001` |

The register-window disable is the whole mechanism behind the documented Waixing
copy-protection sequence: the game parks `$5000-$5FFF` over WRAM, stashes three
bytes there, re-enables the registers, and reads the same bytes back through
`$6000-$7FFF` with WRAM bank 2 selected.

Implemented from the NESdev wiki `INES_Mapper_176` page. Unlike the FK23C banking
transforms in the same file — a disclosed Mesen2 derivation, see `NOTICE` and
`docs/originality-and-provenance.md` §1 — no reference-emulator source was
consulted for any of the FS005 code.

**v2.9.8 survey: staged dumps that are not the board their header names.**
Recorded rather than forced, because the board code is right for the board the
header names and no per-game override is added:

- `21-in-1 [p1][!]` (labelled 133, Sachen SA-72008). 128 KiB PRG and 64 KiB
  CHR, more than the 72008's `$4100` latch can address (one PRG bit, two CHR
  bits, `INES_Mapper_133`), and it never writes `$4100`: its first writes go to
  `$8001`, `$F000`, `$F020` and `$F001`, an address-encoded latch. Re-headed in
  scratch as mapper 225 (ET-4310 / K-1010, `INES_Mapper_225`: banks and
  mirroring in the address of a `$8000-$FFFF` write) it boots to its "21 GAME"
  menu; as 133 it is tile noise.
- *Zhan Guo Si Chuan Sheng (C&E) (Unl)* (labelled 132, TXC 22211). The
  `INES_Mapper_132` page names this exact image: GoodNES sets it to 132, but it
  is a mapper hack with the CHR banks rearranged for some emulators' mapper 132,
  "not on the above implementation based on studying the circuit board"; the
  correct board is mapper 173. Here its title and map screen render, and in-game
  screens draw from the wrong CHR bank. Mapper 173 is not implemented.
- *Uchuusen - Cosmo Carrier (J) [!]* (mapper 78): see the row in the first
  long-tail table; its header's nametable bit names Holy Diver.

*BB Car (Asia) (En) (Unl)* (mapper 152) is not a defect: it never writes a
mapper register, and the "0123456789" screen it shows is its own. Its
controller loop reads the Start bit and discards it, so the harness's START taps
never leave that screen; an A press starts the race.

### Tenth batch — v2.9.6 "Roster" (17 families, 174 → 191)

Every family here is written from its vendored NESdev page, named in the table;
no reference-emulator source was read. The MMC3-based boards live in
`mmc3_boards.rs`, a new module that wraps the project's own `Mmc3` as a register
file and IRQ counter. They are kept out of `mmc3_clones.rs` on purpose: that
file carries a Mesen2 derivation record for its MMC3 variants, and mixing
independently written boards into it would blur which regions the record covers.

Tiers follow the maintainer's rule for this release (2026-09-30). A family is
**Curated** when its page gives exact register masks: ADR 0011's "precise decode
spec", backed by register-decode unit tests and a synthetic CC0 boot fixture in
`crates/rustynes-test-harness/tests/roster_boards.rs`. It is **BestEffort** when
the page gives only Disch's notes, or masks marked "probably".

| iNES | Sub | Board (page) | Tier | IRQ | Notes |
|------|-----|--------------|------|-----|-------|
| 12 | 0 | Gouder SL-5020B (`INES_Mapper_012`) | Curated | MMC3A (the alternate / NEC behaviour) | `$4100` mask `$E100`: CHR A18 per pattern table (bit 0 for PPU A12=0, bit 4 for A12=1), outside the ASIC so unaffected by `$8000` bit 7. The *Dragon Ball Z 5* language bit read at the same address returns 0 on D0: the page says every known copy is hard-wired to Chinese but not which level that is, so this is an assumption. Submapper 1 (the Magic Card 4M extraction) is a different device and is not supported. |
| 37 | — | SMB + Tetris + NWC (`INES_Mapper_037`) | Curated | MMC3 | The 74HC161 at `$6000-$7FFF`, written only while the MMC3's `$A001` allows a PRG-RAM write; PRG A16 = Q0·Q1 + Q2·M16, A17 = CHR A17 = Q2 (the page's NAND equations). Write-only (open bus). The CIC reset clears it (`Mapper::reset`). |
| 45 | — | GA23C (`INES_Mapper_045`) | Curated | MMC3 | Four outer registers written in turn at `$6000` (mask `$F001`): CHR-OR, PRG-OR, CHR-AND + high bits, PRG-AND (inverted) + lock. `$6001` resets and unlocks, as does a soft reset. `$5000-$5FFF` reads the menu DIP switch on D0. WRAM only when a NES 2.0 header declares it. The page gives no power-on or reset value for the outer registers. Power-on, soft reset and `$6001` set `[$00, $00, $0F, $00]`, so CHR-AND passes every MMC3 CHR bit (T-GA23C-POWERON, maintainer 2026-10-05). The evidence: two *Famicom Yarou* menus (54 and Vol.5) draw with CHR banks 0-7 before their first outer-register write, which needs CHR-AND at `$A` or more. CHR-RAM is unbanked: addressed straight from PPU A10-A12, past the MMC3 banks and the outer CHR registers (T-GA23C-CHRRAM, fixed v3.0.1). The page is silent on CHR-RAM; mapper 372, the GA23C with a ROM/RAM switch, documents its RAM as unbanked, and *Famicom Yarou Vol.1* uploads all 8 KiB with every CHR register at 0 and then draws with R0-R5 = 0, 2, 4, 5, 6, 7. |
| 47 | — | Spike V'Ball + NWC (`INES_Mapper_047`) | BestEffort | MMC3 | One block bit in the PRG-RAM window, gated like mapper 37. The page is Disch's notes only. The Kasheng *2-in-1 (Mortal Kombat 6, Samurai Spirits)* is often labelled 47 (512 KiB CHR, `$6000` written with `$C0`/`$60` while WRAM is disabled); it is NES 2.0 mapper 291 (`NES_2_0_Mapper_291`), which this project does not implement. |
| 74 | — | Waixing 43-393 (`INES_Mapper_074`) | Curated | MMC3 | CHR banks 8 and 9 are 2 KiB of CHR-RAM. 8 KiB work RAM. A dump that writes `$A001` with bit 5 set (`$EC`/`$ED`), `$5FF3`, or MMC3 registers 8-11 is a Waixing FS005 re-release, mapper 176 submapper 2 (`INES_Mapper_176`), not this board. |
| 83 | 0/1/2 | Cony / Yoko (`INES_Mapper_083`) | Curated | 16-bit M2, up or down | Three PRG modes, `$6000` ROM (subs 0/1) or 32 KiB banked WRAM (sub 2), 1 KiB / 2 KiB / outer-banked CHR. On iNES the submapper follows the page's CHR-size heuristic. The DIP and scratch-RAM masks are "probably" on the page and are decoded inside `$5000-$5FFF` only. |
| 91 | 0 | JY830623C / YY840238C (`INES_Mapper_091`) | Curated | 64 unfiltered PPU A12 rises | 2 KiB CHR x4, 8 KiB PRG x2 + fixed 16 KiB, outer bank from the `$8000-$9FFF` write address. |
| 91 | 1 | EJ-006-1 | BestEffort | M2, down by 5 every 4th cycle | The page does not say when it asserts; this board asserts on the decrement that would go below zero, then stops until `$7007`. |
| 105 | — | NES-EVENT (`NES_EVENT`) | Curated | 30-bit M2 timer | An embedded `Mmc1` runs the serial port. PRG locked to the first 32 KiB until `$A000` I goes 0 then 1; `O` picks the chip; the timer fires at `$20000000 \| DIP<<25`, default the tournament setting (DIP C, `NWC_TOURNAMENT_DIP`). Reset relocks. |
| 121 | — | Kasheng A9711 / A9713 (`INES_Mapper_121`) | BestEffort | MMC3 | Protection array at `$5000`, the bit-reversed `$8001` latch and `$8003` index overrides, CHR A18 from PPU A12 (A9711) or a `$5180` outer bank (A9713, told apart by 512 KiB PRG). The page's masks are "probably". |
| 153 | — | Bandai LZ93D50 + WRAM (`INES_Mapper_153`) | Curated | LZ93D50 | In `m016_bandai_fcg.rs` (outside its EEPROM region): `$8000-$8003` bit 0 is the outer 256 KiB PRG bank, `$800D` bit 5 the WRAM enable; 8 KiB of unbanked CHR-RAM, addressed directly and never through the CHR bank registers (in v2.9.6 and v2.9.7 all eight 1 KiB windows aliased the first 1 KiB, which striped *Famicom Jump II*'s title); the WRAM is the battery save. Per the page, the game itself freezes on a black screen when it boots with zero-filled WRAM (the default fresh-cartridge state here) and runs after a soft reset. |
| 163 | — | Nanjing FC-001 (`INES_Mapper_163`) | Curated | — | 32 KiB PRG from `$5000`/`$5200` with the mode register's D0/D1 swap (not on 1 MiB boards) and the boot-in-bank-3 rule; feedback register at `$5100`/`$5500`; the automatic CHR-RAM switch latches PPU A9 on each rise of A13, modelled as a nametable access that follows a pattern access. |
| 191 | — | (`INES_Mapper_191`) | BestEffort | MMC3 | CHR bank bit 7 selects 2 KiB CHR-RAM. Disch's notes. The 192 KiB / 160 KiB translations need the non-power-of-two mirroring below. *Q Boy* (Sachen, CHR-RAM) is often labelled 191 but writes only `$4100`/`$4101`: it is a Sachen 8259 board, mapper 141 (`Sachen_8259`), and does not boot as 191. |
| 192 | — | Waixing FS308 (`INES_Mapper_192`) | Curated | MMC3 | CHR banks 8-11 are 4 KiB of CHR-RAM. |
| 194 | — | (`INES_Mapper_194`) | BestEffort | MMC3 | CHR banks 0 and 1 are 2 KiB of CHR-RAM. Disch's notes. |
| 195 | — | Waixing FS303 (`INES_Mapper_195`) | Curated | MMC3 | A PPU write to a bank mapped to ROM selects which banks are RAM, from that bank's number (the page's eight-row table; power-on `$80`). CHR A10-A12 reach the RAM, so `$80` and `$82` share it. The optional 4 KiB at `$5000` appears when a NES 2.0 header declares PRG-RAM. |
| 228 | — | Action 52 / Cheetahmen II (`INES_Mapper_228`) | Curated | — | The register latches the write ADDRESS (mirroring, chip, page, size) and data (CHR low bits). On the 1.5 MiB image chip 3 is the third 512 KiB and chip 2 is open bus. Reset clears it. |
| 249 | — | Waixing T9552 (`T9552`) | Curated | MMC3 | `$5000` selects a PRG A14-A17 / CHR A12-A17 scrambling pattern; the file is stored in the `$5000=$00` order. Pinned to the page's worked example. |

**Non-power-of-two ROM sizes.** Every board in `mmc3_boards.rs` reduces a PRG
or CHR-ROM bank onto the image by the doubling algorithm of
`Non_power_of_two_ROM_size` (the smaller ROM is mirrored up to the next power of
two: 192 KiB reads as `ABCC`, 160 KiB grows 20 -> 24 -> 32 banks), not by a plain
modulo. A modulo sent the MMC3's all-ones fixed bank to bank 15 of a 24-bank
image, which holds no reset vector, so the 192 KiB and 160 KiB mapper 191
translations booted to a blank frame. For power-of-two images the two are
identical.

**Mapper 4, corrected.** The NES 2.0 submappers of mapper 4 were mis-assigned:
submapper 1 was read as "NEC" and 4 as Sharp. `NES_2_0_submappers` defines 1 as
the **MMC6**, 2 as MMC3C with hard-wired mirroring, 3 as Acclaim's **MC-ACC**, 4
as the **NEC** MMC3 and 5 as the **T9552** scrambler. All five are now modelled:
the MMC6's 1 KiB of internal RAM with its per-half read and write enables
(`MMC6.md`), `$A000` ignored on submapper 2, the MC-ACC's falling-edge A12 counter
behind a /8 prescaler, NEC on 4, and T9552 on 5 (the file in the `$02` order). An
iNES 1.0 StarTropics stays a plain MMC3, as the submapper page advises. The
`Mmc3Revision` names were also wrong: MMC3A is the *alternate* behaviour, not
Sharp. MC-ACC (4.3) was BestEffort at v2.9.6, because its prescaler reset and
phase come from a forum measurement the MMC3 page links, not from the page.

**MC-ACC, promoted to Curated (v2.9.7).** Six Acclaim titles with NES 2.0
submapper-3 headers were run headless with scripted input and compared against
the same dumps forced to submapper 0. The dumps are local and gitignored: Alien
3, Terminator 2, The Incredible Crash Dummies, WWF King of the Ring, WWF
WrestleMania: Steel Cage Challenge and T&C Surf Designs. On the first run,
v2.9.6's model broke four of them: HUDs missing, garbled title text, and Alien 3
black. The cause was not the model but the PPU. It reported one A12 edge per
scanline, and the MC-ACC's /8 prescaler expects the hardware's eight
(`docs/ppu-2c02.md`, dots 257-320). With the PPU fixed, all six boot cleanly.
The four that use the raster split draw it correctly only under MC-ACC: their
status bars, portraits and title cards appear, and forced to submapper 0 they
corrupt. The other two draw identically under either model. The same PPU fix
brings mapper 91 submapper 0 ("64 unfiltered rises") and the J.Y. ASIC's A12
mode ("unfiltered, eight per scanline") to their documented rates; both had
been eight times slow.

**MMC3-core boards with their own counter.** `mmc3_clones`, 176 (FK23C), 268
(CoolBoy) and 513 (Sachen 9602) clocked their IRQ counter on every A12 rise,
which was right only while the PPU delivered one rise per line. Since v2.9.7
they apply MMC3's filter (`a12_filter.rs`: a rise counts after three CPU cycles
low), and their save states pack the filter into the old `last_a12` byte
(format versions bumped; older states load with the byte read as the level).

**GTROM (111), promoted to Curated.** Three documented behaviours were missing:

- the latch decodes `/ROMSEL`, A14 and A12 high, which is `$5000-$5FFF` and
  `$7000-$7FFF` only, and a read there latches the value floating on the bus
  (`Mapper::notify_floating_read`);
- each nametable page is 8 KiB covering `$2000-$3EFF` unmirrored, so
  `$3000-$3EFF` is bonus RAM (`Mapper::nametable_unfolded`);
- PRG is an SST39SF040 that games rewrite to save.

The flash model is `sst39sf040.rs`, written from the datasheet's command table:
byte program, 4 KiB sector erase, chip erase and software ID. Programming only
clears bits. Operation time is not modelled, so every command completes within
its write. The flashed image is the board's battery save. It is
exposed through a new `Mapper::save_data` seam rather than `sram()`, which keeps
meaning "the RAM in the `$6000` window", the thing the open-bus rule, the
libretro memory map and RetroAchievements rely on. `parse` marks the cartridge
battery-backed. The desktop `.sav`, the mobile bridge and libretro's `SAVE_RAM`
all persist `save_data()`, a power cycle keeps it, and a power-on movie resets
it with `clear_save_data`, which on a flash board restores the ROM as loaded
rather than zero-filling it. A save state carries only the 4 KiB sectors that
differ from the ROM. The desktop keys `.sav` files by the ROM's hash, so a
flash image is never applied to a different ROM. RetroArch keys saves by content
name, so a renamed or updated ROM can load an older image there.

UNROM 512 (30) uses the same model on its flashable wiring, which needs the
flash window AND CHR-RAM. The CHR-ROM images headered as mapper 30 are Waixing
FS005 `.WXN` conversions (`UNROM_512.md`). Their MMC3-style register writes
reached the flash in this release's first draft and rewrote 21,602 bytes of
*Shui Hu Zhuan*; they are never flashed. The four-screen board now maps the last
8 KiB of its 32 KiB CHR-RAM over `$2000-$3EFF`, where it used to approximate
that as single-screen.

The promotion is backed by the CC0 fixture in `roster_boards.rs`: the register
window, the floating-read latch, bonus RAM and a byte program through the real
bus, plus the battery flag. The old tier note named "*Ninja Ryukenden*" as
GTROM's only dump. That image is a different board, an MMC1 variant with
CHR-ROM that the page describes only as "non-serialized", and it is not
supported.

**Mutation proof.** 31 mutants, each reverting one documented behaviour above
(an equation, a mask, a lock, an IRQ direction, a dispatch, a hook call, a save
path), were all CAUGHT by the unit tests or `roster_boards.rs`. Two needed a new
test first: the bus's floating-read call, which no mapper-level test can reach,
and the PPU's unfolded `$3xxx` path. The record is in the v2.9.6 plan.

### MMC1 boards with two RAM chips (`T-MMC1-SOROM-NVRAM-BANK`, v3.8.3)

SOROM and SZROM carry two 8 KiB RAM chips and one battery. Two sources say where it is:

- kevtris, from a NES-SOROM cartridge he examined
  (`http://kevtris.org/mappers/mmc1/NES_SOROM.html`): "Bank 0 is not battery backed, while
  Bank 1 is."
- NESdev wiki, *MMC1*, the notes on the boards' solder pads: "The first RAM chip will not
  retain its data, but the second one will", of both boards.

So bank 1 is the save, and bank 0 is volatile: it powers on as other volatile RAM does and is
in no save file (`Mmc1::with_one_battery_chip`).

- **Which bit selects the bank.** On a SOROM, which has 8 KiB of CHR, bit 3 of the CHR
  register in use; on an SZROM, with 16 to 64 KiB, bit 4, which is then no line of the CHR. Until v3.8.3 the second bank of an
  SZROM could not be reached at all. (kevtris gives a SOROM bit 4 in 4 KiB CHR mode. The
  wiki's pinout has the RAM's line on the same MMC1 output in both modes, which is bit 3, and
  that is what is built.)
- **What says it is such a board.** An NES 2.0 header with 8 KiB of PRG-RAM and 8 KiB of
  PRG-NVRAM, on a board with a line for the second bank; the wiki names the same test for
  SZROM. The name `SOROM` in a UNIF image. Where a header says otherwise it decides: 16 KiB
  of PRG-NVRAM is all saved, and so is the one 32 KiB chip of an SXROM (`$90`).
- **iNES 1.0** has no field for it. Such an image gets the nominal 8 KiB, one bank, and all
  of it is the save, as before. The game database has a column for RAM banks that is 0 in
  every row, so it cannot tell either: a dump of a two-chip board needs an NES 2.0 header.
- **A Vs. System's** work RAM is the cabinet's, whatever the header's sizes say.
- **Saves of up to v3.8.2** are 16 KiB, both banks. They load: the second half is the save.
  The one exception is an SZROM's whose second half is all zeros. Both of its banks were bank
  0 then, so its first half is what the game saved. The file is kept as it was, as
  `<its .sav>.before-v3.8.3` (`<key>:before-v3.8.3` in a browser), and the next write is
  8 KiB. A 16 KiB file that is put there later is copied too: under the first free name of
  `.before-v3.8.3`, `.before-v3.8.3.2` to `.9`, and the same bytes once.
  If a copy cannot be made, or no name is free, the file is left alone: the
  session plays without it, saves nothing, and the player is told. An 8 KiB file goes into bank 1. A v3.8.2 or older RustyNES refuses the 8 KiB file
  and leaves it alone; give it the kept copy.
- **libretro** goes on showing the frontend 16 KiB. RetroArch loads a `.srm` by copying its
  start into the buffer, so with 8 KiB asked for, bank 0's half of an older file would have
  gone into the save. The 16 KiB are a buffer of the core's, zeros and then the save, and
  bank 0's bytes never get there: with them, the file of an SZROM game that has saved nothing
  looked like one of v3.8.2, whose first half is the save. A shorter `.srm`, 8 KiB from another
  program, goes into bank 1: the core marks the second half before the load and sees whether
  the file reached it (`two_chips.rs`). The mark is an erased chip, `$FF`, since a frontend that
  leaves before the first frame writes it into the `.srm`. A save that is `$FF` from end to end is
  shown in both halves, since the first is read when the second looks untouched. Such a save in a
  v3.8.2 file is not: there the first chip's bytes are taken for the save.
- **Save states** of before load. An SZROM's has the state version 3 now; one of version 2
  gives both banks what bank 0 had, which is what its program saw in both.

### An MMC5's save under an iNES 1.0 header (v3.8.4)

The board has 64 KiB of RAM here whatever the header says, and what is saved is what the header
states. An iNES 1.0 header states nothing. RustyNES takes it for 8 KiB, bank 0, and the MiSTer core
for all 64 KiB, bank 0 first. So the file decides:

- **A game that loaded 64 KiB** saves 64 KiB, for as long as it is open and, since the file is then
  that long, whenever it is opened again. Every byte of every bank is in it, and a change in any bank
  is written. Nothing is lost, so no copy is kept.
- **A game that loaded 8 KiB, or had no save,** saves 8 KiB, as up to v3.8.3. Its program can write
  to the other banks, and that is not in the file, as it never was.

Any other length is refused, and so is a 64 KiB file where an NES 2.0 header states less.

- `Nes::save_data` is the save, of either length. `Nes::sram`, which the memory maps,
  RetroAchievements, the debugger and the race checkpoints go by, is the same 8 KiB in both cases.
- **A save state** holds all 64 KiB in both cases, as it has since v2.7.2, in the same layout. It says
  nothing about the file: loading one brings its bytes, and the save stays as long as it was.
- **A power cycle** keeps the save and its length. **A start without the save** (a movie, a netplay
  match, a race) clears all 64 KiB, and the length is 8 KiB again until the host gives the player's
  save back, so the start is the same whatever file a player has.
- **A corrected header.** The game database writes an iNES 1.0 header as NES 2.0 to give it a region
  or a submapper. The 8 KiB in it are then the nominal ones still, and bits 2 to 7 of byte 14, which
  NES 2.0 reserves, say so (`RAM_UNSTATED_MARK`), in memory only.
- **libretro** does not learn how long a `.srm` is, and a frontend copies no more of it than there is
  room for. So the room is 64 KiB until the game first runs or a state is made or loaded, in a buffer
  of the core's that holds a pattern. What the file did not reach still has the pattern then, and the
  size becomes that of the save, 8 or 64 KiB (`unstated_ram.rs`). The
  pattern is a hash of each byte's place, and fewer than 16 bytes of it before the end of an 8 KiB bank
  are taken for the file's own, so a file of whole banks arrives to the byte. Of one that ends inside a
  bank, which no battery RAM does, the rest is zeros. A frontend that does not ask for the size again writes 64 KiB, with the pattern behind bank 0. The core reads that
  as the 8 KiB save it is, and so keeps it one.

### Mapper 157 — Bandai Datach Joint ROM System (v3.2.0)

Written from `nesdev_wiki/INES_Mapper_157.xhtml` and the pages it links
(`Bandai_FCG_board`, `Bandai_Datach_pinout`, `INES_Mapper_016`). No other
emulator's source was read; the page's link to FCEUX's barcode code was
deliberately not followed. Curated (D23, `docs/compatibility.md`).

| iNES | Sub | Board (page) | Tier | IRQ | Notes |
|------|-----|--------------|------|-----|-------|
| 157 | — | Datach main unit + LZ93D50 game cartridge (`INES_Mapper_157`) | Curated | LZ93D50 (latched 16-bit M2) | A `FcgVariant::Datach` in `m016_bandai_fcg.rs`, built by `BandaiFcg::new_datach`, outside the file's derived EEPROM region except for one opt-in flag (below). Registers mask `$800F` in `$8000-$FFFF` only. `$8008` PRG bank at `$8000` (last bank fixed at `$C000`), `$8009` mirroring, `$800A-$800C` IRQ: as mapper 16 submapper 5. 8 KiB of unbanked CHR-RAM; no CHR banking. `$8000-$8003` bit 3 is the external X24C01's SCL (CHR A13 OUT); `$8004-$8007` do nothing (PA12/PA13 grounded). `$800D` bit 5 is the internal 24C02's SCL, bit 6 both chips' SDA. `$6000-$7FFF` reads: bit 4 the two EEPROMs' data out ANDed, bit 3 the barcode reader. |

**The two EEPROMs.** The main unit's 256-byte 24C02 is always present. The
game cartridge's 128-byte X24C01 exists only when the NES 2.0 header declares
PRG-NVRAM (byte 10 `$10`, *Battle Rush*); it is reached through the existing
X24C01 state machine, on its own clock.

**The battery save holds both (v3.4.0, `T-DATACH-EXT-EEPROM-BATTERY`).** The
board keeps every EEPROM's cells in one image (`BandaiFcg::nv`; the chip
models hold only their protocol state and are handed their slice), and that
image is `sram()` / `save_data()`, so every host persists it through its one
battery file with no host-specific layout code. The layout is fixed and
documented:

| Offset | Bytes | Chip |
|---|---|---|
| `$000-$0FF` | 256 | the main unit's 24C02 |
| `$100-$17F` | 128 | the cartridge's X24C01 (*Battle Rush* only) |

A Datach game without the cartridge chip saves the 256 bytes it always did.
The size is fixed by the header, so a host sees one stable length per ROM,
which libretro's `RETRO_MEMORY_SAVE_RAM` needs. Until v3.4.0 the battery
save was the 24C02 alone and *Battle Rush*'s cartridge-side save was lost at
every power-off (it was kept only in save states).

- **A v3.3.0 save still loads.** *Battle Rush*'s v3.3.0 `.sav` is the 24C02's
  256 bytes. It is the prefix of today's image, so it loads into the 24C02,
  and the cartridge chip is set to its erased state (`$FF`), which is what a
  v3.3.0 session started it at. The board says which lengths it takes
  (`Mapper::accepts_save_len`: its save size, plus 256 on this one board) and
  loads them (`Mapper::load_save_data`); the desktop, web and mobile hosts
  call those instead of comparing lengths themselves, so the rule lives in
  the board. Any other length is refused and the file left untouched, as on
  every board. The next write after a change stores the full 384 bytes.
  libretro needs nothing: RetroArch copies a shorter `.srm` into the start of
  the buffer (`content_load_ram_file` in its `save.c`), which is the 24C02.
- **The main unit's memory is shared** (v3.8.3, `T-DATACH-SHARED-MAIN-UNIT`), as the page
  asks and the hardware has it: what one Datach game stores in the adapter the next one
  finds. The board says how much of its save that is (`Mapper::shared_save_len`: the
  first 256 bytes), and every host keeps those in one record beside the games' own:
  `datach-main-unit.sav` in the desktop's and the phones' `battery` directory and in the
  libretro core's `RustyNES` save directory, `datach-main-unit:battery` in a browser.
- **Where the Datach's memory is saved.** Each byte has one home. The shared record holds
  the main unit's bytes, the game's own save the cartridge's. The own save goes on
  beginning with 256 bytes of the main unit, as every version has written it, but from
  v3.8.3 on they are only copied through, never changed: they are what stood there before.
  The same on the desktop, the phones and in a browser:

  | | the main unit's bytes | the cartridge's bytes |
  |---|---|---|
  | a game starts with | the shared record; without one, the first 256 bytes of its own save; without that, erased memory | its own save |
  | starting writes | nothing | nothing |
  | a change is stored in | the shared record | its own save, behind the 256 bytes as they were (erased, if there was no save) |
  | the record cannot be used (unreadable, or not 256 bytes) | from the own save; not stored, and the player is told; the record is not touched, also when it turns bad during a game | as always |
  | the own save cannot be used | the game plays without a save and stores nothing in either; the player is told | |

  So opening a game replaces nothing a player had. Memory that is all zeros or all `$FF`
  and was so when the game started is not stored: nobody has used it yet, and an empty
  record would stand before the older save of another game. A game that erases memory
  which was in use does store it.
- **Two games one after the other, or at once.** The last one that changes the main unit's
  memory wins, and a session that changes nothing writes nothing. The game that leaves
  stores its last change before the next one reads (Android: when the two change places;
  a browser: its writes and the next read are in that order, and a write that was refused is
  what the next game starts from). What a game that has been left stores later than that goes in
  only while no later game has written the record, so it never undoes the next one's.
- **The price.** v3.8.2 and other emulators read only the own save, whose first 256 bytes
  are from before v3.8.3: there the main unit's memory is as it was then. The same bytes of a second game that had its own copy are
  out of sight once there is a shared record. To make one of them the shared one, close the
  game and copy it: `head -c 256 <its .sav> > datach-main-unit.sav`.
- **libretro** is the exception: the frontend writes the live memory, both chips, into the
  `.srm`. Its first 256 bytes are therefore what the main unit holds now, and an older
  RustyNES finds them there. Before the shared record first takes the place of other, used
  bytes, the core copies the save once to `<ROM hash>.before-shared.srm` in its
  `RustyNES` save directory; without that copy the record is not used, and the player is
  told. The memory is opened before the game's first frame, or before the first state it is
  given or asked for: the frontend fills the save buffer after `retro_load_game`, and a
  state brings the memory of the machine it is from. The frontend answers for the `.srm` itself.
- **A resumed state.** Android resumes a game from the state of its last session and gives it the shared memory
  afterwards: another game may have changed it since. A state the player loads brings its own
  memory, which is then stored like any change.
- **Movies and netplay start from erased chips.** A power-on movie and a netplay
  session clear the save data (`clear_save_data`). Every chip of mappers 16, 157
  and 159 clears to `$FF`, the contents of a board nobody has saved to, so such a
  session starts where a first boot does. Until v3.8.2 (`T-EEPROM-MOVIE-CLEAR`,
  emulation epoch 15) only the cartridge's chip did, and the 24C02 was zeroed.
- **A Power Cycle now keeps the cartridge chip** on *Battle Rush*, as it
  keeps every battery save (`Nes::power_cycle`, v2.9.0); in v3.3.0 the
  rebuild erased it. A console keeps an EEPROM across power-off. Power Cycle
  is refused during a movie or netplay session, so no replay sees it.
- **The header's battery bit does not decide (v3.8.2,
  `T-EEPROM-NO-BATTERY-BIT`).** An EEPROM needs no battery, and many dumps of these
  games have a header without the bit, so nothing they saved was kept. Wherever a
  board of mapper 16, 157 or 159 is built with an EEPROM, `Cartridge::has_battery`
  is set: the hosts persist it and a Power Cycle keeps it. Two kinds of mapper 16
  image are built without one and stay as they were: submapper 4, whose board has
  none, and an NES 2.0 image of submapper 5 that declares no PRG-NVRAM and has no
  battery bit. Every other mapper 16 image is built with a 24C02 that is kept. That
  includes submapper 0, which an iNES 1.0 header always gives, and also where an
  NES 2.0 header of submapper 0 declares no save memory. A game that never writes
  the chip leaves it erased, and a host writes no file for contents that have not
  changed.
- **Save states are byte-identical to v3.3.0.** The blob still writes the
  main chip's 256 bytes where it always did and the cartridge chip's 128 in
  the mapper-157 tail; `eeprom_save_state_bytes_are_unchanged_since_v3_3_0`
  pins the blobs of mappers 16, 159 and 157 (with and without the cartridge
  chip) to hashes taken from the v3.3.0 code before the change.

**The 24C02 random read (`keeps_word_address`).** A 24C02 random read is a
dummy write of the word address, a repeated START, and a read-mode device
select; the read starts at the address just written. The existing model
cleared the address on every START, so every random read began at `$00`.
*Ultraman Club* reads its file table that way: with the address cleared it
reformatted the EEPROM at every boot and stopped on "no free block"; *Dragon
Ball Z* and *SD Gundam Wars* listed garbage save files. Mapper 157's 24C02
keeps the address across a START, written from that protocol description;
with it all three reach their titles and *SD Gundam Wars* lists four empty
files. Keeping the address is a property of the 24C02, so v3.2.0 applies it to
every board that carries one: mapper 16's LZ93D50 + 24C02 too
(`m016_24c02_random_read_starts_at_the_written_address`, which read `$FF`
from the cleared address before). No `external_coverage` baseline of the six
staged mapper-16 dumps, nor of 157 or 159, moved; it falls under v3.2.0's
`EMULATION_EPOCH` 4 all the same. The X24C01 (mapper 159, and the Datach's
external chip) is unchanged: it takes its word address after every START, so
clearing it there is unobservable.

**Power-on EEPROM contents.** `$FF` throughout. Every game detects that as
unformatted and formats it on first boot (*Ultraman Club* writes `BA` then
its tables, *Dragon Ball Z* `BA` and `BB`).

**The barcode reader** (`crates/rustynes-mappers/src/datach_barcode.rs`). The
page says only that bit 3 returns "a sequence of light and dark periods" as a
card is swiped. The core takes a 13- or 8-digit JAN / EAN code
(`Nes::scan_barcode`, validated at the boundary, wrong check digit included,
as `BarcodeScanError::Malformed`), draws its symbol from the published
EAN-13 / EAN-8 tables (95 / 67 modules), and presents it on bit 3 one module
per 1,000 CPU cycles, between 128 light modules of card margin on each side.
Bit 3 reads 1 over light and 0 over a bar and when no card is passing. The
polarity, the idle level, the module time and the margin are not documented
anywhere found; they were measured black-box against the games:

| Choice | Measurement |
|---|---|
| light = 1, bar = 0 | With the opposite polarity no game reacted to any code at any speed. |
| idle = 0 (dark) | Idle-light left *Battle Rush*'s title showing one of its three menu items and ignoring A. |
| 1,000 cycles / module | Accepted windows (128-module margins): *Dragon Ball Z* Karin's room 200-3,000, *SD Gundam Wars* Barcode Lab 200-3,000, *J.League* team select 400-8,000. |
| 128-module margins | With 32, *Dragon Ball Z* needed 700 or more cycles per module. |

A swipe is therefore about 0.2 s of emulated time, advanced from the mapper's
M2 hook (no wall clock), and its in-flight position is in the mapper's save
state. What the games did with a scan (pinned in `external_extended.rs`):
*Dragon Ball Z* Karin's room turns 4006381333931 into Dende and 96385074 into
Android 18 (HP 96000 / BP 86750 / DP 12750); *SD Gundam Wars*' Barcode Lab
turns 4006381333931 into Rafflesia and 96385074 into the RX-78 Gundam;
*J.League* answers an arbitrary code with "not a team card", having decoded
it. *Ultraman Club*, *Yu Yu Hakusho* and *Battle Rush* boot and play, but a
screen that reads a card was not reached in testing, so the reader is not
verified on them.

**Save state.** The Bandai FCG blob keeps version 2. Mapper 157 appends a
tail after the fields every variant writes: the external SCL level, the
X24C01's 128 bytes when present, and the reader (module count, position,
cycles left, the modules bit-packed). No earlier blob of mapper 157 exists, so
nothing else's layout changed and no version moved; `PPU_SNAPSHOT_VERSION` and
`EMULATION_EPOCH` are untouched, because no frame of any game that loaded
before this change is different.

**Movies and netplay.** A scan is an input that changes emulation. Since
v3.5.0 a `.rnm` movie records it (format 7, `ExtraInput::barcode`, on the
frame the scan preceded: `Nes::barcode_this_frame` holds it until the next
frame starts) and playback swipes it again; netplay still does not carry it. A
host must refuse a scan during movie playback or a netplay session, rather than
let it desynchronise; the desktop does (`session_policy`'s `BarcodeScan`, the
reason shown in the menu, the window and the status line), and allows it while
a movie records. The libretro core, the mobile apps and Lua expose no scan
yet.

**Open bus.** The six undriven bits of a `$6000-$7FFF` read are open bus on
the board and read 0 here, as on mapper 16: the bus consults a partial
driven-bit mask only for `$4020-$5FFF`.

**Mutation proof.** Six mutants, each caught by the unit tests: an L-code
entry, a first-digit parity row, the bit-3 polarity, the external SCL bit,
the 24C02 `keeps_word_address` flag, and the EEPROMs' AND. The polarity and
the EEPROM flag were also caught by the game-level snapshots.

### v3.2.0 — MMC3-derived and multi-mode boards (`mmc3_boards_ext.rs`, `m116_somari.rs`)

Written from the vendored NESdev pages named in the table; no
reference-emulator source was read. The boards live in a new module,
`mmc3_boards_ext.rs`, because their board logic sits in FRONT of the MMC3 (a
register address and index scramble) or rewires the PPU address lines the MMC3
sees, where the `mmc3_boards.rs` boards only post-process its bank outputs. The
MMC3 is still the project's own `Mmc3` used as a register file and IRQ counter.
A family is **Curated** on a D23 record (`docs/compatibility.md`, "Curated
evidence from local dumps"): a local dump that boots to its title, pinned by a
boot snapshot in `external_extended.rs` and a committed screenshot.

| iNES | Sub | Board (page) | Tier | IRQ | Notes |
|------|-----|--------------|------|-----|-------|
| 114 | 0/1 | SuperGame / Hosenkan MMC3 scramble (`INES_Mapper_114`) | Curated | MMC3A (alternate) | Register addresses and `$8000` indices permuted per the page's two tables (submapper 1 is Boogerman's pattern). `$6000` (`M.S. BBBb`) is an NROM override of both PRG halves, NROM-256 when S is set; `$6001` bit 0 is CHR A18. Both answer whatever `$A001` says ("not connected to the MMC3 clone's WRAM interface"). The page gives their mask as "probably `$E001`"; that mask is used. GoodNES labels *Boogerman* (Sugar Softec) mapper 215, the assignment the 215 page says was withdrawn; it never writes `$5007` and boots only as 114.1, so its D23 record uses a copy with a NES 2.0 114.1 header (`Nes::rom_sha256` excludes the header, so the identity is the dump's). |
| 182 | — | (`INES_Mapper_182` → `INES_Mapper_114`) | Curated | as 114 | A duplicate of 114: the 182 page is a redirect, and the 114 page says Hosenkan's 182 games write 0 to `$6000`/`$6001` once and never again. Dispatched as 114 submapper 0; the full 114 model is kept rather than the "no `$600x`" simplification, since the zero writes leave it in the MMC3's own banking. |
| 116 | — | SOMARI-P, Huang-1 / Huang-2 (`INES_Mapper_116`) | Curated | MMC3's, in MMC3 mode only | In `m116_somari.rs`, not the MMC3 module: a supervisor at `$4100` (mask `$E100`) selects a simulated VRC2b (0), MMC3 (1) or MMC1 (2, 3), and bit 2 is CHR A18 in every mode. Each chip keeps its own registers (the project's `Mmc3` and `Mmc1` as register files, the VRC2 written here from `VRC2_and_VRC4`); only the selected one takes `$8000-$FFFF` writes and drives banks, mirroring and the IRQ line. VRC2 PRG / mirroring / PRG answer in all of `$8xxx` / `$9xxx` / `$Axxx`; its CHR selects power up at `$FF`. Switching INTO MMC1 mode empties the serial shift register (new `Mmc1::reset_shift_register`, which leaves `control` alone). Huang-2 (MMC1 PRG written one bit left) is picked by the page's heuristic, PRG and CHR both 128 KiB. Not on the page, chosen here: power-on in VRC2 mode (the page's note that *Somari* relies on the VRC2's power-up CHR value implies it); deselected chips keep receiving A12 and CPU-cycle clocks. Not modelled: the VRC2 `$6000` microwire latch and submapper 3 (one sentence on the page, no registers). All four staged dumps (Somari, Kart Fighter, Garō Densetsu Special, A.V. Girl Fighting) cycle the supervisor through all three chips while initialising and then run in MMC3 mode, so the boot snapshots do not reach the VRC2 and MMC1 bank details, which are unit-tested only. *Samurai Spirits (Rex Soft)* and *Chuugoku Taitei (Sachen)* are labelled 116 by GoodNES; `INES_Mapper_014` names the former (the 8-character Rex Soft version) as mapper 14, and neither was tried here. |
| 165 | — | MMC3 + MMC2 latch (`INES_Mapper_165`) | Curated | MMC3 (Sharp) | The page is Disch's notes only, so three readings are this model's. (1) A 4 KiB CHR page is the MMC3 register over 4 (`$0000`: R0 / R1, `$1000`: R2 / R4 by latch), page 0 being the 4 KiB CHR-RAM and page n reading ROM at n x 4 KiB; `$8000` bit 7 has no effect. (2) The latches are the MMC2's (`$0FD8` / `$0FE8` exactly; `$1FD8-$1FDF` / `$1FE8-$1FEF`), switching after the read. The notes' remark that the game reads "`$xFD0` or `$xFE0` via `$2007`" is not taken as a trigger: triggering on all of `$xFD0-$xFDF` drew a stray bar before every intro line on the Fire Emblem translation, the MMC2 triggers draw it clean. (3) 8 KiB of work RAM by default ("SRAM enabling ... as on your vanilla MMC3"): without it *Fire Emblem Gaiden (Ch)* draws its title as garbage. CHR reads are impure (`chr_reads_are_pure` is false). Curated on its D23 records under this release's rule; under v2.9.6's page-only rule a Disch-notes page would have been BestEffort. |
| 197 | 0-3 | MMC3 with 2 / 4 KiB CHR banks (`INES_Mapper_197`) | Curated | MMC3 | Modelled as the page's WIRING, not its bank table: the MMC3 sees PA10 = PPU A11, PA11 = GND (sub 0, 3), Vcc (sub 1) or PPU A11 (sub 2), PA12 = PPU A12; its CHR outputs A10-A17 drive ROM A11-A18 and PPU A10 drives ROM A10. The page's tables for submappers 0-2 follow (unit-tested row by row), and `$8000` bit 7, which the page does not mention, still swaps the pattern tables as the MMC3 would. Submapper 3's `$6000-$7FFF` register (`S..P`: PRG A17 = P when S is set) is on the WRAM interface, so it is taken only while `$A001` allows a write. PRG, mirroring and IRQ are mapper 4's (Sharp). iNES 1.0 images are wired as submapper 0; the page's submapper 1 / 2 games are identified by PRG CRC32 there, which belongs in the per-game database, and no dump of either is staged. |
| 215 | 0/1 | Sugar Softec UNL-8237 / UNL-8237A (`INES_Mapper_215`) | Curated | MMC3 (Sharp; the page names no revision) | `$5007` (mask `$F007`) selects one of eight scramble patterns (0, 2, 5, 6, 7 are the identity; 1, 3, 4 per the page's tables). `$5000` `MCS. BBBb` is 114's NROM override plus `C`, the 128 KiB mode that replaces PRG A17 / CHR A17 with `$5001` bits 4 / 5; `C` is applied after the NROM override, since the page describes it as a substitution on the A17 line both drive (the order is not stated). `$5001` is the outer bank (sub 0: PRG A18-A19 = bits 0-1, CHR A18-A19 = bits 2-3; sub 1: PRG A18/A19/A20 = bits 0/1/3, CHR A18-A20 = bits 1-3), power-up `$xF` (taken as `$0F`) and restored on a console reset; `$5000` and `$5007` power up `$00`. No WRAM unless a NES 2.0 header declares it. The page's index tables were checked black-box: pattern 1 (the *Super 808* menu, then *Aladdin* selected from it) and pattern 4 (*Mortal Kombat 3 Extra 60*) both run, and pattern 1's index table is the inverse of 114 submapper 0's, as printed. The "alternative outer bank registers in the `$6xxx` range" some multicarts carry are not modelled. |

### v3.2.0 batch: TXC, Tengen, Taito, Waixing, reset multicarts, FFE

Written from the vendored NESdev page named in each row; no reference-emulator
source was read. A family is **Curated** when its page gives exact register
masks AND a local dump boots to a correct title or gameplay screen, recorded
under D23 in `docs/compatibility.md` (title, header-excluded SHA-256, frames,
committed screenshot) and pinned by a byte-identity boot snapshot in
`external_extended.rs`. Otherwise it is **BestEffort**, with the reason here.

| iNES | Sub | Board (page) | Tier | IRQ | Notes |
|------|-----|--------------|------|-----|-------|
| 172 | — | Super Mega P-4070, JV001 (`INES_Mapper_172`, `INES_Mapper_136`) | Curated | — | `m172_m173_txc.rs`. The JV001's Input / Register / Output with CPU D0-D5 wired in reverse; Mode and Invert from CPU D5. `$8000-$FFFF` latches Output (CHR bank = Output & 3 in chip order) and sets mirroring from Invert (H when clear, V when set); the header's mirroring holds until then. PRG fixed 32 KiB. `$4100` reads drive D0-D5 only. *1991 Du Ma Racing* passes its protection check and plays. |
| 173 | — | Idea-Tek ET-xx, 05-00002-010 (`INES_Mapper_173`) | Curated | — | Same module. P/R/Output 3 bits, S/C/V 1 bit; `$4100` reads `[xxxx SRRR]` with S XOR V, D4-D7 open bus. CHR bank = (Output & 1) \| (~V << 1), V read live. Hard-wired mirroring. *Xiao Ma Li*'s 8 KiB EPROM with `/PGM` on pin 27 is not modelled beyond wrapping (the page does not say what a disabled CHR read returns). The TXC *Mahjong Block* (CRC32 `0ACFC3CD`), commonly headered 173, is a mapper 132 board per both pages: as 173 it draws garbage, as the page predicts. |
| 158 | — | Tengen 800037 (`INES_Mapper_158`, `RAMBO_1` Variants) | Curated | RAMBO-1 (A12 / CPU) | `Rambo1::new_m158` in `m064_rambo1.rs`: the RAMBO-1 with CHR A17 on CIRAM A10, as TLSROM is to MMC3. Nametable *n* takes bit 7 of the 1 KiB bank in slot *n* of `$0000-$0FFF`, after the C and K bits (R0/R1 in 2 KiB mode, R0/R8/R1/R9 with K, R2-R5 under C). `$A000` is not connected. Mapper 64's path is unchanged. The NES 2.0 *Alien Syndrome (USA) (Unl)* is the dump; the GoodNES `(Tengen) [!]` image has the same body headered as 118, and the game database lists that CRC as 118 (its NES 2.0 guard leaves the 158 header alone). |
| 207 | — | Taito X1-005, CHR A17 mirroring (`INES_Mapper_207`) | Curated | — | `TaitoX1005::new_m207` in `m080_taito_x1_005.rs`: the X1-005 with CHR A17 on CIRAM A10, so bit 7 of `$7EF0` pages nametables `$2000`/`$2400` and bit 7 of `$7EF1` pages `$2800`/`$2C00` (1scA / 1scB / H). `$7EF6-$7EF7` are ignored. Everything else is mapper 80's, whose path is unchanged. Evidence is the English translation, which carries a 207 header; the original Japanese GoodNES `[!]` is headered 80, and the game database lists its CRC as 80 too, so it does not reach this board. The boot snapshot plays into stage 1 (`Held`: the menu ignores one-frame taps). |
| 252 | — | Waixing VRC4 clone (`INES_Mapper_252`) | Curated | VRC4 (scanline / CPU) | `m252_waixing_vrc4.rs`: the project's `Vrc4` wired as mapper 23 submapper 2 (VRC4e: chip A0 = CPU A2, A1 = CPU A3) with its 8 KiB PRG-RAM and IRQ, plus 2 KiB of CHR-RAM: a 1 KiB slot whose bank register holds exactly 6 or 7 reads and writes RAM instead of CHR-ROM. The page names only the page numbers; a whole-value match is the plain reading, and *San Guo Zhi* rules out a 3-bit match (it would turn the portraits' ROM pages 14 and 23 into RAM). Booting it found the VRC4 IRQ mode-bit inversion described below. Mapper 253's older model in `waixing.rs` is not reused. |
| 6 | 0-7 | FFE Magic Card 1M/2M extraction (`INES_Mapper_006`, `Super_Magic_Card`) | Curated | card counter (M2 / PA12), FDS adapter timer | `ffe_super_magic_card.rs`: a model of the Super Magic Card in Play mode (512 KiB PRG DRAM, 256 KiB CHR-RAM, 32 KiB WRAM, 4 KiB scratch RAM; the image loaded at the start of each). The submapper is the initial latch mode (iNES 1.0 = 1, UN1ROM+CHRSW); all eight latch modes, the 2M and 4M modes, 1 KiB CHR, CHR-RAM nametables, MMC4 mode, the `$42Fx` write-enable, the card's 16-bit up-counter and the FDS adapter's 149 1/3-cycle disk IRQ (`$4025` bit 7, `$4024` acknowledge) are modelled. The trainer loads at `$7000`, and a power-on reset runs `JSR $7003` then the game's vector through a six-byte overlay at `$7200`. GUI and pass-through modes are not modelled. The mirroring-type encoding `A0 << 1 \| D4` is the only one consistent with the page's two initial values. *Contra (J) [hFFE]* draws stage 1 with a black background under its header's horizontal mirroring and correctly under vertical: the game never writes `$42Fx`, so the header decides, and this dump's header bit looks wrong; it is not staged. *Kaiketsu Yanchamaru (J) [hFFE]* (no trainer) boots to a grey screen: its reset vector in every PRG page points at data, so it needs a set-up the dump does not carry; not staged. |
| 8 | — | FFE GNROM-mode extraction (`INES_Mapper_008`) | Curated | as 6 | "A synonym of Mapper 6 submapper 4": the same card in latch mode 4 (32 KiB PRG `D5-D4`, 8 KiB CHR `D1-D0`, CHR write-protected). The two *Doraemon World 3* hack images in `mapper-072-Jaleco72/`, whose masked dirty header is mapper 8, now boot and leave `external_coverage`'s `UNSUPPORTED` list. |
| 17 | 0-3 | FFE Super Magic Card extraction (`INES_Mapper_017`) | Curated | as 6 | The same card starting in 4M mode with `$4504-$4507` on the image's last four 8 KiB banks and 1 KiB CHR enabled (`$4500 = $47`). The submapper is the trainer's load address (`$7000`, `$5D00`, `$5E00`, `$5F00`), and a power-on reset jumps to it instead of the vector. `$4510-$4517` start at 0-7 (the page gives no value). |
| 235 | — | "Golden Game" 150-in-1 / 260-in-1 (`INES_Mapper_235`) | Curated | — | `m235_golden_game.rs`. Address latch `1xMP RNBB xxxA AAAA`: 32 KiB page A within the 1 MiB socket B; R = 1 maps half P of it twice; M picks CIRAM A10 from PPU A11 / A10 (H / V) and N forces page A (1scA), per the page's 74'153 description. RESET and power-on clear the register ("All eleven bits ... cleared on reset"). Sockets: a 4 MiB image fills all four; a 2 MiB image is sockets 0 and 2 ("00b = ROM 0, 10b = ROM 1"); 1 MiB or less is socket 0; an empty socket is open bus. The GoodNES `260-in-1 [p1][!]` header has iNES byte 4 = 0 for its 4 MiB, which iNES cannot express, so `parse` reads no PRG; it is staged with a NES 2.0 header (PRG MSB 1) and its body unchanged. |
| 230 | — | 22-in-1, reset-switched (`INES_Mapper_230`, Disch's notes) | BestEffort (the power-on mode and the reset behaviour are the model's choices; `docs/compatibility.md`) | — | `m230_reset_multicart.rs`. Chip 0 (first 128 KiB, *Contra*): `[.... .PPP]` 16 KiB at `$8000`, page 7 fixed at `$C000`, always vertical. Chip 1 (next 512 KiB): `[.MOP PPPP]`, O = 0 one 32 KiB window at P >> 1, O = 1 page P twice, M = 0 horizontal. The console RESET (`Mapper::reset`) toggles the chip and clears the register. The notes leave the power-on mode and the register across a toggle open: this board powers on in *Contra* and clears the register, and the dump behaves that way (title at power-on, menu after RESET). BestEffort under D23 (ADR 0011, maintainer 2026-10-09): the notes do not state the power-on mode or what RESET does to the register, and the model's choices were never tested against an alternative. |

**VRC4 `$9000` group decoded by chip register (v3.7.4).** `m021_vrc4.rs`
(mappers 21, 23 and 25 apart from the VRC2 submappers, and the 183 and 252
boards built on it) chose the PRG swap mode against mirroring by the chip's
A0, so chip `$9002` wrote the mirroring and chip `$9001`/`$9003` the swap.
`VRC2_and_VRC4` ("Registers"): "VRC4 only has mirroring control at $9000
only. $9002 is used to select PRG swap mode instead"; `$9003` is the external
select, and `$9001` does nothing on a VRC4. The decode now follows that, per
variant through `vrc_a_bits` (`vrc4_9000_group_is_decoded_by_chip_register`
holds all six variants' addresses to it), and mapper 183's wrapper no longer
translates its writes around the old decode. An explicit NES 2.0 submapper (1 or 2 on
mappers 21, 23 and 25) now decodes only its variant's pair of lines, so a
write on a line its board leaves unconnected aliases the register it would on
the board; submapper 0 keeps the OR of both candidate lines
(`vrc4_explicit_submapper_ignores_unconnected_lines`, review of #713).

**VRC4 WRAM control (v3.8.2, `T-VRC4-SWAP-WRAM`).** Bit 0 of chip `$9002`: "When
'W' is clear: the 8 KiB page at $6000 is open bus, and WRAM content cannot be read
nor written" (`VRC2_and_VRC4`). The bit used to be dropped and the RAM always
answered. It is obeyed where the header names a VRC4: mapper 21, and 23 and 25 with
NES 2.0 submapper 1 or 2. Without a submapper 23 and 25 may be a VRC2, which has no
such register, so their RAM stays on the bus. The page does not give the bit's
power-on value; it starts clear, as the chip's other registers do here. The clones
built on this core (27, 183, 252, 266, 298, 529, 530) are not on the page and keep the
RAM. A save state from before loads with the bit set. The other half of the ticket,
which register holds the swap mode, was done in v3.7.4 (above).

**VRC4 IRQ mode bit, corrected (v3.2.0).** `m021_vrc4.rs` (mappers 21, 23,
25) read bit 2 of the IRQ control register the wrong way round: `VRC_IRQ`
gives "IRQ Mode (1 = cycle mode, 0 = scanline mode)", and VRC6 and VRC7 had it
right. A game that asked for a scanline split got an IRQ that counted CPU
cycles, roughly 114 times too fast. Found through mapper 252, whose *San Guo
Zhi* sets latch `$52` in scanline mode for its text box and drew the box from
the wrong CHR banks. With the bit corrected, nine staged VRC4 dumps render
differently: *Bio Miracle Bokutte Upa* gains its status bar, the *Wai Wai World
2* map its logo, *Gradius II* reaches "PLAYER 1 START", and *Crisis Force*
loses a black band at the top of the playfield. The `external_coverage` and
`external_real_games` snapshots for them were re-blessed in the same change;
this moves commercial-ROM output, so the release must raise
`EMULATION_EPOCH` (ADR 0045).

### Mapper 59 — BMC-T3H53 / BMC-D1038 (v3.7.2, BestEffort)

Written from the NESdev page `INES_Mapper_059`; no reference-emulator source
was read. The UNIF names **BMC-T3H53** and **BMC-D1038** share one register
table. A write anywhere in `$8000-$FFFF` (mask `$8000`) latches the
**address bus** — the page's write table is headed `A~FEDC BA98 7654 3210`,
so the data byte is ignored and the fields are address lines. That is the only
reading under which A8 (jumper read) and A9 (lock) exist: a byte-wide data
register has no bits 8-9. The page's Errata records that FCEUX and others moved
T3H53 to iNES mapper 60; this crate's mapper 60 is the reset-based NROM-128
4-in-1 (`Multicart60`), a different board, so the two are separate arms.

| iNES | Sub | Board (page) | Tier | IRQ | Notes |
|------|-----|--------------|------|-----|-------|
| 59 | — | BMC-T3H53 / BMC-D1038 (`INES_Mapper_059`) | BestEffort | — | `m059_bmc_t3h53.rs`. Address latch: A9 lock (1 = ignore further writes until reset; RESET clears it), A8 jumper-read control (1 = `$8000-$FFFF` returns `OOOO OOJJ`), A7 PRG A14 mode (0 = NROM-256, A14 from CPU; 1 = NROM-128, A14 = A4), A6-A4 16 KiB PRG bank, A3 mirroring (0 = V, 1 = H), A2-A0 8 KiB CHR bank (three bits), A15 = 1; A14-A10 don't care. A jumper read drives D1-D0 and leaves D7-D2 open bus; the page does not state the jumper value, so it defaults to 0 (`T3h53::with_jumper`). Power-on clears the latch (CHR 0, vertical, NROM-256 banks 0/1, jumper read off, unlocked) — the page is silent, so this is a pinned choice (`power_on_is_register_zero`). No PRG-RAM; `$4020-$7FFF` is open bus. `chr_phys` reports the latched 8 KiB CHR-ROM bank's offset (the same function the PPU read indexes with), so HD-pack `<tile>` keys resolve on this board. A save state's lock byte must be 0 or 1. **BestEffort**: page-only evidence with a stated power-on choice and an unstated board input; no dump is staged. |

### Mapper 196 — MRCM MMC3 clone (BestEffort)

Written from <https://www.nesdev.org/wiki/INES_Mapper_196>, plus the
<https://www.nesdev.org/wiki/INES_Mapper_189> page it links for the 32 KiB PRG
register; no reference-emulator source was read. The module is
`crates/rustynes-mappers/src/m196_mrcm.rs` and embeds the project's own `Mmc3`
for the register file, CHR banking, mirroring and the A12 scanline IRQ. It is
kept out of `mmc3_clones.rs` and away from `m176_bmc_fk23c.rs` on purpose: both
carry Mesen2 derivation records, and nothing in this board came from them.

| iNES | Sub | Board (page) | Tier | IRQ | Notes |
|------|-----|--------------|------|-----|-------|
| 196 | 0-3 | MRCM MMC3 clone (`INES_Mapper_196`, `INES_Mapper_189`) | BestEffort | MMC3 (PPU A12) | The clone's MMC3 **A0 input** is wired to CPU A1 (submappers 1 and 3) or A2 (2), so every even/odd register pair moves: submapper 1 writes the bank select to `$8000` and the data to `$8002`, submapper 2 to `$8000`/`$8004` with `$8001-$8003` aliasing the select, and the same remap applies to `$A000` (mirroring vs PRG-RAM protect), `$C000` and `$E000` (IRQ). Submappers 3 and 0 bank PRG in mapper-189-style 32 KiB units: the 189 page's "Generalized definition for emulation" — every write in `$4020-$7FFF`, bank = upper nibble OR lower nibble, the whole `$8000-$FFFF` window from that one bank — which is the page's own recipe for covering the A-37 / K-3086 / pirate variants without telling them apart. Submapper 0 is the page's heuristic: the chip's A0 input is `(A1 or A2 or A3) and not A0`, and PRG stays normal MMC3 until `$6000-$7FFF` is written. **An iNES 1.0 image has no submapper field, so it runs the submapper-0 heuristic** — as does an NES 2.0 image that leaves submapper 0, and any submapper above 3 (the page defines 0-3 only; falling back rather than refusing is the crate's convention for undefined submappers). That is an approximation of both wired variants, not the identity of either; an exact run needs the NES 2.0 submapper. The page's silent points, each pinned by a test: submapper 3 powers on in 32 KiB bank 0; the write that flips the heuristic also latches its bank; the 189 register is not gated by `$A001`; `$6000-$7FFF` is still 8 KiB of PRG-RAM (the A0 swap is scoped to the register pairs, not the RAM's addressing); a bank number wraps modulo the image's 32 KiB count; the IRQ revision is Sharp. No expansion audio. `sram()` is the MMC3's PRG-RAM, so a battery header reaches the `.srm` path. A save state is refused whole (nothing assigned) when it names another A0 wiring than the board's, a 189-mode byte other than 0/1, a 189 mode the board's fixed wiring cannot be in (submappers 1-3 never change it; the constructor lets only the A1-wired submapper 3 power on in 189 mode), or a non-zero 189 bank with the mode off. While 189 mode is on, the debugger's PRG rows show the 32 KiB window (as latched and as wrapped onto the image) instead of R6 / R7, which still latch but drive nothing. |

**v3.7.4 audit (`T-BESTEFFORT-217-BOARDS`).** Every statement on the
refreshed 196 page was compared with the module: the `A0` rewiring, the four
submappers, the submapper-0 heuristic and its `$6000-$7FFF` mode latch, and
the 189 page's generalized register. No discrepancy was found, so nothing
changed. It stays BestEffort because the page cannot say which variant an
iNES 1.0 dump is and calls its own submapper-0 rule a heuristic. The six
local dumps, all iNES 1.0 and so all on the heuristic, were booted headless
for 3 000 frames with Start pulses (`coverage_smoke`): *Master Fighter II*
reaches a fight, *Super Mario Bros Jurassk Park* and *Super Mario Bros. 17*
reach play, *Street Fighter VI* its player select, and *Mali Boss* and *Super
Mario Bros. 11* their title screens.

### Mapper 108 — FDS-to-cartridge conversions (v3.7.2, BestEffort)

Written from NESdev `INES_Mapper_108`; no reference-emulator source was read.
The page calls mapper 108 "at least four different PCBs used for
FDS-to-cartridge conversions". All four fix the last 32 KiB of PRG at
`$8000-$FFFF`, put one 8 KiB PRG bank at `$6000-$7FFF` (PCB 4 fixes that to the
last 8 KiB too), and hard-wire nametable mirroring; the pattern tables are
8 KiB of CHR-RAM (PCBs 1 and 3) or one 8 KiB CHR-ROM bank (PCBs 2 and 4). There
is no IRQ, no timer, no on-cart audio and no PRG-RAM.

An NES 2.0 submapper names the PCB. **An iNES 1.0 image has no submapper
field**, so it gets the page's own disambiguation rule from its header's CHR
size and mirroring bit: CHR-RAM + horizontal → submapper 1, CHR-RAM + anything
else → 3, CHR-ROM over 16 KiB → 2, CHR-ROM of at most 16 KiB → 4. NES 2.0
submapper 0 and undefined submapper values take the same rule (the crate's
convention for an undefined NES 2.0 submapper: fall back, do not refuse). Each image then
runs its PCB's exact register window, so a dump whose header misdescribes its
CHR size or mirroring gets the wrong window; that is the limit of the iNES 1.0
header, not a board ambiguity.

The page's FCEUX/Mesen write-address snippet (`(addr & $9000) == $8000` or
`addr >= $F000` loads a shared PRG/CHR latch, otherwise the CHR latch takes
`value & 1`) is the compatibility fallback for emulators that do not
disambiguate. Note what the mask actually covers: it is true at `$8000-$8FFF`,
`$A000-$AFFF`, `$C000-$CFFF` **and `$E000-$EFFF`**, so the shared branch spans
`$E000-$FFFF` too and only `$9000-$9FFF`, `$B000-$BFFF` and `$D000-$DFFF` are
CHR-only. It is not used here: it does not say what the fixed-PRG Pro
Wrestling board does with the `$6000` window its shared branch still loads, and
it disagrees with the PCB descriptions where a submapper-1 write lands in
`$8000-$8FFF`, `$A000-$AFFF`, `$C000-$CFFF` or `$E000-$EFFF` (PCB 1 ignores
everything below `$F000`), where a submapper-3 write lands in `$9000-$9FFF`,
`$B000-$BFFF` or `$D000-$DFFF` (PCB 3 answers the whole `$8000-$FFFF` range),
or where a submapper-4 write lands in the shared branch (PCB 4 has no PRG
register). Submapper 2's `$E000-$FFFF` window is the one the snippet reproduces
exactly. The page's next section provides a complete disambiguation, after
which each image uses its PCB's exact window; which decode is right for a
particular game's write addresses is not something the page states.

| iNES | Sub | Board (page) | Tier | IRQ | Notes |
|---:|---:|---|---|---|---|
| 108 | 1 | DH-08 (*Bubble Bobble* LH31, first release) | BestEffort | — | `m108_fds_conv.rs`. CHR-RAM; a write to `$F000-$FFFF` selects the `$6000` PRG bank, writes below `$F000` are ignored. |
| 108 | 2 | UNL-BB (*Bubble Bobble* LH31, CHR-ROM) | BestEffort | — | CHR-ROM; a write to `$E000-$FFFF` selects the `$6000` PRG bank **and** the 8 KiB CHR bank. |
| 108 | 3 | as PCB 1, full window (*Falsion* LH54, *Meikyuu Jiin Dababa* LH28) | BestEffort | — | CHR-RAM; the same PRG register answers across all of `$8000-$FFFF`, which both games require. |
| 108 | 4 | as PCB 2, CHR only (*Pro Wrestling* LE05) | BestEffort | — | CHR-ROM; a write to `$8000-$FFFF` selects the CHR bank only, and `$6000-$7FFF` is the fixed last 8 KiB. |

Choices the page does not make, each pinned by a module test: the bank registers
power on at 0 (submappers 1-3 show PRG bank 0 in `$6000-$7FFF`; submapper 4's
window is the last 8 KiB by definition); both bank numbers wrap modulo the
image's bank count rather than masking invented address lines; submapper 4's
CHR register keeps all eight bits (the page's heuristic's `value & 1` is
indistinguishable on Pro Wrestling's two CHR banks); and an image whose header
contradicts its submapper's CHR backing (CHR-ROM on a CHR-RAM PCB, or none on a
CHR-ROM PCB) is refused with `RomError::InvalidConfig` rather than guessed, as is
a PRG-ROM smaller than the fixed 32 KiB, and so is any mirroring but
**horizontal or vertical**: the page says all four PCBs hard-wire two
nametables, so a four-screen, mapper-controlled or single-screen value (the
page names no such PCB) is refused rather than silently reported as a layout
the PPU then aliases to vertical. PCB 4's register list has only the CHR select, so
its `$8000-$FFFF` write changes no PRG bank; whether the hardware also latches a
PRG value nothing reads is unobservable and not modelled. A save state is
validated the same way: its mirroring byte must match the board's hard-wired
layout, and its `(PRG, CHR)` pair must be one a write can produce (equal on PCB
2, CHR 0 on PCBs 1/3, PRG 0 on PCB 4); anything else is `MapperError::Invalid`
and leaves the board unchanged.

**BestEffort**: page-only evidence with chosen power-on values and no staged
dump. The boot-smoke sweep's generic fixture does reach this board's reset
vector: every PCB's fixed tail holds the vector the fixture writes in its last
8 KiB bank, pinned by `the_reset_vector_always_comes_from_the_fixed_tail` in the
module rather than by the sweep's no-panic check.

### Mapper 558 — Yànchéng YC-03-09 / Wàixīng-compatible (v3.7.2, BestEffort)

Written from the NESdev page `NES_2.0_Mapper_558`; no reference-emulator source
was read. **Yànchéng YC-03-09** (the Chinese *Pokémon: Crystal Edition* and
*Dàhuà Sānguó*) and a compatible board of unknown PCB code used by the Wàixīng
originals (*Pet Family*, *Pet Evolve*, *Pokémon: Diamond*, *Pokémon: Red*,
*Digimon 4*, *Commandos*).

| iNES | Sub | Board (page) | Tier | IRQ | Notes |
|------|-----|--------------|------|-----|-------|
| 558 | — | Yànchéng YC-03-09 / Wàixīng (`NES_2.0_Mapper_558`) | BestEffort | — | `m558_yc0309.rs`. One 32 KiB switchable PRG bank at `$8000-$FFFF`, 8 KiB unbanked CHR-RAM (`$0000-$1FFF`), hard-wired mirroring, 8 KiB PRG-RAM at `$6000-$7FFF`. `$5000` = `.... PPPP` (PRG A18..A15), `$5100` = `.... ..PP` (PRG A20..A19). `$5300` bit 0 swaps D0/D1 on writes to `$5000-$5200` (0 = swap, 1 = leave) — **the page is ambiguous here**: its `$5300` diagram (`.... .AB.`) draws the swap at bit 1, while all six prose statements (the `$5000` and `$5100` notes, the `$5200` CLK/DAT legend, both `$5300` notes and the Notes section) say `$5300.0`; the page has no PCB analysis that settles it, so the model follows the prose and records the conflict in the module docs; bit 2 forces PRG A15/A16 high when 0, so the reset value (`$00`) selects 32 KiB bank #3 — and since the page says all registers are initialized to `$00` on reset, a console RESET (`Mapper::reset`) restores that banking rather than keeping the previous bank; bit 1 has no effect the page describes and is ignored. `$5200` = 93C66 Microwire CS/CLK/DAT and `$5500` read = DAT input (v3.7.4: modelled on the Yànchéng board, see below; on the Wàixīng board the read stays open bus through the trait's default `cpu_read_unmapped`, all of `$4020-$5FFF`). `$5300` itself is exempt from the swap. Mirroring must be horizontal or vertical (the board hard-wires the console's two nametables; four-screen, mapper-controlled and single-screen are refused, as on mapper 108), and an image that carries CHR-ROM is refused: the page gives the board CHR-RAM only. The `$5100` mask `$FB00` leaves A10 undecoded, so a write to `$5500-$55FF` lands in the high bank too. **The save (v3.7.4, `T-BESTEFFORT-217-BOARDS`):** a PRG-NVRAM field of exactly 512 bytes builds the Yànchéng board with a 93C66 EEPROM (`eeprom_93c66.rs`); any other value builds the Wàixīng board, whose 8 KiB WRAM is `sram()` and the save, as before. BestEffort: page-only, no staged dump of either variant, the `$5300` diagram conflict, and an EEPROM whose timing is collapsed (below). |

**The 93C66 (v3.7.4).** The page names the part, its width ("ORG" tied to GND,
8-bit words) and its ports; the command protocol comes from the part's public
datasheet (Microchip AT93C56B/AT93C66B, "2/4-Kbit Microwire Serial EEPROM",
Table 5-1 and sections 5.1-5.7), not from any emulator. The `$5200` latch,
after the D0/D1 swap, drives DAT on bit 0, CLK on bit 1 and CS on bit 2 (the
page's "CLK ($5300.0=0)/DAT ($5300.0=1)" legend read through the swap). A
`$5500-$55FF` read drives bit 2 with the chip's DO, not inverted, and leaves
the other seven bits to open bus (`cpu_read_driven_mask`). Implemented: start
bit, two-bit opcode and nine address bits; READ with its dummy 0 and
sequential reads that wrap at 512; WRITE (no erase needed first), ERASE to
`$FF`, ERAL, WRAL, EWEN and EWDS; power-up write-disabled; the Ready status on
DO when CS rises after a programming instruction. The save is the chip's 512
bytes (`save_data()`, cleared to `$FF`), persisted whatever byte 6's battery
bit says because an EEPROM needs no battery; the `$6000` RAM stays as
`sram()` and is volatile on this board. A console RESET clears `$5200`, so CS
falls, but keeps the array and the write-enable latch. **Choices the
datasheet's text leaves to its timing figures**, each pinned by a test: DI is
sampled on SK's rising edge, and an edge in the same write that raises CS
does not count; zeros before the start bit are ignored; a programming cycle
completes at once, so the busy (`0`) status is never seen; an undriven DO
reads as `1`; a programming instruction sent write-disabled is ignored whole
and arms no status. The variant rule reads the page's "The NES 2.0 Header's
PRG-NVRAM field distinguishes between the two board variants" through the
two sizes it gives (512 bytes against 8 KiB), because the page does not give
the field values. Tests: 15 in `eeprom_93c66.rs`, 5 more in
`m558_yc0309.rs`, and 4 Microwire round-trip tests in
`tests/yc0309_93c66_eeprom.rs`; 24 mutants, each caught. A save state
restores only a chip state the line handling can reach, with CS and CLK
matching the `$5200` latch. The board's save-state layout keeps version 1
and appends the chip, so a state a v3.7.3 build wrote for a 512-byte
PRG-NVRAM image (then a WRAM board) is refused as the wrong length.

### v3.7.2 batch: Waixing FS309 (mapper 199) — documented subset

The `INES_Mapper_199` page is a stub that points at `INES_Mapper_176`/TNROM.
It specifies a TNROM-compatible MMC3, 32 KiB of battery PRG-RAM of which 12 KiB
is visible at `$5000-$7FFF`, 8 KiB of unbanked CHR-RAM, and an MMC3 clone that
addresses more than 512 KiB of PRG. It does **not** give the FS309-specific
extra bank-register map, and that map is not inferred from another emulator's
source under the project firewall.

**No FS309 dump has been run.** The page gives the board "8 KiB of unbanked
CHR-RAM" and names Waixing's own releases (*Genghis Khan*, *Tom Sawyer*,
*Destiny of an Emperor II*); the maintainer's library holds none of them. Its
only two 199-headered GoodNES images, *Silva Saga (J) [T+ChS]* and *San Guo
Zhi 2 (Ch) [T+Chi2.3]*, are fan-translation hacks carrying 256 KiB of
CHR-ROM: mis-headered for another board (the page warns that Chinese
emulators treat 199 as a duplicate of 176), so this model refuses both at load,
which is the correct outcome. Neither is staged (v3.7.2 screenshot pass,
`screenshots/besteffort/README.md`).

| iNES | Sub | Board (page) | Tier | IRQ | Notes |
|------|-----|--------------|------|-----|-------|
| 199 | — | Waixing FS309 (`INES_Mapper_199`, stub → `INES_Mapper_176`/TNROM) | BestEffort | MMC3 A12 | `m199_fs309.rs`, the documented subset only. A TNROM-compatible MMC3: R0-R7 and the `$8000` mode bits, `$A000` H/V mirroring, `$A001` RAM enable/protect, and the `$C000`/`$C001`/`$E000`/`$E001` A12 scanline counter. The 32 KiB battery PRG-RAM is exposed whole through `sram()`; its **low 12 KiB** is the `$5000-$7FFF` window, so `$6000-$7FFF` is the top 8 KiB of that window (not a stock MMC3's 8 KiB at RAM offset 0). The page does not say which 12 KiB of the chip the window is, nor whether the window follows `$A001`; this model chooses the low 12 KiB and applies `$A001` enable/protect, both pinned by unit tests. CHR is 8 KiB of unbanked RAM: R0-R5 and `$8000` bit 7 do not affect it (the page says games do not initialise the CHR registers contiguously). An image that carries CHR-ROM is refused rather than having its CHR silently dropped, as on mappers 108 (CHR-RAM PCBs) and 558. A header whose mirroring is not horizontal or vertical is refused too: the board is TNROM-compatible, with the console's two nametables arranged by `$A000`. Because `sram()[0]` is `$5000`, the board reports its CPU window as `($5000, 12 KiB)` through `Mapper::sram_cpu_window`, and the libretro memory map describes the RAM there (4 KiB at `$5000`, 8 KiB at `$6000`, plus the whole 32 KiB in its `SRAM` space) rather than at `$6000`. >512 KiB PRG works through the MMC3 core's selector masking, so a 1 MiB image uses seven bank bits. The page names no IRQ revision, so the core runs the project default (Sharp) and `set_mmc3_revision_override` reaches it, as on mappers 4 and 196. The embedded MMC3 carries no CHR-RAM or PRG-RAM of its own, so a save state holds the 32 KiB battery RAM and the 8 KiB CHR-RAM once each, and the debugger shows the unbanked CHR window rather than R0-R5. A write of `$02` to `$5FF3` is battery RAM here; mapper-176 detection and reassignment are not implemented. **Not modelled:** the FS309-specific extra PRG/CHR bank registers, because no NESdev page gives a register map. A game that needs them will bank wrongly; that is a reported gap, not a guess. Tier BestEffort: the page has a documented hole and no redistributable dump is staged. |

**v3.7.4 audit (`T-BESTEFFORT-217-BOARDS`).** The refreshed page was compared
with the module: TNROM compatibility, the 32 KiB battery RAM with 12 KiB at
`$5000-$7FFF`, the unbanked CHR-RAM, PRG beyond 512 KiB and the `$5FF3`
note. No discrepancy was found, so nothing changed. The page still gives no
FS309 register beyond the MMC3's, so "199's FS309 bank registers" cannot be
settled from the documentation; the board stays BestEffort for that reason,
with the low-12-KiB and `$A001` choices above. No dump of the page's three
games is available locally to boot.

### Mapper 319 — HP-898F / KD-7/9-E (v3.7.2, BestEffort)

Written from the NESdev page `NES_2.0_Mapper_319`; no reference-emulator source
was read. **HP-898F** / **KD-7/9-E**, UNIF board name **BMC-HP898F**.

**UNIF images are not usable as-is.** `BMC-HP898F` is not in the loader's
`board_to_mapper` table (`unif.rs` strips the `BMC-` prefix and finds no
`HP898F`), so a `.unf` with that board name is rejected with the "not a
known/implemented board" error at board resolution, before mapper 319 is
reached; adding the mapping is a separate loader change. Separately, the page
warns that the public *Prima Soft 9999999-in-1* image stores its 16 KiB PRG
banks in a mixed order (the A14 mode bit then acts on A16), and the correct
order is UNIF banks 0, 4, 1, 5, 2, 6, 3, 7. That bank-order repair is
**unmodelled**: the mapper assumes the PRG bytes are already in the board's
order.

| iNES | Sub | Board (page) | Tier | IRQ | Notes |
|------|-----|--------------|------|-----|-------|
| 319 | — | HP-898F / KD-7/9-E (`NES_2.0_Mapper_319`) | BestEffort | — | `m319_hp898f.rs`. Two 16 KiB PRG windows (`$8000`, `$C000`), an 8 KiB CHR-ROM bank, and H/V mirroring. `$6004` = `MDaB C...`: bit 7 mirroring (0 = H, 1 = V), bit 6 A14 mode (0 = NROM-128, A14 = bit 5; 1 = NROM-256, A14 = CPU A14), bit 5 A14 when mode 0, bit 4 PRG A16, bit 3 PRG A15; bits 2-0 ignored (a 3-bit PRG bank, so at most 128 KiB of PRG-ROM). `$6000` = `CCCC ....`, an 8 KiB CHR bank from the high nibble (a 4-bit bank, at most 128 KiB of CHR-ROM; a smaller ROM wraps modulo its bank count). Both tables print "Mask: `$6004`", which in NESdev notation means a register answers where `(addr & mask) == (base & mask)`: with bases `$6000` and `$6004` that is `(addr & $6004) == $6000` for CHR and `== $6004` for PRG, two distinct registers exactly as the page decodes them, told apart by A2. Both therefore alias every 8 bytes across `$6000-$7FFF` (A12:A3 and A1:A0 are not compared). `$5FF0` (mask "probably `$F000`", so the whole `$5000-$5FFF` window) is the read-back of a physical solder pad on D6, a per-cartridge board option: it powers up **0** (unbridged), `Hp898f::set_solder_pad` bridges it (the same inherent-setter shape as the `set_dip` boards 83, 105 and the MMC3 multicarts), it is part of the save-state, and it has no modelled banking effect because the page describes none. Choices the page does not make: power-on seeds `$6004` bit 7 from the header mirroring and pins the rest at 0 (NROM-128, bank 0 in both windows; pinned by `power_on_maps_bank_zero_to_both_windows`); reset behaviour is undocumented, so the trait default applies: `Mapper::reset` is a no-op and both registers and the nametable RAM keep their values across a soft reset (only a power cycle returns to the power-on state). That is the default for an undocumented board, not a hardware claim; pinned by `console_reset_keeps_the_registers`. The register window is confined to `$6000-$7FFF`: read literally, the mask does not compare A15 and would alias into `$E000-$FFFF`, which is not modelled. No PRG-RAM; `$6000-$7FFF` reads are open bus. **BestEffort**: page-only evidence with a chosen power-on value and a pad effect the page does not state; no dump is staged. |

### v3.7.2 batch: mapper 224 (Jncota KT-008 / AA6023)

The current [INES Mapper 224](https://www.nesdev.org/wiki/INES_Mapper_224)
page is a stub pointing at
[NES 2.0 Mapper 268](https://www.nesdev.org/wiki/NES_2.0_Mapper_268): mapper
224 is the Jncota KT-008, which uses the AA6023 MMC3-superset ASIC in its
submapper-1 configuration. Because iNES has no submapper field, every
mapper-224 image gets the submapper-1 register window. Written from those two
public pages and the repository's own MMC3 core; no reference-emulator source
was read.

| iNES | Sub | Board (page) | Tier | IRQ | Notes |
|------|-----|--------------|------|-----|-------|
| 224 | — | Jncota KT-008 / AA6023 (`INES_Mapper_224` → `NES_2.0_Mapper_268` submapper 1) | BestEffort | MMC3 A12 (NEC) | `m224_kt008.rs`. Six write-only outer registers at `$5000-$5FFF` (mask `$F007`, so A11-A3 alias), up to 32 MiB PRG. The physical board is CHR-RAM only; the constructor also accepts a non-empty CHR-ROM image (some headers mislabel the board) and reads it through the documented CHR-ROM banking path (`CC` = CHR A19/A18, `A` selects the alternate CHR A17, low seven bits from the MMC3). Normal "oversize MMC3" mode: the MMC3's raw 8-bit bank supplies PRG A20..A13; the `I`/`H`/`G`/`B` mask bits choose, per address line, between the MMC3 bit and the documented `J`/`EEE` literal; `CCKK` supplies PRG A24..A21. At power-on every outer register is `$00`, so the MMC3's fixed `$FE/$FF` outputs compose to bank outputs `$3E/$3F`, the last two banks of the first 512 KiB half before `mirror_bank` reduces them onto the image (physical `$1E/$1F` on the 256 KiB boot-smoke fixture; the 1 MiB unit-test fixture is a power of two, where the mapping is the identity). This is the pre-rewrite mapper-224 page's boot note, used as an independent check. `$xxx3` bit 7 locks every outer register but `$xxx2`; RESET clears the outer file. 8 KiB WRAM at `$6000-$7FFF` is gated by MMC3 `$A001`; `$xxx3` bit 5 ("also enable PRG RAM in `$5000-$5FFF`") is stored but not acted on, so that window stays the register file and reads as open bus. Save states refuse an embedded MMC3 blob tagged with any revision but NEC; the check runs inside the MMC3's own atomic parse (`Mmc3::load_state_pinned_revision`), so a malformed core section still reports its own length or version error. The debugger lists the composed physical PRG and CHR banks beside the MMC3's raw registers. **Not modelled:** GNROM mode (`$xxx3` bit 4), the unused "weird" MMC3 mode (bit 6), PRG RAM in `$5000-$5FFF` (bit 5), the 64 MiB YH2018A SC0/SC1 mapping, and the `$xxx4` mixed CHR-ROM/CHR-RAM selection. The legacy pre-rewrite page described a simplified "outer 512 KiB bank at `$5000`"; the current page supersedes it. BestEffort (ADR 0011): register-decode unit-tested, but no redistributable dump is in the tree and the unmodelled modes keep it out of the oracle gate. |

### v3.7.2: Bonza / Magic Jewelry II (mapper 216)

NESdev publishes no register map for this board — the page carries only names
and a Dendy-timing warning — so its behaviour comes from a different kind of
source: **behavioural prose** in Unko (MIT, by this contribution's author),
`docs/mapper-audit.md` §"Bonza / Magic Jewelry II (216)", checked there by
rendering six local images. That prose describes Unko's own implementation of
the board, not a measurement of hardware, and Unko states its boards were added
against the RustyNES and Mesen2 references, so the specification's lineage may
include reference-emulator source (the maintainer's 2026-12-09 decision). The
contributor read no Unko source, no emulator source and no HDL for this code,
and copied none; the module is independent Rust written from that prose. The
provenance record, with the lineage disclosed, is
`docs/originality-and-provenance.md` §3 (behavioural oracles, no code derived)
and `NOTICE`, not §1.

| iNES | Sub | Board (page) | Tier | IRQ | Notes |
|------|-----|--------------|------|-----|-------|
| 216 | — | Bonza / Magic Jewelry II (no page; Unko's prose) | BestEffort | — | `m216_bonza.rs`. One 4-bit latch off the write address: A0 = 32 KiB PRG page, A3-A1 = 8 KiB CHR page, data byte ignored. Writes decode in `$8000-$FFFF` only; `$5000-$5FFF` reads return 0 and are mapped; power-on selects 0/0 and a console RESET keeps the latch (no reset hook; pinned by `a_console_reset_keeps_the_latch`); mirroring is the header's (fixed — no register); 8 KiB CHR-RAM when the image has none; selects wrap modulo the image. Those choices are the model's — the prose gives only the four bits — so the family is **BestEffort** (ADR 0011): there is no page to test them against. All six local images load. What RustyNES shows (`external_coverage` frame 1141, v3.7.2): *Magic Jewelry 2* reaches its menu; the three *Bonza* images (a Russian lottery-terminal cartridge) reach the game's own cartridge-malfunction screen with empty fields, reporting cartridge hardware the model does not have; the two *Videopoker Bonza* images lay out only a backdrop. Unko's prose reports 6/6 load and 4/6 reaching a real screen; by RustyNES's frames only *Magic Jewelry 2* reaches a game screen that is not an error state. |

### Mapper 222 — CTC-31 / *Dragon Ninja* (v3.7.2, BestEffort)

**The specification is Unko's prose, not the wiki.** NESdev's mapper 222 page
carries no register table of its own; its only named source is FCEUX's
implementation, which the project's reference firewall forbids reading. The
behaviour modelled here comes instead from prose in the Unko project's
`docs/mapper-audit.md` (§"Dragon Ninja / CTC-31 (222)"; MIT, by this
contribution's author), checked there by rendering six local mapper-222 images.
That prose describes Unko's own implementation of the board, not a measurement
of hardware, and Unko states its boards were added against the RustyNES and
Mesen2 references, so the specification's lineage may include reference-emulator
source (the maintainer's 2026-12-09 decision). For this code the contributor
read no emulator source, no HDL and no Unko code, and copied none;
`m222_ctc31.rs` is independent Rust written from that prose. The record, with
the lineage disclosed, is §3 of `docs/originality-and-provenance.md` and a
`NOTICE` bullet, not §1, because no code is copied.

What the prose fixes, and what the module implements:

| iNES | Sub | Board | Tier | IRQ | Notes |
|---:|---:|---|---|---|---|
| 222 | — | CTC-31 (*Dragon Ninja*), JY211 (*Super Bros. 8*) | BestEffort | Filtered PPU A12 rise: one clock per rendered scanline only when that line fetches patterns from `$1000` (sprites or background); with both tables at `$0000`, A12 never rises and the counter does not clock | `m222_ctc31.rs`. `$8000-$8FFF` and `$A000-$AFFF` are 8 KiB PRG banks, the last 16 KiB fixed at `$C000-$FFFF`; `$9000` bit 0 is the mirroring (0 V, 1 H); the eight 1 KiB CHR banks are `$B000`/`$B002`, `$C000`/`$C002`, `$D000`/`$D002` and `$E000`/`$E002` (A12-A13 pick the pair, A1 the member, A0 must be 0, A2-A11 are not decoded, so every even address in `$B000-$EFFF` mirrors one of the eight and odd addresses are not registers); no code distinguishes submappers, so the Sub column is `—`; `$F000-$FFFF` is the IRQ reload. |

The prose is a behavioural sentence, not a register dump, so every field it
leaves open is a documented choice pinned by a test: registers power on cleared
with the header's mirroring, normalised to the two arrangements `$9000` can
select (a four-screen or mapper-controlled header reports Vertical, the layout
its 2 KiB of nametable RAM already used, so a save and load reproduce it
exactly); a console RESET changes nothing; `load_state` refuses flag bytes
other than 0/1 and any IRQ state the write paths cannot reach (enabled with a
zero reload, a zero counter or a counter above its reload; disabled with
anything left over); the counter powers on **enabled** with a reload of
240; a write to `$F000` latches the value, reloads the running counter and
clears a pending IRQ; bank numbers are the register's whole byte wrapped modulo
the image's bank count (the odd address beside each CHR register is not
decoded); and the two switchable PRG registers may name the fixed tail.

**One rule was settled by running the ROMs against Unko's rendering rather
than guessed.** *Dragon Ninja* writes `$F000 = 0` before it renders and switches CHR banks from its IRQ
handler. With a counter that loads 0 and then counts 256 lines the handler's
bank write lands on a screen the game does not expect and the top of the title
screen draws a character chart out of the wrong pattern banks. Treating a write
of **0 as "counter off"** (any non-zero write re-enables) reproduces the
oracle's frame exactly, and leaves *Super Bros. 8* — which arms 240 — untouched.

**Verification against Unko's rendering of the same dumps.** All six local
images load and render at 600 frames; `load`/`render` are the sweep's bar, and the
game-level check is a pixel diff against the Unko build rendering the same
dump:

- *Dragon Ninja* (the CTC-31 dump) is **byte-identical** at frame 600 — 0 of
  61 440 pixels differ.
- *Super Bros. 8* (the JY211 dump) is byte-identical at frames 100, 200, 300,
  400, 410, 420 and 430, and **diverges from ~frame 435** in a stable 64-row
  band (rows 161-224, 9 109 pixels). The other three dumps render identically
  to that one at 600 frames.

**The residual, stated plainly.** The *Super Bros. 8* divergence is a
**mid-frame split that the reference build places on a different scanline**, not
a bank-decode error: CPU and PPU state (`pc`, `a`/`x`/`y`/`s`/`p`,
`scanline`/`dot`/`ctrl`/`mask`/`v`/`t`) match the reference **exactly at the
sampled checkpoints through frame 442** (state was compared at sampled points,
not continuously, so pixels can diverge from ~frame 435 inside frames whose
sampled state still matches), the eight CHR bank registers hold the same banks, and mirroring is
stable at `$9000 = $41` for the whole run. The game's attract sequence starts a
raster split around frame 435 and the two builds put it on different lines. It
is unresolved. The one experiment to run next is to instrument the reference's
band boundary (row 161) against this model's free-running 240-line counter
phase and test whether the counter is also clocked on the pre-render line, or
whether the boot write of `$F000 = $F0` loads the counter somewhere other than
"now".

A second open hypothesis sits beside it: **the reload register's `$F000-$FFFF`
alias.** The prose names only `$F000`; the model decodes the whole 4 KiB
page (A0-A11 ignored), as it does for `$8000`, `$9000` and `$A000`. *Dragon
Ninja*'s boot writes both `$F000` and `$F001`, so a board that decodes only
`$F000` (or splits the page, as its CHR registers split on A1) would treat
those two stores differently, and a *Super Bros. 8* write elsewhere in the page
could move or not move the split. Nothing the six images do has been shown to
distinguish the two readings; the alias is recorded here as unverified, with no
behaviour change, and is the second thing to check when the residual is
instrumented.

**v3.7.4 audit (`T-BESTEFFORT-217-BOARDS`).** The refreshed wiki mirror's
mapper 222 page still documents no register, IRQ behaviour or PCB analysis:
it says the board "appears to use a VRC2 and a bunch of 7400-series logic to
form some kind of interrupt controller" and "No better information than
FCEUX's source is currently available", which the firewall closes. So the
documentation cannot settle the *Super Bros. 8* split or the `$F000-$FFFF`
alias, and the module is unchanged. The two local dumps were booted headless
for 3 000 frames with Start pulses: *Dragon Ninja* reaches its character
select and *Super Bros. 8* its world map. Settling the split needs an
output oracle run as a black box on the dump, which this audit did not have.

**BestEffort** on purpose: documented behaviour with no redistributable fixture
and no page register table, and the counter's mid-frame placement is still open
as the residual above shows. The boot-smoke sweep's generic fixture reaches
this board's reset vector — the last 16 KiB is fixed, so no PRG register can
move it, pinned by `the_reset_vector_always_comes_from_the_fixed_tail` in the
module rather than by the sweep's no-panic check.

### v3.7.4 corrections: mappers 16 / 157 / 159, 22, 132, 184 and 185

Five small defects found by the v3.7.4 review
(`docs/digests/analysis/SYNTHESIS-2026-12.md`, rows MP-2 to MP-6), each fixed
from the NESdev page with a unit test that failed first and a mutant that
reverts the fix:

- **132 (TXC 22211), read mask.** `INES_Mapper_132` decodes reads on mask
  `$E100` and writes on `$E103`. Reads used the write mask, so `$4101-$4103`
  (and every other A8-set mirror) read `$00`; they now return `[xxxx SRRR]`,
  with D7-D4 open bus (`cpu_read_driven_mask` `$0F`) and the A8-clear part of
  `$4020-$5FFF` open bus. Re-derived from the wiki under MD-7 (the old
  comments cited GeraNES; see `docs/originality-and-provenance.md` §3).
- **184 (Sunsoft-1), upper CHR bank.** "The most significant bit of H is
  always set in hardware (i.e. its range is 4 to 7)" (`INES_Mapper_184`). The
  register keeps three bits; the forced bit is applied where the bank is used,
  so it holds from power-on and the save-state layout is unchanged.
- **16 / 157 / 159 (Bandai LZ93D50), `$800D` bit 7.** The "Direction bit
  (1=Enable Read)" releases the host's SDA driver; on I²C's open-drain line the
  EEPROM then sees SDA high whatever bit 6 holds (`bit 6 OR bit 7`), so a
  direction change no longer fabricates a START or STOP. Applied to the 24C02 /
  X24C01 and to mapper 157's external X24C01, including its `$8000-$8003`
  clock path.
- **22 / 23.3 / 25.3 (VRC2), `$6000-$7FFF`.** `VRC2_and_VRC4`: "CPU
  `$6000-$6FFF`: 1 bit latch, or CPU `$6000-$7FFF`: optional 8 KiB RAM". A board
  has RAM when an NES 2.0 header declares PRG-RAM / PRG-NVRAM or an iNES 1.0
  header sets the battery bit, and otherwise the latch: D0 read/write at
  `$6000-$6FFF`, D7-D1 open bus, `$7000-$7FFF` open bus. A latch board
  declares `may_drive_partial_prg`, and the bus now merges the driven mask
  over `$6000-$FFFF` (not only `$8000-$FFFF`) for a board that declares it.
  8 KiB RAM boards are unchanged, save state included (section v2); an NES
  2.0 header declaring less RAM now gets that size, repeated through the
  window, and its older 8 KiB states are refused by length. A latch board
  writes section v3, with no RAM block and its latch byte, and each reads
  only its own layout, so a pre-v3.7.4 latch-board state (a v2 blob with
  8 KiB of RAM) is refused as `UnsupportedVersion(2)`.
- **185 (CNROM copy protection), submapper 0.** Re-derived from the online
  `INES_Mapper_185` / `CNROM` pages under MD-7: submappers 4-7 enable CHR
  when the latch's low two bits equal 0-3; submapper 0 disables CHR for "the
  first two reads from `$2007` after a reset and then enable[s] it", using the
  new `Mapper::notify_ppu_data_read` bracket the bus puts around each `$2007`
  read. The old register heuristic ("low nibble non-zero and the value not `$13`") is
  gone. Disabled CHR still reads `$FF`. Save state v2 adds the `$2007` count
  and the CHR enable (a v1 state is refused). *Mighty Bomb Jack* (J) PRG0 and PRG1 boot to the
  title before and after, with byte-identical frames at 1,200.

### v3.7.4 wave 2A: mappers 552, 183, 487 and 595 (BestEffort), and the 136 read decode

Four families written from their pages in the local NESdev mirror
(`nesdev_wiki/`, refreshed 2026-12-10; synthesis row MP-7 in
`docs/digests/analysis/SYNTHESIS-2026-12.md`). No reference-emulator source was
read, and MesenCE PR #310, which adds some of the same boards, was not opened.
Each has unit tests written from the page, a reverting mutant that those tests
catch, a row in `tier.rs`, and a place in the BestEffort boot-smoke sweep.

| iNES | Sub | Board (page) | Tier | IRQ | Notes |
|------|-----|--------------|------|-----|-------|
| 552 | — | Taito X1-017, wired PRG order (`NES_2.0_Mapper_552`, the "Taito X1-017" page) | BestEffort | (decoded, unused, as 82) | `m082_taito_x1_017.rs`, `PrgBitOrder::Mapper552`. The same chip as 82; only `$7EFA-$7EFC` differ. The page draws 82 as `[xxDC BAxx]` (bit 2 = PRG A13 ... bit 5 = A16, `value >> 2`) and 552 as `[xxAB CDxx]` with bit 5 = A13, bit 4 = A14, bit 3 = A15, bit 2 = A16, bit 1 = A17 and bit 0 = A18: "the PRG mask ROM address lines A13-A18 are connected in reverse order", and 552 "represents the actual way the mask ROM is connected". So the 8 KiB bank is the low six register bits reversed, and up to 512 KiB is addressable. The page says 82's reading cannot address more than 128 KiB on hardware; the model's 82 path applies `value >> 2` unmasked (bits 7-6 reach further banks on a larger image) and is unchanged here. The two numbers describe one cartridge dumped in two orders: a 128 KiB 82 image whose bank `b` is moved to bank `rev4(b)` runs identically under 552 (unit test `m552_runs_an_82_image_with_its_banks_reordered`). **Local check, 2026-12-10:** both staged 82 dumps (*Kyuukyoku Harikiri Koushien* and *Kyuukyoku Harikiri Stadium III*), reordered that way and re-headered as NES 2.0 mapper 552, gave byte-identical frames to the 82 originals at 600 and at 1,500 frames (`coverage_smoke`; *Stadium III* is on its mode-select screen at 1,500). Those converted images are test artifacts, not dumps, and are not staged. No 552 dump is in the library. |
| 183 | — | VRC4e clone, *Shui Guan Pipe* (`INES_Mapper_183`) | BestEffort | VRC4 | `m183_shui_guan_pipe.rs`. The project's VRC4 (`m021_vrc4.rs`) wired exactly as the page says, "VRC4 A0=CPU A2, VRC4 A1=CPU A3" (a new `183` arm in `vrc_a_bits` decodes those two lines only, not mapper 23's OR of A0/A2 and A1/A3), plus the board's extra circuit. The `$9000` group is decoded by chip register: CPU `$9000` (chip `$9000`) is the mirroring and CPU `$9008` (chip `$9002`, A1 = CPU A3) the PRG swap mode, as `VRC2_and_VRC4` specifies; CPU `$9004` and `$900C` (chip `$9001`, `$9003`) change neither. The wrapper translates these, because the shared `Vrc4::cpu_write` selects swap versus mirroring by chip A0 (a pre-existing defect it shares with 21/23/25, left for a later ticket because fixing it there moves their goldens). Any write to `$6000-$7FFF` (`A~[011. .... .... PPPP]`) loads A3-A0 of the ADDRESS into a latch ("writing to `$6002` would mean bank 2"), and `$6000-$7FFF` reads that 8 KiB PRG-ROM bank ("only banks 0-15 can be swapped"). The page's errata rules out the early `$A000`/mask-`$F80C` register; none is modelled. Choices the page leaves open: no PRG-RAM (the window is ROM, so `sram()` is empty and no battery save is offered), the latch powers on at 0, and a console reset keeps it. **Dump:** *Shui Guan Pipe (Unl) [!]* (GoodNES 3.23b, PRG 256 KiB, CHR 256 KiB, PRG+CHR SHA-1 `97e8d11b756defe576c3778b60cc6dfbe6de3bc1`) boots to its *Gimmick!* title (START / CONTINUE) at 600 frames; staged as `mapper-183-ShuiGuanPipe`, with an `external_coverage` baseline and a screenshot. |
| 487 | — | AVE NINA-08, the unreleased *Maxivision 30-in-1* (`NES_2.0_Mapper_487`) | BestEffort | — | `m487_ave_nina08.rs`. 32 KiB PRG and 8 KiB CHR windows into 1536 KiB each. Outer `$4180` (mask `$C180`) `[NMCB BBBb]`: C picks the first chip (512 KiB PRG + 512 KiB CHR, NINA-03 inner register at `$4100`, mask `$C180`, `[.... PcCC]`, the format of mapper 79) or the second and third (1024 KiB each, Color Dreams inner register at `$8000-$FFFF`, `[.cCC ...P]`, the format of mapper 11); `BBBB` is A19-A16 (A19 ignored on the first chip); M picks 32 KiB inner banks (A15 from `b`) or 64 KiB (A15 from the inner register's P and c); N is the mirroring (0 = vertical, 1 = horizontal). The images are the three chips in order, so with C = 1 the banks start after the first 512 KiB. Only the active inner register is recognised ("as *Mermaids of Atlantis* retains GNROM writes to `$8000-$FFFF` that must be ignored"). Choices the page leaves open: both inner registers write one latch; everything powers on at 0 and the header's mirroring is not consulted; a reset keeps the registers; no bus conflicts; CHR-ROM is required (a CHR-RAM image is refused). No dump: the cartridge was never released. |
| 595 | — | NES-4MROM-512 (`NES_2.0_Mapper_595`) | BestEffort | — | `m595_4mrom.rs`. A 512 KiB SST39SF040: 16 KiB switchable at `$8000`, the last 16 KiB fixed at `$C000`. A write to `$C000-$FFFF` shifts the register right by one and puts D0 in bit 4 of the five-bit register, which is PRG A18-A14 for `$8000`: no reset bit and no write count, so five writes always settle a bank and every intermediate value is live, as the page warns. A write to `$8000-$BFFF` goes to the flash, "identical to that of UNROM-512", and does not touch the shift register; the chip model and the save-state sector diff are mapper 30's (`sst39sf040.rs`, `flash_state_len`). 8 KiB PRG-RAM at `$6000`; 16 KiB of PPU RAM holds the 8 KiB of CHR-RAM and four nametables (`$2000-$3EFF` indexed by A13-A0), so the board reports four-screen and serves the nametable hooks itself. The flash is the battery save (the battery flag is raised as for 30 and 111) and the PRG is not offered to the debugger as editable ROM; the PRG-RAM is volatile (the page names no battery). Choices the page leaves open: the shift register powers on at 0 and survives a reset; PRG images from 32 KiB to 512 KiB in 16 KiB steps (smaller ones wrap the bank; a single 16 KiB bank is refused, because the command address `5555h` is in the second bank); CHR-ROM is refused. No dump is in the library. |

**136 (Sachen 3011), read decode.** The 136 half of synthesis D6 (wave 1C
fixed 132). `INES_Mapper_136` gives "Mask: `$E103`" and "Read
`$4100-$4103`: `[..RR RRRR]` ... Bits 6-7 are open bus": every one of the
four register addresses reads the register. The read compared the write
decode (`addr & $0103 == $0100`), so `$4101-$4103` and their mirrors read as
open bus and the chip drove D7-D6 low. It now answers where
`addr & $E100 == $4100` and drives D5-D0 only (`cpu_read_driven_mask`
returns `$3F`); the A8-clear part of `$4020-$5FFF` stays open bus. The newly decoded addresses read without the legacy write replay below, so a read of `$4102` cannot clear Input, and `cpu_peek` (the debugger) reads the port without any side effect. Red tests first, and the mutant that restores
the old mask fails both. The staged 136 dump (*Mei Loi Siu Ji (Metal
Fighter)*) and every other baseline are unchanged. Two other non-page
behaviours of this module were seen and left for a later ticket
(`T-M136-TXC-FOLLOWUPS` in `to-dos/ROADMAP.md`), since the wave covers only
the read decode: a read of a `$4100` mirror (the old read
decode, `addr & $0103 == $0100`) also replays a write of `$00` there, as it
did before, and
the shared accumulator splits the register at three bits (`MASK = $07`) where
the page's 136 increments bits 0-3 and inverts bits 0-3 and 4-5 separately.

### v3.7.4 wave 5: mapper 682, Broke Studio's Rainbow (BestEffort)

Synthesis row MP-8, decision MD-1 (BestEffort, built in tiers, Wi-Fi
stubbed). Written from one document only, as MD-5 requires: `NES/mapper-doc.md`
in `github.com/BrokeStudio/rainbow-net` (commit `b624abb9fba9`, 2026-12-03).
The repository's README was read as metadata; it has no licence file and
states no licence. No other file of that repository and no reference-emulator
source was opened. The local mirror's `NES_2.0_Mapper_682` page is a stub
pointing at the same document.

| iNES | Sub | Board (source) | Tier | IRQ | Notes |
|------|-----|----------------|------|-----|-------|
| 682 | — | Rainbow (`rainbow-net` `NES/mapper-doc.md`) | BestEffort | PPU scanline (MMC5-like) + 16-bit CPU cycle | `m682_rainbow.rs`, all three tiers. **Tier 1:** PRG-ROM modes 0-4 (`$4100` bits 2-0, `1xx` = mode 4) over eight `$4108-$410F` / `$4118-$411F` register pairs, each `C....UUU` + `LLLLLLLL`, bank counted in window units, chip bit 7 = PRG-ROM / PRG-RAM; the `$6000` window in 8K or 4K+4K (`$4100` bit 7) over PRG-ROM, PRG-RAM or FPGA-RAM (`$4106-$4107` / `$4116-$4117`, `CC...UUU`); 8 KiB FPGA-RAM at `$4800` (its last 2K) and `$5000` (`$4115` bit 0); CHR modes 0-4 (`$4120` bits 2-0) over CHR-ROM or CHR-RAM (both may be present) with 14-bit banks from `$4130-$414F`, or the fixed FPGA-RAM 4K; each nametable on CIRAM (bank bit 0), CHR-RAM, FPGA-RAM (bank bits 1-0) or CHR-ROM (`$4126-$412D`); the scanline IRQ (`$4150-$4154`) and the CPU-cycle IRQ (`$4157-$415B`, `$4011` acknowledge); the FPGA-RAM auto reader/writer (`$415C-$415F`); `$4160` = `$21` (emulator, version 1); `$4161` IRQ status; NMI/IRQ vector redirection (`$416B-$416F`); and the Wi-Fi stub (`$4190` read back, `$4191` = `$00`, `$4192` = `$80`, no IRQ, no network). The reset table is applied at power-on and on a console reset. A CPU `$4011` read reaches the board through the new `Mapper::apu_window_read` hook (`drives_apu_window_reads`, false for every other board). **Tier 2:** the VRC6 channels at `$41A0-$41A8` (no frequency-scaling register), mixed while `$41A9` enables EXP6 or EXP9, scaled by `$41AA`; `$41A9` bit 2 makes a `$4011` read return the sum doubled (IPCM). **Tier 3:** fill mode; Attribute and Background Extended Modes (palette through `peek_ex_attribute`, a per-tile 4K CHR bank with the `$4121` 256K offset); Window Split through `bg_split_state`, from the board's own count of the line's 34 tile fetches, with coarse X / fine Y scroll and the window nametable's own fill and extended modes; Sprite Extended Mode from the board's own OAM copy (`$2003` / `$2004` and, through the new `Mapper::notify_oam_dma`, OAM DMA) and its own first-eight evaluation; the `$4280` / `$4282` OAM routines as a generated `LDA #imm` / `STA abs` stream (exactly 1548 and 396 cycles for 64 sprites, as documented); and CIRAM as pattern tables, the board holding CIRAM itself. |

**Scanline IRQ.** "Scanline IRQ is very close to MMC5's", so the line detector
is the MMC5's (three reads of one nametable address, detection on the next
read; In-Frame clears after three M2 cycles with no PPU read). The first
detection of a frame is line 0, and `$00` is a real target. Counting the
detection read itself as read 1, the compare is made at read `$4153`, that is
`$4153 - 1` reads after detection: "Offset 1 corresponds to the mapper's
detection of the start of the scanline" and each step is "two PPU dots", one
PPU read during rendering. Latch values 242-255 never pend; pending clears with
In-Frame. `$4151` reads HBlank (from read 128, counting the detection read,
dot 258) and In-Frame, and acknowledges; `$4154` counts M2 cycles while
pending. **Approximation:** this PPU model issues a sprite slot's two pattern
reads together with the slot's second garbage nametable read, at dot 260 + 8k,
rather than at dots 262 and 264, so in dots 258-320 the read count can run up
to two steps (four dots) ahead of the two-dot schedule, and an offset landing
there (about 130-160) can assert up to four dots early. Recorded in
`docs/accuracy-ledger.md`.

**Saves.** The header's PRG-NVRAM is the save: the PRG-RAM chip holds the
non-volatile part first (bank 0, at `$6000` after power-on) and the volatile
part after it, and only the first is persisted. A header declaring CHR-NVRAM is
refused, since battery-backed CHR-RAM has no save path here.

**The `$4151` / `$4161` contradiction** (plan MP-8). Reading A: "very close to
MMC5's", whose `$5204` bit 7 is the pending flag, so `$4151` bit 7 would be
pending. Reading B: the version-1 register diagram gives `$4151` as `HF.. ....`
(HBlank, In-Frame), and the version table says version 1 "updated register
`$4151` to remove the IRQ pending flag (now read from `$4161`)". The model
implements B, because it reports version 1 at `$4160` and B is what version 1
specifies field by field; A is recorded in `docs/accuracy-ledger.md`.

**Tier-3 model choices**, each pinned by a test: the window column of a
fetch is its index in the line plus 2 (fetches 32-33 are the next line's
columns 0-1; the right-edge partial column 32 is inside the window when column
31 is, reading source column 32 plus the scroll, and column 33 is never
substituted; the line detector matches a window-substituted first fetch as
the address the PPU bus carries, so a scrolled window does not hide lines from
the scanline IRQ); "rendering" means the PPU's fetch window (line start to vblank)
with `$2001` bit 3 or 4 set; the board's CIRAM powers on zeroed; the sprite
evaluation takes the first eight in OAM order from the board's own copy; the
OAM routine bytes are the `LDA #imm` / `STA abs` sequence the document's cycle
counts imply, served by offset from the entry point while the routine is
under way (so the slow update passes over `$4282`, and an interrupt or a DMC
DMA inside it re-reads the same bytes), ending at the `RTS`'s read of the byte
after it. The `$4011`
IPCM read and the `$4014` page hand-over are bus hooks that only 682 sets.

**Choices the document leaves open**, each pinned by a unit test: registers
outside the reset table power on at `$00`, except the `$6000` window, which
powers on as PRG-RAM bank 0 (so `$6000` is the board's RAM, as
`sram_cpu_window` assumes); PRG-RAM selected on a board without it floats the
bus; readable registers drive all eight bits; writes to ROM are ignored (the
document gives no flash protocol, so a flash save is not modelled).

**Local boot check.** *Super Tilt Bro.* (sgadrat, WTFPL source; the Rainbow
build from the itch.io Linux bundle, 1 MiB PRG-ROM, 32 KiB CHR-RAM, PAL) boots
offline to its title screen ("PRESS ANY BUTTON", drawn by about frame 100) and,
with Start pressed at frame 400, to its "GAME MODE" menu (drawn by about frame
430); `rainbow_682.rs` pins the frame hashes at 300 and 700. The ROM stays
local (`tests/roms/external/rainbow-682/local/`). Unit tests:
`m682_rainbow_tests.rs`, one or more per register and IRQ rule, each with a
caught mutant (listed in the PR).

### v3.7.4 wave 5: audits AO-10 to AO-15 and the mapper-136 follow-up

The verdicts are in `docs/accuracy-ledger.md` ("Wave 5 audits"); the mapper
changes are:

- **136 (Sachen 3011), the JV001 registers** (`T-M136-TXC-FOLLOWUPS`, closed).
  Rewritten from `INES_Mapper_136`'s five registers. A `$4100` write in Mode 0
  copies Input into Register with bits 0-3 inverted when Invert is set; in
  Mode 1 it increments bits 0-3 and keeps bits 4-5. A read of `$4100-$4103`
  returns Register with bits 4-5 inverted when Invert is set, and has no side
  effect (the `$00` replay on the `$4100` mirrors is gone). A `$8000-$FFFF`
  write copies Register to Output; CHR bank = Output & 7, and the 32 KiB PRG
  bank = Output bit 4 (*Mahjong Companion*'s extra wire). The old model was
  mapper 132's shape: a three-bit adder, D5-D3 read live from the last
  `$4102`, Output bit 4 from Input bit 3, and PRG fixed. *Metal Fighter*'s
  coverage snapshot is unchanged. Save state v2; a v1 state is refused.
- **180 (Nichibutsu), oversize PRG.** The bank register keeps the board's
  three bits (`xxxx xPPP`) for an image of 128 KiB or less, so every such
  image banks as before, and takes the full byte past 128 KiB, as the page's
  "128K/4096K" capacity and the oversize convention allow. It used to wrap a
  larger image at bank 7.
- **34 (BNROM), bus conflicts.** "The original BNROM board is always subject
  to AND-type bus conflicts": now modelled for NES 2.0 submapper 2, "the BNROM
  circuit board" (`M34::with_bus_conflicts`). Submapper 0 and iNES 1.0 images
  keep the conflict-free register, since a header without a submapper may
  describe one of the conflict-free clones oversize homebrew is built on.
- **5 (MMC5), the optional MMC5A** (`Mmc5Revision`, default the letterless
  `Mmc5`). With `Mmc5A`, `$5010` reads bit 0 as 1 and `$5209` / `$520A` run
  the 16-bit hardware timer: each byte overwrites its half of the counter; a
  `$5209` write with a non-zero count starts it (a `$520A` write does not);
  it decrements on every M2 rise; `$0001` -> `$0000` sets the timer IRQ flag
  and stops it; a `$5209` read returns the flag in bit 7 (`$00` while it
  runs) and acknowledges; the IRQ shares the cartridge line but not `$5204`;
  a console RESET clears the timer and its IRQ. A count overwritten to
  `$0000` while running stops without an IRQ, and a restart before the
  acknowledge keeps the flag, which the next `$5209` read reports and clears
  (the page covers neither). The letterless chip never holds timer state:
  selecting it, or restoring a state saved under the MMC5A onto it, clears
  the timer and its IRQ, and its timer neither runs nor drives `/IRQ`. The
  CL3 / SL3 controls (`$5207`, `$5208`) and the `$5800-$5BFF` strobes drive
  pins nothing here connects. The revision is configuration
  (`Nes::set_mmc5_revision`), re-applied on a power cycle and not part of the
  save state; it is not in `HardwareOptions` and no frontend control sets it.
  The MMC5 save state is v9: four bytes for the timer after the v8 tail; a v7
  or v8 state loads with the timer stopped.
- **16 (Bandai FCG), submapper 5 without an EEPROM** was a deferred defect: the
  loader gave every submapper-5 image a 24C02, so a board whose NES 2.0
  header declares no PRG-NVRAM (*Crayon Shin-chan: Ora to Poi Poi*) got a
  256-byte battery save. Fixed in v3.8.0 (`BandaiFcg::without_eeprom`, #782): such a
  board has no EEPROM and writes no save.

### v3.8.0 batch A: twenty page-written boards (BestEffort), and six more UNIF names

Sprint 3.8-S3, first batch. Each board was written from its page in the local
NESdev mirror (`nesdev_wiki/`, pages of 2026-06-15); no reference-emulator
source was read. Each has a unit test per documented rule, a reverting mutant
those tests catch, a save-state round trip that also refuses bad data, a row in
`tier.rs` and a place in the BestEffort boot-smoke sweep. Each was also booted
on the local dumps, named here by checksum prefix, and the frames were looked at.

| iNES | Module | Board | IRQ | Local dumps | Notes |
|------|--------|-------|-----|-------------|-------|
| 55 | `m055_malee2.rs` | BTL-MARIO1-MALEE2 | — | 0753e6db, 0d7131ac | NROM-256 plus 2 KiB of PRG-ROM at `$6000` and 2 KiB of RAM at `$7000`. The wiki's UNIF mapping page says 42; 55's own page names the board, and the dumps are 32 + 2 + 8 KiB |
| 103 | `m103_fds_conv_ram16k.rs` | FDS conversion | — | fb66dcef | 16 KiB of RAM at `$6000` and `$B800`, always written, read unless `$F000` bit 4 is set |
| 125 | `m125_whirlwind_lh32.rs` | UNL-LH32 | — | 60c4e31e | RAM at `$C000`, the bank register at `$6000` |
| 144 | `m011_color_dreams.rs` | Color Dreams with a resistor on CPU D0 | — | 02ff199b, 527df638 | Mapper 11, except that the ROM always wins a bus conflict on D0 |
| 167 | `m167_subor.rs` | Subor | — | 182d5ccb, 75363476, 7ab38eb6, c92007e9 | Two copies of each bank bit, XORed; UNROM, reverse UNROM and NROM-256 modes |
| 190 | `m190_74ls670.rs` | Two 74LS670s | — | 04063e66, cf51e1b3 | `$C000` is the *first* bank. The page does not cover mirroring; it is vertical whatever the header says, because cf51e1b3, whose header says horizontal, only runs that way. Its RAM is never a save: the page says it has no battery |
| 236 | `m236_realtec_8031.rs` | BMC-70in1, BMC-70in1B | — | 40fc3cbb, 9d1d2e8d | Address latches; the CHR-RAM variant moves the outer PRG bits. Solder pads read 0 |
| 265 | `m265_bmc_t262.rs` | BMC-T-262 | — | 0b1f1d8f, 279ea80e, 5baadf86, 96cfa09e, f01aa3bd | Address and data latches; the lock holds the address latch only |
| 283 | `m283_bmc_gs2004.rs` | BMC-GS-2004, BMC-GS-2013 | — | 457f2a98, d081faf2 | 8 KiB of ROM at `$6000`, from its own chip on the GS-2004 |
| 285 | `m285_bmc_a65as.rs` | BMC-A65AS (sub 0), JY-066 (sub 1) | — | 7267945f, 50c684b8 | See below |
| 300 | `m300_bmc_190in1.rs` | BMC-190in1 | — | f4960565 | One number selects PRG and CHR |
| 302 | `m302_kaiser_ks7057.rs` | UNL-KS7057 | — | e81ae8a8 | Eight 2 KiB PRG windows, banks written as nibbles |
| 304 | `m304_fds_conv_09034a.rs` | UNL-SMB2J | M2 | aa64f488 | IRQ 5,750 cycles after `$4068` bit 0 is set. `$4042-$4055` read `$FF` |
| 314 | `m314_bmc_64in1_norepeat.rs` | BMC-64in1NoRepeat | — | 50c04111 | Registers at `$5000-$5002` with documented power-on values |
| 329 | `m329_edu2000.rs` | UNL-EDU2000 | — | 52cb35b4, 6432d2e2 | BNROM-like, 32 KiB of banked RAM |
| 332 | `m332_bmc_ws.rs` | BMC-WS | — | 04711144 | CHR A14 and A13 each from a register or a CNROM latch; the registers clear on reset. Solder pads open |
| 346 | `m346_kaiser_ks7012.rs` | UNL-KS7012 | — | 209e645a | The bank is picked by which of two addresses is written |
| 389 | `m389_caltron.rs` | Caltron | — | 97128790 | Three address latches, NROM-256 or a 64 KiB UNROM |
| 521 | `m521_dreamtech01.rs` | DREAMTECH01 | — | e712f439, 0ac65c87 | One register at `$5020`; the fixed bank is a chip of its own |
| 522 | `m522_whirlwind_lh10.rs` | UNL-LH10 | — | 43a791e9 | Registers 6 and 7 of an MMC3 clone, RAM at `$C000` |

**285 reads its page against a dump.** The page names bits 2-1 alone for the
32 KiB mode, which reaches 128 KiB of a 512 KiB board. The menu of 7267945f
starts two of its games with the values `$48` and `$D0` and jumps into 32 KiB
banks 4 and 8, so the outer bank applies in that mode too. Submapper 0 takes its
horizontal/vertical bit from bit 5, as the page's diagram draws it, not from
"bit 3" as the line below says. Both PCBs have the UNIF name BMC-A65AS, so a
UNIF file is built as submapper 0: 50c684b8 is a JY-066, stays on a grey screen
as UNIF, and runs when the same data carries a NES 2.0 header for 285.1.

**UNIF.** `BMC-D1038` (59), `BMC-Ghostbusters63in1` (226), `BMC-SuperHIK8in1`
(45), `UNL-8237` (215), `UNL-8237A` (215.1) and `UNL-BB` (108) now resolve to
families that already existed, and the fifteen boards above that have a UNIF
name resolve too. A board name can now carry a NES 2.0 submapper, which
`UNL-8237A` needs, under any vendor prefix the mapper lookup accepts. Where a dump's last ROM chip is smaller than 16 KiB, the
synthesized image repeats it on 55, 283 and 304, as 283's page describes; every
other board keeps its zero padding. `UNL-SMB2J` names several boards; only
304's is built, and an image larger than 48 KiB is refused.

**Work RAM.** The eight boards with PRG-RAM (55, 103, 125, 167, 190, 329, 346,
522) always map it, and always describe it to a host through `sram()`, so the
libretro memory map has it. It is a battery save (`save_data()`) only when the
header says so.

**Headers that are wrong rather than boards.** The wiki calls these numbers
duplicates, so they stay refused: 129 is 58, 160 is 90, 248 is 115, 251 is 45
and 255 is 225. Re-headered, the local dumps of 160, 248 and 255 run on those
families. The one for 129 has no CHR-ROM, which 58 needs, and the one for 251
draws nothing on 45.

### v3.8.0 batch B: twenty-three more page-written boards (BestEffort)

Sprint 3.8-S3, second batch, on the same terms as batch A: the NESdev mirror of
2026-06-15 as the source, no reference-emulator source read, a test per
documented rule with a caught mutant, a save-state round trip, and local dumps
booted to frames that were looked at. Dumps are named by checksum prefix.

| iNES | Module | Board | IRQ | Local dumps | Notes |
|------|--------|-------|-----|-------------|-------|
| 14 | `m116_somari.rs` | UNL-SL1632 | A12 | 4bd43306, 44933646 | Mapper 116's Huang-1 under another PAL: the supervisor register at `$A131`, no MMC1 mode, CHR A18 per window |
| 27 | `m027_cc27.rs`, `m021_vrc4.rs` | UNL-CC-21 (CC-27); a `VRC4f` | — ; CPU cycle | 222bbc72, e45ef47f; 90850682, ad73a5f0 | Two boards, told apart by size. See below |
| 106 | `m106_discrete_irq16.rs` | Discrete | 16-bit CPU cycle | 302a893b | The counter stops at `$FFFF` and holds the line |
| 117 | `m117_future_media.rs` | Future Media | A12 | 2e22147f, 57ccddc6 | See below |
| 123 | `m123_kasheng_h2288.rs` | UNL-H2288 | A12 | 30e11e20 | Scrambled MMC3 indices and an NROM override at `$5800` |
| 126 | `m126_tec9719.rs` | TEC9719 | A12 | 80cb7394 | See below |
| 155 | `m001_mmc1.rs` | MMC1A | — | 26f61f9e, 822b0d08 | PRG-RAM always on; PRG bit 4 hands the fixed bank's A17 to bit 3 |
| 168 | `m168_racermate.rs` | RacerMate | 1,024 CPU cycles | 08f3642e, b8e6d2a4, e94a4bdf, ea6987dd | 64 KiB of CHR-RAM; its second chip is the save, whatever the header says. The exercise bike is not modelled |
| 171 | `m001_mmc1.rs` | Kaiser KS-7058 | — | d84e8613 | The old use of the number, now 1.7: an MMC1 with wired nametables |
| 187 | `m187_kasheng_a98402.rs` | Kasheng A98402 | A12 | 0286ff35, 8a203c9e, f2f65b73 | CHR A18 is PPU A12. The protection read drives bit 7 alone, the only documented bit |
| 188 | `m188_karaoke_studio.rs` | Karaoke Studio | — | 26ef83bc, 2d1024f1, 2ff6aa21, 4daeb318, a719c4bb, b496d839, c666dd2d | Internal and expansion ROM; an empty socket floats. The microphone is silent |
| 198 | `m198_tnrom_5000_ram.rs` | MMC3, RAM at `$5000` | A12 | 0eed3058 | An image with CHR-ROM is refused |
| 262 | `m262_sachen_shero.rs` | UNL-SHERO | A12 | e9c9c425, bfa88425 | CHR A18 per 2 KiB, CHR-RAM switch, four-screen |
| 263 | `m263_rex_kof97.rs` | UNL-KOF97 | A12 | 1569ea88, b2d980ac, f82a8997 | Permuted data lines; CPU A12 is the MMC3's A0 |
| 264 | `m083_cony.rs` | UNL-YOKO | 16-bit CPU cycle | 0dfde1a8, aca98e45 | Mapper 83's relative. The DIP switch starts at 1, the NTSC setting |
| 266 | `m266_city_fight.rs` | UNL-CITYFIGHT | CPU cycle | 4918ca46 | A 4-bit DAC whose level is a guess: one 2A03 pulse |
| 287 | `m287_bmc_411120c.rs` | BMC-411120-C, BMC-K-3088 | A12 | d4405826 | See below |
| 298 | `m298_tf1201.rs` | UNL-TF1201 | CPU cycle | 317140cc | A `VRC4b` whose `$F003` acknowledges and no more |
| 331 | `m331_bmc_12in1.rs` | BMC-12-IN-1 | — | 1bee401a | The PRG bank follows PPU A12 |
| 512 | `m512_sachen_vram.rs` | Sachen | A12 | c383b2ae | CHR-RAM or cartridge VRAM; work RAM always on |
| 516 | `m516_edubank.rs` | EduBank, AX5202P | A12 | 045d03b1, faa4f4ad | Outer banks from the write address |
| 529 | `m529_t230.rs` | UNL-T-230, YY0807, J-2148 | CPU cycle | 83afc9c2 | 16 KiB PRG switch and a 93C56 with 16-bit words, which that dump does not declare |
| 530 | `m530_ax5705.rs` | UNL-AX5705 | CPU cycle | fc4d9a36 | See below |

**Where a dump overruled its page.**

- **117.** The page of May 2026 gave `$C000-$C002` one line ("sets the IRQ counter
  AND latch") and lacked `$C003` and `$D000`. Both dumps write a count to `$C001`, start
  it at `$C003`, acknowledge at `$C002` and set the mirroring at `$D000`. The page's
  "scanline MINUS $14 (?)" implies a counter that also runs through vertical blank;
  that cuts through the title text of 2e22147f. Counting filtered PPU A12 rises puts
  every split on a tile boundary. The page of November 2026 has all of these registers
  as the dumps use them, and one thing more: "Writing to this register", `$E000`, "also
  acknowledges the current pending IRQ", with the interrupt left on as well (v3.8.3).
  Both dumps write 6 or 7 there as
  they set a screen up, and neither shows a difference in two minutes of play.
- **126.** "Can only be written to if the WRAM bit is enabled": 80cb7394 clears
  that bit, never sets it, and writes all four registers. The page inverts `$6000`
  bit 5 at the ASIC pin. That is applied to PRG A21 and not to CHR A18, where the
  plain bit selects the half with the menu's font. One reading stays open: `$6002`
  bit 7 is "Lock GFE bits", and the model lets a later write clear it, because it
  is not one of the bits it locks. If it held itself, only a reset could release
  the locks.
- **287.** The page draws the outer register on the data bus. d4405826 starts its
  games with `$00` stored at `$6802` and `$680B`, so the value is the address's
  A5-A0; with the data bus every start falls back to the menu.
- **530.** The page has CHR and PRG lines exchanged but not that CPU A3 drives the
  chip's A12. fc4d9a36 writes its CHR registers at `$A008`, `$C000`, `$C008` and
  `$E000`.
- **27.** `UNL-CC-21` is not on the wiki. Both dumps are 32 + 16 KiB with each
  4 KiB CHR bank stored twice, which is the layout the 27 page gives CC-27, and they
  run on its one-bit latch. The larger board needs the VRC4's ninth CHR bank bit,
  which `Vrc4` now has for images above 256 KiB of CHR-ROM.

**UNIF.** Beside the new names, two old ones moved to the number the wiki gives:
`SC-127` from 35 to 90, and `42IN1RESETSWITCH` from 226 to 233. The dump of the
second, 31a2ac78, writes 233's two mirroring bits, and as 226 part of its games
took the upper one for a PRG bank. It also showed that 233 decoded writes below
`$8000`, had mirroring mode 0 wrong and ignored the reset switch; all three are
fixed. The two 233 images already in the corpus move with that: 997bbb9a's menu
no longer repeats its lower half at the top, and 935aa436 goes from a jam to a
blank screen. No local dump carries `SC-127`.

935aa436 is not a 233 cartridge; its header is wrong and the board is left alone.
It is the page's "Unknown Multi Cart 1": 32 separate programs of 16 KiB PRG-ROM,
each with 8 KiB of CHR-ROM stored eight pages away (CHR page = PRG page - 8). Cut
into 32 NROM images that way, 31 draw a correct screen, and with the CHR page of
the same number none does. 233 cannot run it for two reasons: the board has
CHR-RAM and no CHR-ROM, and it powers on with pages 0 and 1 as one 32 KiB bank, so
the reset vector of page 1's program enters page 0's. What it shows as 233 means
nothing, so it is in the coverage test's `KNOWN_BLANK`. How the real cartridge
picks a page is not known, so no board is guessed for it.

**205 and 52.** 0ba54012 (205) needs the Famicom model, because it writes the PPU
during the warm-up an NES ignores; its third game then showed that block 3 took
block 2's CHR-ROM. 055c3fcb (52) keeps data in RAM under the outer bank register,
which needs the register's lock bit and the RAM itself. Both are fixed.

**Four-screen headers.** Only 262 and 512 have more than 2 KiB of nametable RAM.
262 is always four-screen and serves the four pages itself. On every other v3.8.0
board the header's four-screen bit means Vertical, the layout it gave anyway, so
the board does not report screens it lacks and an MMC3 keeps obeying `$A000`.

**What is kept without power.** 168's second CHR-RAM chip and 529's EEPROM raise
the cartridge's battery flag themselves, as 558's does. 190's RAM is never a save.
Since v3.8.2 the EEPROMs of 16, 157 and 159 do too. Everything else follows the
header's battery bit (`tests/v380_persistence.rs`).

**Save states of older versions that are refused.** Three kinds of image from
v3.7.6 or earlier, each because the state lacks or misplaces something: VRC4 with
more than 256 KiB of CHR-ROM (no ninth bank bits), 52 whose header declares work
RAM (no RAM), and 245 (below). Other images of those boards load as before.

**Dumps that still do not run, and why.** They stay out of the corpus.

- *Wrong headers*, found by booting the dump under the right number: of 187,
  4f179991, 6d7fe79e and b58650e3 are 189, 14c92ec4, b9de86e7 and de167e61 are 121
  and 9f8d19ca is 115; of 198, 54312e61 and ea60995f are 194; of 14, 209f7ca3 is 4.
  4cf1fc14 (187) ran on none of 4, 115, 121 and 189.
- 2dd81217 and its UNIF twin 23e97906 (123) run code from RAM at `$5000-$7FFF`,
  the register's own address included. The page gives the board no RAM.
- 55245071 (254) loads as mapper 14. It has text in header bytes 9-15, and the
  iNES rule in use since v2.9.8 drops mapper bits 4-7 when bytes 12-15 of an iNES
  1.0 header are not zero. It was refused only while 14 was not implemented.
  **Decided in v3.8.1** (`T-MAPPERS-B-FOLLOWUPS`): the rule stays, and no
  per-dump override is added. `nesdev_wiki/INES.xhtml` gives an emulator two
  choices when the last four bytes are not zero: "mask off the upper 4 bits of
  the mapper number or simply refuse to load the ROM". A hash override would serve
  one local dump that CI cannot hold, and the right fix for that file is its
  header. It stays out of the corpus. **Then (2026-12-21):** booted with the
  header's text ignored, it is not a mapper 254 board at all: it runs as plain
  MMC3 (mapper 4), title screen to play, with 15 CHR banks where its source game
  has 16. The maintainer corrected the local copy's header to mapper 4, and it is
  now in the MMC3 coverage set as `MMC3 Hack 55245071 (Header Fixed).nes`, with its
  own `external_coverage` snapshot. Mapper 254 itself stays unimplemented: the wiki
  page has no register description.
- f7640b0b (27) has the PRG-ROM of 90850682 and half its CHR-ROM, with the two
  digits of each bank number exchanged: a bad dump.
- 09a00e46 (168) declares CHR-ROM, which the board does not have.

### v3.8.0: mapper 245 against its page, and two dumps that do not run on it

`INES_Mapper_245` (Waixing F003) wires an MMC3 clone in three ways the model did
not follow, and now does:

- The CHR-RAM is unbanked: `$8000` bit 7 no longer swaps the pattern tables.
- The 512 KiB PRG half is bit 1 of the *active* CHR register: R0/R1 while
  `$8000` bit 7 is clear, R2-R5 while it is set. Only R0 was read before. The
  page requires a set's registers to agree, so the first one stands for it.
- The MMC3's PPU A12 input is grounded, so the board has no scanline IRQ.

None of this changes a picture: every local dump with this header, twenty-three
of them, draws the same frames before and after at five points in 1,500 frames.
A 245 save state from v3.7.6 or earlier is refused (the board's state version is
4; the other MMC3 clones stay at 3): its CHR-RAM could be stored with the pattern
tables swapped, and its IRQ line could be up. A version 4 state with the IRQ up is
refused too, because no such board can have written it.

The two dumps that led here have causes of their own.

- **18c9f26a is a mapper 192 image with a 245 header.** It carries 256 KiB of
  CHR-ROM, which the F003 does not have, and it draws garbled text on 245. On
  192 its first screen is correct.
- **e7d7b49a contradicts itself.** A helper at `$C78D` loads the `$A000` bank
  from `$6033`. Three callers put the wanted bank in A first, as if the helper
  stored it, and the program has just cleared `$6033`, so bank 0 replaces bank 1
  and the next call runs data. The NMI handler does rely on the load. Two related
  dumps (16e6a5b7, 482771e0) have the same bytes. Under every mapper number from
  0 to 255 that loads it, it had drawn no picture by frame 240. In a scratch copy whose three calls go to a stub that stores A
  first, it reaches its title and name entry on 245. Nothing on the page makes a
  load store, so nothing was added to the model for it.

### Mapper accuracy tiering (v1.2.0)

Every supported family is classified `Core` / `Curated` / `BestEffort` by
`rustynes-mappers::mapper_tier(id, submapper)` — an **honesty marker** (runtime
behaviour is identical) that keeps the accuracy claim precise as long-tail
coverage grows. `Core` (the original 51) and `Curated` are gated by the
AccuracyCoin / commercial-ROM oracle suites; `BestEffort` (reference-ported
boards with no redistributable fixture, register-decode unit-tested only) is
**excluded** from that gate. The invariant — no `BestEffort` mapper backs an
oracle ROM — is enforced at the classifier level (`BestEffort` is structurally
never accuracy-gated; the three tier id-sets are disjoint) and by the curated
construction of the byte-oracle corpus. See `docs/adr/0011-mapper-tiering.md`.
Current split: **265 families** — 51 Core + 130 Curated (**181 accuracy-gated**) +
84 BestEffort (v2.3.4 added 154 and 243; v2.9.6 added 17 families and promoted
111; v3.2.0 added 17 families, 230 of them BestEffort, and promoted 47, 121,
154, 191 and 243 on local-dump evidence, maintainer decision D23; v3.7.2
adds 319 (HP-898F), 224 (Jncota KT-008), 216 (Bonza) and 222
(CTC-31), all BestEffort, the last two on documented behavioural prose, and 59
(BMC-T3H53 / BMC-D1038), 196 (the MRCM MMC3 clone), 108 (the FDS-to-cartridge
conversions), 558 (Yànchéng YC-03-09) and 199 (Waixing FS309), five more
BestEffort families; v3.7.4 adds 552 (Taito X1-017 in wired PRG order),
183 (*Shui Guan Pipe*), 487 (AVE NINA-08), 595 (NES-4MROM-512) and 682
(Broke Studio's Rainbow), all BestEffort; v3.8.0 adds the page-written boards of
batches A (twenty) and B (twenty-three), all BestEffort; see above). Submapper-level exceptions: 1.7, 91.1 and 176.2 are
BestEffort, 4.3 (MC-ACC) is Curated (BestEffort until v2.9.7), and 12.1 is
unsupported. The **v2.1.0 "Fathom" F3** batch promoted **86** previously-
BestEffort families to Curated: each has a **cleanly-booting** staged
commercial-ROM dump (57 already in `tests/roms/external/` + 29 sourced from
GoodNES v3.23b) wired into a byte-identity boot-snapshot oracle in
`external_extended.rs` (ADR 0011), taking accuracy-gated coverage from 60 → 146.

<picture><source media="(prefers-color-scheme: dark)" srcset="images/mappers/tiers-dark.svg"><img src="images/mappers/tiers-light.svg" alt="A horizontal bar of the 265 mapper families at v3.8.0: 51 Core and 130 Curated, together 181 accuracy-gated, then 84 BestEffort, which have register-decode and save-state round-trip tests only"></picture>

*The tier split at v3.8.0: the lengths of `CORE_IDS`, `CURATED_IDS` and
`BEST_EFFORT_IDS` in `crates/rustynes-mappers/src/tier.rs`. Drawn by
`images/mappers/plots.py`.*

<picture><source media="(prefers-color-scheme: dark)" srcset="images/modern-features/mapper-families-dark.svg"><img src="images/modern-features/mapper-families-light.svg" alt="A step plot of the number of mapper families by release, from 51 at v1.0.0 through 87, 101, 113, 123, 150, 168, 172, 174, 191, 208, 217 and 222 to 265 at v3.8.0"></picture>

*The family count by release (`docs/STATUS.md`, "Engine-lineage note"); the same plot
as in [`modern-features.md`](modern-features.md).*
The remaining **84** BestEffort families (`tier.rs`, `BEST_EFFORT_IDS`) stay
register-decode and save-state unit-tested, with no accuracy gate (a few, such
as 183 since v3.7.4, also have a reference-only `external_coverage` snapshot
of a local dump, compared only when that dump is staged) — the 16 NES 2.0 high-id boards
(268/286/289/290/299/301/303/305/306/312/320/336/348/349/366/513, which GoodNES
v3.23b's iNES-1.0 headers cannot encode); 8 boards with no matching cart
(29/39/81/104/174/179/238/261); 50, whose only dump (the SMB2j FDS-conversion)
jams at boot; 2 notes-only boards whose unstated choices were never tested
against an alternative (194, and 230 since v3.2.0); 319 (HP-898F /
KD-7/9-E, v3.7.2), a page-only board with a chosen power-on state and an
unspecified solder pad; 224 (Jncota KT-008, v3.7.2), written from the
mapper-224/268 pages but with GNROM, "weird" MMC3 and 64 MiB deliberately
unmodelled; 216 and 222 (v3.7.2), with no published register map, both
written from documented behavioural prose; 59 (BMC-T3H53 / BMC-D1038, v3.7.2), a page-only address-latched
multicart with an unstated jumper value; 196 (the MRCM MMC3 clone, v3.7.2),
whose variant an iNES-1.0 header cannot name, so it runs the page's
submapper-0 heuristic; 108 (FDS-to-cartridge conversions, v3.7.2), whose
iNES 1.0 path runs the page's own disambiguation heuristic and whose power-on
registers are the model's; 558 (Yànchéng YC-03-09, v3.7.2), page-only, with
its 93C66 EEPROM added in v3.7.4 from the part's datasheet and no dump of
either variant, which needs its own boot-smoke arm because
it resets into 32 KiB bank #3, so the sweep builds it as four 32 KiB banks
(8 x 16 KiB); and 199 from v3.7.2, whose NESdev page omits the FS309-specific
extra bank registers; the four v3.7.4 page-only families, 552, 183, 487
and 595; 682 (Rainbow, v3.7.4 wave 5), written from a vendor document; and
the twenty boards of v3.8.0 batch A and the twenty-three of batch B, booted on
local dumps only (16 + 8 + 1 + 2 + 1 + 1 + 2 + 5 + 4 + 1 + 20 + 23 = 84). 111 left the list at
v2.9.6 (its "Ninja Ryukenden" dump turned out to be a different board; GTROM is
Curated). To keep that long tail from silently rotting,
the **v2.1.0 "Fathom" F3.1 CI boot-smoke sweep**
(`crates/rustynes-test-harness/tests/v21_best_effort_sweep.rs`) exercises the
full parse -> construct -> dispatch -> run-loop integration for **every**
`BestEffort` family: it derives the set live from the `mapper_tier` classifier
(so future promotions in/out are covered automatically), builds a synthetic
minimal iNES / NES 2.0 image for each, and runs ~60 headless frames asserting no
panic and a well-formed framebuffer. It gates *integration robustness only*
(register/bank/tick decode never panics or divides by zero), promotes nothing,
and adds no oracle claim — accuracy stays defined by the Core/Curated gate. The
two NTDEC boards **81**/**174**, the CHR-ROM-only HP-898F **319**, BMC-T3H53
**59** and AVE NINA-08 **487** (v3.7.4) validate a non-zero-multiple-of-8-KiB CHR-ROM and honestly reject a
CHR-RAM header with a typed `RomError` (not a panic), so the sweep hands them
CHR-ROM geometry, as it does v3.8.0's **55**, **190**, **300**, **332** and
**389**; **304** gets 32 KiB of PRG, since its board stops at 48, and **103**,
**125** and **522** run the fixture at `$E000`, since they map RAM at `$C000`.
**319** also gets a 128 KiB PRG image (a three-bit bank) and
**59** a 32 KiB one (it powers on in NROM-256 with PRG banks 0/1 at
`$8000`/`$C000`); **558** gets 8 x 16 KiB because it resets into 32 KiB
bank #3. Mapper **108** needs no shape change: all four of its PCBs fix the last
32 KiB at `$8000-$FFFF`, so the sentinel fixture's reset vector is read from
that tail under the iNES 1.0 heuristic's choice (submapper 3, CHR-RAM and
vertical), and the module's
`the_reset_vector_always_comes_from_the_fixed_tail` proves it rather than leaving
boot to the sweep's no-panic check. The mapper *implementations* described below
(reference-ported across v1.2.0-v1.8.9) are unchanged by the promotion — only the
tier marker moved. The
v1.6.0 batch ports MMC3-clone variants
(44/49/52/115/134/189/205/238/245/348/366, on a shared MMC3-style core with an
A12 falling-edge IRQ + per-board outer-bank transform), the Sachen 8259 A/B/C
2 KiB-CHR variants (141/138/139 — siblings of the existing 8259D mapper 137),
and discrete unlicensed / FDS-conversion / multicart boards
(42/50 with CPU-cycle IRQs, 46/51/57/104/120/290/301 hook-free). Mapper 35 is
the J.Y. Company single-game "extended" board folded into `m035_jy_asic.rs` (same
silicon as 209). The v1.7.0 batch ports the next reusable-ASIC
BMC/pirate cores: the Waixing **FK23C** 8/16 Mbit BMC (176, `$5000` config +
MMC3 surface + A12 IRQ), **COOLBOY / MINDKIDS** (268, MMC3 + four `$6000` outer
registers), Sachen **9602** (513, MMC3 + PRG-A19/A20 outer) and **3011** (136,
the TXC protection accumulator driving an 8 KiB CHR select), Waixing **164**
(split `$5000`/`$5100` PRG), **253** (*Dragon Ball Z* VRC4-clone, per-1 KiB CHR
regs + CHR-RAM escape + scaled CPU-cycle IRQ) and **286** (BS-5 DIP-gated
multicart), the **Kaiser** FDS-conversion family (56/142 KS202/KS7032 with an
up-counting M2 IRQ, 303 KS7017 with a down-counting M2 IRQ + read-ack, and the
window boards 305/306/312), and the BMC multicarts **261**/**289**/**320**/
**336**/**349**. All are BestEffort: register-decode + save-state round-trip
unit-tested, outside the AccuracyCoin / oracle gate.

**KS7032 (142) has no work RAM at `$6000` (v2.9.5).** `nesdev_wiki/INES_Mapper_142`
gives that window an 8 KiB switchable PRG-ROM bank, selected by bank-select value
4. The model had read a zero work RAM there until an undocumented register set a
ROM flag, and it now always serves the bank. KS202 (56) keeps the RAM its own
page documents. Core ledger F-09.

**MMC3-clone A12/IRQ timing oracle (Fathom F3.3).** Ten
`Mmc3CloneMapper` boards (44/49/52/115/134/189/205/238/348/366; the eleventh,
245, grounds the MMC3's A12 input and has no scanline IRQ) all route
their `$8000`-`$FFFF` register space — including the IRQ ports
`$C000`/`$C001`/`$E000`/`$E001` — into a single shared `Mmc3Clone` core, so the
A12-clocked scanline IRQ is board-independent by construction.
`crates/rustynes-test-harness/tests/mmc3_clone_a12.rs` is a chip-level oracle
(no ROM files, deterministic, runs in the default `cargo test`) that pins that
timing as **additive evidence** — behind the existing `Curated` classification of
the seven Curated members (44/49/52/115/134/189/205) and, since the three
high-id boards 238/348/366 are `BestEffort`, giving those real IRQ-timing
evidence too. It does **not** move any tier. The centerpiece drives every
clone board and a reference plain `Mmc3` (Sharp / rev A) through the identical
canonical rendering-scanline A12 sequence and asserts the clone reproduces the
reference's per-scanline IRQ-assert bitmap **bit-for-bit**: the first assertion
lands on rising edge `latch + 1` (an initial `$C001` reload consumes edge 0,
then `latch` decrements reach zero) and re-asserts every `latch + 1` scanlines
once acknowledged. The suite additionally pins the `$E001`/`$E000` enable/ack
gate, the `$C001` reload periodicity, and the A12 **edge filter** (holding A12
high across consecutive reads clocks the counter exactly once — no
double-clock). The reference `Mmc3` *is* the oracle, so any board whose shared
core drifted from MMC3's scanline timing would fail; the non-zero latches used
throughout keep the comparison on the mechanism both cores agree on
unconditionally (the Sharp/NEC reload-to-zero sub-cadence and the ~3-M2-cycle
too-close-edges hardware sub-filter are revision/accuracy nuances outside the
Curated clone's remit).

The v1.8.9 "Backlog" beta.6 batch ports four more well-documented
NTDEC / TXC / discrete-BMC multicart cores, none with an IRQ
(`MapperCaps::NONE`): **NTDEC TC-112** (193, *Fighting Hero* — a `$6000-$7FFF`
four-register surface with one switchable 8 KiB PRG window over three fixed and
three 2 KiB CHR selects), the discrete **BMC 2-in-1** (204, an address-decoded
NROM/UNROM multicart), **NTDEC N625092** (221, a `$8000` mode register + `$C000`
inner-PRG register with NROM / UNROM / NROM-256 sub-modes), and **TXC/BMC-11160**
(299, one value-decoded register selecting a 32 KiB PRG bank + an 8 KiB CHR
bank + mirroring). All four are BestEffort: register-decode + save-state
round-trip unit-tested, outside the AccuracyCoin / oracle gate. The same pass
also widened
the UNIF board-name table (`unif.rs`) — wiring well-known board aliases (e.g.
`11160`→299, `N625092`→221, `COOLBOY`→268, `FK23C`→176, the Kaiser `KS70xx`
family, `BS-5`→286, `SA-9602B`→513, `NTBROM`→68, `SL1ROM`→1, `TEROM`→4) to the
families RustyNES already implements, with board-resolution unit tests for each.

### NSF player (synthetic mapper, v1.1.0)

NSF chiptune files are not cartridges: they have no iNES header and no PPU
program. They are played through a synthetic `NsfMapper` (`nsf.rs`), built by the
dedicated `Nes::from_nsf` path (not `parse`). It holds the program, the RAM, the
expansion chips ([expansion-audio.md](expansion-audio.md)) and a small hand-assembled
6502 **driver** in page `$51`, where no chip an NSF can name has anything. The reset
vector points at the driver. Both the classic `NESM` and the chunked `NSFE` container
are read, and three default-no-op `nsf_*` hooks on `Mapper` (song count, current,
set) select the track. Playback is the ordinary `run_frame`, so the APU sounds as it
does for a cartridge and the determinism contract is untouched.

The player does what `nesdev_wiki/NSF.xhtml` asks, since v3.8.0 in all of these:

| The page | Here |
| --- | --- |
| Before INIT: `$00` to `$0000-$07FF` and `$6000-$7FFF`; `$00` to `$4000-$4013`; `$00`, then `$0F` to `$4015`; `$40` to `$4017`; the header's banks | Done before the first song and every later one. The expansion chips start as after power-on too |
| INIT: the song in A, 1 for PAL or 0 for NTSC in X, "recommended" 0 in Y | Done |
| PLAY at 1,000,000 / speed Hz, from the header's word for the console | Counted in CPU cycles with no rounding left over. A speed of 0 is the console's frame rate, 16,639 or 19,997 us |
| "If PLAY takes longer to finish than the specified interval, that interval may be skipped" | One call waits and is made as soon as PLAY returns; more are dropped. PLAY is never entered a second time |
| PLAY "is not required to" return | It runs on undisturbed: the driver uses no interrupt |
| INIT "MUST finish with an RTS instruction before music playback will begin" | One that does not return never gets a PLAY, unless the file is an NSF2 that says so (the next three rows) |
| NSF2 `$07C` bit 4: the IRQ timer at `$401B-$401D` and a vector in RAM at `$FFFE`, "with the starting contents" | Done (v3.8.3); the DMC's and the frame counter's IRQs come through the same vector |
| NSF2 bit 5: INIT is called with `$80` in Y, and again with `$81`, and need not return; PLAY interrupts it | Done (v3.8.3), from the vertical blank's NMI, where a call is due by the header's speed. The player waits for the PPU to warm up first, so such a tune starts two frames later. No call is lost when the two rates drift past each other, but a speed above the picture's is not reached |
| NSF2 bit 6: "the PLAY routine will never be called" | Done (v3.8.3) |
| NSF2 `$07D-$07F`: the program's length, with metadata after it | The metadata is not taken for program (v3.8.3). Its `auth` names replace the header's; `RATE` adds only a Dendy's speed, which no tune plays at here. With bit 7 of `$07C` a chunk this player cannot read, or a list cut short, is the reason not to play the file, and so is a version 2 program longer than the file (v3.8.4) |
| A PAL tune (`$07A` bit 0) | Runs on the PAL console, whose CPU clock its pitch tables are for |
| A dual tune (bit 1), where bit 0 "may be interpreted as a preference" | NTSC, or PAL if bit 0 is set too |
| FDS tunes: `$6000-$DFFF` is RAM; `$5FF6` and `$5FF7` bank `$6000-$7FFF` and start from `$076` and `$077` | Done, as bankswitched RAM; see below. A new song starts from the file again |
| `$8000-$FFFF` is read-only on other tunes, and `$5FF8-$5FFF` are write-only | Done. A program that loads below `$8000` is in RAM there, and can be written to (v3.8.3) |
| Several expansion chips: "many NSF players only support the lowest address, which avoids these conflicts" | Each has the addresses the page lists and no mirrors (v3.8.3); a chip alone keeps its mirrors |
| `NSFe`, `RATE`: the play speeds for NTSC, PAL and Dendy | Done (v3.8.3); it was ignored. Of two chunks the last counts. No tune runs on a Dendy |
| `NSFe`, `BANK`: "If the bank chunk is present, this NSFe should use bankswitching" | Done (v3.8.3); eight zeros counted as none |
| `NSFe`: a chunk whose name opens with a capital letter is mandatory, and a player that cannot read it "should not attempt to play the file" | Refused, and the message names the chunk (v3.8.3); it was skipped. So is a `VRC7` chunk that asks for a YM2413 or brings its own patches |
| `NSFe`: `INFO` "must appear before 'DATA' chunk" and "must be at least 9 bytes long" | Refused with that reason (v3.8.3). Both are musts of the page. A file that breaks them was made by hand or damaged; none is at hand to tell |
| `NSFe`: `NEND` marks the end | A file without it still plays |
| Reads: `$4040-$407F`, `$4090`, `$4092` (FDS); `$4800` (N163); `$5205-$5206`, `$5C00-$5FF5` (MMC5) | Done; the last two as the multiplier and as RAM |

**FDS banks.** The page allows more than one reading: "Some NSF player
implementations will treat this like bankswitched RAM, and some players will treat an
FDS bank switch operation as a copy into RAM", and a mirrored write "is a side effect,
not a supported feature". Here a write lands in the bank and stays there when the bank
is switched out. Three things differ from plain bankswitched RAM, so that a tune's
scratch RAM cannot overwrite its code: until the tune sets `$5FF6` or `$5FF7`, that
slot is a copy of the bank in `$076` or `$077`; `$E000-$FFFF` shows the file, never a
write; and a bank past the file's end is blank RAM of the slot it is mapped in. No
tune at hand has FDS banks, so this is read from the page, not heard. The MiSTer
core's player is written apart from this one and may take the other reading here.

Until v3.8.0 the NMI called PLAY once a frame, and a timer IRQ did for any speed more
than two cycles away from an NTSC frame. The page gives no such tolerance, and a
speed of 16,639 us is played as itself now: 0.5 cycles a call from the frame. Both
interrupts could enter a long PLAY a second time. All tunes ran on the NTSC console,
so a PAL tune was 7.6 % (1.3 semitones) sharp, and a dual one was started as PAL.

**Save states** (v4 of the section since v3.8.3, with the NSF2 device; v3 loads, and an
NSF2 tune in one plays on without its features until the next song) hold the play
phase, every expansion chip and an FDS tune's RAM. Before, a load rebuilt the chips silent and started the play period
over, so a state, a rewind step and each run-ahead frame lost them: with run-ahead on, a
chip was silent and PLAY was never called at a rate below the frame's. A v1 or v2 state
still loads, with the driver it was made with, which then runs until the next song.
One of a PAL tune is refused: it is a state of the NTSC console.

## Edge cases and gotchas

1. **MMC1 consecutive-write bug.** Writes on adjacent CPU cycles after the first are ignored — but only the **data** (bit 0): the bit-7 reset is never ignored (`nesdev_wiki/MMC1.xhtml`, "Consecutive-cycle writes"). *Bill & Ted's Excellent Adventure* needs the data half (an `INC` on `$FF` writes a reset, then a `$00` that must be dropped); *Shinsenden* needs the reset half (it sets bit 7 on an `RRA abs,X`'s second write and crashes if that reset is dropped). Until v2.8.2 the oracle filtered the reset too; the MiSTer RTL did not, and was right (RTL audit R-3.5a). Pinned by `a_reset_on_the_cycle_after_a_write_is_never_ignored` and `a_data_write_on_the_cycle_after_a_reset_is_ignored`.
2. **MMC3 IRQ revision differences.** The Sharp MMC3B / MMC3C (the default) asserts whenever a clock leaves the counter at 0, so a latch of `$00` fires every scanline; the MMC3A and non-Sharp MMC3B (the alternate revision, `Mmc3Revision::Nec`) assert on a 1 -> 0 decrement and on a `$C001` reload to 0, but not when a counter already at 0 reloads 0 by itself. *Star Trek: 25th Anniversary* requires the Sharp behaviour. NES 2.0 submapper 4 selects the alternate revision (submapper 1 is the MMC6); an iNES 1.0 dump uses the default unless `Nes::set_mmc3_revision_override` forces one (v3.1.0). Until the v3.1.0 review this item called Sharp "MMC3A" and put MMC3B on submapper 1, both wrong.

   **The counter rule and the IRQ's deferred output (v2.9.9, T-ORACLE-001).** On each filtered A12 rise the counter follows the NESdev MMC3 page exactly: if the reload flag (set by a `$C001` write) is set or the counter is zero, it reloads from `$C000`'s latch and the flag clears; otherwise it decrements. The IRQ then asserts if the counter is zero and IRQs are enabled. On the default chip that is after any of the three paths; on the alternate chip it is only after a decrement. The IRQ line is raised **at the first per-cycle hook after the rise that asserts it**: `notify_a12` sets `irq_assert_pending_next_cycle`, and the next `notify_cpu_cycle` raises the line. Which CPU cycle that is comes from the bus's order: `Cpu::start_cycle` catches the PPU up to the access and then calls `SystemBus::cpu_clock`, which calls the hook, so a rise caught up before the access is raised in its own cycle and one caught up after it (`end_cycle`) from the next. That is the same split the removed `mmc3-m2-phase-irq` feature made from phase data (this paragraph said "one CPU cycle after the rise" for every rise until the #583 review; ADR 0002's 2026-10-05 correction). An `$E000` write in between cancels the assertion still in flight, as it is the same line. Which rises clock the counter is unchanged; only when the line is seen moves. Until v2.9.9 a `$C001` reload asserted only if the write had cleared a non-zero counter (a latch the page does not have), and the IRQ was seen on the cycle of the rise. That latch made `4-scanline_timing` sub-test 2 pass by raising the IRQ a scanline late, which is what failed sub-test 3. With the page's rule and the deferred output, both `4-scanline_timing` ROMs (`mmc3_test`, `mmc3_test_2`) first fail at sub-test 9 instead of 3, and `mmc3_test/5-MMC3` passes; with the PPU's A12 stream corrected (T-MMC3-BG-A12, `docs/ppu-2c02.md` pitfall 4: the background's fetches at the page's dot 324, and a visible line's dot 0 driving the background CHR address except where the odd-frame skip replaced it) they pass all 13 sub-tests. The delay replaced v2.0.0's `mmc3-m2-phase-irq` feature, which deferred only rises seen in the M2-high half of a cycle; it passed the same ROMs because it makes, in effect, the same split. This form takes that split from the order of the catch-up and the per-cycle hook, with no phase data from the bus, so it is kept and the feature is removed. The MMC3 save-state section is version 5 (v3.7.4): version 4 (v2.9.9) added the in-flight flag, and version 5 appends one trailing byte, `c001_clocks`, the counter clocks seen since the last ordinary `$C001` write, which the double-write quirk reads. A version 4 blob still loads, with `c001_clocks` at its power-on value of 2 (no recent `$C001` write); every other version is refused. ADR 0002 keeps the history of the earlier attempts.
3. **MMC2/MMC4 latch on tile fetch.** PPU calls a "tile fetched" notification with the tile address; mapper switches CHR bank if tile == `$FD` or `$FE`. Used for Punch-Out's character animations.
4. **MMC5 CHR bank sets.** Two register sets: A (`$5120-$5127`) and B (`$5128-$512B`). The PPU's sprite tile fetch path calls `PpuBus::ppu_read_sprite`, which `SystemBus` forwards to `Mapper::ppu_read_sprite`; MMC5 resolves it through the A set. Every other CHR access (background fetches, `$2007`) goes through `ppu_read` / `ppu_write`, and the MMC5 picks the set itself, from its own decode of the PPU's `$2000` (8x16 sprites) and `$2001` (render enables), delivered by `Mapper::notify_ppu_register_write` at the undecoded address, since the chip ignores mirrors. Per the NESdev MMC5 page and the hardware tests it cites: in 8x8 mode only the A set is used, for everything; in 8x16 mode background fetches use the B set while rendering, and `$2007` uses the set written last (reset to A by selecting 8x8), except that `$2007` reads use the A set while extended attributes are on. Which registers drive which window follows `$5101` exactly as the page's table gives, and a register value indexes banks of the selected size. **Changed in v2.9.9 (T-MMC5-8X8-SET):** before it, 8x8 mode drew backgrounds from the B set, sprites read the A set as 1 KiB banks whatever `$5101` said, and the 8, 4 and 2 KiB modes indexed 1 KiB banks and read B registers the table does not use. **The split and extended-attribute overrides (v3.5.1, T-MMC5-LATCH-VBLANK):** the split's `$5202` bank and an ExGrafix tile's 4 KiB bank replace the set's bank only for an access inside the same rendering-fetch predicate the B-set choice uses (the background-fetch window with `$2001` rendering on), because the page describes both as substitutions to background fetches while the PPU renders. Outside it a `$2007` CHR access uses the set above, whatever tile was latched last. Until v3.5.1 the latched bank applied whenever it was set, so a `$2007` read in vertical blank read the last rendered tile's bank. The split's nametable and attribute substitution (`nametable_fetch` reading ExRAM) is gated by the same predicate: outside it a `$2007` nametable read follows `$5105`; until v3.5.1 it returned the split's ExRAM byte (found by the MiSTer sibling's `mapper5latch490` stimulus). **Where the window ends (v3.6.1, T-MMC5-WINDOW-END):** the background-fetch window opens at dot 0 of the pre-render and every visible line and closes on the in-frame flag's idle rule while rendering is enabled (three M2 cycles without a PPU read, a few dots into post-render line 240) and at vertical blank, which the PPU now reports on every frame, a frame whose VBL flag a `$2002` read suppressed included. Until v3.6.1 it closed only at vertical blank and the suppressed frame skipped the notification, so a `$2007` access on line 240, or through a suppressed blank, still took the substitutions. An idle run caused by a `$2001` disable leaves the window as it was, so a mid-frame re-enable fetches as before. **The split's row on the pre-render line (v3.6.1):** the pre-render line's last two fetch groups are line 0's first two tiles, and the PPU passes them scanline 0, so they take row `$5201 + 0` (the page's v-split counter "resets to the vertical scrolling value in \$5201 each v-blank"). Until v3.6.1 the PPU's test for the pre-render line (`scanline < 0`) never held, and they took the split row of scanline 261 (311 on PAL and Dendy) plus `$5201`; found by the MiSTer sibling's `mapper5window491` stimulus.
5. **VRC2/4 mapping confusion.** Different VRC2/4 variants share iNES mapper IDs but route registers differently. NES 2.0 submappers disambiguate.
6. **Namco 163 N163 audio enable bit.** Disabled by default; ROM must set it. Some ROMs forget; default-on causes glitches in those.
7. **Bus conflict timing.** The bus-conflict-AND happens at the time of the write; emulators that compute the conflict after the bank-switch read get it wrong.
8. **PRG-RAM enable bit.** Some mappers (MMC1, MMC3) have a PRG-RAM enable that, when clear, causes reads to return open bus and writes to be ignored. Required for *Low G Man* music to play correctly under MMC3.
9. **NES 2.0 submapper routing.** VRC2/VRC4, MMC3 revision, BNROM/NINA,
   bus-conflict variants, and some multicarts require submapper-specific
   dispatch. Treat an iNES fallback as a compatibility guess, not proof of
   board identity.
10. **Expansion audio mix levels.** VRC6, Sunsoft 5B, Namco 163, MMC5, VRC7,
    and FDS audio use different cartridge output paths and board-dependent
    levels. Keep mapper audio behind explicit state and tests so future PAL,
    Famicom adapter, or front-loader mix options can be added without changing
    mapper banking behavior.
11. **A PRG window larger than the PRG-ROM mirrors it** (v2.9.0, re-audit
    NC-01). Mappers 46, 57, 58, 61, 62, 202 and 212 accept an image smaller
    than their 32 KiB window (16 KiB, or an odd count of 16 KiB banks for 202
    and 212), and the window's index ran past the end: a panic on the first
    fetch from `$C000-$FFFF` in 32 KiB mode. The index is now taken modulo the
    ROM length, as MMC3 always did, which is what a smaller part does on
    hardware with its missing address lines. It is the identity for every
    image whose window fits. Pinned by `tests/undersized_prg.rs`. Validate a
    board's reads against the ROM length, not against the bank count: a count
    clamped with `.max(1)` is still a count of banks that do not exist.
    Since v3.8.4 `parse` fills the smallest chips up for the 25 mapper numbers
    that still read past them, and for NROM, which refused 8 KiB of PRG-ROM
    (`least_rom`); there `chr_phys` counts in the filled chip. No other board
    is given one: some wrap three banks as `ABCABC` and some as `ABCC`, and
    filling the chip for all turned one into the other on more than 60 mapper
    numbers. `tests/odd_rom_sizes.rs` drives every mapper number with 38 sizes,
    down to one byte, and finds a board that is missing in the table.
12. **`load_state` must refuse any value the board's own registers cannot
    produce** (v2.9.0, re-audit NC-02 / NC-06 / NC-07). A field a fetch or
    clock uses unmasked, restored raw, passes the load and fails on the next
    tick, after the restore's rollback can help. Three were found: GTROM
    (111) banks (an index panic), the BS-5 (286) DIP setting, which must be
    one of its four (a shift overflow in `1 << (dip + 4)`), and the FDS audio
    cycle prescaler, which must be 0-15 (an add overflow). Validate before
    assigning, and return `MapperError::Invalid`. Since v3.8.4
    `tests/hostile_board_states.rs` sets one field at a time out of range in
    every board's state and runs the board on; it added the IRQ prescalers of
    VRC6, VRC7 and mapper 253 and the counters of 42 and 50. Do not clamp instead: the
    MMC5's v3.5.0 detector tail clamped its match and idle counts to 2 and 3
    and restored the scanline counter raw (a counter above 239 counts past
    the 240 reset and never leaves the frame). All three are refused since
    the closed-PR review sweep of PR #624
    (`load_state_refuses_detector_values_the_board_cannot_produce`).

## Test plan

- **`holy_diver_battery_test`** / **`holy_mapperel`** (tepples): detects mappers and verifies bank reachability for each PRG/CHR bank. Wired into CI as the **mapper bank-reachability + IRQ regression net** (`crates/rustynes-test-harness/tests/holy_mapperel.rs`, gated on `--features test-roms`): the 19 committed zlib-licensed ROMs (`tests/roms/holy_mapperel/`) are each driven to their settled result screen and pinned by an `insta` framebuffer-hash snapshot, so a silent mapper-detection / bank-layout / RAM-sizing / IRQ regression flips exactly that ROM's hash and fails loudly. The net promotes nothing; it pins the honest current result, including the documented MMC1/FME-7 WRAM-disable residual (see `docs/accuracy-ledger.md`).
- **`mmc3_test_2`** (5 sub-ROMs): MMC3 IRQ behavior including the Sharp/NEC distinction and edge cases.
- **`mmc3_irq_tests`** (blargg): MMC3 IRQ timing.
- **`vrc24test`** (AWJ): all VRC2/4 variants.
- **`AccuracyCoin`** (100thCoin): single-cartridge accuracy battery covering many mappers.
- **Per-mapper boot test**: golden-master framebuffer for the first 60 frames of attract mode of one freely-distributable ROM per mapper.
- **NES 2.0 header corpus**: mapper/submapper fixtures for revision-sensitive
  boards, including MMC3A/B/C, VRC2/VRC4 address wiring, BNROM/NINA, and
  bus-conflict-free board variants.

## Open questions

Re-checked against the code at v3.1.0 (records item DOC-03): the first two
and the fourth are answered, and are kept with their answers rather than
deleted.

- **MMC3 default revision** when iNES (no submapper) is detected. *Answered:*
  the default is Sharp (the "normal" IRQ behaviour); NES 2.0 submapper 4 selects
  the alternate one (MMC3A and the non-Sharp MMC3B), and since v3.1.0 any
  mapper-4 game can be forced either way (`Nes::set_mmc3_revision_override`,
  desktop `[emulation] mmc3_irq_revision`, `T-MMC3-NEC-OVERRIDE`). This line
  used to call the Sharp default "MMC3A", which is the other revision.
- **Mapper #5 (MMC5) audio scope.** *Answered:* the two extra pulses and the
  raw PCM channel landed behind `mapper-audio` (Track C2 / Phase 2.3; the audio
  table in `docs/compatibility.md`).
- **VRC7 FM audio.** YM2413-derived; only Lagrange Point uses it commercially. Banking + IRQ landed in Track C2 / Phase 2.4 (mapper 85; same `mapper-audio` feature flag as VRC6 / Sunsoft 5B / Namco 163 / MMC5). **The FM synthesizer landed** via a clean-room pure-Rust port of `emu2413 v1.5.9` (MIT) at `crates/rustynes-apu/src/opll.rs`; ADR 0006 (`docs/adr/0006-vrc7-audio-landed.md`) supersedes the ADR 0004 deferral. *Lagrange Point* plays with in-game audio (mixed via the `mapper-audio` slot).
- **Pirate / multicart mappers.** *Answered by policy:* none were in the initial
  scope; many are in now (265 families, `docs/STATUS.md`), each admitted under
  the long-tail policy in `docs/compatibility.md` (demand, a fixture or a
  specific NESdev page, and NES 2.0 detection).
