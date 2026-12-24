//! v3.8.2 S2.1: which primary OAM entry drew each sprite pixel.
//!
//! The expected answer is worked out here from the sprite table alone, by the
//! documented rules (`Y` is the line above the sprite, the first eight entries
//! in range are drawn, a lower entry covers a higher one, and the frontmost
//! sprite decides against the background even when it is behind it), and
//! compared pixel by pixel with both forms the PPU offers: the sprite-owner
//! frame and the debugger's pixel provenance. The corner cases of evaluation
//! are unit tests in the PPU crate, which can put the machine in them.

#![cfg(feature = "debug-hooks")]

mod common;

use common::{Scene, sprite_rom};
use rustynes_core::Nes;
use rustynes_core::rustynes_ppu::{
    PixelLayer, SPRITE_OWNER_NONE, SPRITE_SLOT_NONE, SpriteOwnerPixel,
};

const TALL: u8 = 0x20;

/// The two pattern bits of `chr` at pattern row `row` (below 16 for a tall
/// sprite), column `col`, and the address of the row's low byte.
fn texel(chr: &[u8], tall: bool, tile: u8, attr: u8, row: u16, col: u8) -> (u8, u16) {
    let height = if tall { 16 } else { 8 };
    let row = if attr & 0x80 != 0 {
        height - 1 - row
    } else {
        row
    };
    let base = if tall {
        (u16::from(tile & 1) << 12) | (u16::from(tile & 0xFE) << 4) | ((row & 8) << 1)
    } else {
        u16::from(tile) << 4
    };
    let addr = base | (row & 7);
    let bit = if attr & 0x40 != 0 { col } else { 7 - col };
    let lo = chr[usize::from(addr)] >> bit & 1;
    let hi = chr[usize::from(addr | 8)] >> bit & 1;
    (hi << 1 | lo, addr)
}

/// A pixel of the expected frame, and the pattern row behind it.
type Expected = (SpriteOwnerPixel, u16);

/// Every pixel a sprite wins, in raster order. `limit`: sprites per line.
fn expected(scene: &Scene, limit: usize) -> Vec<Expected> {
    let tall = scene.ctrl & TALL != 0;
    let height = if tall { 16 } else { 8 };
    let mut out = Vec::new();
    let in_range = |y: u16| {
        let sprites = scene.oam.chunks(4).enumerate();
        sprites.filter(move |(_, s)| {
            y.checked_sub(u16::from(s[0]) + 1)
                .is_some_and(|row| row < height)
        })
    };
    // Line 0 shows no sprites: nothing is evaluated for it.
    for y in 1..240u16 {
        let line: Vec<(usize, &[u8])> = in_range(y).take(limit).collect();
        // The core commits the next line's sprite count on dot 256, before it
        // draws that dot's pixel, X = 255: a hardware slot the next line does
        // not use is gone by then. This is a description of the picture as it
        // is, not a rule of the hardware; the owners must follow the picture.
        let next_line = in_range(y + 1).take(8).count();
        for x in 0..=255u8 {
            let hit = line.iter().enumerate().find_map(|(slot, &(n, s))| {
                if x == 255 && (next_line..8).contains(&slot) {
                    return None;
                }
                let col = x.checked_sub(s[3]).filter(|c| *c < 8)?;
                let row = y - (u16::from(s[0]) + 1);
                let (bits, addr) = texel(&scene.chr, tall, s[1], s[2], row, col);
                (bits != 0).then_some((n, s[2], bits, addr))
            });
            let Some((n, attr, bits, addr)) = hit else {
                continue;
            };
            // The nametable is all tile 0, unscrolled.
            let (bg, _) = texel(&scene.chr, false, 0, 0, y & 7, x & 7);
            if attr & 0x20 != 0 && bg != 0 {
                continue;
            }
            let color = scene.palette[usize::from(0x10 | (attr & 3) << 2 | bits)];
            let pixel = SpriteOwnerPixel {
                x,
                y: u8::try_from(y).expect("a line"),
                owner: u8::try_from(n).expect("64 entries"),
                index: u16::from(color),
            };
            out.push((pixel, addr));
        }
    }
    out
}

/// xorshift: any fixed sequence will do.
struct Rng(u32);

impl Rng {
    const fn byte(&mut self) -> u8 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0.to_le_bytes()[1]
    }
}

/// Sixty-four sprites crowded into a band of the screen, so that most lines
/// have more than eight, with random tiles (of 16), flips, palettes and
/// priorities, over a background with opaque texels.
fn random_scene(seed: u32, ctrl: u8) -> Scene {
    let mut rng = Rng(seed);
    let mut scene = Scene {
        ctrl,
        ..Scene::default()
    };
    for table in [0usize, 0x1000] {
        for b in &mut scene.chr[table..table + 0x100] {
            *b = rng.byte() & rng.byte();
        }
    }
    for n in 0..64 {
        let entry = [
            80 + rng.byte() % 60,
            rng.byte() & 0x0F,
            rng.byte() & 0xE3,
            rng.byte(),
        ];
        scene = scene.sprite(n, entry);
    }
    // The edges of the screen: the last lines, and past the right border.
    scene.sprite(3, [232, 1, 0, 252]).sprite(4, [0, 1, 0, 0])
}

/// A console showing `scene`, some frames in.
fn console(scene: &Scene, no_limit: bool) -> Nes {
    let mut nes = Nes::from_rom(&sprite_rom(scene)).expect("the built ROM parses");
    nes.set_sprite_limit_disabled(no_limit);
    for _ in 0..8 {
        nes.run_frame();
    }
    nes
}

fn owners(nes: &Nes) -> &[SpriteOwnerPixel] {
    let frame = nes.sprite_owner_frame().expect("armed");
    assert!(frame.is_whole());
    frame.pixels()
}

/// Compare two lists by their first difference; the whole of one is no help.
#[track_caller]
fn assert_pixels(got: &[SpriteOwnerPixel], want: &[SpriteOwnerPixel], what: &str) {
    let first = got.iter().zip(want).position(|(a, b)| a != b);
    if let Some(i) = first {
        panic!("{what}: pixel {i} is {:?}, not {:?}", got[i], want[i]);
    }
    assert_eq!(got.len(), want.len(), "{what}");
}

fn pixels(expected: &[Expected]) -> Vec<SpriteOwnerPixel> {
    expected.iter().map(|&(p, _)| p).collect()
}

/// The case the ghost got wrong: an enemy with the player's own tile and
/// palette, standing half over the player. Entry 9 is the player's.
#[test]
fn a_lookalike_over_the_player_keeps_its_own_pixels() {
    let scene = Scene::default()
        .sprite(5, [104, 1, 2, 103])
        .sprite(9, [100, 1, 2, 100]);
    let mut nes = console(&scene, false);
    nes.set_sprite_owner_capture(true);
    nes.run_frame();
    let count = |n| owners(&nes).iter().filter(|p| p.owner == n).count();
    assert_eq!(count(5), 64, "the enemy, all of it");
    // The enemy covers 5 columns of the player's lower 4 lines.
    assert_eq!(count(9), 64 - 20, "the player, less what is covered");
    assert_eq!(owners(&nes).len(), 128 - 20, "and nobody else");
}

/// Both forms, against the table, on crowded lines: short and tall sprites,
/// with the hardware's eight per line and with the extra sprites drawn, on the
/// fast and the exact dot path.
#[test]
fn every_sprite_pixel_names_its_oam_entry() {
    let mut extra_pixels = 0;
    for (seed, ctrl) in [(1, 0), (2, TALL), (3, 0), (4, TALL)] {
        let scene = random_scene(seed, ctrl);
        for (no_limit, fast) in [(false, true), (true, true), (true, false), (false, false)] {
            let want = expected(&scene, if no_limit { 64 } else { 8 });
            let mut nes = console(&scene, no_limit);
            nes.set_fast_dotloop(fast);
            nes.set_sprite_owner_capture(true);
            nes.set_pixel_provenance(true);
            nes.run_frame();
            let what = format!("seed {seed}, all {no_limit}, fast {fast}");
            assert_pixels(owners(&nes), &pixels(&want), &what);

            // The picture holds the same colours at the same places.
            for p in owners(&nes) {
                let i = usize::from(p.y) * 256 + usize::from(p.x);
                assert_eq!(nes.index_framebuffer()[i], p.index);
                assert_eq!(
                    nes.framebuffer()[i * 4..i * 4 + 4],
                    nes.index_to_rgba(p.index)
                );
            }

            // The capture alone, as a race runs it: one arm flag of the two.
            let mut alone = console(&scene, no_limit);
            alone.set_fast_dotloop(fast);
            alone.set_sprite_owner_capture(true);
            alone.run_frame();
            assert!(alone.pixel_provenance().is_none());
            assert_pixels(owners(&alone), &pixels(&want), &format!("{what}, alone"));

            let prov = nes.pixel_provenance().expect("armed");
            let mut drawn = want.iter().peekable();
            // Line 0 already holds pixels of the next frame; it has no sprites.
            for (i, rec) in prov.pixels().iter().enumerate().skip(256) {
                let (x, y) = (i % 256, i / 256);
                let here = |e: &&Expected| usize::from(e.0.y) * 256 + usize::from(e.0.x) == i;
                if let Some((p, addr)) = drawn.next_if(here) {
                    assert_eq!(rec.layer, PixelLayer::Sprite);
                    assert_eq!(prov.sprite_owner(x, y), Some(p.owner), "({x}, {y})");
                    assert_eq!(rec.pattern_addr, *addr, "({x}, {y}): its own tile");
                    extra_pixels += usize::from(rec.sprite_slot >= 8);
                } else {
                    assert_ne!(rec.layer, PixelLayer::Sprite, "({x}, {y})");
                    assert_eq!(prov.sprite_owner(x, y), Some(SPRITE_OWNER_NONE));
                    assert_eq!(rec.sprite_slot, SPRITE_SLOT_NONE);
                }
            }
            assert!(drawn.next().is_none(), "every expected pixel was met");
        }
    }
    assert!(
        extra_pixels > 1000,
        "the extra sprites were seen: {extra_pixels}"
    );
}

/// Arming changes nothing the machine does, and nothing is there unarmed.
#[test]
fn the_capture_is_observational() {
    let scene = random_scene(5, TALL);
    let (mut off, mut on) = (console(&scene, true), console(&scene, true));
    on.set_sprite_owner_capture(true);
    let mut audio = [vec![0.0f32; 4096], vec![0.0f32; 4096]];
    for frame in 0..10 {
        off.run_frame();
        on.run_frame();
        assert!(off.sprite_owner_frame().is_none(), "off by default");
        assert!(
            off.framebuffer() == on.framebuffer(),
            "frame {frame}: picture"
        );
        assert_eq!(off.cycle(), on.cycle(), "frame {frame}: clock");
        let n = off.drain_audio_into(&mut audio[0]);
        assert_eq!(n, on.drain_audio_into(&mut audio[1]));
        assert!(audio[0][..n] == audio[1][..n], "frame {frame}: audio");
        assert!(off.snapshot() == on.snapshot(), "frame {frame}: state");
    }
    on.set_sprite_owner_capture(false);
    assert!(on.sprite_owner_frame().is_none());
}

/// Two buffers, taken once: a race runs for minutes.
#[test]
fn running_allocates_no_buffer() {
    let mut nes = console(&random_scene(6, 0), true);
    nes.set_sprite_owner_capture(true);
    let mut buffers = Vec::new();
    for _ in 0..12 {
        nes.run_frame();
        buffers.push(owners(&nes).as_ptr());
        // Arming again, as a host may each frame, keeps the frame.
        nes.set_sprite_owner_capture(true);
        assert_ne!(owners(&nes), []);
    }
    buffers.sort_unstable();
    buffers.dedup();
    assert_eq!(buffers.len(), 2);
}

/// A restore drops both frames, and the next one is whole and right again. The
/// stash that run-ahead and the trial runner carry around their restore keeps
/// the frame that was shown.
#[test]
fn a_restore_forgets_and_the_stash_keeps() {
    let scene = random_scene(7, 0);
    let want = pixels(&expected(&scene, 8));
    let mut nes = console(&scene, false);
    nes.set_sprite_owner_capture(true);
    nes.run_frame();
    let state = nes.snapshot();
    nes.run_frame();
    assert_pixels(owners(&nes), &want, "a plain frame");

    nes.restore(&state).expect("its own state");
    let frame = nes.sprite_owner_frame().expect("still armed");
    assert!(!frame.is_whole() && frame.pixels().is_empty());
    nes.run_frame();
    assert_pixels(owners(&nes), &want, "a plain frame");

    let stash = nes.take_provenance();
    assert!(stash.is_armed());
    assert!(nes.sprite_owner_frame().is_none());
    nes.restore(&state).expect("its own state");
    nes.put_provenance(stash);
    assert_pixels(owners(&nes), &want, "the frame that was shown");
    nes.run_frame();
    assert_pixels(owners(&nes), &want, "and nothing of the abandoned one");
}

/// A power cycle keeps the capture armed and empties it. A reset in the middle
/// of a picture ends that picture: its lines are not joined to the next one.
#[test]
fn a_cut_frame_is_not_called_whole() {
    let scene = random_scene(8, 0);
    let want = pixels(&expected(&scene, 8));
    let mut nes = console(&scene, false);
    nes.set_sprite_owner_capture(true);
    nes.run_frame();
    assert_pixels(owners(&nes), &want, "a plain frame");
    for cut in [Nes::power_cycle as fn(&mut Nes), Nes::reset] {
        // Into the band the sprites are in.
        while nes.ppu_snapshot().scanline != 110 {
            nes.step_instruction();
        }
        cut(&mut nes);
        // The reset's own CPU cycles run the new picture into its first frame.
        let frame = nes.sprite_owner_frame().expect("still armed");
        assert!(
            !frame.is_whole(),
            "nothing finished on this side of the cut"
        );
        assert_eq!(frame.pixels(), [], "and no lines of the picture it ended");
        let mut whole = 0;
        for _ in 0..12 {
            nes.run_frame();
            let frame = nes.sprite_owner_frame().expect("still armed");
            let pixels = frame.pixels();
            assert!(pixels.is_empty() || pixels == want, "no part of a picture");
            whole += usize::from(frame.is_whole() && pixels == want);
        }
        assert!(whole > 5, "whole frames again: {whole}");
    }
}

/// A capture armed, or put back after a restore, in the middle of a picture:
/// that picture's frame says it is not whole, and the lines captured at the
/// position the console left are not in it.
#[test]
fn a_capture_begun_in_mid_picture_says_so() {
    let to_the_band = |nes: &mut Nes| {
        while nes.ppu_snapshot().scanline != 110 {
            nes.step_instruction();
        }
    };
    let scene = random_scene(9, 0);
    let want = pixels(&expected(&scene, 8));
    let mut nes = console(&scene, false);
    let state = nes.snapshot();
    to_the_band(&mut nes);
    nes.set_sprite_owner_capture(true);
    nes.run_frame();
    let frame = nes.sprite_owner_frame().expect("armed");
    assert!(!frame.is_whole());
    assert!(!frame.pixels().is_empty() && frame.pixels().len() < want.len());
    nes.run_frame();
    assert_pixels(owners(&nes), &want, "the next one is whole");

    to_the_band(&mut nes);
    let stash = nes.take_provenance();
    nes.restore(&state).expect("its own state");
    nes.put_provenance(stash);
    nes.run_frame();
    assert_pixels(owners(&nes), &want, "only this picture");
}

/// `bus_mut().restore` is public too, and does not go through `Nes::restore`.
#[test]
fn a_restore_of_the_bus_alone_forgets_too() {
    let scene = random_scene(10, 0);
    let mut nes = console(&scene, false);
    nes.set_sprite_owner_capture(true);
    let state = nes.bus().snapshot([0; 6]);
    nes.run_frame();
    assert!(owners(&nes).len() > 100);
    nes.bus_mut().restore(&state).expect("its own state");
    let frame = nes.sprite_owner_frame().expect("still armed");
    assert!(!frame.is_whole());
    assert_eq!(frame.pixels(), []);
}
