//! v1.7.0 "Forge" Workstream G5 — HD-Pack Builder.
//!
//! v1.2.0–v1.6.0 *play* Mesen-style HD-packs (see [`crate::hdpack`]); this module
//! *authors* them. It is an in-emulator recorder: while active it observes the
//! same per-frame PPU tile-source telemetry + CHR snapshot the compositor
//! consumes, accumulates the set of distinct background/sprite tiles the running
//! game actually draws (by [`TileId`], the identity [`crate::hdpack`] substitutes
//! on), collects each tile's native 8x8 RGBA pixels as they show, and on finish emits a Mesen-compatible HD-pack: a packed
//! `tiles.png` tile sheet plus a `hires.txt` manifest with one `<tile>` rule per
//! distinct tile. An artist then repaints the sheet at hi-res and the result
//! loads straight back through [`crate::hdpack`].
//!
//! ## Determinism — output-only, byte-identical
//!
//! Like the loader, this is presentation-only and native-only. It reads the
//! already-deterministic [`HdTileSource`] telemetry + framebuffer + CHR snapshot
//! the present path captured under the emu lock; it mutates no emulation state,
//! adds no determinism surface, and is never serialized into a save-state. When
//! no recording is active — or the `hd-pack` feature is off — the build is
//! byte-identical to stock. See `docs/adr/0017-hd-pack-builder.md`.

#![cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]

use std::collections::HashMap;
use std::path::Path;

use rustynes_core::rustynes_ppu::{HD_CHR_RAM, HD_TILE_NONE, HdTileSource};

use crate::gfx::{NES_H, NES_W};
use crate::hdpack::HdFetched;

/// NES tiles are 8x8.
const TILE: usize = 8;

/// The number of tile columns in the emitted sheet. Mesen packs tiles into a
/// grid; 16 columns keeps the sheet a familiar pattern-table-like layout and
/// bounds its width regardless of how many distinct tiles a game uses.
const SHEET_COLS: usize = 16;

/// The tiles of one sheet: 2,048 rows, the 16,384 pixels the loader takes at the most.
/// A longer recording has more sheets (v3.8.3).
const SHEET_TILES: usize = SHEET_COLS * 2048;

/// The file name of sheet `index`.
fn sheet_name(index: usize) -> String {
    if index == 0 {
        "tiles.png".into()
    } else {
        format!("tiles{index}.png")
    }
}

/// A captured distinct tile: its native 8x8 RGBA pixels and the slot it occupies
/// in the emitted sheet.
struct CapturedTile {
    /// 8*8*4 = 256 RGBA bytes, row-major, top-left origin (un-flipped — the same
    /// orientation [`crate::hdpack`] expects, since H/V flip is re-applied by the
    /// renderer and the key ignores flips). A texel not seen yet is transparent.
    rgba: [u8; TILE * TILE * 4],
    /// The palette the tile was first seen in: its texels are all taken in that
    /// one, or a tile seen under two would be a mixture.
    palette_colors: u32,
    /// And with the emphasis and grayscale bits it was first seen with, which are
    /// in the picture's colours too.
    color_mask: u8,
    /// What the tile is, emitted as the `<tile>` rule's `tileData` field.
    id: TileId,
}

/// What tells one tile from another, as the loader's keys do: a CHR-ROM tile is
/// its place in the ROM, a CHR-RAM tile its content. v3.8.2: until then every
/// tile was written by content, which the loader takes for CHR-RAM, so no rule of
/// a pack built from a CHR-ROM game ever matched.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum TileId {
    /// The absolute tile index in CHR-ROM.
    Rom(u32),
    /// The tile's 16 CHR bytes (un-flipped).
    Ram([u8; 16]),
}

/// Errors produced when emitting an HD-pack.
#[derive(Debug)]
pub enum BuilderError {
    /// No tiles were captured (recording never saw a rendered frame).
    Empty,
    /// A filesystem error writing the pack.
    Io(std::io::Error),
    /// The PNG encoder rejected the sheet.
    Png(String),
}

impl std::fmt::Display for BuilderError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Empty => f.write_str("HD-pack builder captured no tiles"),
            Self::Io(e) => write!(f, "HD-pack builder I/O error: {e}"),
            Self::Png(e) => write!(f, "HD-pack builder PNG error: {e}"),
        }
    }
}

impl std::error::Error for BuilderError {}

impl From<std::io::Error> for BuilderError {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e)
    }
}

/// The in-emulator HD-pack recorder.
///
/// Built once when the user starts a recording, fed [`Self::observe`] each
/// presented frame, then drained with [`Self::write_pack`].
pub struct HdPackBuilder {
    /// Distinct tiles in the order they were first seen, which is their order in
    /// the sheet.
    tiles: Vec<CapturedTile>,
    /// Where each tile is in `tiles`.
    index: HashMap<TileId, usize>,
    /// The game the recording was started in (`Nes::rom_sha256`): a pack is for
    /// one game.
    rom: [u8; 32],
    /// That game is the one loaded.
    active: bool,
    /// Number of frames observed (informational; surfaced in the manifest).
    frames: u64,
    /// The hi-res scale to declare in `hires.txt`. Recording captures 1x native
    /// tiles; the artist repaints at this scale. Mesen's default is 1, but the
    /// builder records the configured factor so the manifest is ready to grow.
    scale: u32,
}

impl HdPackBuilder {
    /// Create an empty recorder for the game `rom`, with the default declared
    /// scale of 1.
    #[must_use]
    pub fn new(rom: [u8; 32]) -> Self {
        Self {
            tiles: Vec::new(),
            index: HashMap::new(),
            rom,
            active: true,
            frames: 0,
            scale: 1,
        }
    }

    /// The loaded game changed to `rom`, `None` when it was closed. v3.8.2: in
    /// another game the recorder waits, with what it has, and it goes on when its
    /// own is loaded again. It used to put both games' tiles in one pack.
    pub fn rom_changed(&mut self, rom: Option<&[u8; 32]>) {
        self.active = rom == Some(&self.rom);
    }

    /// Whether the recorder is taking frames.
    #[must_use]
    pub const fn active(&self) -> bool {
        self.active
    }

    /// Number of distinct tiles captured so far.
    #[must_use]
    pub const fn tile_count(&self) -> usize {
        self.tiles.len()
    }

    /// Number of frames observed so far.
    #[must_use]
    pub const fn frame_count(&self) -> u64 {
        self.frames
    }

    /// Observe one presented frame. `framebuffer` is the stock 256x240 RGBA8 NES
    /// image (NOT the HD-composited output — we want the native pixels). `tiles`
    /// is the per-pixel [`HdTileSource`] telemetry (parallel to `framebuffer`),
    /// and `fetched` the bytes of the tiles they show, as for
    /// [`crate::hdpack::HdCompositor::composite_fetched`].
    ///
    /// Every pixel that shows a tile gives the texel of that tile it samples, so a
    /// scrolled background and a sprite at any position are captured straight.
    /// (Until v3.8.2 the screen's own 8x8 cells were cut out, which is the tile
    /// only when nothing is scrolled.) The first palette a tile is seen in wins:
    /// the emitted rules match at any palette.
    pub fn observe(&mut self, framebuffer: &[u8], tiles: &[HdTileSource], fetched: HdFetched<'_>) {
        // Guard against a short/missing buffer (e.g. a black no-ROM frame).
        let want = NES_W as usize * NES_H as usize;
        if !self.active || framebuffer.len() < want * 4 || tiles.len() < want {
            return;
        }
        self.frames = self.frames.wrapping_add(1);

        // Neighbouring pixels mostly show the same tile.
        let mut last: Option<((u16, u32, u16), usize)> = None;
        let pixels = framebuffer.as_chunks::<4>().0;
        for (i, (rec, pixel)) in tiles[..want].iter().zip(pixels).enumerate() {
            if rec.chr_addr == HD_TILE_NONE {
                continue;
            }
            // The content too: a game can write a tile between two pixels of it.
            let content = fetched.ids.get(i).copied().unwrap_or(u16::MAX);
            let source = (rec.chr_addr, rec.chr_tile_index, content);
            let at = match last {
                Some((s, at)) if s == source => at,
                _ => {
                    // A tile whose content was not kept is not known, so it is no entry.
                    let Some(at) = self.slot_for(rec, content, fetched.bytes) else {
                        continue;
                    };
                    last = Some((source, at));
                    at
                }
            };
            let tile = &mut self.tiles[at];
            if tile.palette_colors == rec.palette_colors && tile.color_mask == rec.color_mask {
                let texel = usize::from(rec.offset_y & 7) * TILE + usize::from(rec.offset_x & 7);
                let texel = &mut tile.rgba[texel * 4..texel * 4 + 4];
                if texel[3] == 0 {
                    texel.copy_from_slice(pixel);
                }
            }
        }
    }

    /// The captured tile `rec` shows, a new one if it was not seen before.
    fn slot_for(&mut self, rec: &HdTileSource, content: u16, bytes: &[u8]) -> Option<usize> {
        let id = if rec.chr_tile_index == HD_CHR_RAM {
            TileId::Ram(*bytes.as_chunks::<16>().0.get(usize::from(content))?)
        } else {
            TileId::Rom(rec.chr_tile_index)
        };
        let at = *self.index.entry(id).or_insert_with(|| {
            self.tiles.push(CapturedTile {
                rgba: [0; TILE * TILE * 4],
                palette_colors: rec.palette_colors,
                color_mask: rec.color_mask,
                id,
            });
            self.tiles.len() - 1
        });
        Some(at)
    }

    /// Render one sheet's tiles into a packed RGBA8 sheet, returning
    /// `(width, height, rgba)`. Tiles are laid out in insertion order across
    /// [`SHEET_COLS`] columns. Empty slots (none, since every index is filled)
    /// would be transparent. Each tile occupies an 8x8 cell at native scale.
    #[must_use]
    fn render_sheet(tiles: &[CapturedTile]) -> (u32, u32, Vec<u8>) {
        let n = tiles.len();
        let rows = n.div_ceil(SHEET_COLS).max(1);
        let w = SHEET_COLS * TILE;
        let h = rows * TILE;
        let mut sheet = vec![0u8; w * h * 4];
        for (index, tile) in tiles.iter().enumerate() {
            let col = index % SHEET_COLS;
            let row = index / SHEET_COLS;
            let ox = col * TILE;
            let oy = row * TILE;
            for ty in 0..TILE {
                for tx in 0..TILE {
                    let src = (ty * TILE + tx) * 4;
                    let dst = ((oy + ty) * w + (ox + tx)) * 4;
                    sheet[dst..dst + 4].copy_from_slice(&tile.rgba[src..src + 4]);
                }
            }
        }
        (
            u32::try_from(w).unwrap_or(0),
            u32::try_from(h).unwrap_or(0),
            sheet,
        )
    }

    /// Build the `hires.txt` manifest text for the captured tiles in the **real
    /// Mesen `<ver>106` format** — one `<tile>` rule per distinct tile, mapping
    /// the tile (`tileData`: the absolute tile index in hex for CHR-ROM, the
    /// 16 CHR bytes as 32 hex chars for CHR-RAM — Mesen's match keys) to its `(x, y)` slot in `tiles.png`. The grammar this emits is exactly what
    /// [`crate::hdpack`]'s loader reads and what real Mesen tooling consumes:
    /// `<tile>bitmapIndex,tileData,palette,x,y,brightness,defaultTile`.
    ///
    /// `bitmapIndex` is the sheet, in the order of the `<img>` declarations. `palette`
    /// is an all-zero placeholder and `defaultTile` is `Y`, which keys each rule
    /// under the palette WILDCARD: both match keys are palette-discriminated, so a
    /// palette-agnostic `defaultTile=Y` rule is what matches the running game's
    /// tile at any palette. `brightness` is `1` (full).
    #[must_use]
    fn manifest_text(&self) -> String {
        use std::fmt::Write as _;
        let mut out = String::new();
        // `<ver>106` is the real Mesen HD-pack format this builder + loader speak.
        out.push_str("<ver>106\n");
        let _ = writeln!(out, "<scale>{}", self.scale);
        // The sheets, referenced by their place in this list in the rules below.
        for sheet in 0..self.tiles.len().div_ceil(SHEET_TILES) {
            let _ = writeln!(out, "<img>{}", sheet_name(sheet));
        }
        // A friendly provenance comment (ignored by the parser, which skips
        // non-`<...>` lines). RustyNES emits the observed frame count.
        let _ = writeln!(
            out,
            "// RustyNES HD-Pack Builder: {} frame(s) observed",
            self.frames
        );
        // Tiles are in the order they were first seen: a stable, diff-friendly
        // manifest.
        // Reused across tiles so the hex buffer is allocated once, not
        // once per tile.
        let mut tile_data = String::with_capacity(32);
        for (index, tile) in self.tiles.iter().enumerate() {
            let (sheet, index) = (index / SHEET_TILES, index % SHEET_TILES);
            let x = index % SHEET_COLS * TILE;
            let y = index / SHEET_COLS * TILE;
            tile_data.clear();
            match tile.id {
                TileId::Rom(index) => {
                    let _ = write!(tile_data, "{index:X}");
                }
                TileId::Ram(chr) => {
                    for b in chr {
                        let _ = write!(tile_data, "{b:02X}");
                    }
                }
            }
            // bitmapIndex,tileData,palette,x,y,brightness,defaultTile.
            // `defaultTile=Y` keys the rule under the palette WILDCARD so it
            // matches the tile at any palette — the CHR-RAM key is
            // palette-discriminated (`CalculateHash(palette ++ data)`), so a
            // `defaultTile=N` rule with the `00000000` palette placeholder would
            // never match the running game's real palette. (v1.8.9.)
            let _ = writeln!(out, "<tile>{sheet},{tile_data},00000000,{x},{y},1,Y");
        }
        out
    }

    /// Write the captured pack to `dir`: a `tiles.png` sheet + a `hires.txt`
    /// manifest. The directory is created if absent.
    ///
    /// # Errors
    ///
    /// [`BuilderError::Empty`] if no tiles were captured, [`BuilderError::Io`] on
    /// a filesystem error, or [`BuilderError::Png`] if the sheet fails to encode.
    pub fn write_pack(&self, dir: &Path) -> Result<usize, BuilderError> {
        if self.tiles.is_empty() {
            return Err(BuilderError::Empty);
        }
        std::fs::create_dir_all(dir)?;
        for (index, tiles) in self.tiles.chunks(SHEET_TILES).enumerate() {
            let (w, h, rgba) = Self::render_sheet(tiles);
            let png_bytes = encode_png(w, h, &rgba)?;
            crate::atomic_write::write_atomic(&dir.join(sheet_name(index)), &png_bytes)?;
        }
        crate::atomic_write::write_atomic(&dir.join("hires.txt"), self.manifest_text().as_bytes())?;
        Ok(self.tiles.len())
    }
}

/// Encode an RGBA8 image to PNG bytes using the same `png` crate the loader
/// decodes replacement images with.
fn encode_png(w: u32, h: u32, rgba: &[u8]) -> Result<Vec<u8>, BuilderError> {
    let mut buf = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut buf, w, h);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder
            .write_header()
            .map_err(|e| BuilderError::Png(e.to_string()))?;
        writer
            .write_image_data(rgba)
            .map_err(|e| BuilderError::Png(e.to_string()))?;
    }
    Ok(buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Show the builder a picture whose tiles are those at their addresses.
    fn look(b: &mut HdPackBuilder, fb: &[u8], ts: &[HdTileSource]) {
        let ids: Vec<u16> = ts.iter().map(|t| t.chr_addr >> 4).collect();
        let bytes: Vec<u8> = (0..0x2000).map(chr_for).collect();
        let (ids, bytes) = (&ids[..], &bytes[..]);
        b.observe(fb, ts, HdFetched { ids, bytes });
    }

    /// A tile there was no room to keep is not known, so it is no tile of the pack.
    #[test]
    fn a_tile_that_was_not_kept_is_left_out() {
        let (fb, ts) = synth_frame(&[(0, 0, 1, [1, 2, 3, 255])]);
        for (id, tiles) in [(0, 1), (u16::MAX, 0)] {
            let mut b = HdPackBuilder::new([0; 32]);
            let ids = vec![id; ts.len()];
            let fetched = HdFetched {
                ids: &ids,
                bytes: &[0; 16],
            };
            b.observe(&fb, &ts, fetched);
            assert_eq!(b.tiles.len(), tiles, "{id}");
        }
    }

    /// Build a framebuffer + tile-source where cell (cx, cy) shows tile `chr`
    /// with a distinctive solid colour, and a CHR snapshot where each tile index
    /// has unique bytes (so distinct tiles get distinct keys).
    fn synth_frame(cells: &[(usize, usize, u16, [u8; 4])]) -> (Vec<u8>, Vec<HdTileSource>) {
        let n = NES_W as usize * NES_H as usize;
        let mut fb = vec![0u8; n * 4];
        let mut ts = vec![HdTileSource::default(); n];
        for s in &mut ts {
            s.chr_addr = HD_TILE_NONE;
        }
        for &(cx, cy, chr, colour) in cells {
            for ty in 0..TILE {
                for tx in 0..TILE {
                    let px = (cy * TILE + ty) * NES_W as usize + (cx * TILE + tx);
                    fb[px * 4..px * 4 + 4].copy_from_slice(&colour);
                    ts[px].chr_addr = chr;
                    ts[px].chr_tile_index = HD_CHR_RAM;
                    ts[px].offset_x = u8::try_from(tx).unwrap();
                    ts[px].offset_y = u8::try_from(ty).unwrap();
                }
            }
        }
        (fb, ts)
    }

    /// CHR peek where each 16-byte tile slot holds bytes derived from its index,
    /// so two different `chr_addr`s are different tiles.
    fn chr_for(addr: u32) -> u8 {
        let tile = ((addr >> 4) & 0xFF) as u8;
        let byte = (addr & 0xF) as u8;
        tile.wrapping_mul(31).wrapping_add(byte)
    }

    #[test]
    fn captures_distinct_tiles_once() {
        let mut b = HdPackBuilder::new([0; 32]);
        let (fb, ts) = synth_frame(&[
            (0, 0, 0x0000, [255, 0, 0, 255]),
            (1, 0, 0x0010, [0, 255, 0, 255]),
            (2, 0, 0x0000, [0, 0, 255, 255]), // same chr as cell 0 -> deduped
        ]);
        look(&mut b, &fb, &ts);
        assert_eq!(
            b.tile_count(),
            2,
            "two distinct tiles, third deduped by content"
        );
        assert_eq!(b.frame_count(), 1);

        // A second identical frame must not grow the set.
        look(&mut b, &fb, &ts);
        assert_eq!(b.tile_count(), 2);
        assert_eq!(b.frame_count(), 2);
    }

    /// The picture's colours include the emphasis bits, so the rest of a tile is
    /// taken only while they are as they were when it was first seen.
    #[test]
    fn a_tile_is_taken_in_one_emphasis() {
        let mut b = HdPackBuilder::new([0; 32]);
        let (fb, mut ts) = synth_frame(&[(0, 0, 0x0010, [10, 20, 30, 255])]);
        let hidden: Vec<HdTileSource> = ts
            .iter()
            .map(|t| HdTileSource {
                chr_addr: if t.offset_x < 4 {
                    t.chr_addr
                } else {
                    HD_TILE_NONE
                },
                ..*t
            })
            .collect();
        look(&mut b, &fb, &hidden);
        let red: Vec<u8> = fb.iter().map(|c| c / 2).collect();
        for t in &mut ts {
            t.color_mask = 0x20;
        }
        look(&mut b, &red, &ts);
        let (w, _, sheet) = HdPackBuilder::render_sheet(&b.tiles);
        let texel = |x: usize| &sheet[x * 4..x * 4 + 4];
        assert!(w >= 8);
        assert_eq!(texel(0), [10, 20, 30, 255]);
        assert_eq!(texel(7), [0; 4], "not in the other emphasis");
        for t in &mut ts {
            t.color_mask = 0;
        }
        look(&mut b, &fb, &ts);
        assert_eq!(
            HdPackBuilder::render_sheet(&b.tiles).2[7 * 4..8 * 4],
            [10, 20, 30, 255]
        );
    }

    #[test]
    fn empty_recording_errors_on_write() {
        let b = HdPackBuilder::new([0; 32]);
        let dir = std::env::temp_dir().join("rustynes-hdpack-builder-empty-test");
        assert!(matches!(b.write_pack(&dir), Err(BuilderError::Empty)));
    }

    #[test]
    fn manifest_has_one_tile_rule_per_capture() {
        let mut b = HdPackBuilder::new([0; 32]);
        let (fb, ts) = synth_frame(&[
            (0, 0, 0x0000, [255, 0, 0, 255]),
            (1, 0, 0x0010, [0, 255, 0, 255]),
        ]);
        look(&mut b, &fb, &ts);
        let text = b.manifest_text();
        let tile_lines: Vec<&str> = text.lines().filter(|l| l.starts_with("<tile>")).collect();
        assert_eq!(tile_lines.len(), 2);
        assert!(text.contains("<ver>106"));
        assert!(text.contains("<img>tiles.png"));
        // Each tile rule is the real Mesen form:
        // `<tile>bitmapIndex,tileData(32 hex),palette,x,y,brightness,defaultTile`.
        for l in &tile_lines {
            let fields: Vec<&str> = l.trim_start_matches("<tile>").split(',').collect();
            assert_eq!(fields.len(), 7, "real Mesen <tile> has 7 fields: {l}");
            assert_eq!(fields[0], "0", "bitmap index 0 (single tiles.png)");
            assert_eq!(fields[1].len(), 32, "tileData is 16 CHR bytes = 32 hex");
            assert!(
                fields[1].chars().all(|c| c.is_ascii_hexdigit()),
                "tileData hex"
            );
            assert_eq!(fields[5], "1", "brightness");
            assert_eq!(fields[6], "Y", "defaultTile (palette wildcard)");
        }
    }

    /// v3.8.3: one sheet for everything grew past the tallest image the loader takes, at
    /// 32,769 tiles, and the capture was thrown away with the pack written.
    #[test]
    fn a_pack_of_more_tiles_than_one_image_holds_loads_back() {
        let mut b = HdPackBuilder::new([0; 32]);
        for index in 0..32_769u32 {
            b.tiles.push(CapturedTile {
                rgba: core::array::from_fn(|i| if i % 4 == 3 { 255 } else { 1 }),
                palette_colors: 0,
                color_mask: 0,
                id: TileId::Rom(index),
            });
        }
        let text = b.manifest_text();
        assert!(text.contains("<img>tiles.png\n<img>tiles1.png\n"));
        assert!(
            text.contains("<tile>0,7FFF,00000000,120,16376,1,Y\n<tile>1,8000,00000000,0,0,1,Y")
        );
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(b.write_pack(dir.path()).expect("written"), 32_769);
        let pack = crate::hdpack::HdPack::load(dir.path()).expect("loads");
        assert_eq!(pack.rule_count(), 32_769);
    }

    #[test]
    fn round_trip_pack_loads_back() {
        // Capture a tiny pack, write it, and confirm the loader parses it.
        let mut b = HdPackBuilder::new([0; 32]);
        let (fb, ts) = synth_frame(&[
            (0, 0, 0x0000, [10, 20, 30, 255]),
            (1, 0, 0x0010, [40, 50, 60, 255]),
            (0, 1, 0x0020, [70, 80, 90, 255]),
        ]);
        look(&mut b, &fb, &ts);
        assert_eq!(b.tile_count(), 3);

        let dir = std::env::temp_dir().join(format!(
            "rustynes-hdpack-builder-roundtrip-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let written = b.write_pack(&dir).expect("write pack");
        assert_eq!(written, 3);
        assert!(dir.join("tiles.png").exists());
        assert!(dir.join("hires.txt").exists());

        // The loader must accept the emitted pack and key all three tiles.
        let pack = crate::hdpack::HdPack::load(&dir).expect("loader accepts builder output");
        let comp = crate::hdpack::HdCompositor::new(pack);
        // The pack declares scale 1.
        assert_eq!(comp.dimensions(), (NES_W, NES_H));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn short_framebuffer_is_ignored() {
        let mut b = HdPackBuilder::new([0; 32]);
        // A too-short buffer (e.g. a black no-ROM present) must be a no-op.
        b.observe(
            &[0u8; 16],
            &[HdTileSource::default(); 4],
            HdFetched::default(),
        );
        assert_eq!(b.tile_count(), 0);
        assert_eq!(b.frame_count(), 0);
    }

    /// A tile is written over between two pixels of it: one address, two tiles.
    #[test]
    fn two_contents_at_one_address_are_two_tiles() {
        let (fb, ts) = synth_frame(&[(0, 0, 0x10, [1, 2, 3, 255]), (1, 0, 0x10, [4, 5, 6, 255])]);
        let ids: Vec<u16> = ts.iter().map(|t| u16::from(t.offset_x >= 4)).collect();
        let bytes = [[1; 16], [2; 16]].concat();
        let mut b = HdPackBuilder::new([0; 32]);
        let (ids, bytes) = (&ids[..], &bytes[..]);
        b.observe(&fb, &ts, HdFetched { ids, bytes });
        assert_eq!(b.tiles.len(), 2);
    }
}
