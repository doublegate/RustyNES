//! v3.8.2 S3.1: a host can turn the HD-pack telemetry off.
//!
//! Until v3.8.2 every build with the `hd-pack` feature filled
//! [`Nes::hd_tile_source`] for all 61,440 pixels of every frame, pack or no
//! pack. These tests pin the two halves of gating it:
//!
//! * **left alone, nothing changed.** It is on in a new console, and [`PINNED`] holds the hash of the buffer after
//!   each frame, taken from the code BEFORE the gate existed, so a record the
//!   gate altered would show;
//! * **turned off, nothing else changed.** The picture, the audio, the CPU clock
//!   and the serialized state match an armed run, and there is no buffer at all.
//!
//! Plus the arm flag's life cycle: arming in the middle of a game, a power
//! cycle, a save-state restore, and disarming.

#![cfg(feature = "hd-pack")]

mod common;

use std::path::PathBuf;

use common::{Scene, sprite_rom};
use rustynes_core::rustynes_ppu::{HD_TILE_NONE, HdTileBytes, HdTileSource};
use rustynes_core::{Buttons, Nes};

const FRAMES: usize = 60;

/// Not a file: twelve overlapping sprites on the same lines, of mixed
/// palettes and flips, some behind the background flag (see [`crowded`]).
const CROWDED: &str = "crowded";

fn crowded() -> Vec<u8> {
    let mut scene = Scene::default();
    // A second tile whose texels differ by row and column.
    scene.chr[0x20..0x30].copy_from_slice(&[
        0xF0, 0x3C, 0x81, 0xFF, 0x0F, 0x42, 0x99, 0x7E, //
        0x0F, 0xC3, 0x7E, 0x18, 0xFF, 0x24, 0x66, 0x81,
    ]);
    for n in 0..12u8 {
        let entry = [100 + n % 3, 1 + n % 2, (n << 5) | (n & 3), 40 + n * 5];
        scene = scene.sprite(usize::from(n), entry);
    }
    sprite_rom(&scene)
}

/// `(ROM, sprite limit disabled, hash)`: the buffer after each of the first
/// [`FRAMES`] frames that draw, folded into one FNV-1a value, measured at `bec6e221`
/// (v3.8.1 plus its closing documents), where the telemetry always ran. All moved in
/// v3.8.3, by the row (`offset_y`) of a background pixel alone: it is the one that was
/// fetched, which in the last column was a row too far, and wherever a program writes the
/// scroll in mid-line, as `scanline.nes` does. With the last column's row put back, the
/// other six are what they were.
const PINNED: &[(&str, bool, u64)] = &[
    ("ghost/ghost_demo.nes", false, 0x074b_c769_9819_2ba9),
    (
        "extra/ppu/ppu_spr_hit_double_height.nes",
        false,
        0xff8d_e6ad_c135_8ad5,
    ),
    (
        "extra/ppu/ppu_spr_hit_flip.nes",
        false,
        0xee5d_48d5_845b_5e2d,
    ),
    (
        "nes-test-roms/scanline/scanline.nes",
        false,
        0x73e3_eb56_36aa_6b5d,
    ),
    (
        "holy_mapperel/M9_P128K_C64K.nes",
        false,
        0xbc22_3678_fb9d_15bf,
    ),
    (CROWDED, false, 0x3f34_bc21_5bae_7b9f),
    // Moved by v3.8.2 S4.5 and nothing else here did: the sprites past the eighth
    // name their own tiles (it was `0x97af_c342_5d45_f7c3`).
    (CROWDED, true, 0x5cd0_061b_2b2a_2a66),
];

fn load(rom: &str) -> Nes {
    if rom == CROWDED {
        return Nes::from_rom(&crowded()).expect("the built ROM parses");
    }
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/roms")
        .join(rom);
    let bytes = std::fs::read(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
    Nes::from_rom(&bytes).expect("the ROM parses")
}

fn fold(mut h: u64, bytes: &[u8]) -> u64 {
    for b in bytes {
        h = (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3);
    }
    h
}

/// The records with the bytes they name in place of where those are, which is each
/// console's own affair.
fn resolved(nes: &Nes) -> Vec<(HdTileSource, HdTileBytes)> {
    let tiles = nes.hd_tile_contents();
    let named = |rec: &HdTileSource| {
        let bytes = match rec.chr_addr {
            HD_TILE_NONE => HdTileBytes::default(),
            _ => tiles[usize::from(rec.content)],
        };
        (HdTileSource { content: 0, ..*rec }, bytes)
    };
    nes.hd_tile_source().iter().map(named).collect()
}

/// Every field of every record, so no part of one can change unseen.
fn fold_tiles(mut h: u64, tiles: &[HdTileSource]) -> u64 {
    for t in tiles {
        h = fold(h, &t.chr_addr.to_le_bytes());
        h = fold(
            h,
            &[
                t.palette,
                u8::from(t.is_sprite),
                u8::from(t.flip_h),
                u8::from(t.flip_v),
                t.offset_x,
                t.offset_y,
                t.color_mask,
                t.sprite_count,
            ],
        );
        h = fold(h, &t.palette_colors.to_le_bytes());
        h = fold(h, &t.chr_tile_index.to_le_bytes());
        for s in &t.sprites {
            h = fold(h, &s.chr_tile_index.to_le_bytes());
            h = fold(h, &s.palette_colors.to_le_bytes());
        }
    }
    h
}

#[test]
fn armed_telemetry_matches_the_ungated_build() {
    let mut got = Vec::new();
    for &(rom, no_limit, _) in PINNED {
        let mut nes = load(rom);
        nes.set_sprite_limit_disabled(no_limit);
        // The switch is not touched: this is the caller that predates it.
        assert_eq!(nes.hd_tile_source().len(), 256 * 240, "before any frame");
        let mut h = 0xcbf2_9ce4_8422_2325;
        let mut sprites = 0usize;
        // The console starts one dot before a frame ends, so the first frame
        // draws nothing: its buffer is the blank one, which used to be 61,440
        // records of tile 0.
        nes.run_frame();
        for _ in 0..FRAMES {
            nes.run_frame();
            sprites += nes.hd_tile_source().iter().filter(|t| t.is_sprite).count();
            h = fold_tiles(h, nes.hd_tile_source());
        }
        println!("{rom}: {h:#018x} ({sprites} sprite pixels)");
        got.push((rom, no_limit, h));
    }
    assert_eq!(got, PINNED);
}

/// Whether every record is the "no tile" one: nothing to substitute anywhere.
fn names_no_tile(nes: &Nes) -> bool {
    nes.hd_tile_source().len() == 256 * 240
        && nes
            .hd_tile_source()
            .iter()
            .all(|t| t.chr_addr == HD_TILE_NONE && t.sprite_count == 0)
}

/// Everything the telemetry could disturb: the picture, its indices, the
/// audio, the CPU's clock and the whole serialized machine (which holds the
/// buses' latches and the mapper).
fn observe(nes: &mut Nes, audio: &mut [f32]) -> (u64, u64, Vec<f32>, u64, Vec<u8>) {
    nes.run_frame();
    let picture = fold(0, nes.framebuffer());
    let indices = nes
        .index_framebuffer()
        .iter()
        .fold(0, |h, i| fold(h, &i.to_le_bytes()));
    let n = nes.drain_audio_into(audio);
    let state = nes.snapshot();
    (picture, indices, audio[..n].to_vec(), nes.cycle(), state)
}

/// Turned off, there is no buffer; and every observable of the machine is the
/// same as an armed console's, frame by frame.
#[test]
fn unarmed_console_matches_an_armed_one() {
    for &(rom, no_limit, _) in PINNED {
        let (mut off, mut on) = (load(rom), load(rom));
        for nes in [&mut off, &mut on] {
            nes.set_sprite_limit_disabled(no_limit);
        }
        off.set_hd_tile_telemetry(false);
        assert!(!off.hd_tile_telemetry());
        let mut audio = vec![0.0; 4096];
        for frame in 0..20 {
            let (a, b) = (observe(&mut off, &mut audio), observe(&mut on, &mut audio));
            assert!(a == b, "{rom}: frame {frame} differs");
            assert!(off.hd_tile_source().is_empty(), "no buffer while off");
        }
    }
}

/// Loading a pack in the middle of a game: "no tile" everywhere until a frame
/// has run, and from that frame on the records of a console armed since
/// power-on. The one exception is the start of line 0 in that first frame. The
/// CPU instruction that ends a frame has already drawn those pixels when the
/// host gets to arm, so they stay "no tile" for one frame.
#[test]
fn arming_mid_game_is_blank_then_whole() {
    for &(rom, no_limit, _) in PINNED {
        let (mut always, mut late) = (load(rom), load(rom));
        late.set_hd_tile_telemetry(false);
        for nes in [&mut always, &mut late] {
            nes.set_sprite_limit_disabled(no_limit);
            for _ in 0..30 {
                nes.run_frame();
            }
        }
        late.set_hd_tile_telemetry(true);
        assert!(names_no_tile(&late), "{rom}: nothing recorded yet");
        for frame in 0..5 {
            always.run_frame();
            late.run_frame();
            let (want, got) = (resolved(&always), resolved(&late));
            for (i, (w, g)) in want.iter().zip(&got).enumerate() {
                let undrawn = frame == 0 && i < 32 && g.0.chr_addr == HD_TILE_NONE;
                assert!(w == g || undrawn, "{rom}: frame {frame}, pixel {i}: {g:?}");
            }
        }
    }
}

/// Removing the pack frees the buffer, and putting one back never shows the
/// records of the first: arming always starts blank. Arming twice keeps the
/// frame, since the frontend arms on every redraw.
#[test]
fn disarming_frees_and_rearming_starts_blank() {
    let mut nes = load(CROWDED);
    for _ in 0..10 {
        nes.run_frame();
    }
    let frame = nes.hd_tile_source().to_vec();
    assert!(frame.iter().any(|t| t.is_sprite), "something to forget");
    nes.set_hd_tile_telemetry(true);
    assert!(nes.hd_tile_source() == frame, "arming twice is nothing");

    nes.set_hd_tile_telemetry(false);
    assert_eq!(nes.hd_tile_source(), []);
    nes.run_frame();
    assert_eq!(nes.hd_tile_source(), []);
    nes.set_hd_tile_telemetry(true);
    assert!(names_no_tile(&nes));
}

/// A power cycle keeps the setting and blanks the records; a restore, which is
/// also what run-ahead does after the frame it shows, keeps the setting and the
/// shown frame's records.
#[test]
fn the_setting_survives_a_power_cycle_and_a_restore() {
    let mut nes = load(CROWDED);
    for _ in 0..10 {
        nes.run_frame();
    }
    let state = nes.snapshot();
    nes.run_frame();
    let shown = nes.hd_tile_source().to_vec();
    nes.restore(&state).expect("its own state");
    assert!(nes.hd_tile_telemetry());
    assert!(nes.hd_tile_source() == shown, "the frame shown stays");

    nes.power_cycle();
    assert!(nes.hd_tile_telemetry());
    assert!(names_no_tile(&nes));
    for _ in 0..10 {
        nes.run_frame();
    }
    assert!(nes.hd_tile_source().iter().any(|t| t.is_sprite));

    nes.set_hd_tile_telemetry(false);
    nes.restore(&state).expect("its own state");
    nes.power_cycle();
    assert!(!nes.hd_tile_telemetry() && nes.hd_tile_source().is_empty());
}

/// `T-HDPACK-RESTORE-PREFETCH` (v3.8.3): no save state holds the tile identities, and the
/// background tiles fetched ahead of a restore are named again from the scroll. A state is
/// taken at every instruction from the end of the line before the picture to the end of
/// its first line.
#[test]
fn a_restored_picture_has_its_prefetched_tiles() {
    for (rom, _, _) in PINNED {
        let mut nes = load(rom);
        for _ in 0..FRAMES {
            nes.run_frame();
        }
        check_prefetched(&mut nes, rom);
    }
    // The demo's camera, over the seam between its two screens.
    let mut nes = load("ghost/ghost_demo.nes");
    let mut scrolls = std::collections::BTreeSet::new();
    while scrolls.len() < 12 {
        nes.set_buttons(0, Buttons::RIGHT);
        nes.run_frame();
        let (x, _) = nes.hd_bg_scroll();
        if (232..264).contains(&x) && scrolls.insert(x) {
            // The top row of the two screens in tiles of its own each.
            for column in 0..32 {
                nes.vram_mut()[column] = 2;
                nes.vram_mut()[0x400 + column] = 4;
            }
            check_prefetched(&mut nes, "the seam");
        }
    }
}

fn check_prefetched(nes: &mut Nes, rom: &str) {
    // To the last line of the next frame's vertical blank, then on by instructions.
    while nes.bus().ppu().scanline() != 261 {
        nes.step_instruction();
    }
    let mut states = Vec::new();
    while nes.bus().ppu().scanline() != 1 {
        if nes.bus().ppu().dot() <= 240
            || nes.bus().ppu().scanline() == 261 && nes.bus().ppu().dot() > 336
        {
            states.push(nes.snapshot());
        }
        nes.step_instruction();
    }
    while nes.bus().ppu().scanline() != 2 {
        nes.step_instruction();
    }
    let whole = nes.hd_tile_source().to_vec();
    let tiles = nes.hd_tile_contents().to_vec();
    assert!(states.len() > 10, "{rom}: {}", states.len());
    let first = states.len();
    for (n, state) in states.iter().enumerate() {
        nes.restore(state).expect("its own state");
        // What the state had already drawn is still there from before; blank it.
        nes.set_hd_tile_telemetry(false);
        nes.set_hd_tile_telemetry(true);
        nes.restore(state).expect("its own state");
        let drawn = match nes.bus().ppu() {
            p if p.scanline() == 0 => usize::from(p.dot()),
            _ => 0,
        };
        while nes.bus().ppu().scanline() != 2 {
            nes.step_instruction();
        }
        let shown = nes.hd_tile_source();
        // The telemetry counts its tiles anew once it was off: compare the bytes.
        let same = |i: usize| {
            let bytes = nes.hd_tile_contents()[usize::from(shown[i].content)];
            let content = whole[i].content;
            HdTileSource {
                content,
                ..shown[i]
            } == whole[i]
                && (shown[i].chr_addr == HD_TILE_NONE || bytes == tiles[usize::from(content)])
        };
        let wrong: Vec<usize> = (drawn..256)
            .filter(|&i| !whole[i].is_sprite && !same(i))
            .collect();
        assert_eq!(
            wrong, [0usize; 0],
            "{rom}: state {n} of {first}, drawn {drawn}"
        );
    }
}

/// Turned on inside a picture, by a debugger that stepped into it: the next
/// `run_frame` finishes that picture, so what was drawn before stays "no tile",
/// and the frame after it is whole.
#[test]
fn arming_inside_a_picture_leaves_its_top_blank() {
    let (mut always, mut late) = (load(CROWDED), load(CROWDED));
    late.set_hd_tile_telemetry(false);
    for nes in [&mut always, &mut late] {
        for _ in 0..10 {
            nes.run_frame();
        }
    }
    while late.cycle() < always.cycle() + 113 * 104 {
        late.step_instruction();
    }
    late.set_hd_tile_telemetry(true);
    always.run_frame();
    late.run_frame();
    let sprites = |nes: &Nes| nes.hd_tile_source().iter().filter(|t| t.is_sprite).count();
    assert!(sprites(&late) > 0 && sprites(&late) < sprites(&always));
    // The first pixels of line 0 are already the next frame's.
    let top = &late.hd_tile_source()[256..256 * 100];
    assert!(top.iter().all(|t| t.chr_addr == HD_TILE_NONE));
    always.run_frame();
    late.run_frame();
    assert_eq!(resolved(&always), resolved(&late));
}

/// A sprite past the eighth on its line, shown with the sprite limit off, has the
/// records it would have as the only sprite: its own tile, flips, texels and entry
/// in the covering list. Until v3.8.2 they named the first hardware slot's tile.
#[test]
fn a_ninth_sprite_reports_its_own_tile() {
    const X: usize = 200;
    for (ctrl, tile) in [(0x00, 2), (0x08, 2), (0x20, 2), (0x20, 3)] {
        for attr in [0x01, 0x42, 0x83, 0xC0, 0x21] {
            let scene = |at: usize| {
                let mut scene = Scene {
                    ctrl,
                    ..Scene::default()
                };
                // Tiles 2 to 5 in both tables, all different in every row.
                for i in (0x20..0x60).chain(0x1020..0x1060) {
                    scene.chr[i] = u8::try_from(i * 37 % 251).unwrap() | 0x10;
                }
                for n in 0..at {
                    scene = scene.sprite(n, [100, 0, 0x03, u8::try_from(n * 10).unwrap()]);
                    // The hardware eight show the solid tile 1 (8x16: 0 and 1).
                    scene.oam[n * 4 + 1] = u8::from(ctrl & 0x20 == 0);
                }
                let mut nes =
                    Nes::from_rom(&sprite_rom(&scene.sprite(at, [100, tile, attr, 200]))).unwrap();
                nes.set_sprite_limit_disabled(true);
                nes.set_hd_tile_telemetry(true);
                for _ in 0..8 {
                    nes.run_frame();
                }
                nes
            };
            let (alone, ninth) = (scene(0), scene(8));
            let mut shown = 0;
            let (want, got) = (resolved(&alone), resolved(&ninth));
            for y in 101..117 {
                for x in X..X + 8 {
                    let (want, got) = (&want[y * 256 + x], &got[y * 256 + x]);
                    assert_eq!(got, want, "{ctrl:#x}, {tile}, {attr:#x}: {x},{y}");
                    shown += u32::from(got.0.is_sprite);
                }
            }
            assert!(shown >= 8, "{ctrl:#x}, {tile}, {attr:#x}: {shown} pixels");
        }
    }
    // Extra sprites in one place: all of them cover it, in OAM order.
    let mut scene = Scene::default();
    for n in 0..8 {
        scene = scene.sprite(n, [100, 1, 0, u8::try_from(n * 10).unwrap()]);
    }
    for (n, palette) in [(8, 1), (9, 2), (10, 3)] {
        scene = scene.sprite(n, [100, 1, palette, 200]);
    }
    let mut nes = Nes::from_rom(&sprite_rom(&scene)).unwrap();
    nes.set_sprite_limit_disabled(true);
    nes.set_hd_tile_telemetry(true);
    for _ in 0..8 {
        nes.run_frame();
    }
    let rec = &nes.hd_tile_source()[104 * 256 + 203];
    assert_eq!((rec.palette, rec.sprite_count), (1, 3));
    let palettes = rec.sprites.map(|s| s.palette_colors);
    assert_eq!(palettes[0], rec.palette_colors);
    assert!(palettes[0] != palettes[1] && palettes[1] != palettes[2]);
}
