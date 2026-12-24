#![allow(missing_docs)]
//! Criterion bench — `Ppu::tick` throughput on a synthetic CHR + nametable
//! image.
//!
//! Per Track B6 of the gap-analysis remediation plan. Baseline numbers for
//! `docs/performance.md`.
//!
//! Methodology: a minimal `PpuBus` returns a deterministic byte for every
//! read, and the PPU runs through one full NTSC frame (89,342 dots). Three rows
//! (v3.8.2, S3.4):
//!
//! * `ppu_tick_one_frame`: a PPU as it powers on, so with rendering OFF. Until
//!   v3.8.2 it was the only row, its comments spoke of the background and sprite
//!   shifters, and neither ever ran: nothing wrote `$2001`. It is the cost of the
//!   dot counter, and keeps its name because its numbers are on record.
//! * `ppu_tick_one_frame_rendering`: background and 64 sprites on, through the
//!   general dot path.
//! * `ppu_tick_one_frame_rendering_fast`: the same through the fast dot path,
//!   which is the default and what a user runs. The two are byte-identical
//!   (`fast_dotloop_diff`), and both are named so that a change of default
//!   cannot change what a row measures.
//!
//! A rendering row says how many pixels the background and the sprites drew in
//! the frame it times, and panics if either drew none.

use criterion::{Criterion, criterion_group, criterion_main};
use rustynes_ppu::{Ppu, PpuBus, PpuRegion};
use std::hint::black_box;

/// Trivial `PpuBus` that returns 0xA5 for every read: tile `$A5` everywhere, and a
/// pattern whose rows mix colours 0 and 3.
struct SyntheticBus;

impl PpuBus for SyntheticBus {
    fn ppu_read(&mut self, _addr: u16) -> u8 {
        0xA5
    }
    fn ppu_write(&mut self, _addr: u16, _value: u8) {}
}

/// NTSC frame: 89,342 PPU dots (262 scanlines * 341 dots, plus pre-render line dot skip).
const DOTS_PER_FRAME: usize = 89_342;

fn run_frame(ppu: &mut Ppu, bus: &mut SyntheticBus) {
    for _ in 0..DOTS_PER_FRAME {
        ppu.tick(bus);
    }
}

/// A PPU two frames in, with a palette of sixteen colours each for background
/// and sprites, 64 sprites laid out eight to a row, and `mask` in `$2001`.
fn rendering_ppu(fast: bool, mask: u8) -> Ppu {
    let (mut ppu, mut bus) = (Ppu::new(PpuRegion::Ntsc), SyntheticBus);
    ppu.set_fast_dotloop(fast);
    // Close the power-on span in which writes to `$2001` are ignored: it is counted
    // in CPU cycles, and there is no CPU here to count them.
    ppu.end_warmup();
    run_frame(&mut ppu, &mut bus);
    ppu.cpu_read_register(2, &mut bus);
    for (reg, value) in [(6, 0x3F), (6, 0x00)] {
        ppu.cpu_write_register(reg, value, &mut bus);
        ppu.tick(&mut bus);
        ppu.tick(&mut bus);
        ppu.tick(&mut bus);
    }
    for colour in 0..32 {
        ppu.cpu_write_register(7, colour, &mut bus);
        // The address steps some dots after the write.
        for _ in 0..12 {
            ppu.tick(&mut bus);
        }
    }
    ppu.cpu_write_register(3, 0, &mut bus);
    for sprite in 0..64u8 {
        let (row, column) = (sprite / 8, sprite % 8);
        for byte in [16 + row * 24, sprite, column & 3, 16 + column * 24] {
            ppu.oam_dma_write(byte);
        }
    }
    ppu.cpu_write_register(1, mask, &mut bus);
    // One more frame, so that the timed one starts with every pipeline full.
    run_frame(&mut ppu, &mut bus);
    ppu
}

/// How many pixels of the frame after `rendering_ppu(fast, a)` differ from those
/// after `rendering_ppu(fast, b)`.
fn pixels_between(fast: bool, a: u8, b: u8) -> usize {
    let [a, b] = [a, b].map(|mask| {
        let mut ppu = rendering_ppu(fast, mask);
        run_frame(&mut ppu, &mut SyntheticBus);
        ppu.framebuffer().to_vec()
    });
    a.as_chunks::<4>()
        .0
        .iter()
        .zip(b.as_chunks::<4>().0)
        .filter(|(a, b)| a != b)
        .count()
}

fn bench_rendering_frame(c: &mut Criterion) {
    /// Background and sprites, the leftmost column included.
    const BOTH: u8 = 0x1E;
    const BACKGROUND: u8 = 0x0A;
    for (name, fast) in [
        ("ppu_tick_one_frame_rendering", false),
        ("ppu_tick_one_frame_rendering_fast", true),
    ] {
        let background = pixels_between(fast, BACKGROUND, 0);
        let sprites = pixels_between(fast, BOTH, BACKGROUND);
        println!("reached: {name}: {background} background pixels, {sprites} sprite pixels");
        assert!(background > 0, "{name} draws no background");
        assert!(sprites > 0, "{name} draws no sprite");
        c.bench_function(name, |b| {
            b.iter_batched(
                || (rendering_ppu(fast, BOTH), SyntheticBus),
                |(mut ppu, mut bus)| {
                    run_frame(&mut ppu, &mut bus);
                    black_box(&ppu);
                },
                criterion::BatchSize::SmallInput,
            );
        });
    }
}

fn bench_one_frame(c: &mut Criterion) {
    c.bench_function("ppu_tick_one_frame", |b| {
        b.iter_batched(
            || (Ppu::new(PpuRegion::Ntsc), SyntheticBus),
            |(mut ppu, mut bus)| {
                run_frame(&mut ppu, &mut bus);
                black_box(&ppu);
            },
            criterion::BatchSize::SmallInput,
        );
    });
}

criterion_group!(benches, bench_one_frame, bench_rendering_frame);
criterion_main!(benches);
