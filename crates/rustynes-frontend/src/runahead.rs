//! v2.8.0 Phase 3 — run-ahead: removing the game's OWN input lag.
//!
//! Most NES games sample the controller in their NMI handler and apply it
//! to gameplay one or more frames later — latency that exists on real
//! hardware. Run-ahead (bsnes pioneered it; Mesen2/RetroArch ship it)
//! removes those internal lag frames with emulation speed: each visible
//! frame, the emulator
//!
//! 1. runs ONE frame normally with the freshly latched input — this is the
//!    **persistent** frame, the real timeline (rewind capture stays on,
//!    its audio is discarded);
//! 2. saves state (the Phase 3 `snapshot_core_into` fast path — ~40 µs);
//! 3. runs `N-1` more hidden frames, then one **visible** frame whose
//!    framebuffer + audio reach the user — the screen shows the state `N`
//!    frames in the future, where the game has already reacted to the
//!    input;
//! 4. restores back to the persistent frame (`restore_quiet` — the rewind
//!    ring is untouched).
//!
//! Cost per visible frame: `N` extra `run_frame`s + one snapshot + one
//! restore (~2.7 ms for N=1 on the bench host — comfortably inside the
//! 16.64 ms NTSC budget; see `docs/benchmarks.md` §8). The persistent
//! timeline is byte-identical to a run-ahead-less run given the same
//! inputs — proven by the unit test below — so determinism, save-states,
//! movies, and netplay semantics are unaffected (run-ahead is auto-disabled
//! during netplay and movie record/playback at the call site).
//!
//! Audio continuity: every cycle outputs the audio of frame `persistent+N`,
//! so consecutive cycles produce the contiguous stream `N+1, N+2, …` — no
//! gaps, no overlaps, just shifted by the same `N` frames as the video.

use rustynes_core::{Nes, VsDualSystem};

/// v3.8.2 (S4.12) — whether this build runs ahead at all. The browser's does not.
///
/// It has one thread for the game and the page, and one emulated frame already
/// takes it about 7 of its 16.6 ms (`docs/performance.md`), so a second would put
/// it over the 75% at which the desktop's own throttle gives run-ahead up. Every
/// control of the setting asks this, so none is offered where it does nothing.
pub const AVAILABLE: bool = cfg!(not(target_arch = "wasm32"));

/// The depth this build runs with when `configured` is set: none in the browser.
#[must_use]
pub const fn depth_here(configured: u32) -> u32 {
    if AVAILABLE { configured } else { 0 }
}

/// Scratch state for the run-ahead cycle (reused buffers — no per-frame
/// allocation in steady state).
#[derive(Debug, Default)]
pub struct RunAhead {
    /// Persistent-frame snapshot (core fast path, no thumbnail).
    snap_buf: Vec<u8>,
    /// Discard sink for muted frames' audio.
    audio_discard: Vec<f32>,
    /// v3.8.2 — the disk drive's report at the snapshot, which does not carry it
    /// ([`rustynes_core::DiskRefusal`]).
    disk_refusal: rustynes_core::DiskRefusal,
}

impl RunAhead {
    /// Phase A of the cycle: run the persistent frame + `n-1` hidden
    /// frames + the visible frame. On return, `nes` holds the VISIBLE
    /// frame's framebuffer and its un-drained audio — the caller copies
    /// the framebuffer out and drains/pushes the audio, then MUST call
    /// [`Self::finish`] to roll back to the persistent frame.
    ///
    /// `n` is the run-ahead depth (>= 1; callers route `n == 0` to a plain
    /// `run_frame`).
    pub fn run_frame_ahead(&mut self, nes: &mut Nes, n: u32) {
        debug_assert!(n >= 1);
        // The persistent frame: the real timeline. Rewind capture stays ON
        // (this is the frame the ring should hold); its audio is discarded
        // (the DAC carries the visible timeline).
        nes.run_frame();
        self.discard_audio(nes);
        nes.snapshot_core_into(&mut self.snap_buf);
        self.disk_refusal = nes.disk_refusal();
        // Hidden + visible frames are off-timeline: no rewind capture.
        nes.set_rewind_capture(false);
        for _ in 1..n {
            nes.run_frame();
            self.discard_audio(nes);
        }
        // The visible frame — its framebuffer + audio are the user-facing
        // output, harvested by the caller before `finish`.
        nes.run_frame();
    }

    /// Phase B: roll back to the persistent frame and re-enable rewind
    /// capture. Call after harvesting the visible framebuffer + audio.
    ///
    /// # Debug provenance (v2.3.6 workstream 0, defect 1)
    ///
    /// The rollback is carried around the pixel-provenance and write-attribution
    /// stores rather than through them. `restore_quiet` clears both, because for
    /// its other callers — a user-driven save-state load, netplay rollback — the
    /// records describe a timeline the restore replaced, and reporting them would
    /// be confidently wrong.
    ///
    /// Run-ahead is the exception, and not because its restore is different: it
    /// is because of *when* it happens. This rollback is the last thing before
    /// the frontend releases the emulator lock, so the UI's first opportunity to
    /// look is always after it. Clearing here does not discard a stale timeline;
    /// it discards the record for the visible frame harvested three lines above,
    /// which is the exact frame on screen. Run-ahead defaults to 1, so this made
    /// the Pixel Provenance inspector show an empty report for every user from
    /// v2.3.2 until this fix.
    ///
    /// Stashing is a move of two boxed stores, and it is skipped entirely when
    /// neither is armed — which is the shipped default. `restore_quiet`'s own
    /// reasoning is untouched: it still sees `None` and still clears for
    /// everybody else.
    ///
    /// # Panics
    ///
    /// Panics if the snapshot fails to restore — impossible for a blob
    /// produced by `snapshot_core_into` on the same instance (the same
    /// guarantee netplay rollback relies on).
    pub fn finish(&mut self, nes: &mut Nes) {
        let stash = nes.take_provenance();
        // v2.3.7 "Overtone" — the audio stores ride the SAME rollback and would
        // be wiped the same way. Carried around it for the identical reason,
        // and added in the same change as the feature rather than after a user
        // reports an empty panel: that is what the video side cost, four
        // releases of a marquee feature that could never show anything.
        let audio_stash = nes.take_audio_provenance();
        nes.restore_quiet(&self.snap_buf)
            .expect("run-ahead snapshot round-trips on the same instance");
        // Why a disk write was not saved, until the host has read it. What the
        // discarded frames said goes with them.
        nes.set_disk_refusal(self.disk_refusal);
        if stash.is_armed() {
            nes.put_provenance(stash);
        }
        if audio_stash.is_armed() {
            nes.put_audio_provenance(audio_stash);
        }
        nes.set_rewind_capture(true);
    }

    /// v3.1.0 (`T-PS-dual-runahead`, ADR 0032 amendment of 2026-10-07) —
    /// [`Self::run_frame_ahead`] for a Vs. `DualSystem` cabinet. The same
    /// cycle on the whole cabinet: the persistent frame, a snapshot of BOTH
    /// consoles and the latch wiring them (the `RVSD` container), `n - 1`
    /// hidden frames, and the visible one. On return the cabinet holds the
    /// visible frame's two framebuffers and the main console's un-drained
    /// audio; the caller harvests them, then MUST call
    /// [`Self::finish_cabinet`].
    ///
    /// The unit is the cabinet and never one console: the two share a WRAM
    /// and drive each other's `/IRQ`, so running one ahead alone would
    /// present a future the partner never reached.
    pub fn run_cabinet_ahead(&mut self, dual: &mut VsDualSystem, n: u32) {
        debug_assert!(n >= 1);
        // The persistent frame: the cabinet's timeline, captured by its
        // rewind ring as a plain frame would be.
        dual.run_frame();
        self.discard_cabinet_audio(dual);
        dual.snapshot_into(&mut self.snap_buf);
        // Hidden + visible frames are off-timeline: no rewind capture.
        dual.set_rewind_capture(false);
        for _ in 1..n {
            dual.run_frame();
            self.discard_cabinet_audio(dual);
        }
        dual.run_frame();
    }

    /// Phase B of [`Self::run_cabinet_ahead`]: roll the cabinet back to the
    /// persistent frame and re-enable its rewind capture. The rollback is
    /// [`VsDualSystem::restore_quiet`], which keeps the cabinet's rewind
    /// ring. The cabinet has no pixel- or audio-provenance stores to carry
    /// around it: the debugger is scoped out of dual mode (ADR 0032).
    ///
    /// # Panics
    ///
    /// Panics if the snapshot fails to restore, which a container produced
    /// by `snapshot_into` on the same cabinet cannot do.
    pub fn finish_cabinet(&mut self, dual: &mut VsDualSystem) {
        dual.restore_quiet(&self.snap_buf)
            .expect("run-ahead cabinet snapshot round-trips on the same cabinet");
        dual.set_rewind_capture(true);
    }

    /// Drain and discard both consoles' audio from a hidden cabinet frame.
    fn discard_cabinet_audio(&mut self, dual: &mut VsDualSystem) {
        let (main, sub) = dual.split_mut();
        self.discard_audio(main);
        self.discard_audio(sub);
    }

    /// Drain and discard whatever audio the last frame synthesized.
    fn discard_audio(&mut self, nes: &mut Nes) {
        // Generously sized: one NTSC frame at 192 kHz is ~3200 samples.
        if self.audio_discard.len() < 8192 {
            self.audio_discard.resize(8192, 0.0);
        }
        let _ = nes.drain_audio_into(&mut self.audio_discard);
    }
}

#[cfg(test)]
pub(crate) mod tests {

    /// v3.7.4 DB-3: run-ahead (depth 1, the default) with the guest profiler
    /// running. The visible frame is speculative and `finish` rolls it back;
    /// its trace records must never be attributed, so every pump attributes
    /// exactly the persistent frame's cycles.
    #[cfg(feature = "guest-profiler")]
    #[test]
    fn run_ahead_frames_never_reach_the_guest_profiler() {
        let rom = crate::runahead::tests::profiler_rom();
        let mut nes = Nes::from_rom(&rom).expect("rom");
        for _ in 0..4 {
            nes.run_frame();
        }
        let mut p = rustynes_core::profiler::GuestProfiler::start(&mut nes);
        let mut ra = RunAhead::default();
        for _ in 0..6 {
            let before = nes.cpu().cycles;
            ra.run_frame_ahead(&mut nes, 1);
            ra.finish(&mut nes);
            let t = p.absorb(&mut nes);
            assert_eq!(t.cycles, nes.cpu().cycles - before, "{t:?}");
            assert_eq!(t.attributed, t.cycles, "speculative cycles charged: {t:?}");
        }
    }

    /// `loop: JSR sub / JMP loop`, `sub: NOP / RTS`, NROM, planted here.
    #[cfg(feature = "guest-profiler")]
    pub(super) fn profiler_rom() -> Vec<u8> {
        let mut prg = vec![0u8; 16 * 1024];
        let program = [
            0x78, 0xD8, 0xA2, 0xFF, 0x9A, 0x20, 0x20, 0xC0, 0x4C, 0x05, 0xC0,
        ];
        prg[..program.len()].copy_from_slice(&program);
        prg[0x20..0x22].copy_from_slice(&[0xEA, 0x60]);
        prg[0x3FF0] = 0x40;
        prg[0x3FFA..0x3FFC].copy_from_slice(&[0xF0, 0xFF]);
        prg[0x3FFC..0x3FFE].copy_from_slice(&[0x00, 0xC0]);
        prg[0x3FFE..0x4000].copy_from_slice(&[0xF0, 0xFF]);
        let mut rom = b"NES\x1A".to_vec();
        rom.extend_from_slice(&[1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        rom.extend_from_slice(&prg);
        rom
    }
    use super::*;
    use rustynes_core::Buttons;
    use std::path::PathBuf;

    fn rom(rel: &str) -> Vec<u8> {
        let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let root = manifest
            .parent()
            .and_then(|p| p.parent())
            .expect("workspace root");
        std::fs::read(root.join("tests").join("roms").join(rel))
            .unwrap_or_else(|e| panic!("read {rel}: {e}"))
    }

    /// Deterministic pseudo-input so the timelines exercise real button
    /// state without wall-clock dependence.
    fn buttons_for(frame: u32) -> Buttons {
        Buttons::from_bits_truncate((frame.wrapping_mul(2_654_435_761) >> 24) as u8)
    }

    /// THE Phase 3 contract: with identical inputs, the run-ahead PERSISTENT
    /// timeline is frame-for-frame identical to a plain run, and each
    /// VISIBLE frame equals the plain run one frame later (N=1).
    #[test]
    fn runahead_persistent_timeline_matches_plain_run() {
        let bytes = rom("assorted/flowing_palette.nes");
        let mut ahead = Nes::from_rom(&bytes).expect("rom parses");
        let mut plain = Nes::from_rom(&bytes).expect("rom parses");
        // Rewind armed on BOTH so the capture-suppression path is exercised.
        ahead.enable_rewind();
        plain.enable_rewind();

        let mut ra = RunAhead::default();
        let mut discard = vec![0.0f32; 8192];

        // Warm up both identically.
        for f in 0..30u32 {
            ahead.set_buttons(0, buttons_for(f));
            plain.set_buttons(0, buttons_for(f));
            ahead.run_frame();
            plain.run_frame();
            let _ = ahead.drain_audio_into(&mut discard);
            let _ = plain.drain_audio_into(&mut discard);
        }

        for f in 30..90u32 {
            let input = buttons_for(f);

            // Run-ahead cycle (N=1) on `ahead`.
            ahead.set_buttons(0, input);
            ra.run_frame_ahead(&mut ahead, 1);
            let visible_fb = ahead.framebuffer().to_vec();
            let _ = ahead.drain_audio_into(&mut discard); // visible audio
            ra.finish(&mut ahead);

            // Plain frame on `plain`.
            plain.set_buttons(0, input);
            plain.run_frame();
            let _ = plain.drain_audio_into(&mut discard);

            // Persistent state == plain state (gameplay surface: the
            // framebuffer + cumulative cycle are the proven byte-
            // deterministic comparators; full snapshots differ only in
            // audio-drain transients).
            assert_eq!(ahead.cycle(), plain.cycle(), "cycle diverged at {f}");
            assert_eq!(
                ahead.framebuffer(),
                plain.framebuffer(),
                "persistent framebuffer diverged at {f}"
            );

            // The visible frame is the plain timeline one frame ahead,
            // given the same input held for that future frame.
            let mut probe = Nes::from_rom(&bytes).expect("rom parses");
            // (Cheaper: clone `plain` via snapshot round-trip.)
            let snap = plain.snapshot();
            probe.restore(&snap).expect("restore probe");
            probe.set_buttons(0, input);
            probe.run_frame();
            assert_eq!(
                visible_fb.as_slice(),
                probe.framebuffer(),
                "visible frame != plain future frame at {f}"
            );
        }
    }

    /// v3.1.0 (`T-PS-dual-runahead`) — a synthetic Vs. `DualSystem` cart whose
    /// two screens change colour every frame and differ from each other: each
    /// console's NMI writes a frame counter into the backdrop entry `$3F00`
    /// (eight colours, `$10-$17` on the main and `$20-$27` on the sub, none of
    /// them black), with background rendering on over blank CHR-RAM. The same cart as `rustynes-test-harness`'s
    /// `vs_dualsystem_rewind.rs`, which explains why the protocol cart there
    /// (rendering off, one unchanging colour) is blind to a framebuffer
    /// comparison.
    pub fn flashing_cabinet() -> Vec<u8> {
        #[rustfmt::skip]
        let program = |base: u8| -> Vec<u8> {
            vec![
                0x78, 0xD8, 0xA2, 0xFF, 0x9A,       // SEI CLD LDX #$FF TXS
                0x2C, 0x02, 0x20, 0x10, 0xFB,       // vblank 1
                0x2C, 0x02, 0x20, 0x10, 0xFB,       // vblank 2
                0xA9, 0x0A, 0x8D, 0x01, 0x20,       // $2001 = $0A (background on)
                0xA9, 0x80, 0x8D, 0x00, 0x20,       // $2000 = $80 (NMI on)
                0x4C, 0x19, 0x80,                   // JMP $8019
                // NMI at $801C
                0xE6, 0x00, 0xA5, 0x00,             // INC $00, LDA $00
                0x29, 0x07, 0x09, base, 0xEA,       // AND #$07 ORA #base NOP
                0xA2, 0x3F, 0x8E, 0x06, 0x20,       // $2006 = $3F
                0xA2, 0x00, 0x8E, 0x06, 0x20,       // $2006 = $00
                0x8D, 0x07, 0x20,                   // $3F00 = A
                0x8E, 0x06, 0x20, 0x8E, 0x06, 0x20, // v = $0000
                0x40,                               // RTI (also the IRQ vector)
            ]
        };
        let mut rom = vec![0u8; 16 + 0x10000];
        rom[0..4].copy_from_slice(b"NES\x1a");
        rom[4] = 0x04; // 64 KiB PRG
        rom[6] = 0x30; // mapper 99
        rom[7] = 0x69; // NES 2.0, Vs. System
        rom[11] = 0x07; // 8 KiB CHR-RAM
        rom[13] = 0x50; // Vs. hardware type 5: DualSystem
        for (half, base) in [(0usize, 0x10u8), (0x8000, 0x20)] {
            let code = program(base);
            rom[16 + half..16 + half + code.len()].copy_from_slice(&code);
            rom[16 + half + 0x7FFA..16 + half + 0x8000]
                .copy_from_slice(&[0x1C, 0x80, 0x00, 0x80, 0x38, 0x80]);
        }
        rom
    }

    fn cabinet() -> VsDualSystem {
        match rustynes_core::Emu::from_rom(&flashing_cabinet()).expect("cart parses") {
            rustynes_core::Emu::Dual(d) => *d,
            rustynes_core::Emu::Single(_) => panic!("a DualSystem cart builds a cabinet"),
        }
    }

    /// v3.1.0 (`T-PS-dual-runahead`, ADR 0032's 2026-10-07 gate: "run-ahead
    /// gives the same output as a run without it") — the cabinet form of
    /// [`runahead_persistent_timeline_matches_plain_run`], at depths 1 and 2.
    /// The persistent cabinet is byte-identical to a plain one after every
    /// cycle, both screens of the visible frame are the plain run's frame `n`
    /// later, and the rewind ring holds persistent frames only.
    #[test]
    fn cabinet_runahead_matches_a_plain_run_on_both_screens() {
        for n in [1u32, 2] {
            let mut ahead = cabinet();
            let mut plain = cabinet();
            ahead.enable_rewind();
            plain.enable_rewind();
            let mut ra = RunAhead::default();
            let mut discard = vec![0.0f32; 8192];
            let mut drain = |d: &mut VsDualSystem| {
                let (main, sub) = d.split_mut();
                let _ = main.drain_audio_into(&mut discard);
                let _ = sub.drain_audio_into(&mut discard);
            };
            for f in 0..20u32 {
                for d in [&mut ahead, &mut plain] {
                    d.set_buttons(0, buttons_for(f));
                    d.run_frame();
                    drain(d);
                }
            }
            for f in 20..50u32 {
                let input = buttons_for(f);
                ahead.set_buttons(0, input);
                ra.run_cabinet_ahead(&mut ahead, n);
                let visible = (
                    ahead.main_framebuffer().to_vec(),
                    ahead.sub_framebuffer().to_vec(),
                );
                drain(&mut ahead);
                ra.finish_cabinet(&mut ahead);

                plain.set_buttons(0, input);
                plain.run_frame();
                drain(&mut plain);
                assert_eq!(
                    ahead.snapshot(),
                    plain.snapshot(),
                    "n={n}: the persistent cabinet diverged from the plain one at {f}"
                );

                // The plain timeline `n` frames on, with the input held.
                let mut probe = cabinet();
                probe.restore(&plain.snapshot()).expect("own snapshot");
                for _ in 0..n {
                    probe.set_buttons(0, input);
                    probe.run_frame();
                }
                assert_eq!(
                    visible.0.as_slice(),
                    probe.main_framebuffer(),
                    "n={n}: the visible main screen at {f} is not the plain run {n} ahead"
                );
                assert_eq!(
                    visible.1.as_slice(),
                    probe.sub_framebuffer(),
                    "n={n}: the visible sub screen at {f} is not the plain run {n} ahead"
                );
                assert_ne!(
                    visible.0.as_slice(),
                    ahead.main_framebuffer(),
                    "the stimulus must tell the visible frame from the persistent one"
                );
            }
            assert_eq!(
                ahead.rewind_len(),
                plain.rewind_len(),
                "n={n}: the ring holds the persistent frames and nothing else"
            );
            assert!(ahead.rewind_capture_enabled(), "capture is back on");
        }
    }

    /// v1.0.0 (UX3 BUG-3) — Game Genie codes are a runtime PRG-read overlay
    /// that lives OUTSIDE the save-state, so the run-ahead snapshot/restore
    /// (`snapshot_core_into` + `restore_quiet`, run every visible frame) must
    /// NOT drop them. Verify the code survives a full run-ahead cycle (it would
    /// be wiped every frame if restore cleared the overlay), so BUG-3 is not a
    /// run-ahead interaction.
    #[test]
    fn runahead_preserves_genie_codes() {
        let bytes = rom("assorted/flowing_palette.nes");
        let mut nes = Nes::from_rom(&bytes).expect("rom parses");
        nes.enable_rewind();
        nes.add_genie_code("SXIOPO").expect("valid 6-char code");
        assert_eq!(nes.genie_codes().count(), 1, "code added");

        let mut ra = RunAhead::default();
        let mut discard = vec![0.0f32; 8192];
        for _ in 0..5u32 {
            ra.run_frame_ahead(&mut nes, 1);
            let _ = nes.drain_audio_into(&mut discard);
            ra.finish(&mut nes);
            // The overlay must survive every snapshot/restore cycle.
            assert_eq!(
                nes.genie_codes().count(),
                1,
                "genie code dropped by a run-ahead snapshot/restore cycle"
            );
        }
    }

    /// Regression: run-ahead must stay byte-identical to a plain run on a game
    /// that toggles rendering MID-FRAME (Wizards & Warriors' sprite-0-hit
    /// status-bar split). That path exercises the per-sprite shifter-halt state,
    /// the 1-dot-delayed rendering gate, and the OAM-row-corruption arming state
    /// — all of which were unserialized before the PPU snapshot v6 tail, so the
    /// per-frame run-ahead snapshot/restore drifted them and corrupted the
    /// playfield + sprites (the desktop W&W bug). Uses a commercial dump staged
    /// under the gitignored `tests/roms/external/`; skips cleanly when absent so
    /// CI (which has no commercial ROMs) still passes. See ADR 0030 / the PPU
    /// snapshot v6 note.
    #[test]
    fn ww_runahead_matches_plain_across_a_mid_frame_split() {
        let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let root = manifest.parent().and_then(|p| p.parent()).unwrap();
        let path = root.join("tests/roms/external/mapper-007-AxROM/Wizards & Warriors.nes");
        let Ok(bytes) = std::fs::read(&path) else {
            eprintln!("skipping: {} absent (no commercial dump)", path.display());
            return;
        };
        let mut ahead = Nes::from_rom(&bytes).expect("rom parses");
        let mut plain = Nes::from_rom(&bytes).expect("rom parses");
        ahead.enable_rewind();
        plain.enable_rewind();
        let mut ra = RunAhead::default();
        let mut discard = vec![0.0f32; 8192];
        // Warm both identically into real gameplay (repeated START past title).
        for f in 0..420u32 {
            let b = if f >= 120 && f % 60 < 2 {
                Buttons::START
            } else {
                Buttons::empty()
            };
            ahead.set_buttons(0, b);
            plain.set_buttons(0, b);
            ahead.run_frame();
            plain.run_frame();
            let _ = ahead.drain_audio_into(&mut discard);
            let _ = plain.drain_audio_into(&mut discard);
        }
        // Run-ahead (N=1) vs plain — the persistent timeline must not drift.
        for f in 420..600u32 {
            ahead.set_buttons(0, Buttons::empty());
            ra.run_frame_ahead(&mut ahead, 1);
            let _ = ahead.drain_audio_into(&mut discard);
            ra.finish(&mut ahead);
            plain.set_buttons(0, Buttons::empty());
            plain.run_frame();
            let _ = plain.drain_audio_into(&mut discard);
            assert_eq!(ahead.cycle(), plain.cycle(), "cycle diverged at f{f}");
            assert_eq!(
                ahead.framebuffer(),
                plain.framebuffer(),
                "run-ahead framebuffer diverged from plain at f{f}"
            );
        }
    }

    /// The pixel a provenance query asks about in the tests below. Screen
    /// centre, matching the inspector panel's own default coordinate.
    const PROBE_X: usize = 128;
    const PROBE_Y: usize = 120;

    /// CONTROL for [`runahead_preserves_pixel_provenance`]: without run-ahead,
    /// a plain `run_frame` leaves a populated provenance record.
    ///
    /// This exists so the sibling test's failure cannot be misread as "the
    /// assertion is wrong" or "this ROM emits nothing". `dot` is the marker
    /// because `Ppu::emit_pixel` stamps it on every emitted pixel as `x + 1`
    /// (so 129 here), while `PixelProvenanceFrame::clear` writes the `Default`
    /// record, whose `dot` is 0 — a value no real record can hold.
    #[test]
    fn plain_run_leaves_pixel_provenance_populated() {
        let bytes = rom("assorted/flowing_palette.nes");
        let mut nes = Nes::from_rom(&bytes).expect("rom parses");
        nes.set_pixel_provenance(true);
        let mut discard = vec![0.0f32; 8192];

        for _ in 0..3u32 {
            nes.run_frame();
            let _ = nes.drain_audio_into(&mut discard);
        }

        let frame = nes
            .pixel_provenance()
            .expect("armed, so the frame is allocated");
        let rec = frame.get(PROBE_X, PROBE_Y).expect("on-screen coordinate");
        assert_ne!(
            rec.dot, 0,
            "control failed: a plain run recorded nothing, so the marker used by \
             `runahead_preserves_pixel_provenance` is not valid"
        );
    }

    /// v2.3.6 workstream 0, defect 1 — run-ahead must not destroy the VISIBLE
    /// frame's provenance record before the UI can read it.
    ///
    /// `finish` rolls back to the persistent frame with `restore_quiet`, and
    /// `Nes::restore_inner` unconditionally clears both provenance stores. That
    /// clear is correct for a user-driven save-state load and for netplay
    /// rollback, and wrong here: run-ahead's rollback is the LAST thing that
    /// happens before the frontend hands the emulator lock to the UI, so the
    /// panel could only ever observe the wiped state. Since run-ahead defaults
    /// to 1, that made the shipped Pixel Provenance inspector render a
    /// complete, confident, entirely empty report for every user.
    ///
    /// The records kept are the visible frame's — one frame ahead of the
    /// restored persistent state, and exactly the frame on screen.
    #[test]
    fn runahead_preserves_pixel_provenance() {
        let bytes = rom("assorted/flowing_palette.nes");
        let mut nes = Nes::from_rom(&bytes).expect("rom parses");
        nes.enable_rewind();
        nes.set_pixel_provenance(true);
        nes.set_write_attribution(true);

        let mut ra = RunAhead::default();
        let mut discard = vec![0.0f32; 8192];

        for _ in 0..3u32 {
            ra.run_frame_ahead(&mut nes, 1);
            // The frontend harvests the visible framebuffer + audio here.
            let _ = nes.drain_audio_into(&mut discard);
            ra.finish(&mut nes);

            // ...and only THEN releases the lock, so this is the first moment
            // the UI could look.
            let frame = nes
                .pixel_provenance()
                .expect("armed, so the frame is allocated");
            let rec = frame.get(PROBE_X, PROBE_Y).expect("on-screen coordinate");
            assert_ne!(
                rec.dot, 0,
                "run-ahead's rollback wiped the visible frame's provenance: the \
                 inspector panel can never see a record"
            );
        }
    }

    /// A frame's worth of mixed cycles, floored well under the NTSC 29,781 so
    /// the assertion is about "a real frame ran" rather than an exact count.
    ///
    /// Deliberately NOT `> 0`: the APU's 8-cycle reset sequence alone produces
    /// eight records, so a non-emptiness check passes on a run that emulated
    /// nothing at all. That is the vacuous-assertion shape this project keeps
    /// paying for.
    const MIN_FRAME_MIXES: usize = 20_000;

    /// CONTROL for [`runahead_preserves_audio_provenance`]: without run-ahead, a
    /// plain run leaves a populated mix trace. If this fails, the run-ahead test
    /// below proves nothing — the store would be empty for a reason unrelated to
    /// the rollback.
    ///
    /// Runs three frames for the same reason the pixel-provenance control does:
    /// a single `run_frame` immediately after `from_rom` can legitimately
    /// advance **zero** cycles, because the PPU starts at a frame boundary.
    /// Writing this with one frame is how I first "disproved" a feature that was
    /// working correctly.
    #[test]
    fn plain_run_leaves_audio_provenance_populated() {
        let bytes = rom("assorted/flowing_palette.nes");
        let mut nes = Nes::from_rom(&bytes).expect("rom parses");
        nes.set_audio_provenance(true);
        let mut discard = vec![0.0f32; 8192];

        for _ in 0..3u32 {
            nes.run_frame();
            let _ = nes.drain_audio_into(&mut discard);
        }

        let trace = nes.mix_trace().expect("armed, so the trace is allocated");
        assert!(
            trace.records().len() >= MIN_FRAME_MIXES,
            "control failed: a plain run recorded {} mixed cycles, so the marker \
             used by `runahead_preserves_audio_provenance` is not valid",
            trace.records().len()
        );
    }

    /// **The test whose absence cost the video side four releases.**
    ///
    /// Pixel Provenance shipped non-functional from v2.3.2 to v2.3.6 because
    /// run-ahead's rollback cleared the store after the visible frame was
    /// produced and before the UI could take the lock. Audio provenance rides
    /// the identical rollback, so it gets the identical test — driving the real
    /// produce path at `run_ahead = 1`, the default, and looking at the first
    /// moment the UI actually could.
    #[test]
    fn runahead_preserves_audio_provenance() {
        let bytes = rom("assorted/flowing_palette.nes");
        let mut nes = Nes::from_rom(&bytes).expect("rom parses");
        nes.enable_rewind();
        nes.set_audio_provenance(true);

        let mut ra = RunAhead::default();
        let mut discard = vec![0.0f32; 8192];

        for frame in 0..3u32 {
            ra.run_frame_ahead(&mut nes, 1);
            // The frontend harvests the visible framebuffer + audio here.
            let _ = nes.drain_audio_into(&mut discard);
            ra.finish(&mut nes);

            // ...and only THEN releases the lock, so this is the first moment
            // the UI could look.
            assert!(
                nes.audio_provenance_armed(),
                "frame {frame}: the rollback disarmed audio provenance"
            );
            let trace = nes.mix_trace().expect("armed, so the trace is allocated");
            assert!(
                trace.records().len() >= MIN_FRAME_MIXES,
                "frame {frame}: run-ahead's rollback wiped the visible frame's mix \
                 trace ({} records) — the inspector panel can never see a record",
                trace.records().len()
            );
        }
    }

    /// Arming must survive the rollback too — a wiped-and-disarmed store would
    /// make the panel say "enable it, then run a frame" forever.
    #[test]
    fn runahead_preserves_the_provenance_arm() {
        let bytes = rom("assorted/flowing_palette.nes");
        let mut nes = Nes::from_rom(&bytes).expect("rom parses");
        nes.enable_rewind();
        nes.set_pixel_provenance(true);
        nes.set_write_attribution(true);

        let mut ra = RunAhead::default();
        let mut discard = vec![0.0f32; 8192];
        ra.run_frame_ahead(&mut nes, 2);
        let _ = nes.drain_audio_into(&mut discard);
        ra.finish(&mut nes);

        assert!(
            nes.pixel_provenance().is_some(),
            "pixel provenance disarmed by the run-ahead rollback"
        );
        assert!(
            nes.write_attribution().is_some(),
            "write attribution disarmed by the run-ahead rollback"
        );
    }

    /// Rewind-ring contents: run-ahead must push exactly one (persistent)
    /// frame per cycle — the hidden + visible frames never land in the
    /// ring, and the rollback must not clear it.
    #[test]
    fn runahead_rewind_ring_holds_persistent_frames_only() {
        let bytes = rom("assorted/flowing_palette.nes");
        let mut nes = Nes::from_rom(&bytes).expect("rom parses");
        nes.enable_rewind();
        let mut ra = RunAhead::default();
        let mut discard = vec![0.0f32; 8192];

        for _ in 0..10u32 {
            ra.run_frame_ahead(&mut nes, 2);
            let _ = nes.drain_audio_into(&mut discard);
            ra.finish(&mut nes);
        }
        // 10 cycles -> exactly 10 ring entries (one per persistent frame).
        assert_eq!(nes.rewind_len(), 10);
    }
}
