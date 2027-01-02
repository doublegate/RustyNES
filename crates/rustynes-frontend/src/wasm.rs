//! v1.3.0 Sprint 1.3 — wasm32 browser emulator (canvas-2D MVP).
//!
//! This module is gated `#[cfg(target_arch = "wasm32")]`. It runs the
//! `rustynes-core` emulator in the browser, rendering the PPU framebuffer
//! to a `<canvas>` via the 2D `ImageData` path and driving the run
//! loop with `requestAnimationFrame`. ROM loading is via an
//! `<input type="file">`; keyboard input maps to player 1.
//!
//! ## Why canvas-2D and not winit/wgpu (yet)
//!
//! The native frontend uses winit + wgpu + cpal + egui. Porting that
//! full stack to wasm32 requires gating `gilrs` / `directories` /
//! `std::fs` and bumping `cpal 0.15 → 0.17` for the Web Audio
//! backend — multi-session work. This module takes the pragmatic
//! path: the PPU framebuffer is already RGBA8 256x240, which is
//! byte-identical to the canvas `ImageData` format, so a direct
//! `put_image_data` blit gets a WORKING browser emulator NOW. The
//! winit/wgpu unification, so the egui shell and the NTSC filter work
//! on the web too, is now the default `wasm-winit` build; this module
//! is the lightweight `wasm-canvas` embed beside it. Audio
//! (`crate::wasm_audio`, Sprint 1.4c) and `IndexedDB` save states
//! (v1.4.0 E2) reach this path too. (Until v3.1.0 this paragraph still
//! called all three follow-ups.)
//!
//! See `docs/audit/v1.3-sprint-1.3-wasm-canvas-mvp-2026-05-24.md`.

use std::cell::RefCell;
use std::rc::Rc;

use rustynes_core::{Buttons, DeviceInput, Nes};
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;
use web_sys::{
    CanvasRenderingContext2d, Event, HtmlCanvasElement, HtmlInputElement, ImageData, KeyboardEvent,
};

// v1.3.0 Sprint 1.4c — Web Audio output moved to the shared
// `crate::wasm_audio` module (used by both this canvas embed path and
// the unified winit path).
use crate::wasm_audio;
// v1.4.0 Workstream E1 — reuse the target-agnostic movie record/play
// state machine (the SAME one the native + winit-wasm paths use) so the
// canvas embed records/replays the deterministic `.rnm` format byte-for-byte.
use crate::movie_ui::MovieUi;
// v3.5.0 (`FE-10`) — the DOM-free half of this embed's Vs. `DualSystem` cabinet.
use crate::canvas_dual::{CabinetFrame, CoinLatch};

const NES_W: u32 = 256;
const NES_H: u32 = 240;

/// Default active save-state slot for the canvas embed (slots are
/// 0-based internally, shown 1-based). v1.4.0 E2 keys the `IndexedDB`
/// store by the ROM SHA-256 and the slot, so multiple slots are supported;
/// the canvas embed's F1/F4 hotkeys use slot 0 (the winit path's
/// Save-States manager exposes the full slot grid).
const CANVAS_SLOT: u8 = 0;

/// Shared emulator state. Web-sys event closures are `'static`, so
/// the `Nes` and the current button state live behind `Rc<RefCell>`.
struct Emu {
    nes: Option<Nes>,
    /// v3.5.0 (`FE-10`) — a Vs. `DualSystem` cabinet, installed INSTEAD of
    /// `nes` (exactly one of the two is `Some` once a ROM is loaded), as
    /// `EmuCore` holds `dual` beside `nes` on the desktop.
    dual: Option<Box<rustynes_core::VsDualSystem>>,
    /// v3.5.0 — the cabinet's coin hold and composed-image buffer.
    cabinet: CabinetFrame,
    /// v3.5.0 — the coin hold for a single Vs. System console (`F10`).
    coin: CoinLatch,
    buttons: Buttons,
    /// v1.4.0 E1 — TAS movie record/play state. Idle until the user
    /// presses F6 (record) / F7 (play) / F8 (branch).
    movie: MovieUi,
}

thread_local! {
    static EMU: Rc<RefCell<Emu>> = Rc::new(RefCell::new(Emu {
        nes: None,
        dual: None,
        cabinet: CabinetFrame::default(),
        coin: CoinLatch::default(),
        buttons: Buttons::empty(),
        movie: MovieUi::default(),
    }));
}

/// Map a `KeyboardEvent::code()` string to a player-1 NES button.
///
/// Mirrors the native default keymap (`docs/frontend.md`): arrows =
/// D-pad, Z = A, X = B, Enter = Start, Right Shift = Select.
fn keycode_to_button(code: &str) -> Option<Buttons> {
    Some(match code {
        "ArrowUp" => Buttons::UP,
        "ArrowDown" => Buttons::DOWN,
        "ArrowLeft" => Buttons::LEFT,
        "ArrowRight" => Buttons::RIGHT,
        "KeyZ" => Buttons::A,
        "KeyX" => Buttons::B,
        "Enter" => Buttons::START,
        "ShiftRight" => Buttons::SELECT,
        _ => return None,
    })
}

/// Entry point invoked from `index.html` after the `.wasm` artifact
/// loads (via `#[wasm_bindgen(start)]`).
///
/// # Errors
///
/// Returns a `JsValue` if the DOM elements can't be located or the
/// canvas 2D context can't be acquired.
#[wasm_bindgen(start)]
pub fn start() -> Result<(), JsValue> {
    console_error_panic_hook::set_once();
    log("RustyNES wasm32 — v1.3.0 Sprint 1.3 canvas-2D MVP boot");

    let window = web_sys::window().ok_or("no window")?;
    let document = window.document().ok_or("no document")?;

    // Locate (or fail loudly on) the canvas + ROM input the host HTML
    // provides.
    let canvas: HtmlCanvasElement = document
        .get_element_by_id("nes-canvas")
        .ok_or("missing <canvas id=\"nes-canvas\">")?
        .dyn_into()?;
    canvas.set_width(NES_W);
    canvas.set_height(NES_H);

    let rom_input: HtmlInputElement = document
        .get_element_by_id("rom-input")
        .ok_or("missing <input id=\"rom-input\">")?
        .dyn_into()?;

    install_rom_loader(&rom_input);
    install_keyboard_handlers(&document);
    // v1.4.0 E1 — wire the hidden `.rnm` movie upload picker (created if the
    // host page doesn't provide one). F7 `.click()`s it from its gesture
    // handler; the selected bytes are deserialized + replayed.
    install_movie_loader(&document);
    // v3.5.0 (`FE-05`) — drag-and-drop a ROM or a movie anywhere on the page.
    install_drop_loader(&document);
    // v3.8.4 — as the full page does since v3.8.3: sound that the browser has stopped starts
    // again at the next click or key.
    wasm_audio::resume_on_gestures(&document);
    release_keys_when_left(&window, &document);
    start_raf_loop(&canvas)?;

    log("RustyNES wasm32 — armed. Load a .nes ROM (or a .zip holding one) to begin.");
    Ok(())
}

/// Wire the `<input type="file">` change handler: on ROM selection,
/// read the bytes via `FileReader` and instantiate the `Nes`.
fn install_rom_loader(rom_input: &HtmlInputElement) {
    start_with_no_file(rom_input);
    let on_change = Closure::<dyn FnMut(Event)>::new(move |ev: Event| {
        let Some(input) = ev
            .target()
            .and_then(|t| t.dyn_into::<HtmlInputElement>().ok())
        else {
            return;
        };
        let Some(files) = input.files() else { return };
        let Some(file) = files.get(0) else { return };
        // Web Audio starts HERE, inside the `change` gesture: the read ends
        // asynchronously, outside it, where `AudioContext.resume()` may leave
        // the context suspended (the winit build does the same).
        let _ = wasm_audio::ensure_audio();

        let _ = crate::wasm_file::read_file_once(&file, load_rom_bytes, |name| {
            log(&format!("could not read {name}"));
        });
    });
    rom_input.set_onchange(Some(on_change.as_ref().unchecked_ref()));
    on_change.forget();
}

/// v3.5.0 (`FE-05`) — accept a ROM or a `.rnm` movie dropped anywhere on the
/// page, routed by [`crate::drop_route::classify`]: the canvas embed's
/// counterpart to `wasm_winit::install_drop_loader`. A ROM goes through
/// [`load_rom_bytes`] (the picker's path), a movie through
/// [`start_movie_from_bytes`] (the movie picker's). This embed has no FDS
/// BIOS upload, so a dropped BIOS is refused with a note, like any other file
/// it cannot load. The drop is a user gesture, so a ROM drop starts the
/// `AudioContext` in the handler itself; [`load_rom_bytes`], which runs when
/// the read ends, finds it already running.
fn install_drop_loader(document: &web_sys::Document) {
    use crate::drop_route::{DropKind, classify};

    let on_dragover = Closure::<dyn FnMut(web_sys::DragEvent)>::new(|ev: web_sys::DragEvent| {
        ev.prevent_default();
        if let Some(dt) = ev.data_transfer() {
            dt.set_drop_effect("copy");
        }
    });
    let _ =
        document.add_event_listener_with_callback("dragover", on_dragover.as_ref().unchecked_ref());
    on_dragover.forget();

    let on_drop = Closure::<dyn FnMut(web_sys::DragEvent)>::new(|ev: web_sys::DragEvent| {
        ev.prevent_default();
        let Some(file) = ev
            .data_transfer()
            .and_then(|dt| dt.files())
            .and_then(|files| files.get(0))
        else {
            return;
        };
        let name = file.name();
        // `File.size` is a JS number of bytes; any real file fits a usize.
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let kind = classify(&name, file.size() as usize);
        match kind {
            // The drop is the gesture: start Web Audio now, not in the read's
            // asynchronous end, where it may stay suspended (CodeRabbit on
            // #624; the winit build already did this).
            DropKind::Rom => {
                let _ = wasm_audio::ensure_audio();
            }
            DropKind::Movie => {}
            DropKind::FdsBios => {
                log(&format!(
                    "dropped {name}: the canvas embed has no FDS support (the full web build has)"
                ));
                return;
            }
            DropKind::Unsupported => {
                log(&format!(
                    "dropped file ignored (not a .nes / .unf / .zip / .rnm): {name}"
                ));
                return;
            }
        }
        let _ = crate::wasm_file::read_file_once(
            &file,
            move |bytes| {
                if kind == DropKind::Movie {
                    start_movie_from_bytes(&bytes);
                } else {
                    load_rom_bytes(bytes);
                }
            },
            |name| log(&format!("could not read {name}")),
        );
    });
    let _ = document.add_event_listener_with_callback("drop", on_drop.as_ref().unchecked_ref());
    on_drop.forget();
}

/// Build the console from picked or dropped ROM bytes and install it in
/// [`EMU`]. Shared by the `<input>` picker and the drop zone (v3.5.0; until
/// then this body was inline in the picker's `onload`).
fn load_rom_bytes(bytes: Vec<u8>) {
    // v3.6.0 — a picked or dropped `.zip` is unpacked first (the shared
    // `rom_archive`, the full web build's and the desktop's code); an archive
    // with nothing loadable leaves the running game alone.
    let mut bytes = match crate::rom_archive::unpack_for_web(bytes) {
        Ok((rom, name)) => {
            if let Some(name) = name {
                log(&format!("loaded {name} from the archive"));
            }
            rom
        }
        Err(msg) => {
            log(&msg);
            return;
        }
    };
    // v2.3.7 — the per-game database's header corrections, applied
    // before the core parses the header. Same fix as the `wasm-winit`
    // demo's `AppEvent::RomLoaded` arm: the helper used to be `cfg`-gated
    // off wasm because a LATER stage of it reads a filesystem, so this
    // stage — a compiled-in table needing nothing — was lost with it, and
    // every mapper / submapper / region fix was absent in the browser.
    // `None` means "not an iNES image" -- which includes formats this
    // path legitimately handles -- so it must not abort the load;
    // `Nes::from_rom` reports a genuinely malformed one.
    //
    // v2.9.8 — the CRC is kept now (it was discarded before): stage two of the shared correction
    // path (`correct_console`, the hardwired-mirroring override) runs on
    // the built console below. This embed skipped it until v2.9.8, so
    // its mirroring corrections were missing even where its header
    // corrections were not.
    let crc = crate::app::apply_game_db_header_overrides(&mut bytes);
    // The file-pick (or drop) is a user gesture, so it's safe to create
    // the AudioContext here (the browser autoplay policy
    // requires a gesture). Create the Nes at the audio
    // context's native sample rate so the APU output needs no
    // resampling before hitting the Web Audio graph.
    let sample_rate = wasm_audio::ensure_audio();
    let nes_result = sample_rate.map_or_else(
        || Nes::from_rom(&bytes),
        |sr| Nes::from_rom_with_sample_rate(&bytes, sr),
    );
    match nes_result {
        Ok(mut nes) => {
            if let Some(crc) = crc {
                crate::game_db::correct_console(&mut nes, crc);
            }
            // v3.5.0 (`FE-10`) — a Vs. `DualSystem` title gets the
            // two-console cabinet, as on the desktop and in the full web
            // build. Until v3.5.0 this embed ran the main console alone
            // with a warning, which never gets past the attract screen.
            // The warning stays for a cabinet that fails to build.
            crate::canvas_dual::apply_vs_db_defaults(&mut nes);
            let cabinet = match crate::canvas_dual::build_cabinet(&nes, &bytes, crc, sample_rate) {
                Some(Ok(dual)) => Some(dual),
                Some(Err(e)) => {
                    crate::app::warn_dual_system_main_only(&format!(
                        "The two-console cabinet failed to build ({e})."
                    ));
                    None
                }
                None => None,
            };
            // v3.8.4: this embed has no mouse input, so a gun game cannot be played.
            if let Some(notice) = crate::app::vs_notice(
                &nes,
                crate::config::ExpansionDevice::None,
                cabinet.is_some(),
            ) {
                log(&notice);
            }
            let dual_mode = cabinet.is_some();
            // NOT `EmuCore::set_nes`: this is the canvas embed's own
            // `Emu`, which holds no mapper-name cache to refresh, so
            // there is nothing for a setter to keep consistent. (The
            // v2.3.2 F3 sweep rewrote this site along with the four
            // real `EmuCore` ones and broke the `wasm-canvas` build,
            // which no native feature combo compiles.)
            EMU.with(|emu| {
                let mut emu = emu.borrow_mut();
                // A movie belongs to the console it runs on. A cabinet refuses
                // every movie hotkey as well (ADR 0032), so a session left
                // running could never be stopped (CodeRabbit on #624); on
                // another cartridge it went on, one game's input on the next
                // (v3.8.3). A ROM that does not load never gets here.
                end_movie_session(&mut emu);
                if let Some(dual) = cabinet {
                    emu.nes = None;
                    emu.dual = Some(dual);
                } else {
                    emu.dual = None;
                    emu.nes = Some(nes);
                }
                emu.coin = CoinLatch::default();
                emu.cabinet = CabinetFrame::default();
            });
            set_canvas_for(dual_mode);
            wasm_audio::clear_ring();
            log(&format!(
                "ROM loaded ({} bytes{}). Running.",
                bytes.len(),
                if dual_mode {
                    ", Vs. DualSystem: two consoles, F10 inserts a coin"
                } else {
                    ""
                }
            ));
        }
        Err(e) => log(&format!("ROM parse error: {e:?}")),
    }
}

/// v3.5.0 (`FE-10`) — size the canvas for one screen (256x240) or a
/// cabinet's two side by side (512x240).
///
/// The host page's stylesheet fixes `#nes-canvas` at a 512:480 aspect, which
/// would stretch a two-screen image to twice its height, so a cabinet also
/// gets an inline `aspect-ratio` (inline style beats the stylesheet); a
/// single console drops it again and the page's own rule applies, exactly
/// as before.
fn set_canvas_for(dual: bool) {
    let Some(canvas) = web_sys::window()
        .and_then(|w| w.document())
        .and_then(|d| d.get_element_by_id("nes-canvas"))
        .and_then(|el| el.dyn_into::<HtmlCanvasElement>().ok())
    else {
        return;
    };
    if dual {
        canvas.set_width(NES_W * 2);
        canvas.set_height(NES_H);
        let _ = canvas.set_attribute("style", "aspect-ratio: 1024 / 480");
    } else {
        canvas.set_width(NES_W);
        canvas.set_height(NES_H);
        let _ = canvas.remove_attribute("style");
    }
}

/// v3.5.0 (`FE-10`) — `F10` inserts a coin (the desktop's default Insert Coin
/// key): into the cabinet's main acceptor, or a single Vs. System console's.
/// Held, then released, by the desktop's countdown (`canvas_dual::CoinLatch`). On a
/// non-Vs. cartridge the latch is unwired and changes nothing.
fn insert_coin() {
    EMU.with(|emu| {
        let mut emu = emu.borrow_mut();
        let emu = &mut *emu;
        if let Some(dual) = emu.dual.as_mut() {
            emu.cabinet.insert_coin(dual);
        } else if let Some(nes) = emu.nes.as_mut() {
            nes.insert_coin(0);
            emu.coin.insert();
        }
    });
}

/// Wire keydown/keyup listeners that OR/clear player-1 buttons and
/// handle the F1 (save state) / F4 (load state) hotkeys (mirrors the
/// native keymap).
fn install_keyboard_handlers(document: &web_sys::Document) {
    let on_keydown = Closure::<dyn FnMut(KeyboardEvent)>::new(move |ev: KeyboardEvent| {
        match ev.code().as_str() {
            "F1" => {
                ev.prevent_default();
                save_state();
                return;
            }
            "F4" => {
                ev.prevent_default();
                load_state();
                return;
            }
            // v1.4.0 E1 — TAS movie hotkeys (mirror the native F6/F7/F8
            // keymap). These run inside the keydown gesture, so the F7
            // file-picker `.click()` satisfies the browser's user-gesture
            // requirement.
            "F6" => {
                ev.prevent_default();
                movie_record_toggle();
                return;
            }
            "F7" => {
                ev.prevent_default();
                movie_play_toggle();
                return;
            }
            "F8" => {
                ev.prevent_default();
                movie_branch();
                return;
            }
            // v3.5.0 (`FE-10`) — Vs. System coin.
            "F10" => {
                ev.prevent_default();
                insert_coin();
                return;
            }
            _ => {}
        }
        if let Some(btn) = keycode_to_button(&ev.code()) {
            ev.prevent_default();
            EMU.with(|emu| emu.borrow_mut().buttons.insert(btn));
        }
    });
    document.set_onkeydown(Some(on_keydown.as_ref().unchecked_ref()));
    on_keydown.forget();

    let on_keyup = Closure::<dyn FnMut(KeyboardEvent)>::new(move |ev: KeyboardEvent| {
        if let Some(btn) = keycode_to_button(&ev.code()) {
            ev.prevent_default();
            EMU.with(|emu| emu.borrow_mut().buttons.remove(btn));
        }
    });
    document.set_onkeyup(Some(on_keyup.as_ref().unchecked_ref()));
    on_keyup.forget();
}

/// The page is left with a key held: its release goes to somebody else (v3.8.4). The button
/// stayed down until it was pressed again.
fn release_keys_when_left(window: &web_sys::Window, document: &web_sys::Document) {
    let on_leave = Closure::<dyn FnMut(Event)>::new(move |_: Event| {
        EMU.with(|emu| emu.borrow_mut().buttons = Buttons::empty());
    });
    let handler = on_leave.as_ref().unchecked_ref();
    let _ = window.add_event_listener_with_callback("blur", handler);
    let _ = document.add_event_listener_with_callback("visibilitychange", handler);
    on_leave.forget();
}

/// Choosing the same file again is a choice too (v3.8.4): a picker says nothing when what is
/// picked is what it had, so it starts with nothing.
fn start_with_no_file(input: &HtmlInputElement) {
    let on_click = Closure::<dyn FnMut(Event)>::new(move |ev: Event| {
        if let Some(input) = ev
            .target()
            .and_then(|t| t.dyn_into::<HtmlInputElement>().ok())
        {
            input.set_value("");
        }
    });
    let _ = input.add_event_listener_with_callback("click", on_click.as_ref().unchecked_ref());
    on_click.forget();
}

/// Start the `requestAnimationFrame` run loop. Each tick: if a ROM is
/// loaded, push the current buttons, run one NES frame, and blit the
/// RGBA8 framebuffer to the canvas via `put_image_data`.
///
/// The callback comes at the display's rate, and the console's frames by the clock
/// (`canvas_dual::FramePace`, v3.8.4): until then one ran for each callback, so a 120 Hz
/// display played at twice the speed and PAL games ran a fifth too fast.
fn start_raf_loop(canvas: &HtmlCanvasElement) -> Result<(), JsValue> {
    let ctx: CanvasRenderingContext2d = canvas
        .get_context("2d")?
        .ok_or("no 2d context")?
        .dyn_into()?;

    // The classic wasm-bindgen rAF self-reschedule pattern: an
    // `Rc<RefCell<Option<Closure>>>` that holds itself so it can
    // re-request on every frame.
    let f = Rc::new(RefCell::new(None::<Closure<dyn FnMut()>>));
    let g = f.clone();

    let mut pace = crate::canvas_dual::FramePace::default();
    *g.borrow_mut() = Some(Closure::<dyn FnMut()>::new(move || {
        let period = EMU.with(|emu| {
            let emu = emu.borrow();
            let single = emu.nes.as_ref().map(Nes::frame_duration);
            single.or_else(|| emu.dual.as_ref().map(|dual| dual.main().frame_duration()))
        });
        // Of several at once only the last is seen, so only that is drawn.
        for later in (0..pace.due(web_time::Instant::now(), period)).rev() {
            EMU.with(|emu| {
                let mut emu = emu.borrow_mut();
                // Reborrow as `&mut Emu` so the movie + nes fields can be borrowed
                // disjointly below (a `RefMut` deref alone won't split-borrow).
                let emu = &mut *emu;
                // v1.2.0 Workstream F1/F2 — fold the on-screen touch overlay into
                // this frame's input at the SAME point the keyboard mask is applied
                // (the canvas embed's single latch site, just before `run_frame`).
                // The touch buttons OR into the routed port; the Power Pad mat mask
                // feeds `set_power_pad` (which self-attaches the mat on port 1) when
                // the touch UI selected the Power Pad. Nothing-touched =
                // byte-identical to the keyboard-only path.
                let touch_buttons = crate::wasm_touch::touch_buttons();
                let touch_port = crate::wasm_touch::touch_target_port();
                let power_pad_active = crate::wasm_touch::touch_power_pad_active();
                let power_pad = crate::wasm_touch::touch_power_pad();
                // v1.7.0 "Forge" beta.5 Workstream H6 — the browser Gamepad API poll
                // (Xbox-style → P1), OR'd into the keyboard mask at this single latch
                // site. Empty when no pad is connected (byte-identical default).
                let buttons = emu.buttons | crate::wasm_gamepad::gamepad_buttons();
                // v3.5.0 (`FE-10`) — a Vs. `DualSystem` cabinet: the keyboard and
                // pad drive P1 (main console port 0), the touch overlay adds to
                // its chosen port (P3 / P4 reach the sub console), and the two
                // screens are blitted side by side. No movie hook: TAS is scoped
                // out of dual mode (ADR 0032), and F6-F8 refuse it.
                if let Some(dual) = emu.dual.as_mut() {
                    let mut ports = [Buttons::empty(); 4];
                    ports[0] = buttons;
                    if let Some(p) = ports.get_mut(touch_port) {
                        *p |= touch_buttons;
                    }
                    // Two consoles have pads alone here; a state may have brought more (v3.8.4).
                    dual.hold_devices([DeviceInput::None; 4]);
                    let (img, w, h) = emu.cabinet.step(dual, ports);
                    if later == 0
                        && let Ok(image) = ImageData::new_with_u8_clamped_array_and_sh(
                            wasm_bindgen::Clamped(img),
                            w,
                            h,
                        )
                    {
                        let _ = ctx.put_image_data(&image, 0, 0);
                    }
                    wasm_audio::push_samples(&crate::canvas_dual::drain_audio(dual));
                } else if let Some(nes) = emu.nes.as_mut() {
                    // v3.5.0 — a single Vs. console's coin hold (F10).
                    if emu.coin.tick() {
                        nes.clear_coin();
                    }
                    // Player 1 is the keyboard-mapped port; the touch overlay can
                    // route its mask to any of ports 0..=3.
                    if touch_port == 0 {
                        nes.set_buttons(0, buttons | touch_buttons);
                    } else {
                        nes.set_buttons(0, buttons);
                        // Ports 1..3 get only the touch contribution (the canvas
                        // embed maps the keyboard solely to player 1).
                        nes.set_buttons(touch_port, touch_buttons);
                    }
                    // The devices of live play: this embed has the Power Pad, and whatever
                    // else a state or a movie left goes (v3.8.4). A movie that plays has its
                    // own.
                    let mat = if power_pad_active {
                        DeviceInput::PowerPad(power_pad)
                    } else {
                        DeviceInput::None
                    };
                    let live = |nes: &mut Nes| nes.hold_devices([DeviceInput::None, mat]);
                    if !emu.movie.is_playing() {
                        live(nes);
                    }
                    // v1.4.0 E1 — fold in the TAS movie hook at the SAME
                    // single-latch site (after `set_buttons`, before `run_frame`),
                    // exactly as the winit/native produce path does:
                    // - recording: capture the just-latched input for this frame;
                    // - playing: override the latched input with the movie's
                    //   recorded input; `false` => the movie is exhausted, so stop
                    //   playback and hand control back to live input.
                    if !emu.movie.before_frame(nes) {
                        emu.movie.stop_playback(Some(nes));
                        log("movie playback finished");
                        live(nes); // the frame that runs now is the player's
                    }
                    nes.run_frame();
                    // The framebuffer is RGBA8 256x240 — byte-identical
                    // to the canvas ImageData layout. A clamped-array
                    // view + put_image_data is the cheapest blit.
                    let fb = nes.framebuffer();
                    if later == 0
                        && let Ok(image) = ImageData::new_with_u8_clamped_array_and_sh(
                            wasm_bindgen::Clamped(fb),
                            NES_W,
                            NES_H,
                        )
                    {
                        let _ = ctx.put_image_data(&image, 0, 0);
                    }
                    // Drain this frame's APU samples into the shared
                    // Web Audio ring (the ScriptProcessorNode consumes
                    // from the front; excess is dropped on overrun).
                    wasm_audio::push_samples(&nes.drain_audio());
                }
            });
        }
        request_animation_frame(f.borrow().as_ref().unwrap());
    }));

    request_animation_frame(g.borrow().as_ref().unwrap());
    Ok(())
}

/// `window.requestAnimationFrame(cb)` helper.
fn request_animation_frame(f: &Closure<dyn FnMut()>) {
    if let Some(win) = web_sys::window() {
        let _ = win.request_animation_frame(f.as_ref().unchecked_ref());
    }
}

/// F1 — serialize the running `Nes` and persist it to `IndexedDB`
/// (v1.4.0 E2), keyed by the ROM SHA-256 and slot. The snapshot is taken
/// synchronously under the `RefCell` borrow; the async IDB write is then
/// driven on the microtask queue so the borrow is released first.
fn save_state() {
    let Some((sha, blob)) = EMU.with(|emu| {
        let emu = emu.borrow();
        // v3.5.0 (`FE-10`) — a cabinet saves its own two-console snapshot
        // (`VsDualSystem::snapshot`, the "RVSD" container) under the ROM hash.
        if let Some(dual) = emu.dual.as_ref() {
            return Some((*dual.main().rom_sha256(), dual.snapshot()));
        }
        emu.nes
            .as_ref()
            .map(|nes| (*nes.rom_sha256(), nes.snapshot()))
    }) else {
        log("save state: no ROM loaded");
        return;
    };
    wasm_bindgen_futures::spawn_local(async move {
        // The canvas embed reports through the console only (it has no
        // status line); the outcome is logged inside `put_state`.
        let _ = crate::wasm_idb::put_state(sha, CANVAS_SLOT, blob).await;
    });
}

/// F4 — read the slot's blob back from `IndexedDB` (or migrate it from
/// `localStorage`) and restore the `Nes`. The async read runs on a
/// `spawn_local` task that re-borrows `EMU` only AFTER the read resolves,
/// guarding against a mid-read ROM swap by re-checking the SHA.
fn load_state() {
    let Some(sha) = EMU.with(|emu| {
        let emu = emu.borrow();
        emu.dual.as_ref().map_or_else(
            || emu.nes.as_ref().map(|n| *n.rom_sha256()),
            |d| Some(*d.main().rom_sha256()),
        )
    }) else {
        log("load state: no ROM loaded");
        return;
    };
    wasm_bindgen_futures::spawn_local(async move {
        let blob = match crate::wasm_idb::get_state(sha, CANVAS_SLOT).await {
            Ok(Some(blob)) => blob,
            Ok(None) => return log("load state: no saved state"),
            Err(why) => return log(&format!("load state: the slot could not be read ({why})")),
        };
        EMU.with(|emu| {
            let mut emu = emu.borrow_mut();
            // Asked here and not at the key: a movie can begin while the browser
            // reads (v3.8.3; this embed did not ask at all).
            if emu.movie.is_recording() || emu.movie.is_playing() {
                log("load state: not during a movie");
                return;
            }
            if let Some(dual) = emu.dual.as_mut() {
                if *dual.main().rom_sha256() != sha {
                    log("load state: ROM changed during load — skipped");
                    return;
                }
                match dual.restore(&blob) {
                    Ok(()) => {
                        // What was still to be heard is of before.
                        wasm_audio::clear_ring();
                        log("state loaded");
                    }
                    Err(e) => log(&format!("load state: restore failed: {e:?}")),
                }
                return;
            }
            let Some(nes) = emu.nes.as_mut() else {
                return;
            };
            if *nes.rom_sha256() != sha {
                log("load state: ROM changed during load — skipped");
                return;
            }
            match nes.restore(&blob) {
                Ok(()) => {
                    wasm_audio::clear_ring();
                    log("state loaded");
                }
                Err(e) => log(&format!("load state: restore failed: {e:?}")),
            }
        });
    });
}

/// v3.5.0 (`FE-10`) — `true` (after a console note) while a Vs. `DualSystem`
/// cabinet runs: TAS movies are scoped out of dual mode on every frontend
/// (ADR 0032), so F6 / F7 / F8 and a dropped `.rnm` do nothing then.
fn dual_refuses_movies() -> bool {
    let dual = EMU.with(|emu| emu.borrow().dual.is_some());
    if dual {
        log("movies are not available on a Vs. DualSystem cabinet (ADR 0032)");
    }
    dual
}

/// What became of a recording's file. One that was not written is kept for F6.
fn movie_ended(outcome: crate::wasm_io::SaveOutcome) {
    if matches!(outcome, crate::wasm_io::SaveOutcome::Failed) {
        log("the movie could not be written; it is kept: press F6 to try again");
    }
}

/// End any movie session before the console is replaced: a
/// recording is finished and offered for download, playback is stopped on the
/// console it was driving.
fn end_movie_session(emu: &mut Emu) {
    if emu.movie.is_recording() {
        if let Some(movie) = emu.movie.finish_recording() {
            let bytes = movie.serialize();
            log(&format!(
                "movie finished ({} frames): another game was loaded",
                movie.len()
            ));
            crate::wasm_io::save_movie(bytes, movie_ended);
        }
    } else if emu.movie.is_playing() {
        emu.movie.stop_playback(emu.nes.as_mut());
        log("movie playback stopped: another game was loaded");
    }
}

/// F6 — toggle TAS movie recording (v1.4.0 E1). **Start**: power-cycle the
/// running `Nes` and record from that fresh power-on. **Stop**: finish the
/// movie, serialize the `.rnm`, and trigger a browser Blob download (the
/// canvas embed has no `rfd` dialog — same path the winit wasm frontend uses).
fn movie_record_toggle() {
    if dual_refuses_movies() {
        return;
    }
    EMU.with(|emu| {
        let mut emu = emu.borrow_mut();
        let emu = &mut *emu;
        if emu.movie.is_recording() {
            let Some(movie) = emu.movie.finish_recording() else {
                return;
            };
            let bytes = movie.serialize();
            let byte_len = bytes.len();
            // v1.7.0 "Forge" beta.5 Workstream H6 — File System Access "Save As"
            // where supported, falling back to the synthetic-anchor download.
            // `bytes` is moved in (owned), avoiding an extra copy.
            crate::wasm_io::save_movie(bytes, movie_ended);
            log(&format!(
                "movie finished ({} frames, {byte_len} bytes) — save triggered",
                movie.len(),
            ));
        } else {
            if let Some(bytes) = crate::wasm_io::take_unsaved_movie() {
                crate::wasm_io::save_movie(bytes, movie_ended);
                return;
            }
            let Some(nes) = emu.nes.as_mut() else {
                log("movie record: no ROM loaded");
                return;
            };
            // v2.3.2 "Lucid": wasm has no run-ahead on this path, so the
            // attestation always describes the persistent timeline.
            emu.movie.start_recording_power_on(nes, true);
            log("movie recording started (power-on)");
        }
    });
}

/// F7 — toggle TAS movie playback (v1.4.0 E1). **Stop**: end playback and
/// return to live input. **Start**: open the hidden `.rnm` file picker (its
/// `change` handler deserializes + replays). The `.click()` runs inside this
/// keydown gesture, satisfying the browser file-picker policy.
fn movie_play_toggle() {
    if dual_refuses_movies() {
        return;
    }
    let playing = EMU.with(|emu| emu.borrow().movie.is_playing());
    if playing {
        EMU.with(|emu| {
            let mut emu = emu.borrow_mut();
            let emu = &mut *emu;
            emu.movie.stop_playback(emu.nes.as_mut());
        });
        log("movie playback stopped");
        return;
    }
    crate::wasm_io::click_file_input("rnm-input");
}

/// F8 — branch the current state into a new recording (v1.4.0 E1).
fn movie_branch() {
    if dual_refuses_movies() {
        return;
    }
    EMU.with(|emu| {
        let mut emu = emu.borrow_mut();
        let emu = &mut *emu;
        let Some(nes) = emu.nes.as_mut() else {
            log("movie branch: no ROM loaded");
            return;
        };
        emu.movie.start_recording_branch(nes, true);
        log("movie branch — recording from current state");
    });
}

/// v1.4.0 E1 — create (if absent) the hidden `<input id="rnm-input"
/// type="file" accept=".rnm">` and wire its change handler to deserialize the
/// uploaded movie, seek the running `Nes` to the movie's start point, and
/// begin playback. Mirrors the winit path's `install_movie_loader`, but the
/// canvas embed drives `EMU` directly (no winit event loop).
fn install_movie_loader(document: &web_sys::Document) {
    let input: HtmlInputElement = if let Some(existing) = document
        .get_element_by_id("rnm-input")
        .and_then(|el| el.dyn_into::<HtmlInputElement>().ok())
    {
        existing
    } else {
        let Some(el) = document
            .create_element("input")
            .ok()
            .and_then(|el| el.dyn_into::<HtmlInputElement>().ok())
        else {
            log("movie loader: could not create <input>");
            return;
        };
        el.set_id("rnm-input");
        el.set_type("file");
        el.set_accept(".rnm");
        let _ = el.set_attribute("style", "display:none");
        if let Some(body) = document.body() {
            let _ = body.append_child(&el);
        }
        el
    };
    start_with_no_file(&input);

    let on_change = Closure::<dyn FnMut(Event)>::new(move |ev: Event| {
        let Some(input) = ev
            .target()
            .and_then(|t| t.dyn_into::<HtmlInputElement>().ok())
        else {
            return;
        };
        let Some(files) = input.files() else { return };
        let Some(file) = files.get(0) else { return };
        let _ = crate::wasm_file::read_file_once(
            &file,
            |bytes| start_movie_from_bytes(&bytes),
            |name| log(&format!("could not read {name}")),
        );
    });
    input.set_onchange(Some(on_change.as_ref().unchecked_ref()));
    on_change.forget();
}

/// Deserialize uploaded `.rnm` bytes, seek the running `Nes` to the movie's
/// start point, and begin playback (v1.4.0 E1).
fn start_movie_from_bytes(bytes: &[u8]) {
    if dual_refuses_movies() {
        return;
    }
    let movie = match rustynes_core::Movie::deserialize(bytes) {
        Ok(m) => m,
        Err(e) => {
            log(&format!("movie parse failed: {e:?}"));
            return;
        }
    };
    EMU.with(|emu| {
        let mut emu = emu.borrow_mut();
        let emu = &mut *emu;
        let Some(nes) = emu.nes.as_mut() else {
            log("movie play: no ROM loaded");
            return;
        };
        let total = movie.len();
        if let Err(e) = emu.movie.start_playback(nes, movie) {
            log(&format!("movie seek failed: {e}"));
            return;
        }
        log(&format!("movie playback started ({total} frames)"));
    });
}

/// `console.log` shim.
fn log(msg: &str) {
    web_sys::console::log_1(&JsValue::from_str(msg));
}
