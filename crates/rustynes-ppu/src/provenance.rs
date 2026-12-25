//! v2.3.2 "Lucid" — per-byte **write attribution** for PPU-visible memory.
//!
//! # What this is for
//!
//! The pixel-provenance debugger answers "why is this pixel this color?" by
//! walking backwards from an emitted pixel through the PPU fetch pipeline to the
//! bytes that fed it — the nametable byte, the attribute byte, the pattern-table
//! bytes, the palette entry, the sprite record. That chain stops dead at the
//! bytes themselves unless something remembers **who put them there**.
//!
//! The existing devtools each hold one piece and none holds this one. The Trace
//! Logger has the PC but not the effect; the Event Viewer
//! (`SystemBus::events`) has the CPU-side `$2000-$3FFF` write with its PPU
//! position but neither the resolved VRAM address nor the PC; the memory-access
//! counter has per-address read/write counts and a last-access cycle stamp but,
//! again, no PC. This module supplies the missing edge: for each byte of the
//! PPU's own memories, the **program counter and CPU cycle of the write that
//! last stored it**.
//!
//! # Why the storage lives here and not on the bus
//!
//! Attribution cannot be recorded at [`crate::PpuBus`]'s CPU-write boundary,
//! because the *effective* destination is not visible there. A nametable byte is
//! written by a `STA $2007` whose target address lives in the PPU's internal `v`
//! register, set earlier by two `$2006` writes; a palette entry is the same
//! `$2007` store landing in a different memory; an OAM byte arrives either
//! through `$2004` or as one of 256 bytes of an OAM DMA burst triggered by a
//! single `$4014` store. Only the PPU knows where each one actually went, so the
//! record is stamped at the store site — [`Ppu::write_vram`], [`Ppu::write_palette`],
//! and the two OAM write paths — with a `(pc, cycle)` context the bus latches per
//! instruction and hands down.
//!
//! [`Ppu::write_vram`]: crate::Ppu
//! [`Ppu::write_palette`]: crate::Ppu
//!
//! # Cost
//!
//! The whole module is `debug-hooks`-gated, and even under that feature the store
//! is allocated lazily — [`Ppu::write_attribution`] is `None` until the frontend
//! arms it, so a `debug-hooks` build with the provenance panel closed pays one
//! `Option` discriminant test per PPU-memory write and nothing else. Armed, it
//! costs [`WriteAttribution::HEAP_BYTES`] of heap and one 16-byte store per
//! write. Nothing here is read by emulation, so the framebuffer, the audio, and
//! the cycle counts are bit-identical whether it is armed or not.
//!
//! [`Ppu::write_attribution`]: crate::Ppu
//!
//! # Deliberate scope limit
//!
//! CHR writes (`$0000-$1FFF`) are **not** attributed. That window is owned by the
//! mapper — it may be ROM (undriveable), CHR-RAM, or a board-specific window with
//! its own banking — so a byte offset here is not a stable identity across a bank
//! switch the way CIRAM, palette RAM, and OAM offsets are. Pattern-table
//! provenance is reported as "supplied by mapper bank N", which the mapper
//! already knows, rather than being faked with an unstable offset.

extern crate alloc;

use alloc::boxed::Box;
use alloc::vec;
use alloc::vec::Vec;

/// Number of attributed CIRAM bytes — the 2 KiB of internal nametable RAM.
///
/// Mapper-supplied nametable memory (`MMC5` `ExRAM`, 4-screen boards) is written
/// through [`crate::PpuBus::write_nametable`] and is not covered; see the module
/// docs.
pub const CIRAM_LEN: usize = 0x0800;

/// Number of attributed OAM bytes (64 sprites x 4).
pub const OAM_LEN: usize = 0x0100;

/// Number of attributed palette-RAM entries.
///
/// Indices are post-mirroring (the `$3F10/$14/$18/$1C` aliases fold onto
/// `$3F00/$04/$08/$0C`), so an attribution looked up through either address
/// returns the same record — which is correct, because they *are* the same byte.
pub const PALETTE_LEN: usize = 0x20;

/// One write-attribution record: who wrote a byte, when, and with what.
///
/// `cycle` is the CPU cycle counter at the instruction that performed the write,
/// which is what makes a record comparable against the Trace Logger and the
/// Event Viewer for the same frame. It is not the PPU dot — the PPU position is
/// recoverable from the cycle and is already carried by the Event Viewer.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub struct WriteAttrib {
    /// CPU cycle count at the writing instruction's opcode fetch.
    pub cycle: u64,
    /// Program counter of the writing instruction.
    ///
    /// For an OAM DMA burst this is the PC of the `STA $4014` that triggered it,
    /// not a synthetic per-byte PC — 256 bytes genuinely share one cause.
    pub pc: u16,
    /// The byte value stored, **as stored**. Palette writes are masked to 6 bits
    /// before recording, so this matches what a subsequent read returns rather
    /// than what the CPU put on the bus.
    pub value: u8,
}

/// One attribution slot: a [`WriteAttrib`] plus whether anything has been
/// written yet.
///
/// A `written` flag rather than a sentinel cycle, because cycle 0 is a legitimate
/// value — the reset sequence performs real writes — and a sentinel would
/// silently misreport the earliest writes in a run as "never written".
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Hash)]
struct Slot {
    rec: WriteAttribInner,
    written: bool,
}

/// Storage-side mirror of [`WriteAttrib`] with a `Default`, so a slot array can
/// be built without inventing a meaningless public default PC.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Hash)]
struct WriteAttribInner {
    cycle: u64,
    pc: u16,
    value: u8,
}

impl Slot {
    const fn get(self) -> Option<WriteAttrib> {
        if self.written {
            Some(WriteAttrib {
                cycle: self.rec.cycle,
                pc: self.rec.pc,
                value: self.rec.value,
            })
        } else {
            None
        }
    }

    const fn set(&mut self, pc: u16, cycle: u64, value: u8) {
        self.rec = WriteAttribInner { cycle, pc, value };
        self.written = true;
    }
}

/// Per-byte write attribution for the PPU's own memories.
///
/// Construct via [`WriteAttribution::new`]. Every index is masked, so no accessor
/// can panic on an out-of-range offset — a provenance query is a debugging
/// convenience and must never be able to take down the emulator it is inspecting.
#[derive(Clone, Debug)]
pub struct WriteAttribution {
    ciram: Box<[Slot]>,
    oam: Box<[Slot]>,
    palette: [Slot; PALETTE_LEN],
}

impl WriteAttribution {
    /// Heap cost of one armed store, in bytes. Reported by the UI so the memory
    /// price of arming is visible rather than folded into general process growth.
    pub const HEAP_BYTES: usize = (CIRAM_LEN + OAM_LEN) * size_of::<Slot>();

    /// Allocate a cleared attribution store.
    #[must_use]
    pub fn new() -> Self {
        Self {
            ciram: vec![Slot::default(); CIRAM_LEN].into_boxed_slice(),
            oam: vec![Slot::default(); OAM_LEN].into_boxed_slice(),
            palette: [Slot::default(); PALETTE_LEN],
        }
    }

    /// Forget every recorded write, keeping the allocation.
    ///
    /// Called on power-cycle and on save-state restore: attribution describes the
    /// history of *this* run, and a restored state's bytes were not written by
    /// any instruction this session executed. Reporting stale PCs after a restore
    /// would be worse than reporting nothing.
    pub fn clear(&mut self) {
        self.ciram.fill(Slot::default());
        self.oam.fill(Slot::default());
        self.palette = [Slot::default(); PALETTE_LEN];
    }

    /// Record a write to internal nametable RAM at physical offset `off`
    /// (mirroring already resolved by the caller).
    pub fn record_ciram(&mut self, off: usize, pc: u16, cycle: u64, value: u8) {
        self.ciram[off & (CIRAM_LEN - 1)].set(pc, cycle, value);
    }

    /// Record a write to OAM at byte index `idx`.
    pub fn record_oam(&mut self, idx: u8, pc: u16, cycle: u64, value: u8) {
        self.oam[idx as usize].set(pc, cycle, value);
    }

    /// Record a write to palette RAM at post-mirroring index `idx`.
    pub const fn record_palette(&mut self, idx: usize, pc: u16, cycle: u64, value: u8) {
        self.palette[idx & (PALETTE_LEN - 1)].set(pc, cycle, value);
    }

    /// The write that last stored the CIRAM byte at physical offset `off`, or
    /// `None` if nothing has written it since the store was armed or cleared.
    #[must_use]
    pub fn ciram(&self, off: usize) -> Option<WriteAttrib> {
        self.ciram[off & (CIRAM_LEN - 1)].get()
    }

    /// The write that last stored OAM byte `idx`.
    #[must_use]
    pub fn oam(&self, idx: u8) -> Option<WriteAttrib> {
        self.oam[idx as usize].get()
    }

    /// The write that last stored palette entry `idx` (post-mirroring).
    #[must_use]
    pub const fn palette(&self, idx: usize) -> Option<WriteAttrib> {
        self.palette[idx & (PALETTE_LEN - 1)].get()
    }
}

impl Default for WriteAttribution {
    fn default() -> Self {
        Self::new()
    }
}

// ---------------------------------------------------------------------------
// Per-pixel provenance
// ---------------------------------------------------------------------------

/// Which layer won the priority decision at a pixel.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Hash)]
pub enum PixelLayer {
    /// Neither layer was opaque: the universal backdrop (`$3F00`), or the
    /// palette-address override the PPU applies when rendering is disabled with
    /// `v` pointing into palette space.
    #[default]
    Backdrop,
    /// The background pattern won.
    Background,
    /// A sprite won — either because the background pixel was transparent or
    /// because the sprite had front priority.
    Sprite,
}

/// [`PixelProvenance::sprite_slot`] when no sprite won the pixel.
pub const SPRITE_SLOT_NONE: u8 = 0xFF;

/// [`PixelProvenanceFrame::sprite_owner`] when no sprite won the pixel.
pub const SPRITE_OWNER_NONE: u8 = 0xFF;

/// The owner of a sprite pixel whose primary OAM entry cannot be established.
///
/// The four bytes the PPU drew it from are not one entry's, or were not read on
/// this timeline. See [`SpriteOwnerPixel::owner`] for the cases.
///
/// Never a guess at the entry: a caller looking for one entry's pixels compares
/// for equality with `0..=63` and leaves these out.
pub const SPRITE_OWNER_UNKNOWN: u8 = 0xFE;

/// [`PixelProvenance::pattern_addr`] when the pixel has no pattern behind it
/// (backdrop), so a zero would be indistinguishable from a real `$0000` fetch.
pub const PATTERN_ADDR_NONE: u16 = 0xFFFF;

/// The causal record for one emitted pixel.
///
/// Recorded in `Ppu::emit_pixel` from state already computed there plus the
/// per-tile address cascade described on `Ppu::prov_bg_cur`. Everything here is
/// an address or a decision the hardware actually made; nothing is reconstructed
/// after the fact, because a reconstruction would silently disagree with the
/// emulator in exactly the corner cases a provenance panel exists to explain.
///
/// # Reading it
///
/// [`Self::palette_index`] indexes straight into
/// [`WriteAttribution::palette`], and [`Self::nt_addr`] resolves (through the
/// mapper's mirroring) to the CIRAM offset for [`WriteAttribution::ciram`] — so
/// the two halves of this module compose into "this pixel is this color because
/// instruction X wrote this palette entry and instruction Y wrote this nametable
/// byte".
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Hash)]
pub struct PixelProvenance {
    /// PPU scanline the pixel was emitted on.
    pub scanline: i16,
    /// PPU dot the pixel was emitted at. Screen X is `dot - 1`.
    pub dot: u16,
    /// Which layer won.
    pub layer: PixelLayer,
    /// The exact palette-RAM address read for the final color, pre-mirroring —
    /// so `$3F10` is reported as `$3F10` even though it reads `$3F00`.
    pub palette_addr: u16,
    /// Post-mirroring palette-RAM index of the final color. Indexes
    /// [`WriteAttribution::palette`] directly.
    pub palette_index: u8,
    /// The 6-bit NES color the palette entry held, before emphasis.
    pub color: u8,
    /// `$2001` grayscale + emphasis bits in effect at this pixel
    /// (`mask & 0xE1`), which is what turns [`Self::color`] into the RGBA
    /// actually written.
    pub color_mask: u8,
    /// Nametable address of the background tile **being displayed** at this
    /// pixel — not the address `v` currently holds, which has already advanced
    /// two tiles ahead. See `Ppu::prov_bg_cur`.
    pub nt_addr: u16,
    /// Attribute address of the displayed background tile. Carried rather than
    /// derived from [`Self::nt_addr`], because an MMC5 vertical split supplies
    /// its own attribute address that the standard arithmetic cannot produce.
    pub at_addr: u16,
    /// CHR address of the pattern row feeding this pixel — the displayed
    /// background tile's row, or the winning sprite's row.
    /// [`PATTERN_ADDR_NONE`] for a backdrop pixel.
    pub pattern_addr: u16,
    /// Background pattern bits (0..=3) at this pixel. 0 is transparent.
    pub bg_idx: u8,
    /// Background attribute / palette group (0..=3).
    pub bg_pal: u8,
    /// Sprite pattern bits (0..=3) at this pixel. 0 is transparent.
    pub spr_idx: u8,
    /// Sprite palette group (0..=3).
    pub spr_pal: u8,
    /// Sprite slot of the winning sprite, or [`SPRITE_SLOT_NONE`].
    ///
    /// `0..=7` is the secondary-OAM slot for the scanline, **not** the primary
    /// OAM sprite number, which is [`PixelProvenanceFrame::sprite_owner`]. `8..=63` is one of
    /// the extra sprites of `Ppu::set_sprite_limit_disabled`, in the order they
    /// were fetched; those have no secondary-OAM slot. Until v3.8.2 an extra
    /// sprite reported slot 0, and slot 0's pattern address with it.
    pub sprite_slot: u8,
    /// `true` when the winning sprite had front priority over the background.
    pub sprite_front: bool,
    /// `true` when sprite 0 contributed an opaque pixel here — the condition the
    /// sprite-0 hit flag is derived from.
    pub sprite_zero: bool,
    /// Fine-X scroll in effect (0..=7): which texel column of the displayed
    /// background tile this pixel samples.
    pub fine_x: u8,
    /// Fine-Y (0..=7): which texel row of the displayed background tile.
    pub fine_y: u8,
}

impl PixelProvenance {
    /// Whether this record was actually emitted, as opposed to being the cleared
    /// [`Default`].
    ///
    /// `Ppu::emit_pixel` stamps [`Self::dot`] on every pixel it records, and the
    /// visible dots are `1..=256` — so dot 0 is unreachable for a real record and
    /// is exactly what `clear` leaves behind. Without this a caller cannot tell a
    /// cleared record from a genuine backdrop pixel, and reads a confident
    /// "scanline 0, dot 0, backdrop, palette $0000" as fact. That is precisely how
    /// the v2.3.2 inspector reported a wiped frame (v2.3.6 workstream 0).
    #[must_use]
    pub const fn is_recorded(&self) -> bool {
        self.dot != 0
    }
}

/// Screen width in pixels, and the stride of a [`PixelProvenanceFrame`].
///
/// An alias, not a second definition: see [`crate::SCREEN_WIDTH`].
pub const SCREEN_W: usize = crate::SCREEN_WIDTH;
/// Screen height in pixels. Alias of [`crate::SCREEN_HEIGHT`].
pub const SCREEN_H: usize = crate::SCREEN_HEIGHT;

/// One frame of [`PixelProvenance`], indexed by `y * SCREEN_W + x`.
///
/// Overwritten in place every frame, exactly like the framebuffer it shadows, so
/// a query after `run_frame` describes the frame the user is looking at.
#[derive(Clone, Debug)]
pub struct PixelProvenanceFrame {
    pixels: Box<[PixelProvenance]>,
    /// See [`Self::sprite_owner`]. Beside the records rather than in them:
    /// [`PixelProvenance`] is a plain struct a caller may build or take apart
    /// field by field, so a new field in it would be a breaking change.
    owners: Box<[u8]>,
}

impl PixelProvenanceFrame {
    /// Heap cost of one armed frame, in bytes.
    pub const HEAP_BYTES: usize = SCREEN_W * SCREEN_H * (size_of::<PixelProvenance>() + 1);

    /// Allocate a cleared frame.
    #[must_use]
    pub fn new() -> Self {
        Self {
            pixels: vec![PixelProvenance::default(); SCREEN_W * SCREEN_H].into_boxed_slice(),
            owners: vec![SPRITE_OWNER_NONE; SCREEN_W * SCREEN_H].into_boxed_slice(),
        }
    }

    /// The record for screen pixel `(x, y)`, or `None` if either coordinate is
    /// off-screen. Returning `None` rather than clamping matters: a clamped
    /// query would answer confidently about a pixel the caller did not ask for.
    #[must_use]
    pub fn get(&self, x: usize, y: usize) -> Option<PixelProvenance> {
        if x >= SCREEN_W || y >= SCREEN_H {
            return None;
        }
        Some(self.pixels[y * SCREEN_W + x])
    }

    /// v3.8.2 — which of the 64 primary OAM entries drew the sprite that won
    /// screen pixel `(x, y)`; [`SPRITE_OWNER_UNKNOWN`] when that cannot be
    /// established, [`SPRITE_OWNER_NONE`] when no sprite won or nothing is
    /// recorded there. `None` off-screen, as [`Self::get`].
    ///
    /// The hardware keeps no such number: evaluation copies bytes from primary
    /// to secondary OAM and forgets where they came from. The PPU model carries
    /// it beside those bytes for telemetry alone. It names the entry as it was
    /// when it was EVALUATED, on the line before the one it draws; OAM may hold
    /// something else by the time a caller looks. [`SpriteOwnerPixel::owner`]
    /// lists the corner cases.
    #[must_use]
    pub fn sprite_owner(&self, x: usize, y: usize) -> Option<u8> {
        if x >= SCREEN_W || y >= SCREEN_H {
            return None;
        }
        Some(self.owners[y * SCREEN_W + x])
    }

    /// The owner that goes with a record just [`Self::set`].
    pub(crate) fn set_sprite_owner(&mut self, x: usize, y: usize, owner: u8) {
        if x < SCREEN_W && y < SCREEN_H {
            self.owners[y * SCREEN_W + x] = owner;
        }
    }

    /// Record a pixel. Out-of-range coordinates are dropped rather than
    /// wrapping into an unrelated pixel.
    pub fn set(&mut self, x: usize, y: usize, rec: PixelProvenance) {
        if x < SCREEN_W && y < SCREEN_H {
            self.pixels[y * SCREEN_W + x] = rec;
            // An owner belongs to the record it was set with.
            self.owners[y * SCREEN_W + x] = SPRITE_OWNER_NONE;
        }
    }

    /// The whole frame, row-major.
    #[must_use]
    pub fn pixels(&self) -> &[PixelProvenance] {
        &self.pixels
    }

    /// Forget every recorded pixel, keeping the allocation.
    ///
    /// Called on power-cycle and on save-state restore for the same reason
    /// [`WriteAttribution::clear`] is: the records describe a timeline the
    /// restore replaced. The framebuffer analogy does NOT excuse keeping them —
    /// the framebuffer is serialized and comes back consistent with the restored
    /// state, whereas this frame is not, so a restore landing mid-frame would
    /// leave pre-restore addresses for every pixel above the current scanline
    /// with nothing marking them stale.
    pub fn clear(&mut self) {
        self.pixels.fill(PixelProvenance::default());
        self.owners.fill(SPRITE_OWNER_NONE);
    }
}

impl Default for PixelProvenanceFrame {
    fn default() -> Self {
        Self::new()
    }
}

// ---------------------------------------------------------------------------
// Which OAM entry drew each sprite pixel
// ---------------------------------------------------------------------------

/// v3.8.2 — one visible sprite pixel, and the primary OAM entry it came from.
///
/// Only pixels a sprite WON are recorded: opaque, and in front of the
/// background or over a transparent part of it. A sprite's pixels that another
/// sprite or the background covers are not there.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub struct SpriteOwnerPixel {
    /// Screen X.
    pub x: u8,
    /// Screen Y.
    pub y: u8,
    /// The primary OAM entry, `0..=63`, or [`SPRITE_OWNER_UNKNOWN`].
    ///
    /// The entry is the one whose four bytes evaluation copied for this sprite,
    /// on the line before the one it draws. The cases that need a rule:
    ///
    /// * **OAMADDR misaligned** (not a multiple of four at dot 65). The copy
    ///   starts inside an entry, so the four bytes are the end of one and the
    ///   start of the next. No entry is that sprite: unknown.
    /// * **OAMADDR aligned but not zero.** Evaluation starts at a later entry,
    ///   and the sprites keep their own numbers. (The first is what the PPU
    ///   treats as sprite 0; its owner still says which entry it is.)
    /// * **The overflow search.** With eight sprites found, the hardware's
    ///   faulty search reads OAM diagonally, but it copies nothing into
    ///   secondary OAM: it sets a flag and draws no pixel, so it owns none.
    /// * **OAM changed in mid-frame**, by a `$2004` write, a second DMA, the
    ///   optional decay, or the row corruption of switching rendering off. The
    ///   number is of the entry evaluated, with the bytes it had then. If a byte
    ///   of secondary OAM is itself overwritten, by the corruption or by a
    ///   clear that rendering interrupted, that sprite is unknown.
    /// * **Sprite fetch frozen** ("OAM2 Overflowed"). Every byte read is the
    ///   first one of secondary OAM: unknown.
    /// * **A sprite left in the shifters**, because rendering was off when the
    ///   next line's should have been fetched, keeps its owner.
    /// * **After a restore**, a sprite already evaluated is unknown until the
    ///   next evaluation: no save-state holds this side band.
    pub owner: u8,
    /// The pixel's colour, exactly as `Ppu::index_framebuffer` holds it:
    /// `(emphasis << 6) | colour`. `Ppu::index_to_rgba` gives the RGBA a
    /// console draws it with; use the player's console to honour their palette.
    pub index: u16,
}

/// v3.8.2 (S2.3) — the scroll one line of the picture was really drawn with.
///
/// Read off the background tile on show at screen X = [`LineScroll::X`]: which
/// nametable byte it came from, and which column and row of the tile. That is what
/// the PPU used, whatever `$2005` and `$2006` hold by the time a caller looks, so a
/// status bar cut off by a write in mid-frame has lines of its own scroll here.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Hash)]
pub struct LineScroll {
    /// The nametable address (`$2000-$2FFF`) of that tile, or 0 when the line was
    /// not drawn on this side of a restore, a reset or the capture being armed, or was
    /// drawn with rendering switched off.
    pub nt_addr: u16,
    /// Which column of the tile (0..=7).
    pub fine_x: u8,
    /// Which row of the tile (0..=7).
    pub fine_y: u8,
}

impl LineScroll {
    /// The screen X the scroll is read at: the middle, clear of the left-edge
    /// clipping and of the column a game redraws at either side. A multiple of
    /// eight, so [`Self::fine_x`] is the fine scroll itself.
    pub const X: u16 = 128;
}

/// v3.8.2 — the sprite pixels of one finished frame, in raster order (by line,
/// then by X), each at most once, and the scroll of its lines.
#[derive(Debug, Default)]
pub struct SpriteOwnerFrame {
    pixels: Vec<SpriteOwnerPixel>,
    lines: Vec<LineScroll>,
    whole: bool,
}

impl SpriteOwnerFrame {
    fn with_room_for_a_frame() -> Self {
        Self {
            pixels: Vec::with_capacity(SCREEN_W * SCREEN_H),
            lines: vec![LineScroll::default(); SCREEN_H],
            whole: false,
        }
    }

    /// Forget what was captured, keeping the memory.
    fn empty(&mut self, whole: bool) {
        self.pixels.clear();
        self.lines.fill(LineScroll::default());
        self.whole = whole;
    }

    /// The pixels, in raster order.
    #[must_use]
    pub fn pixels(&self) -> &[SpriteOwnerPixel] {
        &self.pixels
    }

    /// The scroll each of the 240 lines was drawn with, from the top.
    #[must_use]
    pub fn lines(&self) -> &[LineScroll] {
        &self.lines
    }

    /// Whether every sprite pixel of the frame is here. `false` when the capture
    /// began, or the timeline was cut by a restore, a power cycle or a reset,
    /// with some of the frame already drawn, and before any frame has finished.
    #[must_use]
    pub const fn is_whole(&self) -> bool {
        self.whole
    }
}

/// The two frames of the sprite-owner capture: the last one finished, which is
/// what a host reads, and the one being drawn.
///
/// Two, because `Nes::run_frame` returns after the CPU instruction that ends the
/// frame, and by then the PPU has drawn the first pixels of the next. One list
/// restarted at the frame's first pixel would be empty just when it is read.
/// Both hold a whole picture's worth from the start, so nothing allocates while
/// the console runs.
#[derive(Debug)]
pub(crate) struct SpriteOwnerCapture {
    pub(crate) shown: SpriteOwnerFrame,
    drawing: SpriteOwnerFrame,
}

impl SpriteOwnerCapture {
    /// An empty capture. `nothing_missed`: no sprite pixel of the frame in
    /// progress has been drawn yet.
    pub(crate) fn new(nothing_missed: bool) -> Self {
        let mut capture = Self {
            shown: SpriteOwnerFrame::with_room_for_a_frame(),
            drawing: SpriteOwnerFrame::with_room_for_a_frame(),
        };
        capture.drawing.whole = nothing_missed;
        capture
    }

    /// Drop the frame in progress and begin again from here.
    pub(crate) fn restart(&mut self, nothing_missed: bool) {
        self.drawing.empty(nothing_missed);
    }

    /// Forget both frames.
    pub(crate) fn clear(&mut self, nothing_missed: bool) {
        self.shown.empty(false);
        self.restart(nothing_missed);
    }

    /// The picture ended: show it, and start the next.
    pub(crate) fn finish_frame(&mut self) {
        core::mem::swap(&mut self.shown, &mut self.drawing);
        self.restart(true);
    }

    /// Add a pixel. A frame has room for each of its pixels once, which is all
    /// the PPU draws, so the test never fails; it is what makes "no allocation"
    /// a property of this function rather than of its callers. If it ever did,
    /// the picture would say that it is not whole.
    #[inline]
    pub(crate) fn push(&mut self, pixel: SpriteOwnerPixel) {
        if self.drawing.pixels.len() < self.drawing.pixels.capacity() {
            self.drawing.pixels.push(pixel);
        } else {
            self.drawing.whole = false;
        }
    }

    /// Set the scroll of line `y`.
    pub(crate) fn set_line(&mut self, y: usize, line: LineScroll) {
        if let Some(l) = self.drawing.lines.get_mut(y) {
            *l = line;
        }
    }
}

// ---------------------------------------------------------------------------
// Stashing the stores across a same-timeline restore
// ---------------------------------------------------------------------------

/// The provenance stores, moved out of a [`Ppu`] so a caller can put them back:
/// write attribution, per-pixel provenance, and (v3.8.2) the sprite owners.
///
/// # Why this exists
///
/// A save-state restore clears both stores, and that is right: the restored
/// bytes were not written by anything this session ran, so the honest answer is
/// "no record" rather than a PC from a timeline that no longer exists.
///
/// Run-ahead is the one caller for which that is wrong, and it is wrong for a
/// reason that has nothing to do with the restore itself. Its cycle runs the
/// persistent frame, snapshots, runs the hidden and then the **visible** frame,
/// lets the frontend harvest that frame, and only then rolls back. The rollback
/// is therefore the *last* thing to happen before the emulator lock reaches the
/// UI — so a clear there does not discard a stale timeline, it discards the
/// record for the exact frame the user is looking at, before anyone can read it.
/// That is what made the shipped Pixel Provenance inspector render a complete,
/// confident, entirely empty report (v2.3.6 workstream 0, defect 1).
///
/// Stashing is a **move, not a copy**: both stores are boxed, so this costs two
/// pointer moves per visible frame rather than the ~37 KiB memcpy a snapshot of
/// the contents would. The restore in between sees `None` on both, so its clear
/// is a no-op and its own reasoning is left completely intact — this mechanism
/// changes nothing for save-state loads or for netplay rollback, both of which
/// still want the clear.
///
/// [`Ppu`]: crate::Ppu
#[derive(Debug, Default)]
pub struct ProvenanceStash {
    pub(crate) write_attrib: Option<Box<WriteAttribution>>,
    pub(crate) prov_frame: Option<Box<PixelProvenanceFrame>>,
    pub(crate) prov_armed: bool,
    pub(crate) owners: Option<Box<SpriteOwnerCapture>>,
}

impl ProvenanceStash {
    /// Whether any store was armed when this stash was taken.
    ///
    /// Callers use it to skip the put-back entirely on the overwhelmingly
    /// common path where nothing is armed at all.
    #[must_use]
    pub const fn is_armed(&self) -> bool {
        self.prov_armed || self.write_attrib.is_some() || self.owners.is_some()
    }

    /// The stashed per-pixel provenance frame, or `None` when unarmed.
    ///
    /// v2.3.8 — read-only, so a detached stash can be inspected without being
    /// put back into an emulator first. The Divergence Lens captures a trial's
    /// provenance precisely so it never touches a live `Nes` again; routing the
    /// read through a scratch instance would undo that. Mirrors
    /// `rustynes_apu::provenance::AudioProvenanceStash::mix_trace`.
    #[must_use]
    pub fn pixel_frame(&self) -> Option<&PixelProvenanceFrame> {
        self.prov_frame.as_deref()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_record_takes_the_old_owner_away() {
        let mut frame = PixelProvenanceFrame::default();
        frame.set(3, 2, PixelProvenance::default());
        frame.set_sprite_owner(3, 2, 7);
        assert_eq!(frame.sprite_owner(3, 2), Some(7));
        frame.set(3, 2, PixelProvenance::default());
        assert_eq!(frame.sprite_owner(3, 2), Some(SPRITE_OWNER_NONE));
    }

    /// A picture that lost a pixel for want of room does not call itself whole;
    /// the next one starts clean.
    #[test]
    fn a_dropped_owner_pixel_is_not_a_whole_picture() {
        let pixel = SpriteOwnerPixel {
            x: 1,
            y: 1,
            owner: 7,
            index: 0,
        };
        let mut capture = SpriteOwnerCapture::new(true);
        let room = capture.drawing.pixels.capacity();
        for _ in 0..room {
            capture.push(pixel);
        }
        capture.finish_frame();
        assert!(capture.shown.is_whole() && capture.shown.pixels.len() == room);
        for _ in 0..=capture.drawing.pixels.capacity() {
            capture.push(pixel);
        }
        capture.finish_frame();
        assert!(!capture.shown.is_whole());
        capture.push(pixel);
        capture.finish_frame();
        assert!(capture.shown.is_whole());
    }

    #[test]
    fn unwritten_slots_report_none() {
        let a = WriteAttribution::new();
        assert_eq!(a.ciram(0), None);
        assert_eq!(a.oam(0), None);
        assert_eq!(a.palette(0), None);
    }

    #[test]
    fn cycle_zero_is_a_real_record_not_a_sentinel() {
        // The reset sequence performs writes at low cycle counts; a store that
        // used `cycle == 0` as "never written" would erase them.
        let mut a = WriteAttribution::new();
        a.record_ciram(0x123, 0xC000, 0, 0x42);
        assert_eq!(
            a.ciram(0x123),
            Some(WriteAttrib {
                cycle: 0,
                pc: 0xC000,
                value: 0x42
            })
        );
    }

    #[test]
    fn indices_wrap_instead_of_panicking() {
        let mut a = WriteAttribution::new();
        a.record_ciram(CIRAM_LEN + 5, 0x8000, 7, 0x11);
        assert_eq!(a.ciram(5).map(|r| r.value), Some(0x11));
        a.record_palette(PALETTE_LEN + 3, 0x8001, 8, 0x22);
        assert_eq!(a.palette(3).map(|r| r.value), Some(0x22));
    }

    #[test]
    fn last_write_wins() {
        let mut a = WriteAttribution::new();
        a.record_oam(9, 0xA000, 10, 0x01);
        a.record_oam(9, 0xB000, 20, 0x02);
        assert_eq!(
            a.oam(9),
            Some(WriteAttrib {
                cycle: 20,
                pc: 0xB000,
                value: 0x02
            })
        );
    }

    #[test]
    fn clear_forgets_everything() {
        let mut a = WriteAttribution::new();
        a.record_ciram(1, 0x8000, 1, 1);
        a.record_oam(1, 0x8000, 1, 1);
        a.record_palette(1, 0x8000, 1, 1);
        a.clear();
        assert_eq!(a.ciram(1), None);
        assert_eq!(a.oam(1), None);
        assert_eq!(a.palette(1), None);
    }
}
