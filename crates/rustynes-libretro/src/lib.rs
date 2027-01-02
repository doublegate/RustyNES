//! RustyNES Libretro Core.
//!
//! This crate implements the C ABI boundary for the `rustynes-core` engine, exposing
//! the standard libretro lifecycle hooks (`retro_init`, `retro_load_game`, `retro_run`, etc.)
//! required by RetroArch and other compatible frontends.
//!
//! # Architecture
//!
//! The Libretro wrapper operates as a thin, safe facade over the `Nes` emulator struct.
//! Because the emulator guarantees strict cycle-accuracy (one master clock, every CPU
//! cycle clocked in two halves with the PPU brought up to date at each; ADR 0002 /
//! ADR 0029) and strict determinism, this crate avoids mutating emulation flow.
//!
//! - **Video**: Native 256x240 framebuffers are handed off directly to `VideoContext`.
//!   A Vs. `DualSystem` cabinet (two cross-wired consoles) instead composes its two
//!   256x240 framebuffers into a single 512x240 side-by-side image, presented as a
//!   variable-width frame within the 512-wide `max_width` geometry advertised up front.
//! - **Audio**: Audio is drained per frame and interleaved (left/right) into a pooled
//!   buffer before pushing via `batch_audio_samples`. The accumulator relies on a
//!   pre-allocated array (or sufficient `Vec` capacity) to honor the hot-path allocation bans.
//! - **Input**: The Joypad API is polled each frame and bitmasked into `rustynes_core::Buttons`.
//!   For a `DualSystem` cabinet libretro ports 0/1 drive the MAIN console's P1/P2 and
//!   ports 2/3 drive the SUB console's P1/P2 (matching `VsDualSystem::set_buttons`).
//!   Ports 1 and 2 additionally accept the **NES Zapper** — selected in the frontend's
//!   Controls menu via `RETRO_ENVIRONMENT_SET_CONTROLLER_INFO`, polled through
//!   `RETRO_DEVICE_LIGHTGUN`, and resolved against the CRT beam by
//!   `Nes::set_zapper`. An off-screen or "reload" report is forwarded as a trigger
//!   pull at a guaranteed-dark position, which is how a real Zapper behaves when
//!   pointed away from the television.
//! - **Region & timing**: `retro_get_system_av_info` reports the frame rate of the
//!   cartridge actually loaded — 60.0988 Hz NTSC, 50.0070 Hz PAL/Dendy — derived from
//!   `rustynes_core`'s `FRAME_DURATION_*` rather than transcribed, and
//!   `retro_get_region` reports the matching `RETRO_REGION_*`. The advertised display
//!   aspect is the NES's 8:7 pixel aspect (≈1.219, doubled for a Vs. cabinet's
//!   512-wide present), matching what the desktop frontend applies.
//! - **Save States & Memory Maps**: Direct pointers to WRAM, SRAM, and VRAM are provided
//!   safely by isolating the memory accessors in the core, exposed both via the legacy
//!   `retro_get_memory_data`/`_size` pointer API and the modern
//!   `RETRO_ENVIRONMENT_SET_MEMORY_MAPS` descriptor registration RetroAchievements'
//!   `rcheevos` prefers. Save states serialize statically sized binary blobs natively
//!   through `Nes::snapshot_core_into_slim` (single console; v3.2.0 -- the PPU is
//!   encoded without its 240 KiB framebuffer, which the next `retro_run` repaints
//!   before anything reads it; a full-size state, framebuffer included, is still
//!   accepted) or `VsDualSystem::snapshot_into`
//!   (dual cabinet) — this is also what RetroArch's own generic rollback netplay and
//!   movie/rewind features ride on; RustyNES's bespoke `rustynes-netplay` P2P crate is
//!   intentionally NOT linked into this core, since it would be redundant with (and
//!   conflict with) RetroArch's own equivalent systems.
//! - **FDS**: `.fds` disk images are routed to [`rustynes_core::Nes::from_disk`] (looking
//!   up `disksys.rom` in the frontend's system directory), and multi-side disk swapping is
//!   exposed through libretro's disk-control interface (`on_set_eject_state` et al.).
//!   A disk the game writes to is kept in the frontend's save directory as
//!   `RustyNES/<hash>.fds.sav` and booted in place of the original next time
//!   (`persist_fds_disk`, `restore_fds_disk`).
//! - **Cheats**: Native Game Genie code application via `on_cheat_set`/`on_cheat_reset`,
//!   backed by [`rustynes_core::Nes::add_genie_code`] (excluded from serialized state, so
//!   it never affects save-state/netplay/TAS determinism).
//!
//! # Vs. `DualSystem` present path (v2.1.10 "Web Parity")
//!
//! The core already models the four Vs. `DualSystem` arcade boards (`Emu::Dual`,
//! `rustynes_core::VsDualSystem`). This wrapper detects them at load through
//! [`rustynes_core::Emu::from_rom`] — which OR's the NES 2.0 header Vs. type with the
//! `vs_db` lookup, keyed by the header-excluded ROM identity first and the whole-image
//! hash second (v2.9.8) — and, when a cabinet is loaded, steps BOTH consoles each
//! `retro_run`, composes their framebuffers side-by-side, and presents the 512x240
//! result. The deterministic core is untouched; the dual branch is purely a parallel
//! present/serialize path, exactly mirroring the desktop frontend's `emu.dual` branch.

// We allow `unsafe_code` globally for this crate because it is an FFI boundary
// wrapper (like `rustynes-frontend` and `rustynes-cheevos`). All raw pointers
// originate from or are delivered to the frontend environment.
#![allow(unsafe_code)]
#![allow(clippy::wildcard_imports)]
#![allow(clippy::cast_possible_truncation)]
#![allow(clippy::doc_markdown)]
#![allow(clippy::ptr_as_ptr)]
#![warn(missing_docs)]

use options::STATE_TRAILER_LEN;
use rust_libretro::{
    contexts::*,
    core::{Core, CoreOptions},
    retro_core,
    sys::*,
    types::*,
};
use rustynes_core::rustynes_mappers::Mirroring;
use rustynes_core::{DeviceInput, Emu, Nes, Region, VsDualSystem};
use std::collections::BTreeMap;
use std::ffi::{CStr, CString};

mod notices;
mod options;
mod shared_unit;
mod two_chips;

/// Test-only switch: the next `retro_run` panics inside the frame, so the
/// C-ABI harness can drive a real panic through [`RustyNesLibretro::contained`].
#[cfg(test)]
pub(crate) static INJECT_PANIC_IN_RUN: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// Test-only counter: `retro_serialize` calls whose snapshot outgrew
/// `serialize_buffer`, i.e. reallocated it during gameplay (v2.9.2 audit
/// AUD-17). The C-ABI harness cannot see the core's fields, so
/// `on_serialize` reports the capacity change here.
#[cfg(test)]
pub(crate) static SERIALIZE_BUFFER_GROWTHS: std::sync::atomic::AtomicU32 =
    std::sync::atomic::AtomicU32::new(0);

/// NES native framebuffer width in pixels (one console).
const NES_W: usize = 256;
/// NES native framebuffer height in pixels.
const NES_H: usize = 240;
/// Composed width of a Vs. `DualSystem` side-by-side present (two consoles).
const DUAL_W: usize = NES_W * 2;

/// Frames per second implied by a core frame duration.
///
/// DERIVED from `rustynes_core`'s own constants rather than transcribed. The
/// defect this replaces was a transcribed `60.0988` that no longer had any link
/// to the value it was copied from, so it could not follow the core and did not
/// distinguish regions. A derivation cannot drift.
const fn fps_from(frame: core::time::Duration) -> f64 {
    #[allow(clippy::cast_precision_loss)]
    {
        1_000_000_000.0 / frame.as_nanos() as f64
    }
}

/// 60.0988 Hz — NTSC, and the pre-load default (libretro has no "unknown").
const FPS_NTSC: f64 = fps_from(rustynes_core::FRAME_DURATION_NTSC);

/// 50.0070 Hz — PAL. Dendy shares this frame duration in the core; the regions
/// differ in clock division, not in frames per second.
const FPS_PAL: f64 = fps_from(rustynes_core::FRAME_DURATION_PAL);

/// The NES's pixel aspect ratio: pixels are 8:7, not square.
///
/// Matches what RustyNES's own desktop frontend applies (`crt.rs`: "8:7
/// pixel-aspect / overscan crop"), so the libretro core and the native app agree
/// on how a frame should look. This core previously advertised `aspect_ratio =
/// 0.0`, which tells the frontend to derive one from the pixel dimensions —
/// 256/240 = 1.067, i.e. square pixels, which is not the geometry a NES produces.
const PIXEL_ASPECT: f64 = 8.0 / 7.0;

/// Display aspect ratio for a `width` x `height` present at the NES's 8:7 pixel
/// aspect.
///
/// Derived rather than written out so the two ratios below cannot drift from the
/// framebuffer constants they describe.
const fn dar_for(width: usize, height: usize) -> f64 {
    // The inputs are the fixed framebuffer dimensions (256 / 512 / 240), far
    // inside f64's exact-integer range; the lint is about arbitrary `usize`.
    #[allow(clippy::cast_precision_loss)]
    {
        (width as f64 * PIXEL_ASPECT) / height as f64
    }
}

/// Display aspect for a single console: 256 px at 8:7 over 240 lines ≈ 1.219.
const DAR_SINGLE: f64 = dar_for(NES_W, NES_H);

/// Display aspect for a Vs. `DualSystem` cabinet's 512x240 side-by-side present
/// ≈ 2.438 — two single-console screens, so exactly twice as wide.
const DAR_DUAL: f64 = dar_for(DUAL_W, NES_H);

/// `'static` controller-type tables handed to
/// `RETRO_ENVIRONMENT_SET_CONTROLLER_INFO`.
///
/// These MUST outlive the environment call — see the lifetime note at the call
/// site. The wrapper exists only to satisfy `Sync` for a `static` containing raw
/// pointers.
struct ControllerTables {
    /// Ports 1-2: a pad or the Zapper. Port 2 is where the hardware and
    /// essentially every light-gun game put the Zapper, but nothing forbids
    /// port 1, so both are offered.
    pad_and_gun: [retro_controller_description; 2],
    /// Ports 3-4: pad only. They carry players 3 and 4 when the Four Score
    /// option is on, and a Vs. `DualSystem` cabinet's SUB console (its P1/P2)
    /// otherwise. Neither has a light gun: the Zapper plugs into the console's
    /// own two ports, and a cabinet has none, so offering one here would
    /// advertise hardware that cannot exist.
    pad_only: [retro_controller_description; 1],
}

// SAFETY: every field is either a plain integer or a pointer to a `'static` C
// string literal baked into the binary. The struct is constructed once at
// compile time and never mutated, so concurrent reads observe immutable data and
// the pointers stay valid for the life of the process.
unsafe impl Sync for ControllerTables {}

impl ControllerTables {
    /// The per-port array to hand the frontend, terminated by a zeroed entry.
    ///
    /// Returned by value because RetroArch copies this outer array; only the
    /// `types` pointers it carries need to be `'static`, and they point into
    /// `self`.
    const fn ports(&'static self) -> [retro_controller_info; 5] {
        let gun = retro_controller_info {
            types: self.pad_and_gun.as_ptr(),
            num_types: self.pad_and_gun.len() as std::os::raw::c_uint,
        };
        let pad = retro_controller_info {
            types: self.pad_only.as_ptr(),
            num_types: self.pad_only.len() as std::os::raw::c_uint,
        };
        [
            gun,
            gun,
            pad,
            pad,
            // Terminator: the frontend reads until `types` is null.
            retro_controller_info {
                types: std::ptr::null(),
                num_types: 0,
            },
        ]
    }
}

/// The single `'static` instance of the controller tables.
static CONTROLLER_INFO: ControllerTables = ControllerTables {
    pad_and_gun: [
        retro_controller_description {
            desc: c"NES Controller".as_ptr(),
            id: RETRO_DEVICE_JOYPAD,
        },
        retro_controller_description {
            desc: c"NES Zapper".as_ptr(),
            id: RETRO_DEVICE_LIGHTGUN,
        },
    ],
    pad_only: [retro_controller_description {
        desc: c"NES Controller".as_ptr(),
        id: RETRO_DEVICE_JOYPAD,
    }],
};

/// The eight NES buttons, in the order RetroArch lists them.
const NES_BUTTONS: [(u32, &CStr); 8] = [
    (RETRO_DEVICE_ID_JOYPAD_A, c"NES A Button"),
    (RETRO_DEVICE_ID_JOYPAD_B, c"NES B Button"),
    (RETRO_DEVICE_ID_JOYPAD_SELECT, c"Select"),
    (RETRO_DEVICE_ID_JOYPAD_START, c"Start"),
    (RETRO_DEVICE_ID_JOYPAD_UP, c"D-Pad Up"),
    (RETRO_DEVICE_ID_JOYPAD_DOWN, c"D-Pad Down"),
    (RETRO_DEVICE_ID_JOYPAD_LEFT, c"D-Pad Left"),
    (RETRO_DEVICE_ID_JOYPAD_RIGHT, c"D-Pad Right"),
];

/// Input descriptors for all four ports (players 1-2, and players 3-4 for the
/// Four Score or a Vs. cabinet's second console), then the terminator.
///
/// Two things here are load-bearing, both learned the hard way:
///
/// * **The terminator's `description` is NULL.** libretro.h ends the list at a
///   null description, and RetroArch's handler loops
///   `for (; desc->description; desc++)`. `rust-libretro`'s
///   `input_descriptors!` macro ends its array with `""` instead, a NON-null
///   pointer, so until v2.8.1 RetroArch read past the end of this core's
///   array until it happened on a null (found while adding ports 2-4).
/// * **It is `'static`.** RetroArch keeps the description pointers.
struct InputDescriptors<const N: usize>([retro_input_descriptor; N]);

// SAFETY: plain integers and pointers to `'static` C string literals, built
// once at compile time and never mutated.
unsafe impl<const N: usize> Sync for InputDescriptors<N> {}

/// The standard table: eight buttons on each of four ports.
static INPUT_DESCRIPTORS: InputDescriptors<33> = InputDescriptors(port_descriptors(&[]));

/// The Vs. System panel inputs of a single-console Vs. cartridge (libretro
/// re-audit NL-08; see [`VsPanel`]): RetroPad L on ports 1 and 2 drops a
/// coin in acceptor 1 and 2, and R on port 1 is the service button.
const VS_SINGLE_EXTRAS: [(u32, u32, &CStr); 3] = [
    (0, RETRO_DEVICE_ID_JOYPAD_L, c"Vs. Insert Coin (acceptor 1)"),
    (1, RETRO_DEVICE_ID_JOYPAD_L, c"Vs. Insert Coin (acceptor 2)"),
    (0, RETRO_DEVICE_ID_JOYPAD_R, c"Vs. Service"),
];

/// A Vs. `DualSystem` cabinet's two panels: ports 1-2 are the main
/// console's (as for a single cartridge), ports 3-4 the sub console's.
const VS_DUAL_EXTRAS: [(u32, u32, &CStr); 6] = [
    (
        0,
        RETRO_DEVICE_ID_JOYPAD_L,
        c"Vs. Insert Coin (main, acceptor 1)",
    ),
    (
        1,
        RETRO_DEVICE_ID_JOYPAD_L,
        c"Vs. Insert Coin (main, acceptor 2)",
    ),
    (0, RETRO_DEVICE_ID_JOYPAD_R, c"Vs. Service (main)"),
    (
        2,
        RETRO_DEVICE_ID_JOYPAD_L,
        c"Vs. Insert Coin (sub, acceptor 1)",
    ),
    (
        3,
        RETRO_DEVICE_ID_JOYPAD_L,
        c"Vs. Insert Coin (sub, acceptor 2)",
    ),
    (2, RETRO_DEVICE_ID_JOYPAD_R, c"Vs. Service (sub)"),
];

/// The standard table plus the single-cartridge Vs. panel.
static VS_SINGLE_DESCRIPTORS: InputDescriptors<36> =
    InputDescriptors(port_descriptors(&VS_SINGLE_EXTRAS));

/// The standard table plus both Vs. `DualSystem` panels.
static VS_DUAL_DESCRIPTORS: InputDescriptors<39> =
    InputDescriptors(port_descriptors(&VS_DUAL_EXTRAS));

/// Eight NES buttons on each of four ports, then `extras`, then the
/// null-description terminator. `N` must be `32 + extras.len() + 1`: the
/// `assert!` below makes any other `N` a compile error in the `static`
/// initialisers, so the terminator is always the last entry.
const fn port_descriptors<const N: usize>(
    extras: &[(u32, u32, &'static CStr)],
) -> [retro_input_descriptor; N] {
    let terminator = retro_input_descriptor {
        port: 0,
        device: 0,
        index: 0,
        id: 0,
        description: std::ptr::null(),
    };
    let mut out = [terminator; N];
    let mut port = 0;
    while port < 4 {
        let mut b = 0;
        while b < NES_BUTTONS.len() {
            out[port * NES_BUTTONS.len() + b] = retro_input_descriptor {
                port: port as u32,
                device: RETRO_DEVICE_JOYPAD,
                index: 0,
                id: NES_BUTTONS[b].0,
                description: NES_BUTTONS[b].1.as_ptr(),
            };
            b += 1;
        }
        port += 1;
    }
    let mut e = 0;
    while e < extras.len() {
        out[4 * NES_BUTTONS.len() + e] = retro_input_descriptor {
            port: extras[e].0,
            device: RETRO_DEVICE_JOYPAD,
            index: 0,
            id: extras[e].1,
            description: extras[e].2.as_ptr(),
        };
        e += 1;
    }
    assert!(N == 4 * NES_BUTTONS.len() + extras.len() + 1);
    out
}

/// Named `RETRO_ENVIRONMENT_SET_MEMORY_MAPS` address space for PPU nametable
/// RAM (CIRAM), distinct from the blank/default CPU-bus address space WRAM
/// and SRAM are registered under. See `register_memory_maps`.
const PPU_ADDRSPACE: &CStr = c"PPU";

/// Named address space holding the whole cartridge PRG-RAM buffer, byte `n`
/// at address `n`, when it is larger than the CPU's 8 KiB window (libretro
/// re-audit NL-06; see `memory_descriptors`). libretro.h forbids a name that
/// is another space's name plus hex digits; `S`, `R` and `M` are not hex
/// digits, so it cannot be mistaken for an address in the blank space.
const SRAM_ADDRSPACE: &CStr = c"SRAM";

/// The central libretro core structure for RustyNES.
///
/// This struct holds the underlying cycle-accurate `Nes` emulator instance alongside
/// the operational buffers necessary to interface with libretro's batch APIs. It is
/// statically instantiated via the `retro_core!` macro.
// The flags are independent facts about the libretro session (maps
// registered, poisoned, Four Score option, options declared), each set and
// cleared at its own lifecycle point; folding them into a state enum would
// invent combinations the lifecycle does not have.
#[allow(clippy::struct_excessive_bools)]
pub struct RustyNesLibretro {
    /// The cycle-accurate RustyNES core instance (single-console carts).
    ///
    /// Exists as an `Option` because `retro_init` fires before `retro_load_game`.
    /// Mutually exclusive with [`Self::dual`]: exactly one is `Some` while a ROM is
    /// loaded, matching the desktop frontend's `emu.nes` / `emu.dual` invariant.
    nes: Option<Nes>,

    /// A loaded Vs. `DualSystem` cabinet (two cross-wired consoles), when the ROM
    /// resolves to one of the four dual boards via [`Emu::from_rom`]. Boxed because
    /// `VsDualSystem` owns two full `Nes` instances. Mutually exclusive with
    /// [`Self::nes`]; drives the 512x240 side-by-side present path in `on_run`.
    dual: Option<Box<VsDualSystem>>,

    /// Intermediate buffer for left/right interleaved audio samples.
    ///
    /// Pre-allocated with capacity to hold multiple frames of audio, ensuring
    /// the hot `on_run` loop avoids any heap allocations.
    audio_buffer: Vec<i16>,

    /// Intermediate buffer for raw floating-point audio samples from the core.
    ///
    /// Pre-allocated to avoid heap allocations when draining audio batches.
    audio_float_buffer: Vec<f32>,

    /// The stereo interleave of `audio_float_buffer` for the float callback
    /// (v3.6.0), pre-allocated as `audio_buffer` is.
    audio_stereo_float: Vec<f32>,

    /// The frontend's float sample-batch callback, when it offered one at
    /// `retro_load_game` (`GET_AUDIO_SAMPLE_BATCH_FLOAT`); the core then
    /// sends every sample of the loaded game through it and none through the
    /// `int16_t` callback, as libretro.h requires. Cleared at unload, where
    /// the pointer stops being valid.
    float_audio: Option<AudioSampleBatchFloat>,

    /// Intermediate buffer for the video framebuffer.
    ///
    /// Pre-allocated to hold 256x240 RGBA8 pixels. Used to swap R and B channels
    /// to match the XRGB8888 libretro pixel format.
    video_buffer: Vec<u8>,

    /// Pre-computed save state size (constant for a given ROM and mapper).
    ///
    /// Stored upon ROM loading to satisfy libretro's `get_serialize_size` contract,
    /// guaranteeing the frontend allocates a precisely sized buffer.
    serialize_size: usize,

    /// Pre-allocated buffer for snapshot serialization.
    serialize_buffer: Vec<u8>,

    /// Whether `register_memory_maps` handed the frontend descriptors that
    /// `on_unload_game` must withdraw before the console is dropped.
    memory_maps_registered: bool,

    /// Set when a panic was caught inside an emulation callback; every later
    /// emulation callback is then inert until the game is unloaded. See
    /// [`Self::contained`].
    poisoned: bool,

    /// The frontend's log function (`RETRO_ENVIRONMENT_GET_LOG_INTERFACE`),
    /// fetched in `on_set_environment` and valid until `retro_deinit`. `None`
    /// when the frontend offers none; [`Self::log`] then writes to stderr, as
    /// libretro.h asks of a core without the interface. Before v2.8.0 every
    /// message went to stderr, which a frontend such as `RetroArch` does not
    /// put in its own log (agy, #556).
    log_printf: retro_log_printf_t,

    /// Whether the licence and notices line ([`notices::startup_line`]) has
    /// reached the frontend's log in this init cycle. Set the first time a
    /// log interface is known, not on the first `retro_set_environment`:
    /// a frontend may answer `GET_LOG_INTERFACE` only on a later call.
    notices_logged: bool,

    /// Which libretro device the frontend has assigned to each of the four
    /// ports, as told to us by `retro_set_controller_port_device`.
    ///
    /// Only [`RETRO_DEVICE_LIGHTGUN`] is treated specially; everything else is a
    /// joypad. Tracked per port rather than as a single flag because the Zapper
    /// is a port-2 device in nearly every game that uses it, but nothing in the
    /// hardware requires that, and the Vs. cabinet has four ports.
    port_devices: [u32; 4],

    /// The core options as last read (`on_options_changed`). Among them
    /// `four_score`: whether the Four Score adapter is plugged in, so players
    /// 3 and 4 (libretro ports 2 and 3) reach the game. Off by default, as on
    /// the console, because a game that does not expect the adapter can read
    /// its signature bits.
    options: options::OptionValues,

    /// Whether the core options have been declared (`SET_CORE_OPTIONS_V2`
    /// or `SET_VARIABLES`) since the last `retro_deinit`. Cleared there, so
    /// each init cycle declares them once, from the first
    /// `retro_set_environment` of the cycle (libretro re-audit NL-05; see
    /// [`Self::declare_core_options`]).
    options_declared: bool,

    /// The save file for the loaded FDS disk's in-game saves, or `None` for
    /// a cartridge or a frontend with no save directory (libretro re-audit
    /// NL-03; see [`Self::persist_fds_disk`]).
    fds_save_path: Option<std::path::PathBuf>,

    /// The memory a Datach game shares with the others (v3.8.3); `None` for every other
    /// game, without a save directory, and after its file could not be used.
    shared_unit: Option<shared_unit::SharedUnit>,
    /// What the player has to be told, for the next frame to put on the screen: not every
    /// call has a way to.
    message: Option<String>,
    /// A game was loaded and has not run yet. What its player is told of the ports waits
    /// for the first frame: the frontend sets their saved devices after the load (v3.8.4).
    just_opened: bool,
    /// What the frontend is shown of a board with two RAM chips ([`two_chips`]); `None` for
    /// every other one.
    chips: Option<two_chips::Shown>,

    /// Frames left before a dirty FDS disk is written (see
    /// [`Self::tick_fds_flush`]); 0 while the disk is clean.
    fds_flush_countdown: u32,
    /// What the disk's save file has held since the game was loaded, the present
    /// content last (v3.8.3; [`Self::persist_fds_disk`]). It begins with the disk that
    /// was booted, whether or not there is a file.
    fds_filed: Vec<u64>,
    /// v3.8.4 — digests of disks with a write that was not in the file yet when this
    /// session made a state of them ([`Self::take_restored_disk`]). All of them: one that is
    /// forgotten is a write that is lost, and a game that writes for an hour without a pause,
    /// with a state at every frame, comes to a few megabytes.
    fds_unfiled: std::collections::HashSet<u64>,
    /// A state was loaded since the disk was last compared with its file.
    fds_restored: bool,

    /// The Vs. System coin and service inputs (libretro re-audit NL-08).
    vs_panel: VsPanel,

    /// The DIP-switch setting the game database gave each console at load
    /// (index 0: the cartridge, or a cabinet's main console; 1: its sub
    /// console), which the `rustynes_vs_dip_*` options override switch by
    /// switch (LR-03, [`apply_console_options`]).
    vs_dip_base: [u8; 2],

    /// Whether the loaded single console gets the coherent mid-line copy
    /// correction by default (what `Nes::from_rom` chose from the ROM, v3.6.2;
    /// `false` for a cabinet), which `rustynes_game_corrections` can turn off
    /// and back on ([`apply_console_options`]).
    correction_base: bool,
    /// v3.8.2 (`T-MIRRORING-SETTING-HOSTS`): the mirroring correction the
    /// database gave the single console at load, if any, which it goes back to
    /// when `rustynes_mirroring` is taken off again.
    mirroring_base: Option<Mirroring>,

    /// Whether the input descriptors currently name the Vs. panel, so
    /// unloading (or loading a non-Vs. game) sends the standard table back.
    vs_descriptors: bool,

    /// Active Game Genie codes, keyed by the frontend's per-slot cheat index
    /// (`on_cheat_set`'s `index`). Deliberately NOT part of save-state /
    /// serialized state, matching `Nes::add_genie_code`'s own contract, so
    /// cheats never affect the deterministic core or netplay/TAS replay.
    genie_cheats: BTreeMap<u32, String>,
}

impl Default for RustyNesLibretro {
    fn default() -> Self {
        Self {
            nes: None,
            dual: None,
            // `audio_float_buffer` holds up to 4096 MONO samples (drained per
            // frame — comfortably ~85ms at 48kHz, well beyond the 16.6ms 60Hz
            // frame); `audio_buffer` holds the STEREO interleave of those, so it
            // needs 2x the capacity to stay allocation-free on the hot path.
            audio_buffer: Vec::with_capacity(4096 * 2),
            audio_float_buffer: Vec::with_capacity(4096),
            audio_stereo_float: Vec::with_capacity(4096 * 2),
            float_audio: None,
            // Sized for the widest present (512x240 Vs. DualSystem side-by-side)
            // so the hot path never reallocates even in dual mode.
            video_buffer: Vec::with_capacity(DUAL_W * NES_H * 4),
            serialize_size: 0,
            serialize_buffer: Vec::new(),
            memory_maps_registered: false,
            poisoned: false,
            log_printf: None,
            notices_logged: false,
            // Every port starts as a joypad, which is what the frontend assumes
            // until it says otherwise via `retro_set_controller_port_device`.
            port_devices: [RETRO_DEVICE_JOYPAD; 4],
            options: options::OptionValues::STOCK,
            options_declared: false,
            fds_save_path: None,
            shared_unit: None,
            message: None,
            just_opened: false,
            chips: None,
            fds_flush_countdown: 0,
            fds_filed: Vec::new(),
            fds_unfiled: std::collections::HashSet::new(),
            fds_restored: false,
            vs_panel: VsPanel::new(),
            vs_dip_base: [0; 2],
            correction_base: false,
            mirroring_base: None,
            vs_descriptors: false,
            genie_cheats: BTreeMap::new(),
        }
    }
}

impl CoreOptions for RustyNesLibretro {
    /// Deliberately empty: the options are declared by
    /// `RustyNesLibretro::declare_core_options` (private, so not linked) from
    /// `on_set_environment`.
    ///
    /// `rust-libretro` calls this hook only on the FIRST
    /// `retro_set_environment` the process ever sees, and its instance is
    /// never reset (libretro audit L-1.4), so a frontend that keeps the
    /// library loaded across `retro_deinit` + `retro_init` got no
    /// `SET_VARIABLES` the second time (libretro re-audit NL-05). Declaring
    /// here as well would declare twice on the first call.
    fn set_core_options(&self, _ctx: &SetEnvironmentContext) -> bool {
        true
    }
}

#[repr(C)]
struct RetroGameInfoExt {
    full_path: *const std::os::raw::c_char,
    archive_path: *const std::os::raw::c_char,
    archive_file: *const std::os::raw::c_char,
    dir: *const std::os::raw::c_char,
    name: *const std::os::raw::c_char,
    ext: *const std::os::raw::c_char,
    meta_data: *const std::os::raw::c_char,
    data: *const std::os::raw::c_void,
    size: usize,
    file_in_archive: bool,
    persistent_data: bool,
}

/// Read a libretro lightgun port: the gun the player holds on `port`. Which gun it is on
/// this console, and where it is plugged in, is the core's to say (v3.8.4,
/// [`Nes::hold_devices`]).
///
/// The Zapper reports two things on its port: a trigger, and whether its
/// photodiode currently sees light. RustyNES models the photodiode properly
/// against the CRT beam (`Nes::set_zapper` takes screen coordinates and resolves
/// brightness at the position the beam is painting), which is why this hands over
/// coordinates rather than a pre-computed hit.
///
/// libretro reports lightgun position in the normalized `[-0x8000, 0x7fff]`
/// space of the *viewport*, plus an `IS_OFFSCREEN` flag. Off-screen shots are the
/// interesting case and are handled deliberately: a real Zapper pointed away from
/// the television sees no light, which is exactly how the "shoot off-screen to
/// reload / miss" behaviour games rely on works. So an off-screen report is
/// forwarded as a trigger pull at a position guaranteed to be dark, rather than
/// being dropped.
fn poll_zapper(ctx: &mut RunContext, port: u32) -> DeviceInput {
    let read = |id: u32| ctx.get_input_state(port, RETRO_DEVICE_LIGHTGUN, 0, id);

    let aimed = |x, y, trigger| DeviceInput::Zapper { x, y, trigger };
    let trigger = read(RETRO_DEVICE_ID_LIGHTGUN_TRIGGER) != 0;
    let offscreen = read(RETRO_DEVICE_ID_LIGHTGUN_IS_OFFSCREEN) != 0;

    // `RELOAD` is libretro's explicit "point away and pull" control, which maps
    // onto the same physical act as an off-screen shot.
    let reload = read(RETRO_DEVICE_ID_LIGHTGUN_RELOAD) != 0;

    if offscreen || reload {
        // `set_zapper` only STORES the aim point — it does no clamping and
        // computes no brightness. Light detection happens later, when the port is
        // read during emulation and the photodiode is resolved against what the
        // beam is painting. A coordinate outside the 256x240 active area is
        // therefore never over a lit pixel, which is the honest encoding of "the
        // lens is not pointed at the screen" (and is pinned by the core's
        // `zapper_off_screen_never_sees_light` test).
        return aimed(u16::MAX, u16::MAX, trigger || reload);
    }

    // Map the normalized viewport coordinate onto the 256x240 active area.
    // libretro's range is [-0x8000, 0x7fff] across the full viewport.
    // `span` is a u16 so both conversions below are lossless `f32::from`, with no
    // precision-losing cast to justify.
    let to_pixel = |v: i16, span: u16| -> u16 {
        let normalized = (f32::from(v) + 32_768.0) / 65_536.0;
        let scaled = (normalized * f32::from(span)).clamp(0.0, f32::from(span - 1));
        #[allow(clippy::cast_sign_loss)]
        {
            // Clamped to [0, span-1] immediately above, so the truncation is
            // exact and the value is non-negative.
            scaled as u16
        }
    };

    let x = to_pixel(read(RETRO_DEVICE_ID_LIGHTGUN_SCREEN_X), NES_W as u16);
    let y = to_pixel(read(RETRO_DEVICE_ID_LIGHTGUN_SCREEN_Y), NES_H as u16);
    aimed(x, y, trigger)
}

/// Translate a libretro joypad snapshot for `port` into RustyNES `Buttons`.
///
/// Factored out of `on_run` so both the single-console and Vs. `DualSystem` present
/// paths share one mapping (ports 0/1 → main P1/P2, ports 2/3 → sub P1/P2 in dual).
///
/// One `input_state` call per port: the joypad is read as a bitmask
/// (`RETRO_DEVICE_ID_JOYPAD_MASK`), which `rust-libretro` falls back from to
/// sixteen per-button reads only when the frontend cannot report bitmasks.
/// Until v2.8.1 it was always the sixteen (libretro audit §2.5).
fn joypad_to_buttons(ctx: &mut RunContext, port: u32) -> rustynes_core::Buttons {
    nes_buttons(read_joypad(ctx, port))
}

/// The whole RetroPad on `port`, in one `input_state` call (see
/// [`joypad_to_buttons`]). The Vs. System panel reads L and R from it too, so
/// a Vs. cartridge costs no extra frontend call.
fn read_joypad(ctx: &mut RunContext, port: u32) -> JoypadState {
    // SAFETY: `get_joypad_bitmask` is `unsafe` only because `rust-libretro`
    // marks every "unstable" environment command that way. Its body calls the
    // frontend's `input_state` callback, which `ctx` holds valid for the
    // duration of `on_run`, exactly as the safe `get_joypad_state` does, and
    // falls back to that function when the frontend reports no bitmask support.
    unsafe { ctx.get_joypad_bitmask(port, 0) }
}

/// The NES pad buttons in a RetroPad state.
fn nes_buttons(jp: JoypadState) -> rustynes_core::Buttons {
    let mut bt = rustynes_core::Buttons::empty();
    if jp.contains(JoypadState::A) {
        bt |= rustynes_core::Buttons::A;
    }
    if jp.contains(JoypadState::B) {
        bt |= rustynes_core::Buttons::B;
    }
    if jp.contains(JoypadState::SELECT) {
        bt |= rustynes_core::Buttons::SELECT;
    }
    if jp.contains(JoypadState::START) {
        bt |= rustynes_core::Buttons::START;
    }
    if jp.contains(JoypadState::UP) {
        bt |= rustynes_core::Buttons::UP;
    }
    if jp.contains(JoypadState::DOWN) {
        bt |= rustynes_core::Buttons::DOWN;
    }
    if jp.contains(JoypadState::LEFT) {
        bt |= rustynes_core::Buttons::LEFT;
    }
    if jp.contains(JoypadState::RIGHT) {
        bt |= rustynes_core::Buttons::RIGHT;
    }
    bt
}

/// Frames a Vs. System coin stays latched after RetroPad L is pressed: the
/// desktop frontend's `VS_COIN_HOLD_FRAMES`. The core documents the real
/// coin switch as closing for 40-70 ms (`Nes::insert_coin`); three frames is
/// 50 ms at 60 Hz.
const VS_COIN_HOLD_FRAMES: u8 = 3;

/// What one frame of the Vs. System panel does (libretro re-audit NL-08).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct VsPanelFrame {
    /// The coin acceptors latched for this frame, as a bitmask: for a single
    /// cartridge bits 0-1, for a `DualSystem` cabinet bits 0-1 main and 2-3
    /// sub (`VsDualSystem::insert_coin`). A LEVEL, applied whole every frame
    /// (clear, then latch these), so what the game sees on a frame depends
    /// only on the panel's record and the console's frame number -- never on
    /// what an earlier `retro_run` left in the latch (v2.9.9 re-audit NL-13).
    coins: u8,
    /// The service button of panel 0 (main) and 1 (a cabinet's sub).
    service: [bool; 2],
}

/// The latest coin press: the acceptors its pulse latches and the console
/// frame the pulse started on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct VsCoin {
    /// The console frame number ([`Nes::frame`]) on which the latest press
    /// latched a coin.
    start: u64,
    /// The acceptors latched (bit `n` = acceptor `n`).
    acceptors: u8,
}

/// The Vs. System coin and service inputs, on the RetroPad (libretro
/// re-audit NL-08).
///
/// The core models the coin acceptors and the service button
/// (`Nes::insert_coin` / `clear_coin` / `set_vs_service`, read back through
/// `$4016`), and the desktop binds them to keys, but until v2.9.0 no libretro
/// input reached them, so a Vs. game waiting for a credit could not be given
/// one. The mapping, named in the input descriptors while a Vs. cartridge is
/// loaded (`VS_SINGLE_EXTRAS` / `VS_DUAL_EXTRAS`):
///
/// * **L** on port `n` drops a coin in acceptor `n` (ports 1-2: the main
///   console's acceptors 1-2; ports 3-4: a cabinet's sub console's). L is
///   free on a NES pad, and one button per player keeps each player's coin
///   on their own controller.
/// * **R** on port 1 (and port 3 for a cabinet's sub console) holds the
///   service button while held.
///
/// A coin is a pulse, not a level: pressing L latches it for
/// [`VS_COIN_HOLD_FRAMES`] frames however long L is held, as the desktop
/// does, because a coin switch that stayed closed is not something a game
/// counts as coins.
///
/// # The pulse is timed in EMULATED frames (v2.9.9 re-audit NL-13)
///
/// Until v2.9.9 the pulse was a countdown decremented once per `retro_run`.
/// Run-ahead, preemptive frames, rewind and netplay rollback call `retro_run`
/// more than once per presented frame, with `retro_unserialize` in between,
/// and the coin latch is host input that a save state does not carry
/// (`snapshot_schema_audit`), so the pulse shrank with the run-ahead setting
/// -- 3 frames at run-ahead 0, 2 at 1, 1 (17 ms, under the switch's 40-70 ms)
/// at 2 -- and a rollback across the press lost the coin from the replayed
/// timeline. The pulse is now recorded against the console's own frame
/// counter, which is part of the state and so rewinds with every restore:
///
/// * a press latches its acceptor and records the frame it happened on;
/// * every frame, the latch is set to the record's acceptors while the frame
///   number is inside `start .. start + VS_COIN_HOLD_FRAMES`, and cleared
///   outside it (the record itself is kept; see [`VsPanel::latched`]);
/// * a frame number BEFORE the record's start means the frontend restored a
///   state from before the press: the record is dropped and the edge
///   detector forgets which buttons were down, so the replayed press is seen
///   again on the frame it happens;
/// * so does a frame number EQUAL to the start when it does not advance past
///   the last frame stepped (a restore to the start of the press's own
///   frame): the replay of that frame decides afresh whether L is pressed.
///   Telling that restore from the press's own frame needs the last frame
///   stepped, since both see `frame == start` (#583 review).
#[derive(Clone, Copy, Debug, Default)]
struct VsPanel {
    /// Whether L was down on each port at the previous `retro_run` (edge
    /// detection).
    coin_down: [bool; 4],
    /// The latest coin press, if any since the game loaded (or since a restore
    /// to a frame before it).
    coin: Option<VsCoin>,
    /// The console frame the previous `step` ran, or `None` before the first.
    /// A frame number not past it means the frontend restored a state.
    last_frame: Option<u64>,
}

impl VsPanel {
    /// An idle panel: no button down, no coin in flight.
    const fn new() -> Self {
        Self {
            coin_down: [false; 4],
            coin: None,
            last_frame: None,
        }
    }

    /// The acceptors latched on console frame `frame`: the record's while
    /// `frame` is inside its pulse, none otherwise.
    ///
    /// The record is deliberately KEPT once its pulse is over rather than
    /// dropped: run-ahead runs frames past the pulse's end and then restores
    /// to inside it, and a record dropped on that speculative frame would
    /// cut the pulse short exactly as the call-counted countdown did.
    fn latched(&self, frame: u64) -> u8 {
        match self.coin {
            Some(coin) if frame.wrapping_sub(coin.start) < u64::from(VS_COIN_HOLD_FRAMES) => {
                coin.acceptors
            }
            _ => 0,
        }
    }

    /// Advance one frame given the four RetroPads; `ports` is how many of
    /// them carry a Vs. panel (2 for a single cartridge, 4 for a cabinet).
    /// `frame` is the console's frame number ([`Nes::frame`], the main
    /// console's for a cabinet) BEFORE this frame runs.
    fn step(&mut self, pads: [JoypadState; 4], ports: usize, frame: u64) -> VsPanelFrame {
        let restored = self.last_frame.is_some_and(|last| frame <= last);
        self.last_frame = Some(frame);
        if self
            .coin
            .is_some_and(|coin| frame < coin.start || (restored && frame == coin.start))
        {
            // Restored to before the press, or to the start of its frame:
            // forget it, and the buttons' previous state with it, so the
            // replay sees the press again only if it presses again.
            self.coin = None;
            self.coin_down = [false; 4];
        }
        for (port, pad) in pads.iter().enumerate().take(ports) {
            let down = pad.contains(JoypadState::L);
            if down && !self.coin_down[port] {
                // A new coin restarts the pulse and keeps any acceptor
                // already latched, as the desktop does.
                let acceptors = self.latched(frame) | (1 << port);
                self.coin = Some(VsCoin {
                    start: frame,
                    acceptors,
                });
            }
            self.coin_down[port] = down;
        }
        VsPanelFrame {
            coins: self.latched(frame),
            service: [
                pads[0].contains(JoypadState::R),
                ports > 2 && pads[2].contains(JoypadState::R),
            ],
        }
    }

    /// Apply a frame to a single Vs. console (acceptors 0-1, service 0).
    const fn apply_single(frame: VsPanelFrame, nes: &mut Nes) {
        nes.clear_coin();
        if frame.coins & 0b01 != 0 {
            nes.insert_coin(0);
        }
        if frame.coins & 0b10 != 0 {
            nes.insert_coin(1);
        }
        nes.set_vs_service(frame.service[0]);
    }

    /// Apply a frame to a Vs. `DualSystem` cabinet (acceptors 0-3,
    /// service panels 0-1).
    fn apply_dual(frame: VsPanelFrame, dual: &mut VsDualSystem) {
        dual.clear_coin();
        for acceptor in 0..4 {
            if frame.coins & (1 << acceptor) != 0 {
                dual.insert_coin(acceptor);
            }
        }
        dual.set_vs_service(0, frame.service[0]);
        dual.set_vs_service(1, frame.service[1]);
    }
}

/// v3.8.4 — what the player of a Vs. System game is told when it opens: that its copy
/// protection is missing, and that it is played with a light gun, when no port is one. A
/// core cannot choose the device of a port, only offer it. `guns` is `None` for a cabinet of
/// two consoles, which has no gun here, whatever the ports are.
fn vs_notice(nes: &Nes, guns: Option<[bool; 4]>) -> Option<String> {
    let gun = match guns {
        _ if !nes.wants_vs_zapper() => None,
        None => Some(
            "This game is played with the light gun, which RustyNES does not have for a \
             cabinet with two consoles.",
        ),
        Some([false, false, ..]) => Some(
            "This game is played with the light gun: choose NES Zapper for port 1 or 2 under \
             Controls. A pad on either port has the buttons.",
        ),
        Some(_) => None,
    };
    match (nes.vs_protection_notice(), gun) {
        (Some(a), Some(b)) => Some(format!("{a} {b}")),
        (a, b) => a.or(b).map(str::to_owned),
    }
}

/// Apply the Vs. System per-game database to a freshly loaded console
/// (libretro re-audit NL-08), as the desktop's `apply_vs_db` does.
///
/// iNES 1.0 Vs. dumps carry no PPU type, so the parser gives every one the
/// 2C03 palette; many Vs. games used a 2C04 whose colour table differs, and
/// [`rustynes_core::vs_db`] supplies the right one (matched on the
/// header-excluded ROM identity first, then the whole-image hash, since
/// v2.9.8). Before
/// v2.9.0 the libretro core loaded through `Emu::from_rom` alone, which uses
/// the database only to recognise a `DualSystem` cabinet, so every Vs. dump
/// in the database rendered in the wrong colours (7 of 7 local dumps
/// measured by the re-audit). The database's factory DIP-switch setting is
/// applied too; the desktop lets a config file override it, and since v3.6.0
/// (LR-03) the `rustynes_vs_dip_*` core options override it here, switch by
/// switch, through [`apply_console_options`].
///
/// Both setters are no-ops on a cartridge that is not a Vs. System, and the
/// palette changes only the colour table the PPU emits through, never game
/// logic.
fn apply_vs_database(nes: &mut Nes) {
    apply_vs_entry(nes, rustynes_core::vs_db::lookup(nes));
}

/// Build a cartridge console from `rom`, with the game database's load-time
/// corrections applied (v2.9.8).
///
/// The correction path is the one every platform calls:
/// `rustynes_gamedb::correct_rom` rewrites the header in place before the core
/// parses it (mapper, submapper, region; the NES 2.0 guard; the PAL / Dendy
/// promotion of an iNES 1.0 image), and `rustynes_gamedb::correct_console`
/// applies a hardwired-mirroring override to the built console. Before v2.9.8
/// this core called `Emu::from_rom` on the frontend's bytes as they came, so
/// none of those corrections reached RetroArch. A Vs. `DualSystem` cabinet
/// gets both stages, the mirroring correction on each of its two consoles, as
/// on the desktop and the mobile bridge. The database is the vendored table; the desktop's user
/// overlay is never configured here.
///
/// The bytes are corrected in place because they are the frontend's copy
/// already (`load_game` takes an owned `Vec`). RetroAchievements hashes the
/// content RetroArch read from disk, not these bytes, and its NES hash leaves
/// the header out anyway; the identity the core reports for its own saves
/// (`Nes::rom_sha256`) excludes the header too, so no correction renames one.
///
/// An MMC5 with a battery saves all of its RAM here if the header that came with it does not
/// say how much there is ([`save_all_ram`]).
fn build_cartridge(rom: &mut [u8]) -> Result<Emu, rustynes_core::rustynes_mappers::RomError> {
    // Asked before the correction, which may write the header as NES 2.0.
    let ines1 = rom.starts_with(b"NES\x1A") && rom.get(7).is_some_and(|b| b & 0x0C != 0x08);
    let crc = rustynes_gamedb::correct_rom(rom);
    let mut emu = Emu::from_rom(rom)?;
    if let Some(crc) = crc {
        match &mut emu {
            Emu::Single(nes) => {
                rustynes_gamedb::correct_console(nes, crc);
            }
            Emu::Dual(dual) => {
                rustynes_gamedb::correct_console(dual.main_mut(), crc);
                rustynes_gamedb::correct_console(dual.sub_mut(), crc);
            }
        }
    }
    if let Emu::Single(nes) = &mut emu
        && ines1
    {
        save_all_ram(nes);
    }
    Ok(emu)
}

/// Make `nes` save all 64 KiB of an MMC5's RAM from the start, where its header is iNES 1.0 and
/// so does not say how much there is (v3.8.4). Every other board is left as it is.
///
/// The other hosts read the save file, and its length tells them (`docs/mappers.md`). A frontend
/// copies a `.srm` into the room it is shown, as much as fits, and never says how long the file
/// was. With 8 KiB of room the 64 KiB of this project's `MiSTer` core lost seven banks. With 64
/// every file arrives whole, a shorter one with zeros behind it, which is what the RAM holds when
/// it is switched on; and the size is the same whenever it is asked for.
fn save_all_ram(nes: &mut Nes) {
    const ALL: usize = 0x1_0000;
    if nes.has_battery() && nes.save_data().len() < ALL && nes.accepts_save_len(ALL) {
        let taken = nes.load_save_data(&vec![0; ALL]);
        debug_assert!(taken, "a length it accepts");
    }
}

/// How much a state can grow by what the game saves (v3.8.4): the whole chip of a board that
/// writes its own PRG flash, and 0 for every other one.
///
/// Such a board's state has the 4 KiB sectors that differ from the image, and none do when the
/// game is loaded. Until v3.8.4 there was no room for any, so once the game had saved, or its
/// `.srm` had been loaded, no state could be made: no save state, rewind or run-ahead.
///
/// These boards, mappers 30, 111 and 595, are the ones that keep count of changes to their save
/// ([`Nes::is_save_data_dirty`]), because it is as large as the chip.
/// `abi_tests::the_state_of_every_board_fits_whatever_was_written` finds one that does not.
fn flash_room(nes: &Nes) -> usize {
    match nes.is_save_data_dirty() {
        Some(_) => nes.save_data().len(),
        None => 0,
    }
}

/// The database step of [`apply_vs_database`], split out so a test can hand
/// it an entry without a commercial dump.
const fn apply_vs_entry(nes: &mut Nes, entry: Option<rustynes_core::vs_db::VsDbEntry>) {
    if let Some(entry) = entry {
        nes.set_vs_ppu_type(entry.vs_ppu_type);
        nes.set_vs_dip(entry.vs_dip);
    }
}

/// `RETRO_ENVIRONMENT_GET_AUDIO_SAMPLE_BATCH_FLOAT`: the frontend offers a
/// float sample-batch callback in place of the `int16_t` one (v3.6.0).
///
/// Not in the vendored `libretro.h` (`vendor/rust-libretro-sys`, the
/// 2020-era header `rust-libretro-sys` 0.3.2 ships), so the command number
/// and the two types below are transcribed from upstream's header:
/// `libretro-common/include/libretro.h` in `libretro/RetroArch`, added by
/// commit `28f4c9c6a361` ("audio: add RETRO_ENVIRONMENT_GET_AUDIO_SAMPLE_BATCH_FLOAT
/// float output negotiation", 2026-06-29), read at `master` on 2026-10-23.
/// That header is MIT-licensed ("Copyright (C) 2010-2024 The RetroArch
/// team"), as is the vendored one; these are interface definitions a core
/// must match, written here as Rust declarations, and credited in `NOTICE`
/// and `docs/originality-and-provenance.md` section 5.
/// The command is in the experimental range (`RETRO_ENVIRONMENT_EXPERIMENTAL`
/// set), and no RetroArch release offers it yet (1.22.2, 2025-11, predates
/// it), so on every frontend in use today the query returns `false` and the
/// `int16_t` path runs unchanged.
/// (`85 | RETRO_ENVIRONMENT_EXPERIMENTAL` in the header; 85 is `0x55`.)
const RETRO_ENVIRONMENT_GET_AUDIO_SAMPLE_BATCH_FLOAT: u32 = 0x55 | RETRO_ENVIRONMENT_EXPERIMENTAL;

/// `retro_audio_sample_batch_float_t`: interleaved stereo `float` frames,
/// normalised to `[-1.0, 1.0]`; returns the frames processed, as
/// `retro_audio_sample_batch_t` does.
type AudioSampleBatchFloat = unsafe extern "C" fn(data: *const f32, frames: usize) -> usize;

/// `struct retro_audio_sample_float_callback`: the frontend sets `batch`.
#[repr(C)]
struct AudioSampleFloatCallback {
    batch: Option<AudioSampleBatchFloat>,
}

/// Ask the frontend for its float sample-batch callback. `None` when it
/// does not recognise the command (every released frontend today), refuses
/// it, or answers `true` without setting the pointer.
///
/// libretro.h: negotiate once, during `retro_load_game`, and commit to one
/// format for the loaded game; the pointer is valid until
/// `retro_unload_game`.
///
/// # Safety
///
/// `cb` must be the frontend's environment callback, valid for the call.
unsafe fn negotiate_float_audio(cb: retro_environment_t) -> Option<AudioSampleBatchFloat> {
    let cb = cb?;
    let mut answer = AudioSampleFloatCallback { batch: None };
    // SAFETY: the caller guarantees `cb`; `answer` is a live, writable
    // `struct retro_audio_sample_float_callback` for the duration of the
    // call, which is all the command's `data` contract asks.
    let offered = unsafe {
        cb(
            RETRO_ENVIRONMENT_GET_AUDIO_SAMPLE_BATCH_FLOAT,
            std::ptr::addr_of_mut!(answer).cast::<std::os::raw::c_void>(),
        )
    };
    if offered { answer.batch } else { None }
}

/// One mixer sample for the float callback: the same full scale as
/// [`sample_to_i16`] (`1.0`), clamped to the `[-1.0, 1.0]` libretro.h
/// requires, and `0.0` for a NaN, which the `i16` cast also gives.
#[inline]
const fn sample_to_f32(sample: f32) -> f32 {
    if sample.is_nan() {
        0.0
    } else {
        sample.clamp(-1.0, 1.0)
    }
}

/// Convert one mixer sample to the frontend's `i16`, with `1.0` at full scale.
///
/// The mixer's output is bipolar and DC-blocked. Measured over 900 frames of
/// the bbbradsmith `db_*` ROMs (v2.8.1): the 2A03 alone spans about
/// `-0.385..0.223`, and a Namco 163 channel reaches `+/-0.870`. Until v2.8.1
/// this scaled by `65535`, putting full scale at `0.5` on the premise that the
/// output stays inside `[-0.5, 0.5]`; that holds for the 2A03 and not for
/// expansion audio, so `db_n163` hard-clipped 14,017 samples here while the
/// desktop frontend, which hands the same `f32`s to the audio device, played
/// them clean. Full scale at `1.0` is the desktop's scale: nothing measured
/// clips, and the libretro core is about 6 dB quieter than before.
#[inline]
fn sample_to_i16(sample: f32) -> i16 {
    // The clamp keeps a stray out-of-range sample (or a NaN, which `as`
    // maps to 0) from wrapping; it is saturation, not normal operation.
    (sample * 32767.0).clamp(-32768.0, 32767.0) as i16
}

/// Hold one console to the core options that change what it does (v3.6.0):
/// the CPU overclock and the sprite limit (`T-LIBRETRO-EMU-OPTIONS`, the
/// desktop's v3.1.0 options) and the Vs. DIP switches (LR-03).
///
/// Each setting is compared first and set only when it differs, so calling
/// this every frame costs a few comparisons, and a console at the defaults
/// is never written to: the default build's output is byte-identical to a
/// core without the options. The desktop applies the overclock and the
/// sprite limit the same way, every frame (`EmuCore::produce_frame`).
/// `dip_base` is the DIP-switch setting the game database gave this console
/// at load ([`apply_vs_database`]; 0 for a Vs. game it does not list); the
/// `rustynes_vs_dip_*` options replace the switches they force. The bank is
/// written only on a Vs. System console, the only kind that reads it.
///
/// `correction_base` is whether the console got the per-game coherent
/// mid-line copy correction at load (v3.6.2); `rustynes_game_corrections =
/// disabled` turns it off, and back to `enabled` restores it.
///
/// `mirroring_base` is the database's mirroring correction from load (v3.8.2).
/// `rustynes_mirroring = four_screens` replaces it with four screens on any
/// board that takes them, by the rule every host shares
/// (`rustynes_gamedb::takes_four_screens`, ADR 0031), and back to `cartridge`
/// restores it. A Vs. System cabinet has four screens already, and a board with
/// nametables of its own has nothing to give: both are left alone.
fn apply_console_options(
    nes: &mut Nes,
    options: options::OptionValues,
    dip_base: u8,
    correction_base: bool,
    mirroring_base: Option<Mirroring>,
) {
    if nes.cpu_overclock() != options.cpu_overclock {
        nes.set_cpu_overclock(options.cpu_overclock);
    }
    if nes.sprite_limit_disabled() != options.sprite_limit_disabled {
        nes.set_sprite_limit_disabled(options.sprite_limit_disabled);
    }
    let correction = correction_base && !options.game_corrections_off;
    if nes.coherent_midline_copy() != correction {
        nes.set_coherent_midline_copy(correction);
    }
    let decay = options.open_bus_decay_cycles();
    if nes.open_bus_decay_cycles() != decay {
        nes.set_open_bus_decay_cycles(decay);
    }
    if nes.dmc_unexpected_reload() != options.dmc_unexpected_reload {
        nes.set_dmc_unexpected_reload(options.dmc_unexpected_reload);
    }
    if nes.mmc5_revision() != options.mmc5_revision() {
        nes.set_mmc5_revision(options.mmc5_revision());
    }
    // On a board that takes none the wish is not one: compared with every frame, it
    // would never be met (review on #838).
    let wanted = if options.four_screens && rustynes_gamedb::takes_four_screens(nes) {
        Some(Mirroring::FourScreen)
    } else {
        mirroring_base
    };
    if nes.mirroring_override() != wanted {
        nes.set_mirroring_override(wanted);
    }
    if nes.is_vs_system() {
        let dip = options.dip_for(dip_base);
        if nes.vs_dip() != dip {
            nes.set_vs_dip(dip);
        }
    }
}

/// [`apply_console_options`] for both consoles of a Vs. `DualSystem`
/// cabinet, each against its own database setting (`dip_base[0]` main,
/// `[1]` sub): the two sides of a real cabinet have a bank each.
fn apply_cabinet_options(
    dual: &mut VsDualSystem,
    options: options::OptionValues,
    dip_base: [u8; 2],
) {
    apply_console_options(dual.main_mut(), options, dip_base[0], false, None);
    apply_console_options(dual.sub_mut(), options, dip_base[1], false, None);
}

/// Restore `state` into `nes` under the CPU overclock `overclock`, the
/// per-game correction setting `correction` and the MMC5 die `mmc5` (all from
/// the state's record), or under the running ones when the state has none.
///
/// The multiplier goes in first because the restore keeps the state's
/// position in the overclocked cycle pattern only under a multiplier that
/// could have produced it. The correction goes in first for the same kind of
/// reason (v3.6.2, review round 8 on #640): the PPU's restore keeps a copy
/// the coherent mid-line copy correction is holding only while the
/// correction is on, and lands it at once otherwise, so restoring under the
/// menu's setting and applying the state's afterwards would replay that
/// frame differently from the run that saved it. So does the MMC5 die (v3.8.0):
/// restoring onto the letterless chip drops a running MMC5A timer. When any
/// changes and the
/// restore is refused, all are put back from a backup of the running
/// machine, taken only in that case (a different setting is a user's load,
/// not run-ahead's per-frame restore, so the copy is not on a hot path).
fn restore_console(
    nes: &mut Nes,
    state: &[u8],
    overclock: Option<u8>,
    correction: Option<bool>,
    mmc5: Option<rustynes_core::rustynes_mappers::Mmc5Revision>,
) -> Result<(), rustynes_core::save_state::SnapshotError> {
    let running = nes.cpu_overclock();
    let running_correction = nes.coherent_midline_copy();
    let k = overclock.filter(|&k| k != running);
    let running_mmc5 = nes.mmc5_revision();
    let c = correction.filter(|&c| c != running_correction);
    let m = mmc5.filter(|&m| m != running_mmc5);
    if k.is_none() && c.is_none() && m.is_none() {
        return nes.restore_quiet(state);
    }
    let mut backup = Vec::new();
    nes.snapshot_core_into(&mut backup);
    if let Some(k) = k {
        nes.set_cpu_overclock(k);
    }
    if let Some(c) = c {
        nes.set_coherent_midline_copy(c);
    }
    if let Some(m) = m {
        nes.set_mmc5_revision(m);
    }
    let result = nes.restore_quiet(state);
    if result.is_err() {
        nes.set_cpu_overclock(running);
        nes.set_coherent_midline_copy(running_correction);
        nes.set_mmc5_revision(running_mmc5);
        let rolled_back = nes.restore_quiet(&backup);
        debug_assert!(rolled_back.is_ok(), "own snapshot refused: {rolled_back:?}");
    }
    result
}

/// [`restore_console`] for a Vs. `DualSystem` cabinet: both consoles take
/// the state's multiplier before the restore, and get the running one back
/// with the backup if it is refused.
fn restore_cabinet(
    dual: &mut VsDualSystem,
    state: &[u8],
    overclock: Option<u8>,
) -> Result<(), rustynes_core::save_state::SnapshotError> {
    let running = dual.main().cpu_overclock();
    let Some(k) = overclock.filter(|&k| k != running) else {
        return dual.restore(state);
    };
    let mut backup = Vec::new();
    dual.snapshot_into(&mut backup);
    dual.main_mut().set_cpu_overclock(k);
    dual.sub_mut().set_cpu_overclock(k);
    let result = dual.restore(state);
    if result.is_err() {
        dual.main_mut().set_cpu_overclock(running);
        dual.sub_mut().set_cpu_overclock(running);
        let rolled_back = dual.restore(&backup);
        debug_assert!(rolled_back.is_ok(), "own snapshot refused: {rolled_back:?}");
    }
    result
}

/// Two pads that press one stick's buttons. A stick cannot be held both ways of one axis, as
/// two pads can be together: both are let go then, as the desktop app does (v3.8.4).
const fn one_stick(pads: [rustynes_core::Buttons; 2]) -> rustynes_core::Buttons {
    use rustynes_core::Buttons;
    let mut both = pads[0].union(pads[1]);
    let (vertical, horizontal) = (
        Buttons::UP.union(Buttons::DOWN),
        Buttons::LEFT.union(Buttons::RIGHT),
    );
    if both.contains(vertical) {
        both = both.difference(vertical);
    }
    if both.contains(horizontal) {
        both = both.difference(horizontal);
    }
    both
}

/// Hand one frame's pad state to a single console: players 1-2 always, and
/// players 3-4 with the Four Score adapter plugged in exactly when `extra` is
/// present (the `rustynes_four_score` option). Unplugging it again restores
/// the standard two-pad reads, byte-identical to a console that never had it.
const fn apply_pads(
    nes: &mut Nes,
    pads: [rustynes_core::Buttons; 2],
    extra: Option<(rustynes_core::Buttons, rustynes_core::Buttons)>,
) {
    nes.set_buttons(0, pads[0]);
    nes.set_buttons(1, pads[1]);
    nes.set_four_score(extra.is_some());
    if let Some((p3, p4)) = extra {
        nes.set_buttons(2, p3);
        nes.set_buttons(3, p4);
    }
}

/// Copy one RGBA8 NES scanline into an XRGB8888 destination scanline, swapping the
/// R and B channels (RGBA in memory → B G R X for libretro's XRGB8888). `dst` and
/// `src` must each be at least `NES_W * 4` bytes.
#[inline]
fn blit_scanline_rgba_to_xrgb(dst: &mut [u8], src: &[u8]) {
    for x in 0..NES_W {
        let d = x * 4;
        let s = x * 4;
        dst[d] = src[s + 2]; // B
        dst[d + 1] = src[s + 1]; // G
        dst[d + 2] = src[s]; // R
        dst[d + 3] = src[s + 3]; // X (alpha byte, ignored by XRGB8888)
    }
}

impl RustyNesLibretro {
    /// Record the device the frontend assigned to `port`, and take a Zapper
    /// off the bus when the port stops being a light gun.
    ///
    /// The Zapper is attached lazily, by the first `set_zapper` of a frame in
    /// which the port is a light gun. Until v2.8.1 nothing detached it, so a
    /// port switched back to a joypad went on reading the gun and the pad on
    /// it was dead for the rest of the session (libretro audit summary, L-S1).
    fn set_port_device(&mut self, port: u32, device: u32) {
        let Some(slot) = self.port_devices.get_mut(port as usize) else {
            // Ports beyond the NES's four are ignored rather than refused:
            // libretro permits a frontend to probe more ports than a system has.
            return;
        };
        *slot = device;
        self.hold_ports();
    }

    /// Plug in what the ports are, and nothing else ([`Nes::hold_devices`]): light guns,
    /// and pads on the others. Each frame does it with the guns' aim; this is for a port
    /// that changes and a state that is loaded, before the frontend can take the next state,
    /// for whose size a device more would count (v3.8.4). Two consoles have pads alone.
    ///
    /// A gun that is rightly there keeps its aim and its trigger, so that a state that is
    /// loaded and taken again is the same bytes: run-ahead and netplay compare them.
    fn hold_ports(&mut self) {
        let guns = self.lightgun_ports();
        if let Some(nes) = self.nes.as_mut() {
            let aimed = |port: usize| {
                // A cabinet's one gun is on port 1, whichever port holds it.
                let at = if nes.is_vs_system() { 0 } else { port };
                match DeviceInput::capture(nes.expansion_device(at)) {
                    gun @ (DeviceInput::Zapper { .. } | DeviceInput::VsZapper { .. }) => gun,
                    _ => DeviceInput::Zapper {
                        x: u16::MAX,
                        y: u16::MAX,
                        trigger: false,
                    },
                }
            };
            let held = [0, 1].map(|port| {
                if guns[port] {
                    aimed(port)
                } else {
                    DeviceInput::None
                }
            });
            nes.hold_devices(held);
        }
        if let Some(dual) = self.dual.as_mut() {
            dual.hold_devices([DeviceInput::None; 4]);
        }
    }

    /// Run `f`, stopping a panic at this layer (libretro audit §1.1).
    ///
    /// Every `Core` callback that runs emulation goes through here. A panic
    /// that reached the `extern "C"` boundary would abort the whole frontend,
    /// taking RetroArch down with no chance to write a battery save; caught
    /// here, it marks the core **poisoned** instead, and every later emulation
    /// callback returns `fallback` without running.
    ///
    /// Poisoned, not dropped. The frontend holds raw pointers into this
    /// console's WRAM, SRAM and CIRAM (the memory maps and
    /// `retro_get_memory_data`), so dropping the console here would turn a
    /// panic into a use-after-free. It stays allocated, readable and inert
    /// until `retro_unload_game` withdraws the maps and frees it; the battery
    /// save is still there to be written. The next `retro_load_game` clears
    /// the poison.
    ///
    /// This is live only because the libretro core is built with
    /// `panic = "unwind"` (crate `Makefile`, `.gitlab-ci.yml`, the
    /// `libretro-cross` gate). Under the workspace's release `panic = "abort"`
    /// the panic would end the process before `catch_unwind` saw it, which is
    /// what a direct `cargo build --release` produces: `build.rs` warns then,
    /// and `on_load_game` logs it.
    fn contained<R>(&mut self, what: &str, fallback: R, f: impl FnOnce(&mut Self) -> R) -> R {
        if self.poisoned {
            return fallback;
        }
        // `AssertUnwindSafe`: after a caught panic nothing reads the
        // half-updated state except through the poisoned guard above, which
        // refuses every emulation call until the game is unloaded.
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(self))).unwrap_or_else(
            |payload| {
                self.poisoned = true;
                // The panic's own message, when it carries one (`panic!` with a
                // literal gives `&str`, with arguments `String`), so the report in
                // the frontend's log names the fault and not only the callback.
                let cause = payload
                    .downcast_ref::<&str>()
                    .copied()
                    .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
                    .unwrap_or("no message");
                self.log(
                    retro_log_level::RETRO_LOG_ERROR,
                    &format!(
                        "internal error in {what} ({cause}); emulation stopped for this game. \
                     Its memory stays readable, so battery saves can still be written. \
                     Reload the game to continue."
                    ),
                );
                fallback
            },
        )
    }

    /// Declare the core's options; `true` when the frontend took them.
    ///
    /// Core Options v2 (`SET_CORE_OPTIONS_V2`: categories, sublabels, value
    /// labels) when the frontend reports a core-options version of 2 or
    /// more, the legacy `SET_VARIABLES` otherwise (v3.6.0,
    /// `T-LIBRETRO-OPTIONS-V2`); both from the one table in
    /// [`options::OPTIONS`]. Until v3.6.0 every frontend got
    /// `SET_VARIABLES`, which was enough while the Four Score switch was the
    /// only option (libretro audit summary, L-S1). libretro.h asks for the
    /// first declaration "as early as possible (ideally in
    /// retro_set_environment)" and allows later ones as long as the number of
    /// options does not change; this core declares once per init cycle
    /// (libretro re-audit NL-05).
    ///
    /// # Safety
    ///
    /// `cb` must be the frontend's environment callback, valid for the
    /// duration of the call (as it is inside `retro_set_environment`).
    unsafe fn declare_core_options(&self, cb: retro_environment_t) -> bool {
        // SAFETY: the caller guarantees `cb`; the tables `options::declare`
        // hands over are `'static` and never move.
        match unsafe { options::declare(cb) } {
            options::Declared::V2 { categories } => {
                self.log(
                    retro_log_level::RETRO_LOG_DEBUG,
                    &format!("core options declared (v2; categories shown: {categories})."),
                );
                true
            }
            options::Declared::V0 => true,
            options::Declared::Refused => {
                self.log(
                    retro_log_level::RETRO_LOG_WARN,
                    "the frontend refused the core options; every option keeps its default.",
                );
                false
            }
        }
    }

    /// Write one line to the frontend's log, or to stderr when it has none.
    ///
    /// The frontend's function is C `printf`: the format is fixed at `"%s"`,
    /// so no byte of `msg` is read as a conversion specifier, and `msg` itself
    /// is only ever the one argument that conversion consumes.
    fn log(&self, level: retro_log_level, msg: &str) {
        let Some(printf) = self.log_printf else {
            eprintln!("[RustyNES] {msg}");
            return;
        };
        // An interior NUL would end the C string early; replace it instead of
        // losing the rest of the message.
        let Ok(text) = CString::new(msg.replace('\0', "?")) else {
            return;
        };
        // SAFETY: `printf` is the frontend's `retro_log_printf_t`, obtained
        // from `GET_LOG_INTERFACE` and valid until `retro_deinit`, which clears
        // it. The format is a static NUL-terminated literal whose only
        // conversion is one `%s`, matched by exactly one argument: `text`, a
        // NUL-terminated string that outlives the call.
        unsafe { printf(level, c"[RustyNES] %s\n".as_ptr(), text.as_ptr()) };
    }

    /// `retro_load_game`, run inside [`Self::contained`] by `on_load_game`.
    #[allow(clippy::too_many_lines)] // one step of the load after another
    fn load_game(
        &mut self,
        game: Option<retro_game_info>,
        ctx: &mut LoadGameContext,
    ) -> Result<(), Box<dyn std::error::Error>> {
        // libretro.h requires `retro_unload_game` between two loads, which
        // already wrote the previous disk; a frontend that skips it still
        // keeps the previous game's disk saves.
        self.persist_last_fds_disk();
        self.fds_save_path = None;
        self.leave_shared_unit();
        // We use `GET_GAME_INFO_EXT` directly via the raw environment callback.
        //
        // Split into the smallest unsafe regions the type system allows, so the
        // early return is no longer buried inside a block evaluated as an
        // expression. (Review on #423 proposed lifting the callback extraction out
        // entirely; that is not possible -- `environment_callback` is itself an
        // `unsafe fn`, so it needs a block of its own. Trying it is what
        // established that, and the suggestion is right about the shape.)
        let generic_ctx: GenericContext = (&*ctx).into();
        let cart_save_dir = generic_ctx
            .get_save_directory()
            .map(std::path::Path::to_path_buf);

        // SAFETY: `ctx` is the live `LoadGameContext` the frontend passed into
        // this call, so the environment callback it carries is the frontend's own
        // and is valid for the duration of `on_load_game`. Reading it performs no
        // dereference of its own.
        let cb = unsafe { generic_ctx.environment_callback() };
        let Some(cb) = cb else {
            return Err("libretro frontend supplied no environment callback".into());
        };
        let mut ptr: *const RetroGameInfoExt = std::ptr::null();

        // SAFETY: `cb` is a valid function pointer supplied by the libretro frontend
        // via the environment context. If the callback returns true, the spec guarantees
        // `ptr` is set to a valid, aligned, frontend-owned `RetroGameInfoExt` whose
        // lifetime is at least as long as this `on_load_game` invocation.
        // `as_ref()` returns `None` if `ptr` remains null (a spec-violating frontend
        // that returns `true` without setting the pointer), ensuring we never produce
        // a reference from an invalid address.
        //
        // The note sits above the `unsafe` token rather than inside the block so
        // `clippy::undocumented_unsafe_blocks` can see it; the lint reads only the
        // lines immediately preceding the block.
        let ext_info = unsafe {
            if cb(
                rust_libretro::sys::RETRO_ENVIRONMENT_GET_GAME_INFO_EXT,
                std::ptr::addr_of_mut!(ptr).cast::<std::os::raw::c_void>(),
            ) {
                ptr.as_ref()
            } else {
                None
            }
        };

        // Two load paths (libretro audit §1.2). `GET_GAME_INFO_EXT` first: it
        // carries the original extension even for an in-memory load, which is
        // how `.fds` images are routed. A frontend that refuses it gets the
        // standard `retro_game_info` path, which libretro.h requires every
        // frontend to supply. Before v2.8.0 that second path did not exist: the
        // `rust-libretro-sys` binding reduced `retro_game_info` to one opaque
        // byte, so `game` carried nothing (fixed in the vendored copy under
        // `vendor/rust-libretro-sys`), and such a frontend could not load at all.
        //
        // A frontend that answers `GET_GAME_INFO_EXT` but leaves `data` null
        // (a path-only load, which `need_fullpath = false` says it should not
        // do) is treated as not having answered: the standard path can still
        // read the file from `retro_game_info::path` (agy, #556). Before, that
        // frontend got an error and no game.
        let ext_info = ext_info.filter(|e| !e.data.is_null() && e.size != 0);
        let (mut rom_data, is_fds) = if let Some(ext_info) = ext_info {
            // SAFETY: `data` is non-null and `size` non-zero (the filter above). The
            // libretro spec guarantees it references `size` contiguous bytes owned
            // by the frontend for the duration of this call.
            let rom =
                unsafe { std::slice::from_raw_parts(ext_info.data.cast::<u8>(), ext_info.size) }
                    .to_vec();
            // `ext_info.ext` reflects the original file extension even when the
            // ROM was handed to us as an in-memory buffer. Route `.fds` disk images
            // to the dedicated FDS constructor: `Emu::from_rom` only parses iNES /
            // NES 2.0 cartridge headers.
            // SAFETY: `ext_info.ext` is either null or a valid, NUL-terminated,
            // frontend-owned C string for the duration of this call, per the same
            // `RetroGameInfoExt` contract relied on above for `data`/`size`.
            //
            // The signature is the fallback here too, so both load paths
            // classify the same bytes the same way (see `has_fds_signature`).
            let is_fds = ((!ext_info.ext.is_null())
                && unsafe { CStr::from_ptr(ext_info.ext) }
                    .to_str()
                    .is_ok_and(|ext| ext.eq_ignore_ascii_case("fds")))
                || has_fds_signature(&rom);
            (rom, is_fds)
        } else {
            let game = game.ok_or("the frontend supplied no game and no GET_GAME_INFO_EXT")?;
            let rom = standard_game_bytes(&game)?;
            let is_fds = standard_game_is_fds(&game, &rom);
            (rom, is_fds)
        };
        self.log(
            retro_log_level::RETRO_LOG_INFO,
            &format!("Loading {} bytes (FDS: {is_fds}).", rom_data.len()),
        );

        // Where this game's FDS disk writes persist; set only for an FDS load.
        let mut fds_save = None;
        let emu = if is_fds {
            let (nes, path) = self.load_fds(&rom_data, ctx)?;
            fds_save = path;
            Emu::Single(Box::new(nes))
        } else {
            // `Emu::from_rom` picks the right shape for the cart: a `VsDualSystem` for
            // the four Vs. DualSystem boards (detected via the NES 2.0 header Vs. type OR
            // the `vs_db`, matched on the header-excluded ROM identity first and the
            // whole-image hash second since v2.9.8), else a standard single `Nes`. This is the SAME
            // detection the desktop frontend uses, so the libretro core presents dual
            // cabinets identically (two consoles side-by-side) instead of booting a
            // single console that would hang waiting on its cross-wired partner.
            //
            // v2.9.8 — through `build_cartridge`, which applies the game
            // database's load-time corrections around that call.
            match build_cartridge(&mut rom_data) {
                Ok(e) => e,
                Err(e) => {
                    self.log(
                        retro_log_level::RETRO_LOG_ERROR,
                        &format!("Failed to parse ROM: {e:?}"),
                    );
                    return Err(format!("Failed to load ROM: {e:?}").into());
                }
            }
        };

        // Clear whichever emulator shape a prior load left behind so the two
        // Options stay mutually exclusive; `size_serialize_buffer` then
        // answers `retro_serialize_size` for whichever one is loaded.
        match emu {
            Emu::Single(nes) => {
                let mut nes = *nes;
                apply_vs_database(&mut nes);
                // The options themselves are applied at the top of every
                // frame (`run_single`), before the console runs at all.
                self.vs_dip_base = [nes.vs_dip(), 0];
                self.correction_base = nes.coherent_midline_copy();
                self.mirroring_base = nes.mirroring_override();
                self.nes = Some(nes);
                self.dual = None;
                self.log(
                    retro_log_level::RETRO_LOG_INFO,
                    "Loaded single-console cart.",
                );
            }
            Emu::Dual(mut dual) => {
                // Both consoles are the same board; the desktop applies the
                // database to both too.
                apply_vs_database(dual.main_mut());
                apply_vs_database(dual.sub_mut());
                self.vs_dip_base = [dual.main().vs_dip(), dual.sub().vs_dip()];
                (self.correction_base, self.mirroring_base) = (false, None);
                self.dual = Some(dual);
                self.nes = None;
                self.log(
                    retro_log_level::RETRO_LOG_INFO,
                    "Loaded Vs. DualSystem cabinet (512x240 side-by-side).",
                );
            }
        }
        self.size_serialize_buffer();
        self.register_memory_maps(ctx);
        self.memory_maps_registered = true;
        self.fds_save_path = fds_save;
        self.shared_unit = self
            .nes
            .as_ref()
            .and_then(|nes| shared_unit::SharedUnit::new(cart_save_dir.as_deref(), nes));
        self.chips = self.nes.as_ref().and_then(two_chips::Shown::new);
        self.watch_fds_file();
        self.just_opened = true;
        self.vs_panel = VsPanel::default();
        let vs_table: Option<&'static [retro_input_descriptor]> = if self.dual.is_some() {
            Some(&VS_DUAL_DESCRIPTORS.0)
        } else if self.nes.as_ref().is_some_and(Nes::is_vs_system) {
            Some(&VS_SINGLE_DESCRIPTORS.0)
        } else {
            None
        };
        let generic_ctx: GenericContext = (&*ctx).into();
        // SAFETY: `ctx` is the live `LoadGameContext`; its environment
        // callback is the frontend's own, valid for this call.
        let cb = unsafe { *generic_ctx.environment_callback() };
        self.announce_game(cb, vs_table, generic_ctx.get_system_directory());
        Ok(())
    }

    /// Tell the frontend about the game just loaded: its inputs, its audio
    /// format and (v3.7.5) whether an EPSM cartridge's drums can play.
    fn announce_game(
        &mut self,
        cb: rust_libretro::sys::retro_environment_t,
        vs_table: Option<&'static [retro_input_descriptor]>,
        system_dir: Option<&std::path::Path>,
    ) {
        self.describe_inputs(cb, vs_table);
        self.negotiate_audio(cb);
        self.install_rhythm_rom(system_dir, cb);
    }

    /// v3.7.5 (D9) — give an EPSM cartridge the user's rhythm ROM from the
    /// frontend's system directory. Without a usable one the game plays with
    /// silent drums, and the frontend is asked to say so once, for ten seconds:
    /// a missing file is otherwise invisible to a player.
    fn install_rhythm_rom(
        &mut self,
        system_dir: Option<&std::path::Path>,
        cb: rust_libretro::sys::retro_environment_t,
    ) {
        let Some(nes) = self.nes.as_mut() else {
            return;
        };
        if nes.epsm().is_none() {
            return;
        }
        let found = rhythm_rom_from_dir(system_dir);
        let (level, text) = match &found {
            Ok(FoundRhythmRom {
                path,
                unexpected: None,
                ..
            }) => (
                retro_log_level::RETRO_LOG_INFO,
                format!("EPSM rhythm ROM recognised: {}.", path.display()),
            ),
            Ok(FoundRhythmRom {
                path,
                unexpected: Some(hash),
                ..
            }) => (
                retro_log_level::RETRO_LOG_WARN,
                format!(
                    "EPSM rhythm ROM {} is not the expected one (sha256 {hash}...); the drums may sound wrong.",
                    path.display()
                ),
            ),
            Err(why) => (retro_log_level::RETRO_LOG_WARN, why.clone()),
        };
        let recognised = found.as_ref().is_ok_and(|found| found.unexpected.is_none());
        nes.set_epsm_rhythm_rom(found.ok().map(|found| found.rom));
        self.log(level, &text);
        // Only a recognised ROM goes without a word: a wrong one sounds wrong.
        if !recognised {
            // SAFETY: `cb` is the frontend's environment callback, valid for the
            // current `retro_load_game` call (the caller's context); the message
            // is copied by the call and outlives nothing.
            unsafe { rust_libretro::environment::set_message(cb, &text, 600) };
        }
    }

    /// Choose the loaded game's audio format: float when the frontend
    /// offers it (`GET_AUDIO_SAMPLE_BATCH_FLOAT`, v3.6.0), else `int16_t`.
    /// Called once per load, at its end, as libretro.h asks.
    fn negotiate_audio(&mut self, cb: retro_environment_t) {
        // SAFETY: `cb` is the frontend's callback, valid for the
        // `retro_load_game` this runs inside.
        self.float_audio = unsafe { negotiate_float_audio(cb) };
        if self.float_audio.is_some() {
            self.log(
                retro_log_level::RETRO_LOG_INFO,
                "audio: the frontend takes float samples; sending them unconverted.",
            );
        }
    }

    /// `retro_unserialize`, run inside [`Self::contained`].
    ///
    /// Restores the console's (or the cabinet's two consoles') state from
    /// the blob. A refused state leaves the machine as it was (NL-01); the
    /// reason goes to the frontend's log (NL-11).
    ///
    /// # The options record (v3.6.0, `T-LIBRETRO-EMU-OPTIONS`)
    ///
    /// A state written since v3.6.0 ends with the emulation options it was
    /// made under ([`options::split_state`]), and they are applied with it,
    /// replacing the menu's until the frontend next reports an option
    /// change. The desktop records the same options in a movie header and
    /// a netplay handshake (`rustynes_core::HardwareOptions`); a libretro
    /// frontend replays a movie from a state and starts a netplay peer from
    /// the host's state, so the state is where the record has to be for
    /// either to run the machine it was made on. RetroArch's netplay also
    /// compares state CRCs, which now differ when the peers' options do.
    ///
    /// The overclock and the per-game correction are set BEFORE the restore
    /// (the correction since v3.6.2's review round 8 on #640: the PPU keeps a
    /// held coherent copy only while the correction is on). The overclock: the state carries the
    /// position inside the overclocked cycle pattern, and the core keeps a
    /// restored position only if the multiplier already running could have
    /// produced it (`SystemBus::restore`), while changing the multiplier
    /// afterwards resets it. If the restore is then refused, the multiplier
    /// and the machine are both put back. A state without a record (every
    /// state from before v3.6.0) restores exactly as it did.
    fn unserialize(&mut self, slice: &[u8]) -> bool {
        self.put_save_together();
        let (state, recorded) = match options::split_state(slice) {
            Ok(split) => split,
            Err(why) => {
                self.log(
                    retro_log_level::RETRO_LOG_WARN,
                    &format!("save state refused: its RustyNES options record holds {why}."),
                );
                return false;
            }
        };
        let overclock = recorded.map(|r| r.cpu_overclock);
        // The correction the state's options give this console: on only for
        // a dump that got it at load (a cabinet never does) and only if the
        // record does not turn corrections off. Applied before the restore,
        // like the overclock (see `restore_console`).
        let correction_base = self.correction_base;
        let correction = recorded.map(|r| correction_base && !r.game_corrections_off);
        let result = if let Some(nes) = self.nes.as_mut() {
            let mmc5 = recorded.map(options::OptionValues::mmc5_revision);
            restore_console(nes, state, overclock, correction, mmc5)
        } else if let Some(dual) = self.dual.as_mut() {
            restore_cabinet(dual, state, overclock)
        } else {
            return false;
        };
        if let Err(err) = result {
            self.log(
                retro_log_level::RETRO_LOG_WARN,
                &refused_state_message(&err),
            );
            return false;
        }
        self.hold_ports();
        if let Some(recorded) = recorded
            && recorded != self.options
        {
            self.log(
                retro_log_level::RETRO_LOG_INFO,
                &format!(
                    "the loaded state was made with other emulation options ({}); \
                     running with them until a core option is changed.",
                    recorded.describe()
                ),
            );
            self.options = recorded;
        }
        // With one content filed, there is no earlier one that the file could go back to,
        // and run-ahead loads a state every frame.
        self.take_restored_disk();
        true
    }

    /// Answer `retro_serialize_size` for the console `load_game` just
    /// installed, and leave `serialize_buffer` ready for `on_serialize`.
    ///
    /// The frontend reads `retro_serialize_size` once and sizes every
    /// save-state, rewind and run-ahead buffer from it, so the answer must
    /// cover the largest snapshot this game can produce, not the one it
    /// produces now. A single console's snapshot grows when an expansion
    /// device attaches: a port reads "unplugged" (1 byte) until the host
    /// plugs in, e.g., a Zapper, which `set_zapper` does lazily on the first
    /// `retro_run` after the frontend selects the light gun. Measuring at
    /// load therefore under-sized the buffer and every later save failed
    /// (libretro audit §2.1). The headroom covers both ports at the largest
    /// device encoding; `on_serialize` zeroes whatever it does not use, and
    /// `SectionIter` reads a zero tail as padding.
    ///
    /// A Vs. `DualSystem` cabinet's snapshot is a self-describing blob of
    /// both consoles and gets no headroom: the dual path never attaches an
    /// expansion device (a Vs. cabinet has no light gun, and `run_dual` never
    /// calls `set_zapper`), so its size cannot grow after load. Since v2.9.1
    /// (NL-09) it is sized with the same thumbnail-free encoder `on_serialize`
    /// uses, which is smaller than `snapshot()`.
    ///
    /// The sizing snapshot goes into `serialize_buffer` itself, the buffer
    /// `on_serialize` reuses, rather than a throwaway `Vec` (v2.9.2 audit
    /// AUD-17). The encoder is the one `on_serialize` calls, so the size is
    /// unchanged; what changes is that the first `retro_serialize` -- the
    /// first frame of run-ahead or rollback netplay -- no longer grows the
    /// buffer from nothing during gameplay (about 260 KB before v3.2.0's slim
    /// states, about 16 KB since; 645 KB for a cabinet). The single console also reserves the device headroom, so a
    /// Zapper attached later does not reallocate it either. Pinned by
    /// `abi_tests::no_serialize_reallocates_the_buffer_sized_at_load`.
    fn size_serialize_buffer(&mut self) {
        use rustynes_core::SAVE_STATE_DEVICE_HEADROOM as HEADROOM;
        if let Some(nes) = self.nes.as_mut() {
            self.serialize_buffer.clear();
            // v3.8.2: with the memory of four screens in it, which a state has
            // once `rustynes_mirroring` gives the game that.
            let base = nes.mirroring_override();
            if rustynes_gamedb::takes_four_screens(nes) {
                nes.set_mirroring_override(Some(Mirroring::FourScreen));
            }
            nes.snapshot_core_into_slim(&mut self.serialize_buffer);
            if nes.mirroring_override() != base {
                nes.set_mirroring_override(base);
            }
            let room = HEADROOM + flash_room(nes);
            self.serialize_size = self.serialize_buffer.len() + room + STATE_TRAILER_LEN;
            self.serialize_buffer.reserve(room);
        } else if let Some(dual) = self.dual.as_mut() {
            // `snapshot_into` clears the buffer itself.
            dual.snapshot_into(&mut self.serialize_buffer);
            self.serialize_size = self.serialize_buffer.len() + STATE_TRAILER_LEN;
        }
    }

    /// Name the inputs: `vs` (the standard table plus a Vs. panel) for a Vs.
    /// cartridge, else the standard table if a Vs. one was sent before
    /// (libretro re-audit NL-08). libretro.h allows `SET_INPUT_DESCRIPTORS`
    /// "at any time"; every table is `'static`, because RetroArch keeps the
    /// description pointers.
    fn describe_inputs(
        &mut self,
        cb: retro_environment_t,
        vs: Option<&'static [retro_input_descriptor]>,
    ) {
        let table: &'static [retro_input_descriptor] = match vs {
            Some(table) => table,
            None if self.vs_descriptors => &INPUT_DESCRIPTORS.0,
            None => return,
        };
        // SAFETY: `cb` is the frontend's environment callback, valid for the
        // current call (the caller's context); `table` is a `'static`,
        // null-description-terminated array.
        unsafe { rust_libretro::environment::set_input_descriptors(cb, table) };
        self.vs_descriptors = vs.is_some();
    }

    /// Hand the frontend an empty memory map if `register_memory_maps`
    /// gave it descriptors, so it holds no pointer into a console about to
    /// be dropped (libretro audit §1.3).
    ///
    /// Called from `on_unload_game`, and from `on_deinit` for a frontend
    /// that skips `retro_unload_game` (v2.9.2 audit AUD-16). libretro.h says
    /// `retro_unload_game` is "Called before retro_deinit", so a conforming
    /// frontend reaches `on_deinit` with the flag already cleared and this
    /// sends nothing; the core already tolerates the skipping frontend for
    /// the FDS disk save and the console drop, and without this that path
    /// freed WRAM / SRAM / CIRAM with the descriptors still registered.
    /// An empty map clears them in RetroArch: its `SET_MEMORY_MAPS` handler
    /// frees the previous descriptors before it reads the new count.
    fn withdraw_memory_maps(&mut self, cb: retro_environment_t) {
        if !std::mem::take(&mut self.memory_maps_registered) {
            return;
        }
        let empty = retro_memory_map {
            descriptors: std::ptr::null(),
            num_descriptors: 0,
        };
        // SAFETY: `cb` is the frontend's environment callback, valid for the
        // current `retro_unload_game` / `retro_deinit` call (the caller's
        // context). `empty` names no descriptors, so no pointer in it is read.
        unsafe { rust_libretro::environment::set_memory_maps(cb, empty) };
    }

    /// Build an FDS console for `disk`: read `disksys.rom` from the
    /// frontend's system directory, and boot the disk's saved image from the
    /// save directory when there is one. Returns the console and the path its
    /// disk saves go to (`None` without a save directory).
    fn load_fds(
        &self,
        disk: &[u8],
        ctx: &mut LoadGameContext,
    ) -> Result<(Nes, Option<std::path::PathBuf>), Box<dyn std::error::Error>> {
        let generic_ctx: GenericContext = (&*ctx).into();
        let bios_dir = generic_ctx
            .get_system_directory()
            .ok_or("Frontend did not provide a system directory for the FDS BIOS")?;
        let bios_path = bios_dir.join("disksys.rom");
        let bios = std::fs::read(&bios_path).map_err(|e| {
            format!(
                "Missing FDS BIOS at {}: {e} (RustyNES needs disksys.rom in the \
                 frontend's system directory to boot Famicom Disk System games)",
                bios_path.display()
            )
        })?;
        let pristine = match Nes::from_disk(disk, &bios) {
            Ok(nes) => nes,
            Err(e) => {
                self.log(
                    retro_log_level::RETRO_LOG_ERROR,
                    &format!("Failed to parse FDS disk image: {e:?}"),
                );
                return Err(format!("Failed to load FDS disk: {e:?}").into());
            }
        };
        // The disk's in-game saves (libretro re-audit NL-03). Keyed by the
        // ORIGINAL image's hash, so the key survives the image changing as
        // the game writes to it.
        let save_dir = generic_ctx
            .get_save_directory()
            .map(std::path::Path::to_path_buf);
        let path = fds_save_path(save_dir.as_deref(), pristine.rom_sha256());
        let (nes, writable) = self.restore_fds_disk(pristine, path.as_deref(), &bios);
        Ok((nes, path.filter(|_| writable)))
    }

    /// Build the FDS console from the disk's saved image when one exists,
    /// else keep `pristine` (libretro re-audit NL-03).
    ///
    /// The saved image is the whole writable disk as the game last left it
    /// (`Nes::disk_image_bytes`), so booting from it carries every in-game
    /// save forward. A file that no longer parses is reported and ignored:
    /// the pristine disk boots, and the next flush replaces the bad file, which
    /// is copied beside it first ([`set_aside`], v3.8.2).
    /// Building from it before the first `retro_run` means nothing has
    /// pointed into the console yet, unlike a `SAVE_RAM` buffer the
    /// frontend would fill after `retro_load_game`.
    ///
    /// The flag says whether the file may be written. Not one that is there and
    /// could not be read (v3.8.2): no save and a save out of reach are different
    /// things, and the first flush would have replaced the player's. Nor a
    /// damaged one of which no copy could be made.
    fn restore_fds_disk(
        &self,
        pristine: Nes,
        path: Option<&std::path::Path>,
        bios: &[u8],
    ) -> (Nes, bool) {
        let Some(path) = path else {
            self.log(
                retro_log_level::RETRO_LOG_WARN,
                "the frontend has no save directory; this disk's in-game saves will not \
                 be kept when the game is closed",
            );
            return (pristine, false);
        };
        let saved = match read_disk_save(path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return (pristine, true),
            Err(e) => {
                self.log(
                    retro_log_level::RETRO_LOG_ERROR,
                    &format!(
                        "could not read the disk save {}: {e}. It is left as it is, and \
                         this session's disk saves will not be kept",
                        path.display()
                    ),
                );
                return (pristine, false);
            }
        };
        // A save with fewer sides is a damaged one, though it parses (v3.8.4).
        let boot = pristine
            .check_disk_save(&saved)
            .and_then(|()| Nes::from_disk(&saved, bios));
        match boot {
            Ok(nes) => {
                self.log(
                    retro_log_level::RETRO_LOG_INFO,
                    &format!("restored the disk's saves from {}", path.display()),
                );
                (nes, true)
            }
            Err(e) => {
                let copy = set_aside(path, &saved);
                let then = match &copy {
                    Ok(copy) => format!("A copy is kept as {}", copy.display()),
                    Err(e) => format!(
                        "No copy could be kept ({e}), so it is left as it is, and this \
                         session's disk saves will not be kept"
                    ),
                };
                self.log(
                    retro_log_level::RETRO_LOG_ERROR,
                    &format!(
                        "the disk save {} is damaged ({e}); booting the original disk. {then}",
                        path.display()
                    ),
                );
                (pristine, copy.is_ok())
            }
        }
    }

    /// Show the frontend the save as it is now, of a board with two RAM chips.
    fn show_chips(&mut self) {
        if let (Some(chips), Some(nes)) = (self.chips.as_mut(), self.nes.as_ref()) {
            chips.show(nes);
        }
    }

    /// Before a game first runs, or takes or gives a state: a Datach game finds what the adapter
    /// holds ([`shared_unit`]), and a board with two RAM chips gets its save out of what the
    /// frontend loaded ([`two_chips`]).
    fn put_save_together(&mut self) {
        if let (Some(chips), Some(nes)) = (self.chips.as_mut(), self.nes.as_mut()) {
            chips.take(nes);
        }
        let (Some(unit), Some(nes)) = (self.shared_unit.as_mut(), self.nes.as_mut()) else {
            return;
        };
        if unit.waits()
            && let Err(e) = unit.open(nes, write_file_atomically)
        {
            self.shared_unit = None;
            let trouble = rustynes_gamedb::shared_save::trouble(&e);
            self.log(retro_log_level::RETRO_LOG_ERROR, &trouble);
            self.message = Some(trouble);
        }
    }

    /// Tell the player that the shared memory was not stored.
    fn say_if_not_stored(&mut self, stored: std::io::Result<()>) {
        if let Err(e) = stored {
            let trouble = format!("The Datach's shared memory could not be saved: {e}");
            self.log(retro_log_level::RETRO_LOG_ERROR, &trouble);
            self.message = Some(trouble);
        }
    }

    /// Have the first frame show [`vs_notice`], behind what it is to show already.
    fn say_vs_notice(&mut self) {
        let guns = self.dual.is_none().then(|| self.lightgun_ports());
        let Some(notice) = self.active_nes().and_then(|nes| vs_notice(nes, guns)) else {
            return;
        };
        self.log(retro_log_level::RETRO_LOG_WARN, &notice);
        let waiting = self.message.take().filter(|first| !first.is_empty());
        self.message = Some(match waiting {
            Some(first) if first.ends_with(['.', '!', '?']) => format!("{first} {notice}"),
            Some(first) => format!("{first}. {notice}"),
            None => notice,
        });
    }

    /// The game goes: store the shared memory, and forget what its next frame was to say,
    /// which the next game's first frame would show as its own.
    fn leave_shared_unit(&mut self) {
        self.store_shared_unit();
        self.shared_unit = None;
        self.message = None;
        self.just_opened = false;
    }

    /// Guarded as the disk's last write is: it runs on a poisoned core too, and outside
    /// [`Self::contained`].
    fn store_shared_unit(&mut self) {
        let (Some(unit), Some(nes)) = (self.shared_unit.as_mut(), self.nes.as_ref()) else {
            return;
        };
        let stored = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            unit.store(nes, write_file_atomically)
        }));
        let why = match stored {
            Ok(Ok(())) => return,
            Ok(Err(e)) => e.to_string(),
            Err(_) => "an internal error".into(),
        };
        self.log(
            retro_log_level::RETRO_LOG_ERROR,
            &format!("could not save the Datach's shared memory: {why}"),
        );
    }

    /// Write the FDS disk to its save file if the game has written to it
    /// since the last write (libretro re-audit NL-03).
    ///
    /// Written whole and atomically (a temporary file, then a rename), so a
    /// crash mid-write leaves the previous save rather than half of one.
    /// The dirty flag is cleared only after the rename succeeds, so a failed
    /// write is retried at the next opportunity. A no-op for a cartridge or
    /// a clean disk.
    ///
    /// # A timeline that is taken back (v3.8.3)
    ///
    /// Run-ahead, rewind and netplay run frames and then load an earlier state. A
    /// write that was made in such frames is not the game's any more, and the state,
    /// whose disk is clean, does not say that a file differs from it: until v3.8.3 the
    /// file kept the abandoned write. So after a state was loaded the disk is compared
    /// with what the file has held in this session. If it is one of the earlier
    /// contents, the console is back before the later write, and the file goes back
    /// too. If it is none of them, the state is from another time or place, and the
    /// file stays until the game writes to the disk.
    ///
    /// Runs even on a poisoned core, like the battery RAM the frontend still
    /// reads after a contained panic (libretro audit L-1.1): the disk image
    /// is the player's save. The read is itself guarded, because this runs
    /// from `retro_unload_game` and `retro_deinit`, which are not inside
    /// [`Self::contained`].
    fn persist_fds_disk(&mut self) {
        let Some(path) = self.fds_save_path.clone() else {
            return;
        };
        let Some(nes) = self.nes.as_ref() else {
            return;
        };
        let restored = std::mem::take(&mut self.fds_restored);
        let read = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let dirty = nes.disk_is_dirty();
            (dirty || restored).then(|| (nes.disk_image_bytes(), dirty))
        }));
        let Ok(Some((image, dirty))) = read else {
            return;
        };
        let digest = disk_digest(&image);
        // The last is what the file holds. The booted disk can stand there and first too.
        let is_filed = self.fds_filed.last() == Some(&digest);
        if !is_filed && (dirty || self.fds_filed.contains(&digest)) {
            if let Err(e) = write_file_atomically(&path, &image) {
                self.fds_restored = restored;
                self.log(
                    retro_log_level::RETRO_LOG_ERROR,
                    &format!("could not save the disk to {}: {e}", path.display()),
                );
                return;
            }
            remember_filed(&mut self.fds_filed, digest);
        }
        if dirty && let Some(nes) = self.nes.as_mut() {
            nes.clear_disk_dirty();
        }
    }

    /// [`Self::persist_fds_disk`] for a game that goes: a write it left half done
    /// is said to be lost (v3.8.2), which the drive says only when it stops.
    fn persist_last_fds_disk(&mut self) {
        if self.fds_save_path.is_some() {
            // Guarded as the read in `persist_fds_disk` is, for the same callers.
            let nes = self.nes.as_mut();
            let refusal = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                nes.and_then(Nes::take_last_disk_save_refusal)
            }));
            if refusal.is_err() {
                self.log(
                    retro_log_level::RETRO_LOG_ERROR,
                    "could not ask whether the game's last disk write was saved",
                );
            }
            self.log_disk_refusal(refusal.ok().flatten());
        }
        self.persist_fds_disk();
    }

    fn log_disk_refusal(&self, refusal: Option<&'static str>) {
        if let Some(why) = refusal {
            self.log(
                retro_log_level::RETRO_LOG_WARN,
                &format!("the last disk write was not saved: {why}"),
            );
        }
    }

    /// A state is made while the drive has a write that is not in the file: remember the
    /// disk, for [`Self::take_restored_disk`].
    fn note_unfiled_disk(&mut self) {
        let Some(digest) = self.dirty_disk() else {
            return;
        };
        self.fds_unfiled.insert(digest);
    }

    /// A state was loaded. What it says of a write that waits is about the file of the
    /// session that made it (v3.8.4): if that was this one, the write is still to be filed;
    /// if not, the file here has a save that this disk knows nothing of, and it stays until
    /// the game writes again. Until v3.8.4 such a disk was written at once.
    ///
    /// Every state made here while a write waited is known by its disk, except one of only
    /// half a write, which the game goes on with.
    fn take_restored_disk(&mut self) {
        if self.fds_save_path.is_none() {
            return;
        }
        let ours = self.dirty_disk().is_none_or(|digest| {
            self.fds_unfiled.contains(&digest) || self.fds_filed.contains(&digest)
        });
        if !ours && let Some(nes) = self.nes.as_mut() {
            nes.clear_disk_dirty();
        }
        self.fds_restored |= self.fds_filed.len() > 1;
    }

    /// The digest of the disk, if it has a write that is not in the file.
    fn dirty_disk(&self) -> Option<u64> {
        let nes = self.nes.as_ref().filter(|_| self.fds_save_path.is_some())?;
        nes.disk_is_dirty()
            .then(|| disk_digest(&nes.disk_image_bytes()))
    }

    /// The disk of the game that has just been loaded is what its file begins with.
    fn watch_fds_file(&mut self) {
        self.fds_flush_countdown = 0;
        self.fds_restored = false;
        let booted = self.nes.as_ref().filter(|_| self.fds_save_path.is_some());
        let booted = booted.map(|nes| disk_digest(&nes.disk_image_bytes()));
        self.fds_filed = booted.into_iter().collect();
        self.fds_unfiled.clear();
    }

    /// Before every frame: write the FDS disk [`FDS_FLUSH_FRAMES`] frames after
    /// the game first dirties it, so a save survives a crash or a frontend
    /// that never unloads, without writing the file on every frame of a
    /// disk-write sequence (which spans many frames).
    ///
    /// Before and not after it (v3.8.3): what the frame does may be taken back, and
    /// where run-ahead has done so, the console now stands where the game does.
    fn tick_fds_flush(&mut self) {
        if self.fds_save_path.is_none() {
            return;
        }
        let refusal = self.nes.as_mut().and_then(Nes::take_disk_save_refusal);
        self.log_disk_refusal(refusal);
        let dirty = self.nes.as_ref().is_some_and(Nes::disk_is_dirty);
        if !dirty && !self.fds_restored {
            self.fds_flush_countdown = 0;
            return;
        }
        if self.fds_flush_countdown == 0 {
            self.fds_flush_countdown = FDS_FLUSH_FRAMES;
            return;
        }
        self.fds_flush_countdown -= 1;
        if self.fds_flush_countdown == 0 {
            self.persist_fds_disk();
        }
    }

    /// The single `Nes` that RetroAchievements / cheats / disk-control / memory-maps
    /// target: the single-console instance, or the MAIN console of a loaded Vs.
    /// `DualSystem` cabinet. Factored out of `get_memory_data`/`get_memory_size` (which
    /// duplicated this match) and shared by `register_memory_maps`, the disk-control
    /// hooks, and the cheat hooks — all of which use the same MAIN-console convention.
    fn active_nes_mut(&mut self) -> Option<&mut Nes> {
        match (self.nes.as_mut(), self.dual.as_mut()) {
            (Some(nes), _) => Some(nes),
            (None, Some(dual)) => Some(dual.main_mut()),
            (None, None) => None,
        }
    }

    /// Shared-reference counterpart of [`Self::active_nes_mut`].
    fn active_nes(&self) -> Option<&Nes> {
        match (self.nes.as_ref(), self.dual.as_ref()) {
            (Some(nes), _) => Some(nes),
            (None, Some(dual)) => Some(dual.main()),
            (None, None) => None,
        }
    }

    /// Ports the frontend has assigned a lightgun to, in port order.
    ///
    /// Returned as a small fixed array rather than an iterator so the caller can
    /// take it before borrowing `self.nes` mutably; the NES has at most four
    /// ports, so there is nothing to allocate.
    fn lightgun_ports(&self) -> [bool; 4] {
        let mut out = [false; 4];
        for (slot, device) in out.iter_mut().zip(self.port_devices.iter()) {
            *slot = *device == RETRO_DEVICE_LIGHTGUN;
        }
        out
    }

    /// Region of the loaded cartridge, or `None` when nothing is loaded.
    ///
    /// For a Vs. `DualSystem` cabinet this reports the MAIN console's region.
    /// Both consoles in a cabinet are the same hardware revision, so they cannot
    /// disagree; taking `main()` is exact rather than a simplification.
    fn active_region(&self) -> Option<Region> {
        self.active_nes().map(Nes::region)
    }

    /// Register `RETRO_ENVIRONMENT_SET_MEMORY_MAPS` descriptors for WRAM, the
    /// cartridge's PRG-RAM, and PPU nametable VRAM (see [`memory_descriptors`]).
    /// This is the memory-inspection path RetroAchievements' `rcheevos` prefers
    /// over the legacy `get_memory_data`/`_size` pointer API, which stays
    /// alongside it because RetroArch's own `.srm` persistence goes through that
    /// path. The descriptor pointers are the SAME fixed-size, constructed-once
    /// allocations the legacy path exposes, so reusing them here is exactly as
    /// safe.
    fn register_memory_maps(&mut self, ctx: &mut LoadGameContext) {
        let Some(nes) = self.active_nes_mut() else {
            return;
        };
        let descriptors = memory_descriptors(nes);
        let map = retro_memory_map {
            descriptors: descriptors.as_ptr(),
            num_descriptors: descriptors.len() as std::os::raw::c_uint,
        };
        // SAFETY: `ctx` carries a valid environment callback for the duration of
        // `on_load_game` (guaranteed by the libretro spec); the frontend copies
        // `descriptors[0..num_descriptors]` synchronously before this call returns
        // (standard `RETRO_ENVIRONMENT_SET_MEMORY_MAPS` semantics), so `descriptors`
        // only needs to outlive this call, not `self`.
        unsafe {
            ctx.set_memory_maps(map);
        }
    }

    /// Convert `produced` mono `f32` samples from `audio_float_buffer` into
    /// interleaved stereo `i16` and push them. Shared by both present paths so the
    /// audio scaling / interleave logic lives in exactly one place. The buffer is
    /// pre-allocated to `2 * 4096` (the stereo interleave of the widest mono
    /// drain), so this stays allocation-free on the hot path; the `reserve` below
    /// is a belt-and-suspenders no-op that keeps that guarantee true even if the
    /// mono drain buffer is ever grown past 4096.
    fn push_audio(&mut self, ctx: &mut RunContext, produced: usize) {
        if let Some(batch) = self.float_audio {
            // v3.6.0: the frontend negotiated float samples at load, so they
            // go out as the mixer made them, at the `i16` path's scale and
            // clamped to libretro's `[-1.0, 1.0]`, with no `i16` call at all.
            self.audio_stereo_float.clear();
            self.audio_stereo_float.reserve(produced * 2);
            for &sample in &self.audio_float_buffer[..produced] {
                let s = sample_to_f32(sample);
                self.audio_stereo_float.push(s);
                self.audio_stereo_float.push(s);
            }
            // SAFETY: `batch` is the frontend's float callback, valid until
            // `retro_unload_game` (which clears it); the pointer covers
            // `produced` stereo frames, `2 * produced` `f32`s, alive for the
            // call.
            unsafe { batch(self.audio_stereo_float.as_ptr(), produced) };
            return;
        }
        self.audio_buffer.clear();
        // No-op while capacity already covers `2 * produced` (the common case);
        // only ever allocates if a future change enlarges `audio_float_buffer`.
        self.audio_buffer.reserve(produced * 2);
        for &sample in &self.audio_float_buffer[..produced] {
            let s16 = sample_to_i16(sample);
            // Duplicate the sample for stereo interleaving (Left, Right).
            self.audio_buffer.push(s16);
            self.audio_buffer.push(s16);
        }
        rust_libretro::contexts::AudioContext::from(&mut *ctx)
            .batch_audio_samples(&self.audio_buffer);
    }

    /// Whether RetroArch is currently fast-forwarding (either user-requested or the
    /// rollback-netplay/GGPO catch-up path). The emulation clock itself can't be
    /// cheaply skipped (no mixer-bypass exists in `rustynes-core`), but the per-frame
    /// `f32`→`i16` interleave + `batch_audio_samples` FFI push is pure presentation
    /// overhead that's safe to skip while fast-forwarding — a modest, safe win, not a
    /// large perf change (APU synthesis inside `run_frame()` dominates and isn't
    /// touched by this).
    fn is_fastforwarding(ctx: &mut RunContext) -> bool {
        // SAFETY: `ctx` carries a valid environment callback for the duration of
        // `on_run` (guaranteed by the libretro spec).
        unsafe {
            let generic_ctx: GenericContext = (&*ctx).into();
            generic_ctx.get_fastforwarding()
        }
    }

    /// The classic single-console present path: 256x240 XRGB8888 + one audio stream.
    fn run_single(&mut self, ctx: &mut RunContext) {
        // An FDS disk the game has written to is saved a second later.
        self.tick_fds_flush();
        // No `poll_input` here: `rust-libretro`'s `retro_run` has already
        // polled the frontend before calling `on_run`, and a second poll per
        // frame was pure overhead (libretro audit §2.5).
        //
        // Port 0 → Player 1, Port 1 → Player 2; with the Four Score option,
        // ports 2 and 3 → Players 3 and 4.
        let jp0 = read_joypad(ctx, 0);
        let jp1 = read_joypad(ctx, 1);
        let pads = [nes_buttons(jp0), nes_buttons(jp1)];
        let four_score = self.options.four_score;
        let options = self.options;
        let dip_base = self.vs_dip_base[0];
        let correction_base = self.correction_base;
        let mirroring_base = self.mirroring_base;
        let b34 = four_score.then(|| (joypad_to_buttons(ctx, 2), joypad_to_buttons(ctx, 3)));
        // Which ports the frontend has set to a lightgun, captured before the
        // mutable borrow of `self.nes` below.
        let zapper_ports = self.lightgun_ports();
        // A Vs. System cartridge's coin and service inputs, from L and R on
        // ports 1-2 (see `VsPanel`); nothing for any other cartridge.
        let vs = match self.nes.as_ref() {
            Some(nes) if nes.is_vs_system() => {
                let none = JoypadState::empty();
                Some(self.vs_panel.step([jp0, jp1, none, none], 2, nes.frame()))
            }
            _ => None,
        };
        {
            let Some(nes) = self.nes.as_mut() else {
                return;
            };
            apply_console_options(nes, options, dip_base, correction_base, mirroring_base);
            if let Some(frame) = vs {
                VsPanel::apply_single(frame, nes);
            }
            // Test-only: stands in for an internal error inside a frame, so the
            // C-ABI harness can prove `contained` stops it at this layer.
            #[cfg(test)]
            assert!(
                !INJECT_PANIC_IN_RUN.swap(false, std::sync::atomic::Ordering::SeqCst),
                "injected by the C-ABI harness"
            );
            apply_pads(nes, pads, b34);
            // A Zapper occupies a port INSTEAD of a joypad, but the joypad write
            // above is harmless and deliberate: the Zapper's own byte is assembled
            // from what it holds, and leaving the pad state written keeps a port that
            // the user switches back to a joypad mid-session from reading stale.
            //
            // The console has exactly two controller ports, so a lightgun assignment
            // on port 3 or 4 is not read.
            let mut held = [DeviceInput::None; 2];
            for ((held, is_gun), port) in held.iter_mut().zip(zapper_ports).zip(0..) {
                if is_gun {
                    *held = poll_zapper(ctx, port);
                }
            }
            nes.hold_devices(held);
            if nes.is_vs_system() && (zapper_ports[0] || zapper_ports[1]) {
                // The one gun takes the right stick's place on $4016, so the buttons are
                // the left one's, on $4017: either port's pad presses them, or a gun on
                // port 2 would leave a player with a pad on port 1 without any.
                nes.set_buttons(1, one_stick(pads));
            }
            // Advance the emulator by precisely one frame (the core's one-clock
            // scheduler drives CPU/PPU/APU progression). The returned framebuffer borrow is
            // dropped immediately; we re-read it below via `framebuffer()` to keep the
            // video copy disjoint from the audio drain.
            nes.run_frame();
        }
        if let (Some(unit), Some(nes)) = (self.shared_unit.as_mut(), self.nes.as_ref()) {
            let stored = unit.tick(nes, write_file_atomically);
            self.say_if_not_stored(stored);
        }
        self.video_buffer.clear();
        let Some(nes) = self.nes.as_ref() else {
            return;
        };
        self.video_buffer.extend_from_slice(nes.framebuffer());
        for chunk in self.video_buffer.as_chunks_mut::<4>().0 {
            chunk.swap(0, 2); // RGBA8 → XRGB8888 (in-memory B G R X).
        }
        ctx.draw_frame(&self.video_buffer, NES_W as u32, NES_H as u32, NES_W * 4);

        self.audio_float_buffer.resize(4096, 0.0);
        let Some(nes) = self.nes.as_mut() else {
            return;
        };
        let produced = nes.drain_audio_into(&mut self.audio_float_buffer);
        if !Self::is_fastforwarding(ctx) {
            self.push_audio(ctx, produced);
        }
    }

    /// The Vs. `DualSystem` present path: step BOTH consoles, compose their two
    /// 256x240 framebuffers side-by-side into a single 512x240 XRGB8888 image, and
    /// present it. Only the MAIN console's audio is played (one stream, matching the
    /// desktop frontend); the SUB console's APU ring is drained-and-discarded to keep
    /// it bounded. The deterministic core is untouched — this is a parallel present.
    fn run_dual(&mut self, ctx: &mut RunContext) {
        // Input was already polled by `retro_run`; see `run_single`.
        // Ports 0/1 drive the MAIN console's P1/P2; ports 2/3 the SUB console's.
        let pads = [
            read_joypad(ctx, 0),
            read_joypad(ctx, 1),
            read_joypad(ctx, 2),
            read_joypad(ctx, 3),
        ];
        // Both panels of the cabinet: coins and service on L and R.
        let options = self.options;
        let dip_base = self.vs_dip_base;
        {
            let Some(dual) = self.dual.as_mut() else {
                return;
            };
            apply_cabinet_options(dual, options, dip_base);
            // The pulse is timed on the MAIN console's frame counter; the two
            // consoles advance together, one frame each per call.
            let vs = self.vs_panel.step(pads, 4, dual.main().frame());
            VsPanel::apply_dual(vs, dual);
            for (port, pad) in pads.into_iter().enumerate() {
                dual.set_buttons(port, nes_buttons(pad));
            }
            dual.run_frame();
        }
        self.compose_dual();
        ctx.draw_frame(&self.video_buffer, DUAL_W as u32, NES_H as u32, DUAL_W * 4);

        // Main console audio (the presented stream).
        self.audio_float_buffer.resize(4096, 0.0);
        let Some(dual) = self.dual.as_mut() else {
            return;
        };
        let produced = dual
            .main_mut()
            .drain_audio_into(&mut self.audio_float_buffer);
        if !Self::is_fastforwarding(ctx) {
            self.push_audio(ctx, produced);
        }

        // Bound the SUB console's APU buffer even though its audio is not played:
        // drain it into a small stack scratch, looping until a partial fill signals
        // the ring is empty. Stack-allocated, so no heap traffic on the hot path.
        let mut scratch = [0.0f32; 1024];
        let Some(dual) = self.dual.as_mut() else {
            return;
        };
        while dual.sub_mut().drain_audio_into(&mut scratch) == scratch.len() {}
    }

    /// Compose the dual cabinet's two framebuffers into `video_buffer` as a 512x240
    /// XRGB8888 image (MAIN on the left, SUB on the right). Pre-sized once so the
    /// `resize` never reallocates.
    ///
    /// The scanline loop writes all four bytes of every pixel in both halves
    /// of every row, so nothing the buffer held before survives. It is
    /// therefore sized only when its length is wrong (the first dual frame
    /// after a single-console one, or after `retro_unload_game` cleared it),
    /// not cleared and zero-filled every frame: that was 491,520 bytes of
    /// zeros per frame, all overwritten (v2.9.2 audit AUD-19; pinned by
    /// `compose_dual_overwrites_every_byte_whatever_the_buffer_held`).
    fn compose_dual(&mut self) {
        const LEN: usize = DUAL_W * NES_H * 4;
        if self.video_buffer.len() != LEN {
            self.video_buffer.clear();
            self.video_buffer.resize(LEN, 0);
        }
        let Some(dual) = self.dual.as_ref() else {
            return;
        };
        let main = dual.main_framebuffer();
        let sub = dual.sub_framebuffer();
        for y in 0..NES_H {
            let src = y * NES_W * 4;
            let dst = y * DUAL_W * 4;
            // Left half ← MAIN, right half ← SUB. Each half is one NES scanline.
            let (left, right) = self.video_buffer[dst..dst + DUAL_W * 4].split_at_mut(NES_W * 4);
            blit_scanline_rgba_to_xrgb(left, &main[src..src + NES_W * 4]);
            blit_scanline_rgba_to_xrgb(right, &sub[src..src + NES_W * 4]);
        }
    }
}

/// Frames between the game first writing to an FDS disk and the disk being
/// written to its save file: one second at 60 Hz. A disk-write sequence
/// spans many frames, so writing on every dirty frame would rewrite the
/// whole image dozens of times per in-game save.
const FDS_FLUSH_FRAMES: u32 = 60;

/// How many contents of the disk's save file are remembered, by digest: more than an hour of
/// a game that writes all the time. Until v3.8.4 the disks themselves were kept, eight of
/// them, so a step back to before a write of eight seconds left the later content in the
/// file.
const FDS_FILED: usize = 4096;

/// `digest` is what the file holds now, so it comes last.
///
/// The first one is the disk that was booted. It stays where it is, also when the file goes
/// back to it: a state from the start of the session is a likely one.
fn remember_filed(filed: &mut Vec<u64>, digest: u64) {
    if filed.last() == Some(&digest) {
        return;
    }
    let again = filed.iter().skip(1).position(|&known| known == digest);
    if let Some(at) = again {
        // The later ones stay known: a state of theirs may be loaded next.
        filed.remove(at + 1);
    } else if filed.len() == FDS_FILED {
        filed.remove(1);
    }
    filed.push(digest);
}

/// What a disk is known by in [`RustyNesLibretro::fds_filed`]. Only this session's own disks
/// are compared, so nobody chooses the contents.
fn disk_digest(image: &[u8]) -> u64 {
    use std::hash::Hasher as _;
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    hasher.write(image);
    hasher.finish()
}

/// The save file for the FDS disk whose ORIGINAL image hashes to `sha256`:
/// `<save directory>/RustyNES/<sha256 in hex>.fds.sav`. `None` without a
/// save directory.
///
/// The name and contents match the desktop frontend's `.fds.sav`
/// (`<data dir>/fds-saves/<hex>.fds.sav`, the headerless image from
/// `Nes::disk_image_bytes`), so a save can be copied between the two. The
/// hash of the original image, not of the current one, is the key: the
/// image changes every time the game saves.
fn fds_save_path(
    save_dir: Option<&std::path::Path>,
    sha256: &[u8; 32],
) -> Option<std::path::PathBuf> {
    use std::fmt::Write as _;
    let mut hex = String::with_capacity(64);
    for byte in sha256 {
        let _ = write!(hex, "{byte:02x}");
    }
    save_dir.map(|dir| dir.join("RustyNES").join(format!("{hex}.fds.sav")))
}

/// Write `bytes` to `path` via a temporary file in the same directory and a
/// rename, creating the directory first. A crash mid-write leaves the old
/// file, not a truncated one; the rename replaces an existing file on every
/// platform `std` supports.
///
/// The data is `sync_all`ed before the rename (agy on #561). `fs::write`
/// leaves it in the page cache, and a filesystem may commit the rename's
/// directory entry before the data, so a power loss just after the rename
/// could leave an empty `.fds.sav` in place of the old one -- the outcome the
/// temporary file exists to prevent. A failed write removes the temporary
/// file rather than leaving it beside the save.
///
/// On Unix the parent directory is synced after the rename (agy on #561), as
/// the desktop's `write_atomic` does: the rename is a directory change, and
/// without it the new entry may not survive a power loss. A filesystem that
/// does not offer a directory `fsync` (`EINVAL`, `ENOTSUP`, `EBADF`) is not a
/// failure. Any other error is returned even though the file was replaced,
/// which here only leaves the disk marked dirty, so the next flush writes it
/// again.
fn write_file_atomically(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write as _;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = std::path::PathBuf::from(tmp);
    let written = std::fs::File::create(&tmp).and_then(|mut file| {
        file.write_all(bytes)?;
        file.sync_all()
    });
    if let Err(e) = written {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    std::fs::rename(&tmp, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })?;
    #[cfg(unix)]
    {
        let dir = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| std::path::Path::new("."));
        match std::fs::File::open(dir).and_then(|d| d.sync_all()) {
            Err(e)
                if !matches!(
                    e.kind(),
                    std::io::ErrorKind::InvalidInput | std::io::ErrorKind::Unsupported
                ) && e.raw_os_error() != Some(libc::EBADF) =>
            {
                return Err(e);
            }
            _ => {}
        }
    }
    Ok(())
}

/// The largest disk save read: the phones' bound, and far above any disk
/// (a side is 65,500 bytes).
const MAX_DISK_SAVE: u64 = 16 * 1024 * 1024;

/// Read a disk save, refusing what is no regular file (opening a FIFO waits for
/// a writer, for ever) and more than [`MAX_DISK_SAVE`] bytes, whatever the
/// metadata said (v3.8.2). Either is an error like any other here: the save is
/// left alone.
fn read_disk_save(path: &std::path::Path) -> std::io::Result<Vec<u8>> {
    use std::io::Read as _;
    let meta = std::fs::metadata(path)?;
    if !meta.is_file() {
        return Err(std::io::Error::other("not a regular file"));
    }
    if meta.len() > MAX_DISK_SAVE {
        return Err(std::io::Error::other("too large for a disk"));
    }
    let mut bytes = Vec::new();
    std::fs::File::open(path)?
        .take(MAX_DISK_SAVE + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_DISK_SAVE {
        return Err(std::io::Error::other("too large for a disk"));
    }
    Ok(bytes)
}

/// The copies [`set_aside`] keeps of one save.
const SET_ASIDE_COPIES: u32 = 9;

/// Keep `bytes`, the content of a save that did not parse, beside `path`
/// before the save is written over (v3.8.2). Returns the copy.
///
/// `<path>.corrupt.bak`, the desktop's name for it, then `.corrupt.2.bak` and
/// on: a later damaged save must not cost an earlier copy, which may be the one
/// worth repairing. The same bytes are kept once, so opening the game again
/// adds nothing. In the directory of the save itself, the only one the core
/// writes in.
///
/// # Errors
///
/// The copy could not be written, or every name is taken; the file at `path`
/// must then not be written.
fn set_aside(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<std::path::PathBuf> {
    let mut free = None;
    for n in 1..=SET_ASIDE_COPIES {
        let mut copy = path.as_os_str().to_owned();
        copy.push(match n {
            1 => ".corrupt.bak".to_owned(),
            n => format!(".corrupt.{n}.bak"),
        });
        let copy = std::path::PathBuf::from(copy);
        match std::fs::symlink_metadata(&copy) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                free.get_or_insert(copy);
            }
            Err(e) => return Err(e),
            // A link to the save itself would go with it: not a copy.
            Ok(meta)
                if meta.is_file()
                    && meta.len() == bytes.len() as u64
                    && std::fs::read(&copy).is_ok_and(|kept| kept == bytes) =>
            {
                return Ok(copy);
            }
            Ok(_) => {}
        }
    }
    if let Some(copy) = free {
        write_file_atomically(&copy, bytes)?;
        return Ok(copy);
    }
    Err(std::io::Error::other("every name for a copy is taken"))
}

/// Hand the frontend the disk-control interface: the extended one (with
/// side labels) when it reports interface version 1 or later, else the v0
/// one (libretro re-audit NL-07).
///
/// Until v2.9.0 only v0 was registered (`enable_disk_control_interface`),
/// and v0 has no `get_image_label`, so the "Side A" / "Side B" labels never
/// reached a frontend. `rust-libretro`'s own extended registration is not
/// used, because its label callback copies the label with no terminating
/// NUL and no null check on the buffer (libretro audit L-1.5); the label
/// entry below is [`disk_image_label`] instead, and every other entry is
/// `rust-libretro`'s trampoline, exactly as the v0 path registers it.
///
/// `set_initial_image` and `get_image_path` are left NULL, which libretro.h
/// allows ("Optional - may be NULL"). With both present the frontend records
/// the last side used and asks for it at the next load; an FDS game boots
/// from side A, and a single `.fds` container has no per-side file path to
/// check the request against, so the core declines that feature.
///
/// # Safety
///
/// `cb` must be the frontend's environment callback, valid for the call.
unsafe fn register_disk_control(cb: retro_environment_t) {
    // SAFETY: the caller guarantees `cb`. Both calls pass structs of
    // `extern "C"` function pointers that live for the process; the
    // frontend copies the struct during the call.
    unsafe {
        if rust_libretro::environment::get_disk_control_interface_version(cb) >= 1
            && rust_libretro::environment::set_disk_control_ext_interface(
                cb,
                retro_disk_control_ext_callback {
                    set_eject_state: Some(rust_libretro::retro_set_eject_state_callback),
                    get_eject_state: Some(rust_libretro::retro_get_eject_state_callback),
                    get_image_index: Some(rust_libretro::retro_get_image_index_callback),
                    set_image_index: Some(rust_libretro::retro_set_image_index_callback),
                    get_num_images: Some(rust_libretro::retro_get_num_images_callback),
                    replace_image_index: Some(rust_libretro::retro_replace_image_index_callback),
                    add_image_index: Some(rust_libretro::retro_add_image_index_callback),
                    set_initial_image: None,
                    get_image_path: None,
                    get_image_label: Some(disk_image_label),
                },
            )
        {
            return;
        }
        rust_libretro::environment::set_disk_control_interface(
            cb,
            retro_disk_control_callback {
                set_eject_state: Some(rust_libretro::retro_set_eject_state_callback),
                get_eject_state: Some(rust_libretro::retro_get_eject_state_callback),
                get_image_index: Some(rust_libretro::retro_get_image_index_callback),
                set_image_index: Some(rust_libretro::retro_set_image_index_callback),
                get_num_images: Some(rust_libretro::retro_get_num_images_callback),
                replace_image_index: Some(rust_libretro::retro_replace_image_index_callback),
                add_image_index: Some(rust_libretro::retro_add_image_index_callback),
            },
        );
    }
}

/// The log line for a save state `retro_unserialize` refused (v2.9.9
/// re-audit NL-11), phrased for the user reading the frontend's log.
///
/// Until v2.9.9 the core dropped the [`SnapshotError`] and returned a bare
/// `false`, so the frontend could show only its own generic failure, although
/// v2.9.8's CHANGELOG promises a pre-v2.9.8 state "is refused with a clear
/// error". The common case gets its own wording: v2.9.8 (ADR 0042) stopped
/// reading container formats below [`MIN_FORMAT_VERSION`], so a state saved
/// by RustyNES v2.9.7 or earlier can only be replaced, not converted. Every
/// other refusal (a different game's or board's state, a truncated or
/// damaged file) carries the core's own reason.
///
/// This runs only when a restore FAILS. Run-ahead, rewind and netplay hand
/// the core its own states, which do not fail, so nothing here is on the
/// per-frame path.
///
/// [`SnapshotError`]: rustynes_core::save_state::SnapshotError
/// [`MIN_FORMAT_VERSION`]: rustynes_core::save_state::MIN_FORMAT_VERSION
fn refused_state_message(err: &rustynes_core::save_state::SnapshotError) -> String {
    use rustynes_core::save_state::SnapshotError;
    match err {
        SnapshotError::FormatTooOld { got, min } => format!(
            "save state refused: it is from an older RustyNES (container format {got}; \
             this core reads format {min} and later, so states saved by RustyNES v2.9.7 \
             or earlier cannot be loaded); re-record it from the game or an in-game save. \
             The running game was left as it was."
        ),
        other => format!(
            "save state refused: {other}. It may be from a different game or core version, \
             or damaged. The running game was left as it was."
        ),
    }
}

/// The label of FDS side `index`: "Side A" to "Side Z", then "Side 27" and
/// so on. `index` comes from the frontend, so it is bounded rather than
/// added to `b'A'` (which would overflow `u8` past 'Z').
fn side_label(index: u32) -> String {
    match u8::try_from(index) {
        Ok(i) if i < 26 => format!("Side {}", char::from(b'A' + i)),
        _ => format!("Side {}", index.saturating_add(1)),
    }
}

/// `retro_get_image_label_t` for the extended disk-control interface.
///
/// libretro.h: returns `false` if `index` is invalid (`>= get_num_images()`)
/// or the label is otherwise unavailable. The label is written as a C
/// string, truncated to `len - 1` bytes so the terminating NUL always fits.
/// A null or zero-length buffer is refused without a write.
unsafe extern "C" fn disk_image_label(
    index: std::os::raw::c_uint,
    label: *mut std::os::raw::c_char,
    len: usize,
) -> bool {
    if label.is_null() || len == 0 {
        return false;
    }
    // SAFETY: `rust-libretro`'s own trampoline, the one registered as
    // `get_num_images` beside this function. It reads the core instance,
    // which exists: this function is only reachable through the interface
    // `on_set_environment` registered on that instance, and a frontend
    // calls disk control between, never during, other core calls.
    let sides = unsafe { rust_libretro::retro_get_num_images_callback() };
    if index >= sides {
        return false;
    }
    let text = side_label(index);
    let n = text.len().min(len - 1);
    // SAFETY: `label` is non-null and, per libretro.h, valid for `len`
    // bytes of writes for the duration of the call; `n + 1 <= len`.
    unsafe {
        std::ptr::copy_nonoverlapping(text.as_ptr(), label.cast::<u8>(), n);
        *label.add(n) = 0;
    }
    true
}

/// The CPU address of the stock PRG-RAM window (and of the FDS RAM
/// adapter's). A cartridge's own window comes from `Nes::sram_cpu_window`,
/// which is `$6000` and 8 KiB on every board but mapper 199.
const PRG_RAM_BASE: usize = 0x6000;

/// The Famicom Disk System's RAM adapter maps 32 KiB at `$6000-$DFFF`.
const FDS_RAM_WINDOW: usize = 0x8000;

/// The `RETRO_ENVIRONMENT_SET_MEMORY_MAPS` descriptors for one console.
///
/// * **WRAM**: 2 KiB at `$0000`, `SYSTEM_RAM`.
/// * **PRG-RAM**: the cartridge RAM (`Nes::sram`), when there is any, in
///   two views (libretro re-audit NL-02, NL-06):
///   - the CPU's own window, where `Nes::sram_cpu_window` says the board
///     maps `sram()[0]`: 8 KiB at `$6000` on almost every board (32 KiB, to
///     `$DFFF`, for the FDS; 12 KiB at `$5000` for mapper 199's FS309), or
///     the whole buffer when it is smaller. Until v2.9.0 this was
///     one descriptor `{start: $6000, select: 0, len: sram_len}` for every
///     size, so a 64 KiB buffer claimed `$6000-$15FFF` (past the 16-bit bus),
///     a 32 KiB one claimed PRG-ROM at `$8000-$DFFF`, and a 73,728-byte one
///     broke libretro.h's rule that `select == 0` needs a power-of-two `len`.
///     The window shows the buffer's first bytes, which is what `$6000-$7FFF`
///     reads on these boards until they switch banks; a descriptor is
///     registered once at load and cannot follow a bank switch, so a board
///     that banks its RAM is shown bank 0 here, as before;
///   - when the buffer is larger than the window, the WHOLE buffer in its own
///     `"SRAM"` address space, byte `n` at address `n`, so a cheat search or
///     an achievement reaches the banks the window does not show.
///
///   Both are cut into aligned power-of-two pieces by [`push_aligned`].
///
///   Both views carry `SAVE_RAM` only when the header declares a battery
///   (`Nes::has_battery`); volatile work RAM is described with no flag, so it
///   stays visible and is not mistaken for a save.
/// * **CIRAM**: nametable RAM on the PPU's own bus, in a named `"PPU"` space.
///   A four-screen machine's other 2 KiB follows at `$2800` (v3.8.0).
///
/// Every descriptor points at the same fixed-size buffer the legacy
/// `retro_get_memory_data` path exposes, and libretro.h's "the same byte, the
/// same pointer" rule holds because both PRG-RAM views use the buffer's base
/// with an `offset`.
fn memory_descriptors(nes: &mut Nes) -> Vec<retro_memory_descriptor> {
    let mut descriptors = Vec::with_capacity(6);
    let wram = nes.wram_mut();
    descriptors.push(retro_memory_descriptor {
        flags: u64::from(RETRO_MEMDESC_SYSTEM_RAM),
        ptr: wram.as_mut_ptr().cast::<std::os::raw::c_void>(),
        offset: 0,
        start: 0x0000,
        select: 0,
        disconnect: 0,
        len: wram.len(),
        addrspace: std::ptr::null(),
    });

    let is_fds = nes.disk_side_count() > 0;
    let flags = if nes.has_battery() {
        u64::from(RETRO_MEMDESC_SAVE_RAM)
    } else {
        0
    };
    // Where the board puts `sram()[0]` on the CPU bus (v3.7.2): `$6000` and
    // 8 KiB on almost every cartridge, but mapper 199's FS309 maps the low
    // 12 KiB of its RAM at `$5000-$7FFF`, so describing its byte 0 as `$6000`
    // would hand achievements and cheat searches the bytes 4 KiB away from
    // the ones the game reads. The FDS adapter's 32 KiB is the disk system's.
    let (cpu_base, cpu_window) = if is_fds {
        (PRG_RAM_BASE, FDS_RAM_WINDOW)
    } else {
        let (base, len) = nes.sram_cpu_window();
        (usize::from(base), len)
    };
    let sram = nes.sram_mut();
    let sram_len = sram.len();
    if sram_len > 0 {
        let ptr = sram.as_mut_ptr().cast::<std::os::raw::c_void>();
        let cpu_len = sram_len.min(cpu_window);
        push_aligned(
            &mut descriptors,
            flags,
            ptr,
            cpu_base,
            cpu_len,
            std::ptr::null(),
        );
        if sram_len > cpu_len {
            push_aligned(
                &mut descriptors,
                flags,
                ptr,
                0,
                sram_len,
                SRAM_ADDRSPACE.as_ptr(),
            );
        }
    }

    // Nametable RAM (CIRAM) lives on the PPU's own internal address bus, not
    // the CPU's: on the CPU bus, $2000-$2007 are the PPU MMIO registers
    // (PPUCTRL/PPUMASK/etc.), not video RAM. Registering this under the
    // blank/default (CPU) address space at $2000 would therefore be
    // misleading, so it gets its own named "PPU" address space instead —
    // the same convention `libretro.h` documents for other genuinely
    // separate buses (e.g. the SNES SPC700 audio coprocessor's "S" space).
    let vram = nes.vram_mut();
    descriptors.push(retro_memory_descriptor {
        flags: u64::from(RETRO_MEMDESC_VIDEO_RAM),
        ptr: vram.as_mut_ptr().cast::<std::os::raw::c_void>(),
        offset: 0,
        start: 0x2000,
        select: 0,
        disconnect: 0,
        len: vram.len(),
        addrspace: PPU_ADDRSPACE.as_ptr(),
    });
    // v3.8.0: the other two screens of a four-screen machine, where they are on
    // the same bus. CIRAM then keeps `$2000-$27FF` alone.
    if let Some(ram) = nes.four_screen_ram_mut() {
        descriptors.push(retro_memory_descriptor {
            flags: u64::from(RETRO_MEMDESC_VIDEO_RAM),
            ptr: ram.as_mut_ptr().cast::<std::os::raw::c_void>(),
            offset: 0,
            start: 0x2800,
            select: 0,
            disconnect: 0,
            len: ram.len(),
            addrspace: PPU_ADDRSPACE.as_ptr(),
        });
    }
    descriptors
}

/// Describe buffer bytes `0..len` (from `ptr`) at addresses
/// `start..start + len` of `addrspace`, as descriptors each a power of two
/// long and starting on a multiple of their own length.
///
/// libretro.h requires a power-of-two `len` whenever `select` is zero, and
/// with `select` zero the frontend has to work out which addresses a
/// descriptor claims from `start` and `len` alone. A region that is aligned
/// to its own length is unambiguous under any reading of that rule; an
/// unaligned one (the FDS's 32 KiB at `$6000`) is not. So the range is cut at
/// its largest aligned power-of-two pieces: `$6000 + 32 KiB` becomes 8 KiB at
/// `$6000`, 16 KiB at `$8000` and 8 KiB at `$C000`, and a 73,728-byte buffer
/// at 0 becomes 64 KiB at 0 and 8 KiB at 65,536. Every piece points at the
/// buffer's base with an `offset`, which libretro.h asks for ("the same byte,
/// the same pointer").
fn push_aligned(
    out: &mut Vec<retro_memory_descriptor>,
    flags: u64,
    ptr: *mut std::os::raw::c_void,
    start: usize,
    len: usize,
    addrspace: *const std::os::raw::c_char,
) {
    let mut done = 0;
    while done < len {
        let addr = start + done;
        // The largest power of two that both divides `addr` (alignment) and
        // fits in what is left. `addr == 0` is aligned to anything.
        let by_alignment = if addr == 0 {
            usize::MAX
        } else {
            1_usize << addr.trailing_zeros()
        };
        let by_length = 1_usize << (len - done).ilog2();
        let piece = by_alignment.min(by_length);
        out.push(retro_memory_descriptor {
            flags,
            ptr,
            offset: done,
            start: addr,
            select: 0,
            disconnect: 0,
            len: piece,
            addrspace,
        });
        done += piece;
    }
}

/// The bytes of a game passed through the standard `retro_game_info`.
///
/// `need_fullpath` is false, so a frontend normally loads the file and passes
/// `data`; one that passes only `path` is served by reading the file here,
/// which libretro.h permits. Every pointer is checked before use.
fn standard_game_bytes(game: &retro_game_info) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    if !game.data.is_null() && game.size > 0 {
        // SAFETY: `data` is non-null and `size` non-zero (checked above), and
        // libretro.h guarantees `size` readable bytes for the duration of
        // `retro_load_game`, which is the only caller.
        let bytes = unsafe { std::slice::from_raw_parts(game.data.cast::<u8>(), game.size) };
        return Ok(bytes.to_vec());
    }
    let path =
        standard_game_path(game).ok_or("the frontend supplied neither game data nor a path")?;
    std::fs::read(&path).map_err(|e| format!("could not read {path}: {e}").into())
}

/// The `path` of a standard `retro_game_info`, when present and valid UTF-8.
fn standard_game_path(game: &retro_game_info) -> Option<String> {
    if game.path.is_null() {
        return None;
    }
    // SAFETY: `path` is non-null (checked above); libretro.h defines it as a
    // NUL-terminated UTF-8 string valid for the duration of `retro_load_game`.
    unsafe { CStr::from_ptr(game.path) }
        .to_str()
        .ok()
        .map(str::to_owned)
}

/// Whether `rom` carries a Famicom Disk System signature: the fwNES container
/// header (`"FDS\x1A"`) or a raw side, which opens with the disk-info block
/// `\x01*NINTENDO-HVC*`. These are the two forms the FDS loader accepts. An
/// iNES / NES 2.0 image always opens with `"NES\x1A"`, so it can match
/// neither, and trusting the signature over a missing or wrong extension
/// cannot misroute a cartridge.
fn has_fds_signature(rom: &[u8]) -> bool {
    rom.starts_with(b"FDS\x1A") || rom.get(..15) == Some(b"\x01*NINTENDO-HVC*".as_slice())
}

/// The rhythm ROM found in the system directory.
#[derive(Debug)]
struct FoundRhythmRom {
    rom: rustynes_core::rustynes_apu::ymf288::RhythmRom,
    /// Which of the two names it was found under.
    path: std::path::PathBuf,
    /// For a file that is not the expected one, the start of its SHA-256 in
    /// hex, so the player can compare; `None` for the expected ROM.
    unexpected: Option<String>,
}

/// v3.7.5 (D9) — the EPSM's rhythm ROM from the frontend's system directory,
/// under either name emulators use for it, and whether it is the expected one.
/// `Err` says why there is none, for the player.
fn rhythm_rom_from_dir(dir: Option<&std::path::Path>) -> Result<FoundRhythmRom, String> {
    use rustynes_core::rhythm_rom::{FILE_NAMES, ROM_SIZE, RhythmStatus, classify, to_core};
    use std::io::Read as _;
    let missing = || {
        format!(
            "EPSM game: its drums are silent without {} in the system directory.",
            FILE_NAMES[0]
        )
    };
    let dir = dir.ok_or_else(missing)?;
    // The first name present. Only "not found" moves on to the next: any other
    // error (permissions, a directory by that name) is the player's to fix and
    // is reported as itself.
    let mut found = None;
    for name in FILE_NAMES {
        let path = dir.join(name);
        match std::fs::metadata(&path) {
            Ok(meta) if meta.is_file() => {
                found = Some((meta.len(), path));
                break;
            }
            Ok(_) => {
                return Err(format!(
                    "EPSM rhythm ROM {} is not a file; the drums are silent.",
                    path.display()
                ));
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => {
                return Err(format!(
                    "EPSM rhythm ROM {} unreadable: {e}; the drums are silent.",
                    path.display()
                ));
            }
        }
    }
    let Some((len, path)) = found else {
        return Err(missing());
    };
    // Then at most one byte past the size is read.
    if len != ROM_SIZE as u64 {
        return Err(format!(
            "EPSM rhythm ROM {} is {len} bytes, not {ROM_SIZE}; the drums are silent.",
            path.display()
        ));
    }
    let mut bytes = Vec::new();
    std::fs::File::open(&path)
        .and_then(|f| f.take(ROM_SIZE as u64 + 1).read_to_end(&mut bytes))
        .map_err(|e| {
            format!(
                "EPSM rhythm ROM {} unreadable: {e}; the drums are silent.",
                path.display()
            )
        })?;
    let unexpected = match classify(&bytes) {
        RhythmStatus::WrongSize(n) => {
            return Err(format!(
                "EPSM rhythm ROM {} is {n} bytes, not {ROM_SIZE}; the drums are silent.",
                path.display()
            ));
        }
        RhythmStatus::Recognized => None,
        RhythmStatus::Unverified(hash) => {
            Some(hash[..8].iter().fold(String::new(), |mut hex, b| {
                use std::fmt::Write as _;
                let _ = write!(hex, "{b:02x}");
                hex
            }))
        }
    };
    let rom = to_core(&bytes).ok_or_else(missing)?;
    Ok(FoundRhythmRom {
        rom,
        path,
        unexpected,
    })
}

/// Whether a game passed through the standard `retro_game_info` is a Famicom
/// Disk System image: a `.fds` path, or the FDS signature in the bytes.
///
/// The signature is checked whenever the extension does not already say FDS,
/// including when a path is present: a frontend may pass a path with no
/// extension, such as a temporary file extracted from an archive (agy, #556).
/// Before, any path at all decided by extension alone, and such an image was
/// handed to the iNES parser and refused.
fn standard_game_is_fds(game: &retro_game_info, rom: &[u8]) -> bool {
    let fds_extension = standard_game_path(game).is_some_and(|path| {
        std::path::Path::new(&path)
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("fds"))
    });
    fds_extension || has_fds_signature(rom)
}

impl Core for RustyNesLibretro {
    fn get_info(&self) -> SystemInfo {
        SystemInfo {
            library_name: CString::new("RustyNES").unwrap(),
            library_version: CString::new(env!("CARGO_PKG_VERSION")).unwrap(),
            valid_extensions: CString::new("nes|fds|qd|unf|unif").unwrap(),
            need_fullpath: false,
            block_extract: false,
        }
    }

    fn on_get_av_info(&mut self, _ctx: &mut GetAvInfoContext) -> retro_system_av_info {
        // Frame rate is REGION-DEPENDENT and must be read from the loaded
        // cartridge, not assumed.
        //
        // This returned a hardcoded 60.0988 for every cartridge, which is the
        // NTSC rate. RustyNES has always emulated PAL and Dendy correctly --
        // `Nes::region()` reports them and `frame_duration()` gives 19.9972 ms
        // against NTSC's 16.6393 ms -- but the libretro core told the frontend
        // every game was NTSC. RetroArch paces the core from this figure, so a
        // PAL cartridge ran ~20% fast with audio pitched up to match, and
        // RetroArch's own A/V sync then fought a mismatch it had been misinformed
        // about. Nothing in the deterministic core was wrong; only what the
        // wrapper advertised.
        //
        // Reading the region here is sound because libretro guarantees
        // `retro_get_system_av_info` is called AFTER `retro_load_game`, so a
        // cartridge is loaded by the time this runs. Before load -- and for the
        // frontend's initial probe -- there is no cartridge to ask, so NTSC is
        // the honest default rather than a guess: it is the region the
        // overwhelming majority of dumps declare, and any real value replaces it
        // once a game is loaded.
        let fps = self
            .active_region()
            .map_or(FPS_NTSC, |region| match region {
                // 50.0070 Hz. PAL and Dendy share a frame duration in the core
                // (`FRAME_DURATION_PAL` == `FRAME_DURATION_DENDY`); they differ in
                // CPU/PPU clock division, not in frames per second.
                Region::Pal | Region::Dendy => FPS_PAL,
                Region::Ntsc => FPS_NTSC,
            });

        // The declared audio rate stays 44_100 -- `DEFAULT_SAMPLE_RATE`, which is
        // what `Nes::from_rom` builds the APU with, so the figure below and the
        // samples actually produced cannot disagree.
        //
        // Deliberately NOT raised to 48 kHz. The BLEP synthesizes band-limited
        // output directly at whatever target rate it is given and the mixer
        // designs its one-poles from `fs`, so the DSP is rate-agnostic -- and a
        // matched-normalized-frequency SFDR measurement confirms it: 81.6 dB at
        // 44.1 kHz versus 82.2 dB at 48 kHz, i.e. equivalent. There is therefore
        // no accuracy being left on the table, while 44_100 is the ONLY rate at
        // which this project's audio is actually verified (the SFDR gate, the
        // expansion-audio decibel oracle, and the mixer filter tests are all
        // written at it). Advertising an unverified operating point to gain
        // nothing measurable is the kind of claim module 20 exists to prevent.
        retro_system_av_info {
            geometry: retro_game_geometry {
                base_width: 256,
                base_height: 240,
                // max_width is 512 so a Vs. DualSystem cabinet's 512x240 side-by-side
                // present fits without a geometry renegotiation: RetroArch honors a
                // per-frame width up to max_width, so a single-console 256x240 frame and
                // a dual 512x240 frame both draw correctly against the same AV info.
                max_width: DUAL_W as u32,
                max_height: 240,
                // Keyed on what is actually loaded, for the same reason `fps` is:
                // a cabinet presents a 512-wide frame, so it needs twice the
                // display aspect of a single console. A single fixed value cannot
                // be right for both, and `0.0` (derive from pixel dimensions) is
                // right for neither, because it assumes square pixels.
                #[allow(clippy::cast_possible_truncation)]
                aspect_ratio: if self.dual.is_some() {
                    DAR_DUAL as f32
                } else {
                    DAR_SINGLE as f32
                },
            },
            timing: retro_system_timing {
                fps,
                sample_rate: f64::from(rustynes_core::DEFAULT_SAMPLE_RATE),
            },
        }
    }

    /// Report the cartridge's region to the frontend.
    ///
    /// Previously left at `rust_libretro`'s default, which is an unconditional
    /// `RETRO_REGION_NTSC` — so RetroArch was told every cartridge was NTSC even
    /// when the header said otherwise. Paired with the hardcoded 60.0988 fps
    /// above, a PAL game was misdescribed on both axes at once.
    fn on_get_region(&mut self, _ctx: &mut GetRegionContext) -> std::os::raw::c_uint {
        match self.active_region() {
            Some(Region::Pal | Region::Dendy) => RETRO_REGION_PAL,
            // No cartridge loaded, or a genuine NTSC one. libretro has no
            // "unknown" region, so NTSC is the required answer rather than a
            // chosen one.
            _ => RETRO_REGION_NTSC,
        }
    }

    fn on_set_environment(&mut self, _initial: bool, ctx: &mut SetEnvironmentContext) {
        // SAFETY: The Libretro API guarantees that the context provides a valid environment
        // callback pointer. `set_pixel_format` and `set_input_descriptors` invoke safe FFI
        // abstractions over that valid pointer.
        unsafe {
            let generic_ctx: GenericContext = (&*ctx).into();
            let cb = *generic_ctx.environment_callback();

            // Route the core's messages into the frontend's log. A frontend
            // that refuses the command leaves `log_printf` as `None`, and
            // `Self::log` falls back to stderr.
            self.log_printf = rust_libretro::environment::get_log_callback(cb)
                .ok()
                .flatten()
                .and_then(|c| c.log);

            // v3.7.4 (T-LIBRETRO-NOTICES): say once, as soon as the frontend's
            // log is known, where the licence and the third-party notices
            // are. The buildbot's archive carries only this library, so the
            // texts are inside it (`notices`); this line tells a user they are
            // there. It also reads both statics, which keeps them in any link.
            if self.log_printf.is_some() && !self.notices_logged {
                self.notices_logged = true;
                self.log(retro_log_level::RETRO_LOG_INFO, &notices::startup_line());
            }

            // XRGB8888 is preferred by RustyNES because it maps well to standard 32-bit GPU textures.
            if !rust_libretro::environment::set_pixel_format(cb, PixelFormat::XRGB8888) {
                self.log(
                    retro_log_level::RETRO_LOG_ERROR,
                    "Frontend rejected XRGB8888 pixel format. Colors will be broken.",
                );
            }

            // Name the buttons on all four ports; see `INPUT_DESCRIPTORS` for
            // why the table is a null-terminated `'static`.
            rust_libretro::environment::set_input_descriptors(cb, &INPUT_DESCRIPTORS.0);

            // Advertise the devices each port accepts, so RetroArch's
            // Controls menu offers "NES Zapper" instead of only a gamepad.
            //
            // Without this the `on_set_controller_port_device` hook below can
            // never fire for a light gun: the user has no way to select one. The
            // Zapper is offered on both ports because, while port 2 is where the
            // hardware and essentially every game put it, nothing prevents port 1
            // and there is no reason to forbid what the console permits.
            //
            // LIFETIME, and it is not symmetric — read before changing.
            //
            // RetroArch's handler `memcpy`s the OUTER `retro_controller_info`
            // array into its own storage, but that copy is SHALLOW: the `types`
            // pointers inside each entry are retained as-is and dereferenced
            // later, when the Controls menu is built. So:
            //
            //   * the outer array may live on the stack (it is copied), but
            //   * everything `types` points at MUST outlive this call.
            //
            // Hence `PAD_AND_GUN` / `PAD_ONLY` are `'static`. Building them as
            // locals compiled and appeared to work, and would have handed the
            // frontend dangling stack pointers to read at menu-open time.
            //
            // (The `set_input_descriptors` call above is NOT affected: RetroArch
            // walks that array during the call and retains only the `description`
            // string pointers, which are `'static` literals.)
            rust_libretro::environment::set_controller_info(cb, &CONTROLLER_INFO.ports());

            // Register the disk-control callback trampolines (on_set_eject_state,
            // on_get_image_index, etc. below) so RetroArch's Quick Menu → Disk
            // Control surfaces FDS multi-side swapping.
            register_disk_control(cb);

            if !self.options_declared {
                self.options_declared = self.declare_core_options(cb);
            }
        }
    }

    fn on_load_game(
        &mut self,
        game: Option<retro_game_info>,
        ctx: &mut LoadGameContext,
    ) -> Result<(), Box<dyn std::error::Error>> {
        // A new game starts unpoisoned: a panic in the previous one says
        // nothing about this one.
        self.poisoned = false;
        // A core built outside the supported paths (a bare `cargo build
        // --release`, whose workspace profile aborts) cannot contain a panic.
        // `build.rs` warns at build time; this says so in the frontend's log,
        // where a crash report would be read.
        if cfg!(panic = "abort") {
            self.log(
                retro_log_level::RETRO_LOG_WARN,
                "this core was built with panic = \"abort\"; an internal error will close \
                 the frontend. Build it with `make` in crates/rustynes-libretro or \
                 CARGO_PROFILE_RELEASE_PANIC=unwind.",
            );
        }
        self.contained(
            "retro_load_game",
            Err("internal error while loading the game".into()),
            |core| core.load_game(game, ctx),
        )
    }

    fn on_run(&mut self, ctx: &mut RunContext, _delta_us: Option<i64>) {
        // Two mutually-exclusive shapes: a single console, or a Vs. DualSystem
        // cabinet. The dual branch steps both consoles and presents a 512x240
        // side-by-side image; otherwise the classic single-console 256x240 path runs.
        self.contained("retro_run", (), |core| {
            if core::mem::take(&mut core.just_opened) {
                core.say_vs_notice();
            }
            if core.dual.is_some() {
                core.run_dual(ctx);
            } else if core.nes.is_some() {
                core.put_save_together();
                core.run_single(ctx);
                core.show_chips();
            }
            if let Some(message) = core.message.take() {
                let generic_ctx: GenericContext = (&*ctx).into();
                // SAFETY: `ctx` carries the frontend's own environment callback, valid for
                // the duration of `retro_run`; the text is copied into a C string that
                // outlives the call.
                unsafe {
                    let cb = *generic_ctx.environment_callback();
                    rust_libretro::environment::set_message(cb, &message, 480); // eight seconds
                }
            }
        });
    }

    /// Record the device the frontend assigned to a port.
    ///
    /// Previously the default no-op, so the core could not tell a joypad from a
    /// light gun. RustyNES has modelled the NES Zapper for a long time —
    /// `Nes::set_zapper` resolves the photodiode against the CRT beam — but the
    /// libretro wrapper polled joypads only, so light-gun games were unplayable
    /// through RetroArch despite the emulation being present and correct.
    fn on_set_controller_port_device(&mut self, port: u32, device: u32, _ctx: &mut GenericContext) {
        self.set_port_device(port, device);
    }

    /// Read the core options. `rust-libretro` calls this before
    /// `retro_load_game` and before any `retro_run` for which the frontend
    /// reports a change, so the settings are current on every frame. Every
    /// option is read, whichever form declared them: `GET_VARIABLE` answers
    /// by key either way.
    fn on_options_changed(&mut self, ctx: &mut OptionsChangedContext) {
        let generic_ctx: GenericContext = (&*ctx).into();
        // SAFETY: the context carries the frontend's environment callback for
        // the duration of this call; reading it performs no dereference.
        let cb = unsafe { *generic_ctx.environment_callback() };
        self.options = options::OptionValues::read(|key| {
            // SAFETY: `cb` is the frontend's, valid for this call; the
            // returned string is copied out before the next query.
            unsafe {
                rust_libretro::environment::get_variable(cb, key.to_str().unwrap_or_default())
            }
            .map(str::to_owned)
        });
    }

    /// Soft-reset the console — RetroArch's Restart, and the front-panel RESET
    /// button it stands for.
    ///
    /// This was never implemented, so it fell through to `rust_libretro`'s
    /// default, which is literally "do nothing". **RetroArch's Reset has been
    /// inert in this core for its entire existence**: the menu entry and the
    /// hotkey both appeared to work and did nothing at all.
    ///
    /// `Nes::reset` is the correct primitive rather than `power_cycle`:
    /// `retro_reset` means the RESET line, which preserves RAM contents and the
    /// CPU/PPU phase alignment the determinism contract depends on. A power cycle
    /// would additionally re-randomize power-on RAM, which is a different button
    /// the NES also has and libretro does not expose here.
    ///
    /// Game Genie codes deliberately survive. The Genie is a pass-through
    /// cartridge sitting between the console and the game, so its patches persist
    /// across a front-panel reset on real hardware; RetroArch likewise keeps
    /// cheats applied across a restart.
    fn on_reset(&mut self, _ctx: &mut ResetContext) {
        self.contained("retro_reset", (), |core| {
            if let Some(dual) = core.dual.as_mut() {
                // One cabinet, one RESET line: a Vs. DualSystem's two consoles share
                // the cabinet's reset, so resetting only `main` would desynchronize
                // the pair — and they are cross-wired, so a desynchronized cabinet is
                // not a state the hardware can be in.
                dual.main_mut().reset();
                dual.sub_mut().reset();
            } else if let Some(nes) = core.nes.as_mut() {
                nes.reset();
            }
        });
    }

    /// Release everything the core holds when the frontend shuts it down.
    ///
    /// `rust-libretro` keeps the core in a process-global instance that it
    /// never frees (libretro audit §1.4), so the default no-op here left the
    /// video, audio and snapshot buffers allocated until the process exited,
    /// even after `retro_deinit`. They are released here; a later
    /// `retro_init` + `retro_load_game` grows them again. A game is normally
    /// unloaded first, so the consoles are already gone; dropping them again is
    /// a no-op, kept so a frontend that skips `retro_unload_game` still frees
    /// them. Such a frontend also still holds the memory maps, which are
    /// withdrawn before the consoles go (v2.9.2 audit AUD-16); after a
    /// `retro_unload_game` there is nothing left to withdraw and no
    /// environment call is made.
    fn on_deinit(&mut self, ctx: &mut DeinitContext) {
        // SAFETY: `ctx` carries the frontend's own environment callback,
        // valid for the duration of `retro_deinit`; reading it performs no
        // dereference of its own.
        let cb = unsafe { *ctx.environment_callback() };
        self.withdraw_memory_maps(cb);
        // A frontend that skips `retro_unload_game` still keeps the disk's
        // saves.
        self.persist_last_fds_disk();
        self.fds_save_path = None;
        self.leave_shared_unit();
        self.nes = None;
        self.dual = None;
        // As `on_unload_game` (v3.8.4): the frontend would still get the last game's save.
        self.fds_filed = Vec::new();
        self.fds_unfiled = std::collections::HashSet::new();
        self.fds_restored = false;
        self.chips = None;
        self.poisoned = false;
        // The log interface is valid only until `retro_deinit`; the next init
        // cycle names the notices again.
        self.log_printf = None;
        self.notices_logged = false;
        // The next init cycle declares the core options again: the frontend
        // may have dropped them with this one (libretro re-audit NL-05).
        self.options_declared = false;
        self.genie_cheats.clear();
        self.serialize_size = 0;
        self.audio_buffer = Vec::new();
        self.audio_float_buffer = Vec::new();
        self.audio_stereo_float = Vec::new();
        self.float_audio = None;
        self.video_buffer = Vec::new();
        self.serialize_buffer = Vec::new();
    }

    /// Drop the loaded cartridge and every piece of per-game state with it.
    ///
    /// Also previously the default no-op. The console handles themselves are
    /// replaced on the next `on_load_game`, so the leak that actually mattered
    /// was `genie_cheats`: the map is keyed by the frontend's cheat *index*, and
    /// it survived unloading, so indices from the previous game stayed live and a
    /// later `on_cheat_set` removal could act on a code belonging to a cartridge
    /// that was no longer inserted.
    ///
    /// `serialize_size` is zeroed for the same reason — reporting the previous
    /// game's snapshot size while no game is loaded invites the frontend to size
    /// a buffer against a cartridge that is gone.
    fn on_unload_game(&mut self, ctx: &mut UnloadGameContext) {
        // Withdraw the memory maps BEFORE the console they point into is
        // dropped (libretro audit §1.3). RetroArch keeps registered descriptors
        // until the whole core is torn down (`runloop_system_info_free`, reached
        // from `uninit_libretro_symbols`), not when content closes, so without
        // this its cheat search and RetroAchievements keep raw pointers into
        // freed WRAM / SRAM / CIRAM. An empty map clears them: RetroArch's
        // `SET_MEMORY_MAPS` handler frees the previous descriptors before it
        // reads the new count. See [`Self::withdraw_memory_maps`].
        //
        // SAFETY: `ctx` carries the frontend's own environment callback,
        // valid for the duration of `retro_unload_game`; reading it performs
        // no dereference of its own.
        let cb = unsafe { *ctx.environment_callback() };
        self.withdraw_memory_maps(cb);
        // A Vs. cartridge's coin and service names go with it.
        self.describe_inputs(cb, None);
        // Write the FDS disk's in-game saves before the console goes
        // (libretro re-audit NL-03). Before v2.9.0 nothing did, and a disk
        // save was lost when the game closed.
        self.persist_last_fds_disk();
        self.fds_save_path = None;
        self.leave_shared_unit();
        self.fds_filed.clear();
        self.fds_unfiled.clear();
        self.chips = None;
        self.nes = None;
        self.dual = None;
        self.genie_cheats.clear();
        self.serialize_size = 0;
        // The scratch buffers keep their capacity on purpose: they are pooled to
        // honour the hot-path allocation ban, and a subsequent load would only
        // have to grow them again.
        self.audio_buffer.clear();
        self.audio_float_buffer.clear();
        self.audio_stereo_float.clear();
        // libretro.h: the float callback is valid until `retro_unload_game`.
        self.float_audio = None;
        self.video_buffer.clear();
    }

    fn get_memory_data(
        &mut self,
        id: std::os::raw::c_uint,
        _ctx: &mut GetMemoryDataContext,
    ) -> *mut std::os::raw::c_void {
        if id == RETRO_MEMORY_SAVE_RAM
            && let Some(chips) = self.chips.as_mut()
        {
            return chips.bytes_mut().as_mut_ptr().cast();
        }
        // Expose zero-cost direct memory maps for RetroAchievements and cheat engines.
        // Memory boundary enforcement remains safe within the `rustynes_core` design.
        // In dual mode the MAIN console is the one RetroAchievements / cheats target
        // (its memory map is where gameplay state lives); expose it, matching the
        // single-console mapping (see `Self::active_nes_mut`). Kept alongside the
        // richer `RETRO_ENVIRONMENT_SET_MEMORY_MAPS` registration (`register_memory_maps`)
        // since RetroArch's own `.srm` persistence goes through this legacy path
        // regardless.
        let Some(nes) = self.active_nes_mut() else {
            return std::ptr::null_mut();
        };
        match id {
            // Only battery-backed RAM is save RAM (libretro re-audit NL-02).
            // RetroArch writes whatever this returns to a `.srm` and loads it
            // back after `retro_load_game`, so exposing volatile work RAM here
            // gave a cartridge without a battery a save the hardware never
            // had, restored on every boot. Several boards expose RAM through
            // `sram()` whatever the header says (NROM always has 8 KiB; MMC1
            // and MMC3 allocate by default), so `sram()` being non-empty is not
            // the question; `has_battery()` is, as it is for the desktop's
            // `.sav`. An FDS image has no battery either: its saves live on
            // the disk image, not in the RAM adapter's 32 KiB.
            RETRO_MEMORY_SAVE_RAM => {
                if !nes.has_battery() {
                    return std::ptr::null_mut();
                }
                // v2.9.6: `save_data`, which is the flash image on a
                // self-flashable board (GTROM, UNROM 512); the `$6000` RAM
                // the memory map describes stays `sram()`. An MMC1 board with
                // two RAM chips has a buffer of its own (`two_chips`), returned above.
                let sram = nes.save_data_mut();
                if sram.is_empty() {
                    std::ptr::null_mut()
                } else {
                    sram.as_mut_ptr().cast::<std::os::raw::c_void>()
                }
            }
            RETRO_MEMORY_SYSTEM_RAM => nes.wram_mut().as_mut_ptr().cast::<std::os::raw::c_void>(),
            RETRO_MEMORY_VIDEO_RAM => nes.vram_mut().as_mut_ptr().cast::<std::os::raw::c_void>(),
            _ => std::ptr::null_mut(),
        }
    }

    fn get_memory_size(
        &mut self,
        id: std::os::raw::c_uint,
        _ctx: &mut GetMemorySizeContext,
    ) -> usize {
        // Mirror `get_memory_data`: the MAIN console in dual mode.
        let Some(nes) = self.active_nes() else {
            return 0;
        };
        match id {
            // Battery-backed RAM only; see `get_memory_data`. Without a
            // battery this falls through to the `_ => 0` arm.
            RETRO_MEMORY_SAVE_RAM if nes.has_battery() => {
                let shown = self.chips.as_ref().map(two_chips::Shown::len);
                shown.unwrap_or_else(|| nes.save_data().len())
            }
            RETRO_MEMORY_SYSTEM_RAM => nes.wram().len(),
            RETRO_MEMORY_VIDEO_RAM => nes.vram().len(),
            _ => 0,
        }
    }

    fn get_serialize_size(&mut self, _ctx: &mut GetSerializeSizeContext) -> usize {
        self.serialize_size
    }

    fn on_serialize(&mut self, slice: &mut [u8], _ctx: &mut SerializeContext) -> bool {
        self.contained("retro_serialize", false, |core| {
            // libretro.h: "If failed, or size is lower than
            // retro_serialize_size(), it should return false". The state is
            // usually smaller than the size reported (that includes the
            // expansion-device headroom), so "the state fits" is not the
            // test; until v2.9.0 it was, and a buffer up to 26 bytes short
            // succeeded (libretro re-audit NL-10). Checked before the
            // snapshot so a refused call costs nothing.
            if slice.len() < core.serialize_size {
                return false;
            }
            // Before the first state too: one made of the game's own save would put that
            // back over the shared memory (review on #859).
            core.put_save_together();
            // Generates the deterministic binary blob representing the console hardware
            // state. Single console → `snapshot_core_into`; a Vs. DualSystem cabinet →
            // `VsDualSystem::snapshot_into` (a self-describing blob of BOTH consoles,
            // without thumbnails, into the same reused buffer -- v2.9.1, NL-09).
            #[cfg(test)]
            let capacity = core.serialize_buffer.capacity();
            if let Some(nes) = core.nes.as_ref() {
                core.serialize_buffer.clear();
                nes.snapshot_core_into_slim(&mut core.serialize_buffer);
            } else if let Some(dual) = core.dual.as_mut() {
                dual.snapshot_into(&mut core.serialize_buffer);
            } else {
                return false;
            }
            #[cfg(test)]
            if core.serialize_buffer.capacity() != capacity {
                SERIALIZE_BUFFER_GROWTHS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            }
            // The last `STATE_TRAILER_LEN` bytes of the frontend's buffer
            // carry the emulation options (v3.6.0, see `options::split_state`);
            // the core's state goes at the front.
            let Some(body_len) = slice.len().checked_sub(STATE_TRAILER_LEN) else {
                return false;
            };
            let (body, record) = slice.split_at_mut(body_len);
            let Some((payload, tail)) = body.split_at_mut_checked(core.serialize_buffer.len())
            else {
                return false;
            };
            payload.copy_from_slice(&core.serialize_buffer);
            // Zero the headroom `retro_serialize_size` reserves (see
            // `on_load_game`). The frontend's buffer may be reused and hold anything,
            // and `SectionIter` recognises padding only by its being all zero.
            tail.fill(0);
            record.copy_from_slice(&core.options.trailer());
            core.note_unfiled_disk();
            true
        })
    }

    fn on_unserialize(&mut self, slice: &mut [u8], _ctx: &mut UnserializeContext) -> bool {
        self.contained("retro_unserialize", false, |core| {
            let loaded = core.unserialize(slice);
            core.show_chips();
            if loaded
                && let (Some(unit), Some(nes)) = (core.shared_unit.as_mut(), core.nes.as_ref())
            {
                let stored = unit.restored(nes, write_file_atomically);
                core.say_if_not_stored(stored);
            }
            loaded
        })
    }

    // --- Disk control (FDS multi-side swap) ---------------------------------------
    //
    // Backed entirely by `Nes::disk_side_count`/`inserted_disk_side`/`set_disk_side`
    // (the same API the desktop frontend's F9 disk-swap keybind uses) — no cartridge
    // build ever reports more than 0 sides, so these are no-ops outside FDS. Callback
    // trampolines are registered by `register_disk_control` from
    // `on_set_environment` (the extended interface, with side labels, when the
    // frontend supports it).

    fn on_set_eject_state(&mut self, ejected: bool) -> bool {
        self.contained("set_eject_state", false, |core| {
            let Some(nes) = core.active_nes_mut() else {
                return false;
            };
            // Cartridge builds report 0 sides; `Nes::set_disk_side` is a safe no-op
            // for them (the `Mapper` trait's default impl), so this can't panic
            // either way, but reporting `false` for non-disk content is more
            // honest than silently no-op-ing and claiming success.
            if nes.disk_side_count() == 0 {
                return false;
            }
            if ejected {
                nes.set_disk_side(None);
            } else {
                // Re-insert whichever side was last active, defaulting to side 0 (Side A)
                // if the disk had never been inserted this session.
                let side = nes.inserted_disk_side().unwrap_or(0);
                nes.set_disk_side(Some(side));
            }
            true
        })
    }

    fn on_get_eject_state(&mut self) -> bool {
        self.active_nes_mut()
            .is_some_and(|nes| nes.inserted_disk_side().is_none())
    }

    fn on_get_image_index(&mut self) -> u32 {
        self.active_nes()
            .and_then(Nes::inserted_disk_side)
            .map_or(0, |i| i as u32)
    }

    fn on_set_image_index(&mut self, index: u32) -> bool {
        self.contained("set_image_index", false, |core| {
            let Some(nes) = core.active_nes_mut() else {
                return false;
            };
            if (index as usize) >= nes.disk_side_count() {
                return false;
            }
            nes.set_disk_side(Some(index as usize));
            true
        })
    }

    fn on_get_num_images(&mut self) -> u32 {
        self.active_nes_mut()
            .map_or(0, |nes| nes.disk_side_count() as u32)
    }

    // No `on_get_image_path` / `on_get_image_label`: the extended interface
    // registers its own label callback, `disk_image_label`, and no path
    // callback (see `register_disk_control`), so `rust-libretro`'s trampolines
    // for those two are never handed to a frontend.

    // --- Cheats (native Game Genie) ------------------------------------------------
    //
    // Backed by `Nes::add_genie_code`/`remove_genie_code`/`clear_genie_codes`, which
    // are deliberately excluded from serialized state, so cheats never affect
    // save-state / netplay / TAS determinism. `genie_cheats` just remembers which
    // code string was applied at each frontend-assigned slot `index`, since
    // `on_cheat_set` only tells us the code being toggled, not what was there before.

    fn on_cheat_set(
        &mut self,
        index: std::os::raw::c_uint,
        enabled: bool,
        code: &CStr,
        _ctx: &mut CheatSetContext,
    ) {
        self.contained("retro_cheat_set", (), |core| {
            let Ok(code_str) = code.to_str() else {
                core.log(
                    retro_log_level::RETRO_LOG_WARN,
                    &format!("Ignoring non-UTF8 cheat code at index {index}."),
                );
                return;
            };
            if enabled {
                // A frontend may re-toggle/edit the code at an already-active slot
                // without disabling it first; remove whatever code was previously
                // applied at this index so it doesn't stay active alongside the new
                // one (both would otherwise patch the ROM simultaneously).
                if let Some(old_code) = core.genie_cheats.remove(&index)
                    && let Some(nes) = core.active_nes_mut()
                {
                    nes.remove_genie_code(&old_code);
                }
                let applied = core
                    .active_nes_mut()
                    .is_some_and(|nes| nes.add_genie_code(code_str).is_ok());
                if applied {
                    core.genie_cheats.insert(index, code_str.to_owned());
                } else {
                    core.log(
                        retro_log_level::RETRO_LOG_WARN,
                        &format!("Rejected Game Genie code {code_str:?} at index {index}."),
                    );
                }
            } else if let Some(old_code) = core.genie_cheats.remove(&index)
                && let Some(nes) = core.active_nes_mut()
            {
                nes.remove_genie_code(&old_code);
            }
        });
    }

    fn on_cheat_reset(&mut self, _ctx: &mut CheatResetContext) {
        self.contained("retro_cheat_reset", (), |core| {
            core.genie_cheats.clear();
            if let Some(nes) = core.active_nes_mut() {
                nes.clear_genie_codes();
            }
        });
    }
}

retro_core!(RustyNesLibretro {
    nes: None,
    dual: None,
    audio_buffer: Vec::with_capacity(4096 * 2),
    audio_float_buffer: Vec::with_capacity(4096),
    audio_stereo_float: Vec::with_capacity(4096 * 2),
    float_audio: None,
    video_buffer: Vec::with_capacity(DUAL_W * NES_H * 4),
    serialize_size: 0,
    serialize_buffer: Vec::new(),
    memory_maps_registered: false,
    poisoned: false,
    log_printf: None,
    notices_logged: false,
    port_devices: [RETRO_DEVICE_JOYPAD; 4],
    options: options::OptionValues::STOCK,
    options_declared: false,
    fds_save_path: None,
    shared_unit: None,
    message: None,
    just_opened: false,
    chips: None,
    fds_flush_countdown: 0,
    fds_filed: Vec::new(),
    fds_unfiled: std::collections::HashSet::new(),
    fds_restored: false,
    vs_panel: VsPanel::new(),
    vs_dip_base: [0; 2],
    correction_base: false,
    mirroring_base: None,
    vs_descriptors: false,
    genie_cheats: BTreeMap::new(),
});

#[cfg(test)]
mod abi_tests;

#[cfg(test)]
mod tests {
    use super::*;

    /// v3.7.5 (D9) — the rhythm ROM is found under either name, refused at
    /// the wrong size, and its absence is explained. The real ROM is never in
    /// the repository, so a found file is an unrecognised one here.
    #[test]
    fn the_rhythm_rom_is_read_from_the_system_directory() {
        use rustynes_core::rhythm_rom::{FILE_NAMES, ROM_SIZE};
        let dir = std::env::temp_dir().join(format!("rustynes-d9-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let missing = rhythm_rom_from_dir(Some(&dir)).unwrap_err();
        assert!(missing.contains(FILE_NAMES[0]), "{missing}");
        assert!(rhythm_rom_from_dir(None).is_err());
        for name in FILE_NAMES {
            std::fs::write(dir.join(name), vec![0x5A; ROM_SIZE]).unwrap();
            let found = rhythm_rom_from_dir(Some(&dir)).unwrap();
            assert_eq!(found.path, dir.join(name));
            assert_eq!(
                found.unexpected.as_ref().map(String::len),
                Some(16),
                "{name}"
            );
            std::fs::remove_file(dir.join(name)).unwrap();
        }
        std::fs::write(dir.join(FILE_NAMES[1]), vec![0; ROM_SIZE + 100]).unwrap();
        let wrong = rhythm_rom_from_dir(Some(&dir)).unwrap_err();
        std::fs::remove_file(dir.join(FILE_NAMES[1])).unwrap();
        // Not a file, and a directory that cannot be searched: each is reported
        // as itself, not as a missing or empty file.
        std::fs::create_dir(dir.join(FILE_NAMES[0])).unwrap();
        let not_file = rhythm_rom_from_dir(Some(&dir)).unwrap_err();
        assert!(not_file.contains("not a file"), "{not_file}");
        std::fs::remove_dir(dir.join(FILE_NAMES[0])).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let locked = dir.join("locked");
            std::fs::create_dir(&locked).unwrap();
            std::fs::write(locked.join(FILE_NAMES[0]), vec![0; ROM_SIZE]).unwrap();
            std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
            // A privileged process (root in a container) reads it anyway; the
            // file system says so, and then there is nothing to refuse.
            let privileged = std::fs::read_dir(&locked).is_ok();
            let refused = rhythm_rom_from_dir(Some(&locked));
            std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o700)).unwrap();
            if !privileged {
                let refused = refused.unwrap_err();
                assert!(refused.contains("unreadable"), "{refused}");
            }
        }
        assert!(
            wrong.contains(&format!("{} bytes", ROM_SIZE + 100)),
            "{wrong}"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The fields of a `retro_memory_descriptor` that libretro.h puts rules
    /// on, copied out so a check can run after the frontend call returns.
    #[derive(Clone, Debug)]
    pub struct DescView {
        pub ptr: usize,
        pub offset: usize,
        pub start: usize,
        pub select: usize,
        pub len: usize,
        pub addrspace: String,
    }

    /// Check every rule libretro.h puts on the descriptors this core
    /// registers for save or work RAM of `sram_len` bytes (libretro re-audit
    /// NL-06). Shared by the C-ABI test and the corpus sweep below.
    pub fn assert_descriptor_shape(descs: &[DescView], sram_len: usize, is_fds: bool) {
        // The CPU sees an 8 KiB window at $6000-$7FFF (FDS: 32 KiB at
        // $6000-$DFFF). Nothing may claim $8000 and up on a cartridge, which
        // is PRG-ROM.
        let (window, ceiling) = if is_fds {
            (0x8000, 0xE000)
        } else {
            (0x2000, 0x8000)
        };
        assert_descriptor_shape_at(descs, sram_len, 0x6000, window, ceiling);
    }

    /// [`assert_descriptor_shape`] for a board whose `sram()[0]` sits at
    /// `base` with `window` bytes mapped from there (`Nes::sram_cpu_window`),
    /// and whose window may not run past `ceiling`.
    pub fn assert_descriptor_shape_at(
        descs: &[DescView],
        sram_len: usize,
        base: usize,
        window: usize,
        ceiling: usize,
    ) {
        for d in descs {
            // libretro.h, `select`: "Can be zero, in which case each byte is
            // assumed mapped exactly once. In this case, 'len' must be a
            // power of two."
            if d.select == 0 {
                assert!(
                    d.len.is_power_of_two(),
                    "select 0 needs a power-of-two len: {d:?} (sram {sram_len})"
                );
                assert_eq!(
                    d.start % d.len,
                    0,
                    "a power-of-two region must start on a multiple of its length: {d:?}"
                );
            }
        }
        if sram_len == 0 {
            return;
        }
        let first = descs
            .iter()
            .find(|d| d.addrspace.is_empty() && d.start == base)
            .unwrap_or_else(|| panic!("no ${base:04X} window for {sram_len} bytes: {descs:?}"));
        let ptr = first.ptr;
        // The window is contiguous from `base`.
        let cpu_len = sram_len.min(window);
        let mut cpu: Vec<&DescView> = descs
            .iter()
            .filter(|d| d.addrspace.is_empty() && d.ptr == ptr)
            .collect();
        cpu.sort_by_key(|d| d.start);
        let mut next = base;
        for d in &cpu {
            assert_eq!(
                d.start, next,
                "the ${base:04X} window has a gap or overlap: {cpu:?}"
            );
            assert_eq!(
                d.offset,
                d.start - base,
                "address ${base:04X}+n is byte n: {d:?}"
            );
            next += d.len;
        }
        assert_eq!(
            next,
            base + cpu_len,
            "window length for {sram_len} bytes: {cpu:?}"
        );
        assert!(
            next <= ceiling,
            "the window overruns ${ceiling:04X}: {cpu:?}"
        );
        // A buffer larger than the window is reachable in full, each byte
        // exactly once, in the named SRAM space.
        let mut chunks: Vec<&DescView> = descs.iter().filter(|d| d.addrspace == "SRAM").collect();
        if sram_len > cpu_len {
            chunks.sort_by_key(|d| d.start);
            let mut next = 0;
            for c in &chunks {
                assert_eq!(
                    c.start, next,
                    "the SRAM space has a gap or overlap: {chunks:?}"
                );
                assert_eq!(c.offset, c.start, "SRAM address n is buffer byte n: {c:?}");
                assert_eq!(c.ptr, ptr, "one chip, one pointer (libretro.h)");
                next += c.len;
            }
            assert_eq!(
                next, sram_len,
                "the SRAM space covers the whole buffer: {chunks:?}"
            );
        } else {
            assert!(
                chunks.is_empty(),
                "the window already shows it all: {chunks:?}"
            );
        }
    }

    fn views(descs: &[retro_memory_descriptor]) -> Vec<DescView> {
        descs
            .iter()
            .map(|d| DescView {
                ptr: d.ptr as usize,
                offset: d.offset,
                start: d.start,
                select: d.select,
                len: d.len,
                addrspace: if d.addrspace.is_null() {
                    String::new()
                } else {
                    // SAFETY: every non-null `addrspace` this crate sets is a
                    // `'static` C string literal.
                    unsafe { CStr::from_ptr(d.addrspace) }
                        .to_string_lossy()
                        .into_owned()
                },
            })
            .collect()
    }

    /// The PPU's nametables are 2 KiB at `$2000`, and 2 KiB more at `$2800` on a
    /// four-screen machine (v3.8.0).
    #[test]
    fn a_four_screen_machine_describes_all_four_nametables() {
        for (flags6, want) in [
            (0x40u8, vec![(0x2000usize, 0x800usize)]),
            (0x48, vec![(0x2000, 0x800), (0x2800, 0x800)]),
        ] {
            let mut rom = vec![0u8; 16 + 2 * 0x4000 + 0x2000];
            rom[..8].copy_from_slice(&[b'N', b'E', b'S', 0x1A, 2, 1, flags6, 0]);
            let mut nes = Nes::from_rom(&rom).expect("mapper 4");
            let ppu: Vec<_> = views(&memory_descriptors(&mut nes))
                .into_iter()
                .filter(|d| d.addrspace == "PPU")
                .map(|d| (d.start, d.len))
                .collect();
            assert_eq!(ppu, want, "flags 6 = {flags6:#04x}");
        }
    }

    /// Check one console's descriptors against libretro.h and the battery
    /// rule; `what` names the image in a failure.
    fn check_console(nes: &mut Nes, what: &str) {
        let sram_len = nes.sram().len();
        let is_fds = nes.disk_side_count() > 0;
        let battery = nes.has_battery();
        let (base, window) = nes.sram_cpu_window();
        let descs = memory_descriptors(nes);
        if is_fds {
            assert_descriptor_shape(&views(&descs), sram_len, true);
        } else {
            assert_descriptor_shape_at(&views(&descs), sram_len, usize::from(base), window, 0x8000);
        }
        for d in &descs {
            let save = d.flags & u64::from(RETRO_MEMDESC_SAVE_RAM) != 0;
            assert!(
                !save || battery,
                "{what}: SAVE_RAM flag without a battery ({sram_len} bytes)"
            );
        }
    }

    pub fn walk_nes(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk_nes(&path, out);
            } else if path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("nes"))
            {
                out.push(path);
            }
        }
    }

    /// v2.9.8 — the mirroring half of the game database's corrections, which
    /// no libretro call reports (the region half is checked through the C ABI
    /// in `abi_tests::a_cartridge_gets_the_game_database_corrections`).
    #[test]
    fn a_cartridge_gets_the_game_database_mirroring() {
        use rustynes_core::rustynes_mappers::Mirroring;
        let mut rom = rustynes_gamedb::test_support::gradius_europe_with_a_wrong_header();
        let Ok(Emu::Single(nes)) = build_cartridge(&mut rom) else {
            panic!("the corrected image builds one console");
        };
        assert_eq!(nes.region(), Region::Pal);
        assert_eq!(nes.mirroring_override(), Some(Mirroring::Vertical));
    }

    /// libretro re-audit NL-08. A Vs. database entry sets the PPU palette
    /// and the DIP switches. nestest re-headed as a Vs. System cartridge
    /// (NES 2.0 console type 1, byte 13 PPU type 0 = the 2C03 an iNES 1.0
    /// Vs. dump defaults to) stands in for a commercial dump, and a 2C04
    /// entry must change the picture it renders; no entry changes nothing.
    #[test]
    fn a_vs_database_entry_sets_the_palette_and_the_dips() {
        use rustynes_core::rustynes_mappers::VsPpuType;
        use rustynes_core::vs_db::VsDbEntry;
        let mut rom = include_bytes!("../../../tests/roms/nestest/nestest.nes").to_vec();
        rom[7] = 0x09; // NES 2.0, Vs. System
        rom[13] = 0x00;
        let entry = VsDbEntry {
            vs_dip: 0xA5,
            vs_ppu_type: VsPpuType::Rp2C04_0001,
            dual_system: false,
        };
        let mut plain = Nes::from_rom(&rom).expect("loads");
        let mut none = Nes::from_rom(&rom).expect("loads");
        let mut db = Nes::from_rom(&rom).expect("loads");
        assert!(db.is_vs_system());
        apply_vs_entry(&mut none, None);
        apply_vs_entry(&mut db, Some(entry));
        assert_eq!(db.vs_dip(), 0xA5, "the database's DIP switches");
        for _ in 0..30 {
            plain.run_frame();
            none.run_frame();
            db.run_frame();
        }
        assert_eq!(
            plain.framebuffer(),
            none.framebuffer(),
            "no entry: no change"
        );
        assert_ne!(
            plain.framebuffer(),
            db.framebuffer(),
            "a 2C04 entry must change the colours from the 2C03 default"
        );
    }

    /// libretro re-audit NL-08, on real dumps where they exist: every image
    /// under `tests/roms` whose SHA-256 is in the Vs. database must get that
    /// entry's DIP switches from [`apply_vs_database`] (the palette half is
    /// pinned above). The committed corpus has no Vs. dump, so in CI this
    /// finds none and checks nothing; locally the gitignored `external/`
    /// dumps exercise the lookup.
    #[test]
    fn database_listed_vs_dumps_get_their_entry() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/roms");
        let mut paths = Vec::new();
        walk_nes(&root, &mut paths);
        let mut found = 0;
        for path in &paths {
            let Ok(bytes) = std::fs::read(path) else {
                continue;
            };
            let Ok(Ok(emu)) = std::panic::catch_unwind(|| Emu::from_rom(&bytes)) else {
                continue;
            };
            let (mut single, mut dual);
            let nes: &mut Nes = match emu {
                Emu::Single(nes) => {
                    single = nes;
                    &mut single
                }
                Emu::Dual(pair) => {
                    dual = pair;
                    dual.main_mut()
                }
            };
            let Some(entry) = rustynes_core::vs_db::lookup(nes) else {
                continue;
            };
            nes.set_vs_dip(!entry.vs_dip);
            apply_vs_database(nes);
            assert_eq!(nes.vs_dip(), entry.vs_dip, "{}", path.display());
            found += 1;
        }
        eprintln!("Vs. database dumps checked: {found}");
    }

    /// libretro re-audit NL-02 and NL-06, over every `.nes` image under
    /// `tests/roms` (the committed CC0 corpus in CI; locally also any dumps
    /// in the gitignored `external/`), plus the FDS RAM adapter (the three
    /// synthetic MMC1 sizes are the C-ABI test's). Each console's descriptors
    /// must satisfy libretro.h and carry `SAVE_RAM` only with a battery.
    #[test]
    fn every_image_gets_legal_prg_ram_descriptors() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/roms");
        let mut paths = Vec::new();
        walk_nes(&root, &mut paths);
        assert!(
            paths.len() > 100,
            "the corpus was not found at {}",
            root.display()
        );
        let mut checked = 0;
        for path in &paths {
            let Ok(bytes) = std::fs::read(path) else {
                continue;
            };
            // Some corpus images are deliberately malformed; a parse panic is
            // not what this test is about.
            let Ok(Ok(emu)) = std::panic::catch_unwind(|| Emu::from_rom(&bytes)) else {
                continue;
            };
            let what = path.display().to_string();
            match emu {
                Emu::Single(mut nes) => check_console(&mut nes, &what),
                Emu::Dual(mut dual) => check_console(dual.main_mut(), &what),
            }
            checked += 1;
        }
        assert!(checked > 100, "only {checked} images loaded");

        // The FDS RAM adapter: 32 KiB really is mapped at $6000-$DFFF, and
        // an FDS image has no battery.
        let mut bios = vec![0u8; 0x2000];
        bios[0x1FFC] = 0x00;
        bios[0x1FFD] = 0xE0;
        let mut disk = vec![0u8; 16 + 65_500];
        disk[..4].copy_from_slice(b"FDS\x1A");
        disk[4] = 1;
        disk[16] = 0x01;
        disk[17..31].copy_from_slice(b"*NINTENDO-HVC*");
        let mut fds = Nes::from_disk(&disk, &bios).expect("synthetic disk loads");
        assert_eq!(fds.sram().len(), 0x8000, "the RAM adapter's 32 KiB");
        // `check_console` asserts the window runs $6000-$DFFF in full.
        check_console(&mut fds, "synthetic FDS");
    }

    /// v3.7.2 — mapper 199 (Waixing FS309) maps the LOW 12 KiB of its 32 KiB
    /// battery RAM at `$5000-$7FFF`, so `sram()[0]` is `$5000`. The CPU-bus
    /// descriptors must say so: a descriptor claiming byte 0 at `$6000` would
    /// make RetroAchievements and cheat searches read the byte 4 KiB away from
    /// the one the game reads. Checked through the descriptors themselves and
    /// against a CPU read of the same addresses.
    #[test]
    fn mapper_199_ram_is_described_at_5000() {
        // iNES 1.0, mapper 199 ($C7: low nibble 7 in byte 6, high nibble C
        // in byte 7), battery, 128 KiB PRG, no CHR (the board is CHR-RAM).
        let mut rom = vec![0u8; 16 + 8 * 0x4000];
        rom[..4].copy_from_slice(b"NES\x1A");
        rom[4] = 8;
        rom[5] = 0;
        rom[6] = 0x72; // mapper low nibble 7, battery
        rom[7] = 0xC0; // mapper high nibble C
        let mut nes = Nes::from_rom(&rom).expect("mapper 199 loads");
        assert_eq!(nes.sram().len(), 0x8000, "the FS309's 32 KiB");
        assert_eq!(nes.sram_cpu_window(), (0x5000, 0x3000));
        check_console(&mut nes, "synthetic mapper 199");

        let descs = views(&memory_descriptors(&mut nes));
        let cpu: Vec<&DescView> = descs
            .iter()
            .filter(|d| d.addrspace.is_empty() && d.start >= 0x5000 && d.start < 0x8000)
            .collect();
        // 12 KiB from $5000 cut into aligned pieces: 4 KiB at $5000, 8 KiB at
        // $6000, both pointing at the buffer base with the matching offset.
        assert_eq!(
            cpu.iter()
                .map(|d| (d.start, d.offset, d.len))
                .collect::<Vec<_>>(),
            vec![(0x5000, 0, 0x1000), (0x6000, 0x1000, 0x2000)],
            "{descs:?}"
        );
        // The whole 32 KiB is also reachable in the SRAM space.
        assert!(descs.iter().any(|d| d.addrspace == "SRAM"));

        // The descriptor and the CPU agree on which byte is where.
        nes.sram_mut()[0x0000] = 0x5A;
        nes.sram_mut()[0x1000] = 0xA5;
        assert_eq!(nes.peek(0x5000), 0x5A, "$5000 is sram()[0]");
        assert_eq!(nes.peek(0x6000), 0xA5, "$6000 is sram()[$1000]");
    }

    #[test]
    fn switching_a_port_away_from_the_zapper_unplugs_it() {
        // Executive-summary claim (L-S1). The Zapper is attached lazily by
        // `set_zapper`; before v2.8.1 nothing detached it, so a port switched
        // back to a joypad kept reading the gun.
        let rom = include_bytes!("../../../tests/roms/nestest/nestest.nes");
        let mut core = RustyNesLibretro {
            nes: Some(Nes::from_rom(rom).expect("nestest loads")),
            ..RustyNesLibretro::default()
        };
        core.set_port_device(1, RETRO_DEVICE_LIGHTGUN);
        // What the first light-gun frame does.
        core.nes.as_mut().unwrap().set_zapper(1, 10, 10, false);
        assert!(matches!(
            core.nes.as_ref().unwrap().expansion_device(1),
            Some(rustynes_core::InputDevice::Zapper(_))
        ));
        core.set_port_device(1, RETRO_DEVICE_JOYPAD);
        assert!(
            core.nes.as_ref().unwrap().expansion_device(1).is_none(),
            "the Zapper must come off the bus when the port becomes a pad"
        );
        // Port 0 is untouched by a port-1 change, and ports past the
        // console's two are recorded without touching the bus.
        core.set_port_device(3, RETRO_DEVICE_JOYPAD);
        assert_eq!(core.port_devices[3], RETRO_DEVICE_JOYPAD);
    }

    /// v3.8.4 (review on #871): what waits for the first frame already is not lost to the
    /// Vs. notice, nor to its absence.
    #[test]
    fn the_vs_notice_takes_no_other_messages_place() {
        let said_first = "The save could not be read";
        for (rom, gun) in [
            (&include_bytes!("../../../tests/roms/vs/gun.nes")[..], true),
            (
                &include_bytes!("../../../tests/roms/nestest/nestest.nes")[..],
                false,
            ),
        ] {
            for stop in ["", ".", "!"] {
                let mut core = RustyNesLibretro {
                    nes: Some(Nes::from_rom(rom).expect("it loads")),
                    message: Some(format!("{said_first}{stop}")),
                    ..RustyNesLibretro::default()
                };
                core.say_vs_notice();
                let said = core.message.expect("still there");
                let rest = said.strip_prefix(said_first).expect("first");
                let one = if stop.is_empty() && gun { "." } else { stop };
                assert!(
                    rest.starts_with(one) && !rest.starts_with(&format!("{one}.")),
                    "{said}"
                );
                assert_eq!(
                    rest.contains(" This game is played with the light gun"),
                    gun,
                    "{said}"
                );
            }
        }
    }

    /// v3.8.4 (second review on #871): a state holds the guns that were connected when it was
    /// made. Loaded where no port is a light gun, they go, or the pad did nothing for good.
    #[test]
    fn a_states_gun_goes_where_no_port_is_one() {
        for rom in [
            &include_bytes!("../../../tests/roms/vs/gun.nes")[..],
            &include_bytes!("../../../tests/roms/nestest/nestest.nes")[..],
        ] {
            let nes = Nes::from_rom(rom).expect("it loads");
            let (port, other) = if nes.is_vs_system() { (0, 1) } else { (1, 0) };
            let mut core = RustyNesLibretro {
                nes: Some(nes),
                ..RustyNesLibretro::default()
            };
            let guns = |core: &RustyNesLibretro| {
                let nes = core.nes.as_ref().unwrap();
                [0, 1].map(|p| nes.expansion_device(p).is_some())
            };
            core.nes.as_mut().unwrap().set_light_gun(10, 10, false);
            let state = core.nes.as_ref().unwrap().snapshot();
            core.nes.as_mut().unwrap().set_expansion_device(port, None);
            for (gun_port, kept) in [
                (None, false),
                (Some(port), true),
                (Some(other), core.nes.as_ref().unwrap().is_vs_system()),
            ] {
                core.port_devices = [RETRO_DEVICE_JOYPAD; 4];
                if let Some(p) = gun_port {
                    core.port_devices[p] = RETRO_DEVICE_LIGHTGUN;
                }
                assert!(core.unserialize(&state));
                assert_eq!(guns(&core)[port], kept, "{gun_port:?}");
            }
        }
    }

    /// v3.8.4 (third review on #871): two consoles have no gun here, whatever a state brings
    /// and whichever port is one, and the player is told.
    #[test]
    fn a_cabinet_of_two_consoles_has_no_gun() {
        let mut rom = include_bytes!("../../../tests/roms/vs/gun.nes").to_vec();
        rom[13] |= 5 << 4;
        let mut dual = VsDualSystem::from_rom(&rom).expect("a cabinet");
        dual.main_mut().set_light_gun(1, 2, true);
        dual.sub_mut().set_light_gun(1, 2, true);
        let state = dual.snapshot();
        let mut core = RustyNesLibretro {
            dual: Some(Box::new(dual)),
            ..RustyNesLibretro::default()
        };
        core.port_devices[0] = RETRO_DEVICE_LIGHTGUN;
        assert!(core.unserialize(&state));
        let dual = core.dual.as_ref().unwrap();
        for nes in [dual.main(), dual.sub()] {
            assert!(nes.expansion_device(0).is_none());
        }
        core.message = Some(String::new());
        core.say_vs_notice();
        let said = core.message.expect("said");
        assert!(said.starts_with("This"), "nothing to stand behind: {said}");
        assert!(
            said.contains("light gun") && !said.contains("NES Zapper"),
            "{said}"
        );
    }

    /// v3.8.4 (fifth review on #871): nor does any other device of a state stay on a port:
    /// this core has pads and light guns. Each kind of port, on a home console, a Vs. System
    /// and two consoles.
    #[test]
    fn a_states_devices_go_but_for_the_guns_that_ports_are() {
        use rustynes_core::ExtraInput;
        let gun = include_bytes!("../../../tests/roms/vs/gun.nes");
        let mut two = gun.to_vec();
        two[13] |= 5 << 4;
        let home = include_bytes!("../../../tests/roms/nestest/nestest.nes");
        let kinds = |nes: &Nes| {
            ExtraInput::capture(nes)
                .devices
                .map(|d| core::mem::discriminant(&d))
        };
        for rom in [&home[..], &gun[..], &two[..]] {
            for guns in 0..4_usize {
                let open = || {
                    let mut core = RustyNesLibretro::default();
                    match Emu::from_rom(rom).expect("it loads") {
                        Emu::Dual(dual) => core.dual = Some(dual),
                        Emu::Single(nes) => core.nes = Some(*nes),
                    }
                    for (port, device) in core.port_devices.iter_mut().take(2).enumerate() {
                        if guns >> port & 1 != 0 {
                            *device = RETRO_DEVICE_LIGHTGUN;
                        }
                    }
                    core
                };
                let held = |core: &RustyNesLibretro| match (&core.nes, &core.dual) {
                    (Some(nes), _) => [kinds(nes); 2],
                    (_, Some(dual)) => [kinds(dual.main()), kinds(dual.sub())],
                    _ => unreachable!(),
                };
                let mut fresh = open();
                fresh.hold_ports();
                let wanted = held(&fresh);
                for left in [
                    DeviceInput::Vaus {
                        position: 9,
                        fire: true,
                    },
                    DeviceInput::PowerPad(0x0F0),
                    DeviceInput::NetworkController(7),
                    DeviceInput::Zapper {
                        x: 1,
                        y: 2,
                        trigger: true,
                    },
                    DeviceInput::VsZapper {
                        x: 1,
                        y: 2,
                        trigger: true,
                    },
                ] {
                    let mut core = open();
                    let plug = |nes: &mut Nes| {
                        left.apply(nes, 0);
                        left.apply(nes, 1);
                    };
                    let state = if let Some(nes) = core.nes.as_mut() {
                        plug(nes);
                        nes.snapshot()
                    } else {
                        let dual = core.dual.as_mut().unwrap();
                        plug(dual.main_mut());
                        plug(dual.sub_mut());
                        dual.snapshot()
                    };
                    assert!(core.unserialize(&state));
                    assert_eq!(held(&core), wanted, "{left:?}, gun ports {guns:#b}");
                }
            }
        }
    }

    /// A state of v3.8.3 or older may have an NES Zapper in a cabinet, where RetroArch had it
    /// on the port that was a light gun. It answers on no line there and covers the stick.
    #[test]
    fn an_old_states_zapper_goes_from_a_cabinet() {
        let rom = include_bytes!("../../../tests/roms/vs/gun.nes");
        for (port, guns) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
            let mut nes = Nes::from_rom(rom).unwrap();
            nes.set_zapper(port, 10, 10, false);
            let state = nes.snapshot();
            let mut core = RustyNesLibretro {
                nes: Some(Nes::from_rom(rom).unwrap()),
                ..RustyNesLibretro::default()
            };
            if guns == 1 {
                core.port_devices[1] = RETRO_DEVICE_LIGHTGUN;
            }
            assert!(core.unserialize(&state));
            let nes = core.nes.as_ref().unwrap();
            let left = [0, 1].map(|p| match nes.expansion_device(p) {
                Some(rustynes_core::InputDevice::Zapper(gun)) => Some(gun.is_vs()),
                _ => None,
            });
            // The cabinet's own if a port is a gun, and never the other.
            let own = (guns == 1).then_some(true);
            assert_eq!(left, [own, None], "on port {port}, {guns} gun ports");
        }
    }

    /// v3.8.4: the cabinet's gun is on `$4016`, whichever port the player gave to a light
    /// gun, and goes with the last of them.
    #[test]
    fn a_vs_systems_gun_is_on_4016_and_goes_with_the_last_gun_port() {
        let rom = include_bytes!("../../../tests/roms/vs/gun.nes");
        let mut core = RustyNesLibretro {
            nes: Some(Nes::from_rom(rom).expect("it loads")),
            ..RustyNesLibretro::default()
        };
        let on_4016 =
            |core: &RustyNesLibretro| core.nes.as_ref().unwrap().expansion_device(0).is_some();
        assert!(vs_notice(core.nes.as_ref().unwrap(), Some(core.lightgun_ports())).is_some());
        core.set_port_device(0, RETRO_DEVICE_LIGHTGUN);
        core.set_port_device(1, RETRO_DEVICE_LIGHTGUN);
        assert!(vs_notice(core.nes.as_ref().unwrap(), Some(core.lightgun_ports())).is_none());
        core.nes.as_mut().unwrap().set_light_gun(10, 10, false);
        core.set_port_device(0, RETRO_DEVICE_JOYPAD);
        assert!(on_4016(&core), "port 2 is still a light gun");
        core.set_port_device(1, RETRO_DEVICE_JOYPAD);
        assert!(!on_4016(&core));
    }

    #[test]
    fn the_four_score_is_plugged_in_exactly_while_the_option_is_on() {
        use rustynes_core::Buttons;
        let rom = include_bytes!("../../../tests/roms/nestest/nestest.nes");
        let mut nes = Nes::from_rom(rom).expect("nestest loads");
        apply_pads(
            &mut nes,
            [Buttons::A, Buttons::B],
            Some((Buttons::START, Buttons::UP)),
        );
        assert!(nes.four_score(), "players 3-4 need the adapter");
        assert_eq!(nes.buttons(2), Buttons::START);
        assert_eq!(nes.buttons(3), Buttons::UP);
        apply_pads(&mut nes, [Buttons::A, Buttons::B], None);
        assert!(!nes.four_score(), "turning the option off unplugs it");
        assert_eq!(nes.buttons(0), Buttons::A);
    }

    /// Set the version byte of the last `CPU ` section, so a restore refuses
    /// the blob partway through.
    fn damage_cpu_section(state: &mut [u8]) {
        let at = state
            .windows(4)
            .rposition(|w| w == b"CPU ")
            .expect("a CPU section");
        state[at + 4] = state[at + 4].wrapping_add(1);
    }

    /// `T-LIBRETRO-EMU-OPTIONS`: a state whose record names another
    /// multiplier is restored under that multiplier, and when the restore is
    /// refused, the console gets its own multiplier and its own machine back,
    /// at every point in the overclocked cycle pattern. Below the C ABI
    /// because the multiplier itself is configuration, not state: the next
    /// frame's `apply_console_options` would set it again, hiding a wrong one
    /// from any serialize the frontend can make.
    #[test]
    fn a_refused_restore_under_a_new_multiplier_puts_the_console_back() {
        let rom = include_bytes!("../../../tests/roms/nestest/nestest.nes");
        let mut donor = Nes::from_rom(rom).expect("parses");
        donor.set_cpu_overclock(2);
        for _ in 0..3 {
            donor.run_frame();
        }
        let mut x2 = Vec::new();
        donor.snapshot_core_into_slim(&mut x2);
        let mut damaged = x2.clone();
        damage_cpu_section(&mut damaged);

        let mut nes = Nes::from_rom(rom).expect("parses");
        nes.set_cpu_overclock(3);
        for frame in 0..12 {
            nes.run_frame();
            let mut before = Vec::new();
            nes.snapshot_core_into(&mut before);
            assert!(restore_console(&mut nes, &damaged, Some(2), None, None).is_err());
            assert_eq!(
                nes.cpu_overclock(),
                3,
                "frame {frame}: the multiplier is put back"
            );
            let mut after = Vec::new();
            nes.snapshot_core_into(&mut after);
            assert!(after == before, "frame {frame}: the machine is put back");
        }
        assert!(restore_console(&mut nes, &x2, Some(2), None, None).is_ok());
        assert_eq!(
            nes.cpu_overclock(),
            2,
            "an accepted restore runs at the state's"
        );
    }

    /// v3.6.2, review round 8 on #640 (Antigravity) — the state's per-game
    /// correction setting is in force during the restore, not only from the
    /// next frame: the PPU's restore keeps a held coherent copy only while
    /// the correction is on (`a_held_copy_restores_held_only_with_the_correction_on`
    /// in `rustynes-ppu` pins that half). An accepted restore runs under the
    /// state's setting; a refused one puts the running setting and the
    /// machine back.
    #[test]
    fn a_restore_applies_the_state_correction_first_and_puts_it_back_if_refused() {
        let rom = include_bytes!("../../../tests/roms/nestest/nestest.nes");
        let mut donor = Nes::from_rom(rom).expect("parses");
        donor.set_coherent_midline_copy(true);
        for _ in 0..3 {
            donor.run_frame();
        }
        let mut state = Vec::new();
        donor.snapshot_core_into_slim(&mut state);
        let mut damaged = state.clone();
        damage_cpu_section(&mut damaged);

        let mut nes = Nes::from_rom(rom).expect("parses");
        assert!(
            !nes.coherent_midline_copy(),
            "fixture: nestest gets no correction"
        );
        nes.run_frame();
        let mut before = Vec::new();
        nes.snapshot_core_into(&mut before);
        assert!(restore_console(&mut nes, &damaged, None, Some(true), None).is_err());
        assert!(
            !nes.coherent_midline_copy(),
            "a refused restore puts the setting back"
        );
        let mut after = Vec::new();
        nes.snapshot_core_into(&mut after);
        assert!(after == before, "a refused restore puts the machine back");
        assert!(restore_console(&mut nes, &state, None, Some(true), None).is_ok());
        assert!(
            nes.coherent_midline_copy(),
            "an accepted restore runs under the state's setting"
        );
        assert!(restore_console(&mut nes, &state, None, Some(false), None).is_ok());
        assert!(
            !nes.coherent_midline_copy(),
            "and under the state's setting when it is off"
        );
    }

    /// v3.8.0 (AO-12) — the state's MMC5 die is in force during the restore.
    /// The letterless chip has no timer and drops a running one, so a state
    /// restored before the die is set would not come back as it was saved. A
    /// refused restore puts the running die and the machine back.
    #[test]
    fn a_restore_applies_the_state_mmc5_die_first_and_puts_it_back_if_refused() {
        use rustynes_core::rustynes_mappers::Mmc5Revision;
        // Mapper 5, 128 KiB PRG; $E000 is the last 8 KiB at power-on.
        let mut rom = vec![0xFFu8; 16 + 128 * 1024 + 8 * 1024];
        rom[..16].copy_from_slice(b"NES\x1A\x08\x01\x50\0\0\0\0\0\0\0\0\0");
        let end = 16 + 128 * 1024;
        let at = end - 8 * 1024;
        // SEI; LDA #$FF; STA $520A; STA $5209 (starts the timer); JMP *
        let program = [
            0x78, 0xA9, 0xFF, 0x8D, 0x0A, 0x52, 0x8D, 0x09, 0x52, 0x4C, 0x09, 0xE0,
        ];
        rom[at..at + program.len()].copy_from_slice(&program);
        rom[end - 4..end - 2].copy_from_slice(&[0x00, 0xE0]);

        let mut donor = Nes::from_rom(&rom).expect("parses");
        donor.set_mmc5_revision(Mmc5Revision::Mmc5A);
        // The first call ends within a dot of power-on; the timer counts for
        // 65,535 cycles, a little over two frames.
        donor.run_frame();
        donor.run_frame();
        let mut state = Vec::new();
        donor.snapshot_core_into(&mut state);
        // Fixture: the donor's timer is running, so passing through the
        // letterless die changes its image.
        donor.set_mmc5_revision(Mmc5Revision::Mmc5);
        donor.set_mmc5_revision(Mmc5Revision::Mmc5A);
        let mut stopped = Vec::new();
        donor.snapshot_core_into(&mut stopped);
        assert!(stopped != state, "fixture: the timer is running");
        let mut damaged = state.clone();
        damage_cpu_section(&mut damaged);

        let mut nes = Nes::from_rom(&rom).expect("parses");
        nes.run_frame();
        let image = |nes: &Nes| {
            let mut out = Vec::new();
            nes.snapshot_core_into(&mut out);
            out
        };
        let before = image(&nes);
        let a = Some(Mmc5Revision::Mmc5A);
        assert!(restore_console(&mut nes, &damaged, None, None, a).is_err());
        assert_eq!(nes.mmc5_revision(), Mmc5Revision::Mmc5, "put back");
        assert!(
            image(&nes) == before,
            "a refused restore puts the machine back"
        );
        assert!(restore_console(&mut nes, &state, None, None, a).is_ok());
        assert_eq!(nes.mmc5_revision(), Mmc5Revision::Mmc5A);
        assert!(image(&nes) == state, "the running timer came back too");
    }

    /// v3.8.0 — the chip-revision options reach the console, and leave it again.
    #[test]
    fn the_chip_revision_options_are_applied_and_taken_back() {
        use rustynes_core::rustynes_mappers::Mmc5Revision;
        let rom = include_bytes!("../../../tests/roms/nestest/nestest.nes");
        let mut nes = Nes::from_rom(rom).expect("parses");
        let on = options::OptionValues {
            dmc_unexpected_reload: true,
            mmc5a: true,
            ..options::OptionValues::STOCK
        };
        apply_console_options(&mut nes, on, 0, false, None);
        assert!(nes.dmc_unexpected_reload());
        assert_eq!(nes.mmc5_revision(), Mmc5Revision::Mmc5A);
        apply_console_options(&mut nes, options::OptionValues::STOCK, 0, false, None);
        assert!(!nes.dmc_unexpected_reload());
        assert_eq!(nes.mmc5_revision(), Mmc5Revision::Mmc5);
    }

    /// v3.8.2 (`T-MIRRORING-SETTING-HOSTS`) — the four-screen option reaches a
    /// board that takes it, whatever its header says, and gives back the
    /// database's correction (or none) when it is taken off.
    #[test]
    fn the_four_screen_option_is_applied_and_taken_back() {
        let four = options::OptionValues {
            four_screens: true,
            ..options::OptionValues::STOCK
        };
        let stock = options::OptionValues::STOCK;
        let nestest = include_bytes!("../../../tests/roms/nestest/nestest.nes");
        let mut nes = Nes::from_rom(nestest).expect("parses");
        for base in [None, Some(Mirroring::Vertical)] {
            nes.set_mirroring_override(base);
            apply_console_options(&mut nes, stock, 0, false, base);
            assert_eq!(nes.mirroring_override(), base, "off: as at load");
            for _ in 0..2 {
                apply_console_options(&mut nes, four, 0, false, base);
                assert_eq!(nes.mirroring_override(), Some(Mirroring::FourScreen));
            }
            apply_console_options(&mut nes, stock, 0, false, base);
            assert_eq!(nes.mirroring_override(), base, "off again");
        }
        // The MMC5 has nametables of its own and a Vs. console has four screens
        // whatever the cartridge says: neither gets the override.
        let mut mmc5 = nestest.to_vec();
        mmc5[6] = (mmc5[6] & 0x0F) | 0x50;
        let mut vs = nestest.to_vec();
        vs[7] |= 0x01;
        for (rom, what) in [(mmc5, "MMC5"), (vs, "Vs.")] {
            let mut nes = Nes::from_rom(&rom).expect("parses");
            apply_console_options(&mut nes, four, 0, false, None);
            assert_eq!(nes.mirroring_override(), None, "{what}");
        }
    }

    /// The cabinet half: both consoles take the state's multiplier before
    /// the restore (each keeps its place in the cycle pattern only under a
    /// multiplier that could have produced it), and both get theirs back
    /// when it is refused.
    #[test]
    fn a_cabinet_restores_under_the_state_multiplier_on_both_consoles() {
        let mut rom = include_bytes!("../../../tests/roms/nestest/nestest.nes").to_vec();
        rom[7] = 0x08 | 0x01;
        rom[13] = 0x50;
        let cabinet = || match Emu::from_rom(&rom) {
            Ok(Emu::Dual(dual)) => dual,
            _ => panic!("fixture: a DualSystem cabinet"),
        };
        let mut donor = cabinet();
        donor.main_mut().set_cpu_overclock(2);
        donor.sub_mut().set_cpu_overclock(2);
        for _ in 0..3 {
            donor.run_frame();
        }
        let mut x2 = Vec::new();
        donor.snapshot_into(&mut x2);
        let mut damaged = x2.clone();
        damage_cpu_section(&mut damaged);

        let mut dual = cabinet();
        dual.run_frame();
        let mut before = Vec::new();
        dual.snapshot_into(&mut before);
        assert!(restore_cabinet(&mut dual, &damaged, Some(2)).is_err());
        let mut after = Vec::new();
        dual.snapshot_into(&mut after);
        assert!(after == before, "a refused restore puts the cabinet back");
        assert_eq!(
            (dual.main().cpu_overclock(), dual.sub().cpu_overclock()),
            (1, 1),
            "a refused restore puts both multipliers back"
        );
        assert!(restore_cabinet(&mut dual, &x2, Some(2)).is_ok());
        assert_eq!(
            (dual.main().cpu_overclock(), dual.sub().cpu_overclock()),
            (2, 2),
            "both consoles restore under the state's multiplier"
        );
    }

    /// LR-03: a cabinet's two consoles each get the DIP options, against
    /// their own database setting. Below the C ABI because the frontend sees
    /// only the main console's memory, so no ABI test can read the sub's bank.
    #[test]
    fn both_consoles_of_a_cabinet_get_the_dip_options() {
        let mut rom = include_bytes!("../../../tests/roms/nestest/nestest.nes").to_vec();
        rom[7] = 0x08 | 0x01; // NES 2.0, Vs. System
        rom[13] = 0x50; // Vs. DualSystem
        let Ok(Emu::Dual(mut dual)) = Emu::from_rom(&rom) else {
            panic!("fixture: a DualSystem cabinet");
        };
        let options = options::OptionValues::read(|key| {
            (key == options::VS_DIP_KEYS[1]).then(|| "on".to_owned())
        });
        apply_cabinet_options(&mut dual, options, [0x10, 0x01]);
        assert_eq!(
            dual.main().vs_dip(),
            0x12,
            "main: its base with switch 2 on"
        );
        assert_eq!(
            dual.sub().vs_dip(),
            0x03,
            "sub: its own base with switch 2 on"
        );
    }

    #[test]
    fn expansion_audio_is_not_clipped() {
        // The Namco 163 peak measured on `db_n163` (v2.8.1), and the 2A03's
        // own most negative sample. Neither may reach an `i16` rail; the old
        // `* 65535` scale sent the first to `i16::MAX`.
        for peak in [0.8699_f32, -0.8697, -0.3853] {
            let s = sample_to_i16(peak);
            assert!(s != i16::MAX && s != i16::MIN, "{peak} clipped to {s}");
        }
        // Full scale is 1.0, as on the desktop frontend.
        assert_eq!(sample_to_i16(1.0), i16::MAX);
        assert_eq!(sample_to_i16(-1.0), -i16::MAX);
        assert_eq!(sample_to_i16(0.0), 0);
        // Saturation, not wraparound, past full scale; NaN is silence.
        assert_eq!(sample_to_i16(4.0), i16::MAX);
        assert_eq!(sample_to_i16(-4.0), i16::MIN);
        assert_eq!(sample_to_i16(f32::NAN), 0);
    }

    #[test]
    fn unif_is_an_advertised_extension() {
        // libretro audit §3.4 (L-3.4b). The core loads UNIF (`rustynes-mappers`
        // `parse` recognises the `UNIF` magic), but RetroArch filters its file
        // browser by `valid_extensions`, so `.unf` / `.unif` images were hidden.
        let info = RustyNesLibretro::default().get_info();
        let exts = info.valid_extensions.to_str().expect("ASCII");
        let exts: Vec<&str> = exts.split('|').collect();
        for ext in ["nes", "fds", "unf", "unif"] {
            assert!(exts.contains(&ext), "{ext} missing from {exts:?}");
        }
    }

    /// A standard `retro_game_info` with only `path` set.
    fn game_at(path: &CStr) -> retro_game_info {
        retro_game_info {
            path: path.as_ptr(),
            data: std::ptr::null(),
            size: 0,
            meta: std::ptr::null(),
        }
    }

    #[test]
    fn fds_images_are_recognised_by_signature_even_behind_a_path() {
        // Review on #556 (agy). A path without the `.fds` extension used to
        // decide "not FDS" before the bytes were looked at, so an FDS image
        // behind an extension-less path (an extracted temp file) went to the
        // iNES parser and was refused.
        let fwnes = b"FDS\x1A\x01\0\0\0\0\0\0\0\0\0\0\0";
        let raw_side = b"\x01*NINTENDO-HVC*\0\0\0";
        let ines = b"NES\x1A\x02\x01\0\0\0\0\0\0\0\0\0\0";
        for path in [c"/tmp/extracted", c"/roms/game.nes", c"/roms/game.bin"] {
            let game = game_at(path);
            assert!(standard_game_is_fds(&game, fwnes), "{path:?}: fwNES header");
            assert!(standard_game_is_fds(&game, raw_side), "{path:?}: raw side");
            assert!(
                !standard_game_is_fds(&game, ines),
                "{path:?}: iNES stays iNES"
            );
        }
        // The extension still decides on its own when it says FDS.
        assert!(standard_game_is_fds(&game_at(c"/roms/game.FDS"), ines));
        // No path at all: the signature alone, as before.
        let no_path = retro_game_info {
            path: std::ptr::null(),
            data: std::ptr::null(),
            size: 0,
            meta: std::ptr::null(),
        };
        assert!(standard_game_is_fds(&no_path, fwnes));
        assert!(!standard_game_is_fds(&no_path, ines));
    }

    /// Historical value: the literal this core hardcoded into
    /// `retro_get_system_av_info` for every cartridge, regardless of region.
    const HISTORICAL_HARDCODED_FPS: f64 = 60.0988;

    /// The NTSC derivation must reproduce the old hardcoded number exactly.
    ///
    /// This is the no-regression half. The overwhelming majority of dumps are
    /// NTSC, so if the derivation moved that figure even slightly it would be a
    /// pacing change for nearly every user — which would be a far bigger problem
    /// than the PAL bug it was introduced to fix.
    #[test]
    fn ntsc_fps_is_unchanged_by_the_derivation() {
        assert!(
            (FPS_NTSC - HISTORICAL_HARDCODED_FPS).abs() < 5e-5,
            "NTSC pacing moved: derived {FPS_NTSC} vs the historical {HISTORICAL_HARDCODED_FPS}"
        );
    }

    /// PAL must be 50.0070 Hz, not the NTSC rate.
    ///
    /// The defect: `on_get_av_info` returned 60.0988 for every cartridge, so
    /// RetroArch paced PAL games ~20% fast with audio pitched to match. The core
    /// itself was always right — `FRAME_DURATION_PAL` is 19.9972 ms — only the
    /// wrapper's advertisement was wrong.
    #[test]
    fn pal_fps_is_the_pal_rate_and_not_the_ntsc_one() {
        assert!(
            (FPS_PAL - 50.0070).abs() < 5e-5,
            "PAL should be 50.0070 Hz, derived {FPS_PAL}"
        );

        let error = (FPS_NTSC / FPS_PAL - 1.0) * 100.0;
        assert!(
            error > 19.0 && error < 21.0,
            "sanity: reporting NTSC for a PAL cart should be ~20% fast, computed {error:.1}%"
        );
    }

    /// Dendy shares PAL's frame duration; the regions differ in clock division.
    ///
    /// Pinned because `on_get_av_info` folds `Dendy` into the PAL arm. If the
    /// core ever gives Dendy its own duration, that fold becomes silently wrong,
    /// and this fails at that moment rather than shipping a mispaced region.
    #[test]
    fn dendy_shares_pals_frame_duration() {
        assert_eq!(
            rustynes_core::FRAME_DURATION_DENDY,
            rustynes_core::FRAME_DURATION_PAL,
            "Dendy no longer shares PAL's frame duration -- `on_get_av_info` and \
             `on_get_region` fold them together and must be split"
        );
    }

    /// The advertised display aspect must be the NES's 8:7 pixel aspect, not
    /// square pixels.
    ///
    /// The core previously sent `aspect_ratio = 0.0`, which tells the frontend to
    /// derive the ratio from the pixel dimensions — 256/240 = 1.067, i.e. square
    /// pixels. A NES does not produce square pixels, and RustyNES's own desktop
    /// frontend applies 8:7, so RetroArch and the native app disagreed about the
    /// shape of the same frame.
    #[test]
    fn display_aspect_is_the_nes_pixel_aspect_not_square() {
        // 256/240 = 1.0667 — what `aspect_ratio = 0.0` made the frontend assume.
        const SQUARE_PIXEL_DAR: f64 = 256.0 / 240.0;

        assert!(
            (DAR_SINGLE - 1.219_047_6).abs() < 1e-6,
            "single-console DAR should be 256*(8/7)/240, got {DAR_SINGLE}"
        );
        assert!(
            (DAR_SINGLE - SQUARE_PIXEL_DAR).abs() > 0.1,
            "DAR must not have collapsed back to the square-pixel 256/240"
        );
    }

    /// A Vs. cabinet presents two screens side by side, so it needs exactly twice
    /// the display aspect. A single fixed ratio cannot serve both.
    #[test]
    fn dual_cabinet_aspect_is_exactly_twice_the_single_one() {
        assert!(
            DAR_SINGLE.mul_add(-2.0, DAR_DUAL).abs() < 1e-9,
            "dual DAR {DAR_DUAL} should be exactly 2x single {DAR_SINGLE}"
        );
    }

    /// The controller tables handed to the frontend must be `'static`, and must
    /// cover every port the core can use.
    ///
    /// RetroArch shallow-`memcpy`s the outer `retro_controller_info` array but
    /// RETAINS the `types` pointers inside it, dereferencing them later when the
    /// Controls menu is built. Building the description arrays as locals compiled
    /// cleanly and handed the frontend dangling stack pointers — a defect no
    /// compiler check catches, hence this test.
    ///
    /// Rust has no runtime lifetime assertion, so this pins the two properties
    /// that make the lifetime correct by construction: the tables come from a
    /// `static`, and the pointers into them are stable across calls.
    #[test]
    fn controller_tables_are_static_and_cover_every_port() {
        let first = CONTROLLER_INFO.ports();
        let second = CONTROLLER_INFO.ports();

        // Same backing storage on every call => it is not a temporary.
        assert_eq!(
            first[0].types, second[0].types,
            "`types` must point into `static` storage, not a per-call temporary"
        );
        assert_eq!(
            first[0].types,
            CONTROLLER_INFO.pad_and_gun.as_ptr(),
            "port 1 must point at the static pad+gun table"
        );

        // Four real ports (a Vs. cabinet uses all four) plus a null terminator.
        assert_eq!(first.len(), 5, "4 ports + terminator");
        assert!(
            first[4].types.is_null() && first[4].num_types == 0,
            "the array must end with a zeroed terminator"
        );
        for (i, entry) in first.iter().take(4).enumerate() {
            assert!(
                !entry.types.is_null() && entry.num_types > 0,
                "port {i} must advertise at least one device"
            );
        }

        // Ports 1-2 offer the Zapper; ports 3-4 (a cabinet's SUB console) do not,
        // because a Vs. cabinet has no light gun.
        assert_eq!(first[1].num_types, 2, "port 2 should offer pad + Zapper");
        assert_eq!(first[2].num_types, 1, "port 3 should be pad-only");
    }

    /// Ports default to a joypad, and only an explicit lightgun assignment
    /// changes that.
    ///
    /// Guards the Zapper wiring's premise: if `port_devices` did not start as
    /// joypads, or `lightgun_ports` misread them, every port would silently poll
    /// the wrong device.
    #[test]
    fn ports_are_joypads_until_the_frontend_says_lightgun() {
        let mut core = RustyNesLibretro::default();
        assert_eq!(
            core.lightgun_ports(),
            [false; 4],
            "no port should be a light gun before the frontend assigns one"
        );

        // Port 2 is where the Zapper physically lives on the console.
        core.port_devices[1] = RETRO_DEVICE_LIGHTGUN;
        assert_eq!(
            core.lightgun_ports(),
            [false, true, false, false],
            "only the assigned port should read as a light gun"
        );
    }

    /// v2.9.2 audit AUD-15 claimed `disk_image_label` could unwind a panic
    /// out of `side_label` into the frontend. `side_label` is total over
    /// `u32`: `b'A' + i` is taken only for `i < 26`, and the numbered form
    /// saturates at `u32::MAX`. Pinned at the edges, where an overflow or an
    /// out-of-range `char` would be.
    #[test]
    fn side_label_is_total_at_its_edges() {
        for (index, label) in [
            (0, "Side A"),
            (25, "Side Z"),
            (26, "Side 27"),
            (255, "Side 256"),
            (256, "Side 257"),
            (u32::MAX, &*format!("Side {}", u32::MAX)),
        ] {
            assert_eq!(side_label(index), label, "index {index}");
        }
    }

    /// v2.9.2 audit AUD-19. `compose_dual` writes every byte of the 512x240
    /// image, so it no longer zero-fills `video_buffer` before composing
    /// each frame; it only sizes the buffer when its length is wrong. The
    /// composed image must therefore be the same whatever the buffer held
    /// before: stale bytes of the right length (the steady state, which is
    /// no longer zeroed), a single console's frame (the wrong length), or
    /// nothing. The expected image is built here from the two framebuffers
    /// directly, left MAIN and right SUB, each pixel RGBA to XRGB8888.
    #[test]
    fn compose_dual_overwrites_every_byte_whatever_the_buffer_held() {
        let mut rom = include_bytes!("../../../tests/roms/nestest/nestest.nes").to_vec();
        // A NES 2.0 Vs. DualSystem header (console type Vs. System, byte-13
        // hardware type 5), as the C-ABI cabinet tests build it.
        rom[7] = 0x08 | 0x01;
        rom[13] = 0x50;
        let Ok(Emu::Dual(mut dual)) = Emu::from_rom(&rom) else {
            panic!("the header must make a DualSystem cabinet");
        };
        for _ in 0..3 {
            dual.run_frame();
        }
        let mut expected = Vec::with_capacity(DUAL_W * NES_H * 4);
        for y in 0..NES_H {
            for fb in [dual.main_framebuffer(), dual.sub_framebuffer()] {
                for px in fb[y * NES_W * 4..(y + 1) * NES_W * 4].as_chunks::<4>().0 {
                    expected.extend_from_slice(&[px[2], px[1], px[0], px[3]]);
                }
            }
        }
        let mut core = RustyNesLibretro {
            dual: Some(dual),
            ..RustyNesLibretro::default()
        };
        for (what, stale) in [
            (
                "stale bytes of the right length",
                vec![0xAA; DUAL_W * NES_H * 4],
            ),
            ("a single console's frame", vec![0x55; NES_W * NES_H * 4]),
            ("an empty buffer", Vec::new()),
        ] {
            core.video_buffer = stale;
            core.compose_dual();
            assert!(
                core.video_buffer == expected,
                "composed over {what}: the image differs"
            );
        }
    }

    /// The declared audio rate must be the rate the APU is actually built with.
    ///
    /// Declaring a rate the core does not produce pitches every game. Reading the
    /// constant instead of transcribing it makes the two incapable of disagreeing;
    /// this test pins that they are in fact the same source.
    #[test]
    fn declared_sample_rate_is_the_rate_the_core_produces() {
        assert_eq!(
            rustynes_core::DEFAULT_SAMPLE_RATE,
            44_100,
            "the APU default moved; `on_get_av_info` follows it automatically, but \
             every audio verification in this project (SFDR gate, decibel oracle, \
             mixer filter tests) is written at 44_100 and must be re-run first"
        );
    }
}
