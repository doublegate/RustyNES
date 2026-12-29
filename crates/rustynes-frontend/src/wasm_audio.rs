//! Shared Web Audio output for both wasm32 frontends (`wasm-canvas` embed
//! mode + `wasm-winit` unified path).
//!
//! v2.8.0 Phase 6 — **AudioWorklet** is now the primary output path,
//! replacing the deprecated `ScriptProcessorNode` (which kept its audio
//! callback on the main thread, contending with the emulator + rAF loop).
//! The worklet `process()` callback runs on the browser's dedicated audio
//! rendering thread, so audio is decoupled from the single wasm main thread
//! exactly as the native lock-free SPSC ring + cpal callback decouples it on
//! desktop. `ScriptProcessorNode` remains as an automatic fallback when the
//! browser lacks `AudioWorklet`.
//!
//! ## No SharedArrayBuffer
//!
//! GitHub Pages cannot send the COOP/COEP headers `SharedArrayBuffer`
//! requires, so the main thread and the worklet communicate purely via
//! `port.postMessage`: the producer (the emulator frame loop) posts each
//! frame's samples to the worklet, and the worklet posts its ring occupancy
//! back. That occupancy drives the SAME dynamic-rate-control law as native
//! ([`crate::resampler`]): a frontend Hermite resampler nudges the output
//! rate ±0.5% so the worklet ring neither underruns (silence) nor overruns
//! (dropped samples) from the rAF-clock vs audio-clock drift.
//!
//! ## Autoplay policy
//!
//! Browsers require a user gesture before audio can start, so
//! [`ensure_audio`] must be called from within a gesture call chain (the ROM
//! file-picker `change` handler). It is idempotent: the first call builds the
//! `AudioContext` + `resume()`s it (the gesture-critical part, done
//! synchronously) and then kicks off the worklet module load (async — the
//! node attaches a few milliseconds later); samples pushed before the node is
//! live are buffered briefly then dropped (an inaudible startup transient).

// This module is dense with Web Audio API proper nouns (AudioWorklet,
// ScriptProcessorNode, SharedArrayBuffer, AudioWorkletGlobalScope, ...);
// backticking every prose mention would hurt readability for no gain.
#![allow(clippy::doc_markdown)]

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{AudioContext, AudioProcessingEvent, MessageEvent};

use crate::resampler::{HermiteResampler, drc_ratio};

/// Cap the main-side staging ring (samples pushed before the worklet node is
/// live, or the `ScriptProcessorNode` fallback ring). ~0.5 s at 48 kHz; a
/// backgrounded tab (rAF still producing, audio throttled) can't grow it.
const AUDIO_RING_CAP: usize = 24_000;

/// Target buffered-audio latency on wasm, in milliseconds. Browser audio is
/// jankier than native, so a slightly larger target than the native 60 ms
/// gives more stall tolerance; the DRC servo holds the worklet ring here.
const WASM_LATENCY_MS: f64 = 80.0;

/// The AudioWorklet processor module, embedded as a string and loaded via a
/// `Blob:` URL (so there is no separate asset file for trunk to ship and no
/// GitHub-Pages `--public-url` path-prefix concern). Runs in
/// `AudioWorkletGlobalScope`, where `sampleRate` is a global. Receives
/// `Float32Array` sample batches from the main thread, drains them in
/// `process()` (silence on underrun), and posts `[occupancy, underruns, dropped]`
/// back ~every 2048 frames for the main-thread DRC + Perf HUD. v3.8.2: any other
/// message empties it ([`clear_ring`]). Its test is
/// `services/hosted/test/audio-worklet.test.ts`, beside the RA glue's.
const WORKLET_JS: &str = include_str!("wasm_audio_worklet.js");

/// Which output backend is live.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    /// No node attached yet (context resumed, worklet still loading).
    Uninit,
    /// AudioWorklet node attached — the primary path.
    Worklet,
    /// `ScriptProcessorNode` fallback (no `AudioWorklet` support).
    ScriptProcessor,
}

/// Main-thread audio state: the DRC resampler + servo inputs + health
/// counters. Single-threaded (wasm main thread), so a plain `RefCell`.
struct State {
    sample_rate: u32,
    /// DRC equilibrium occupancy (samples) = `WASM_LATENCY_MS` of audio.
    latency_samples: usize,
    /// Frontend DRC resampler stage (`None` = bit-exact passthrough).
    drc: Option<HermiteResampler>,
    /// Reused resample scratch (no per-frame alloc).
    resample_buf: Vec<f32>,
    /// Worklet-reported ring occupancy (samples) — the DRC servo input.
    occupancy: usize,
    /// Worklet-reported cumulative underruns (silent callbacks).
    underruns: u64,
    /// Main-side dropped samples (node not live yet, or fallback ring full).
    overruns: u64,
    /// v3.8.2 — the player's volume, 0 when muted ([`set_gain`]).
    gain: f32,
    /// v3.8.2 — samples the worklet dropped because its own ring was full, as it
    /// reported them. Until then these were lost without being counted.
    worklet_dropped: u64,
    /// v3.8.2 — how often the worklet's ring was cleared ([`clear_ring`]).
    worklet_clears: u32,
    mode: Mode,
}

impl State {
    const fn new() -> Self {
        Self {
            sample_rate: 0,
            latency_samples: 0,
            drc: None,
            resample_buf: Vec::new(),
            occupancy: 0,
            underruns: 0,
            overruns: 0,
            gain: 1.0,
            worklet_dropped: 0,
            worklet_clears: 0,
            mode: Mode::Uninit,
        }
    }
}

thread_local! {
    /// The Web Audio context (created on the first [`ensure_audio`] gesture).
    static AUDIO: RefCell<Option<AudioContext>> = const { RefCell::new(None) };
    /// The AudioWorklet node, once its module has loaded + it is connected.
    static WORKLET: RefCell<Option<web_sys::AudioWorkletNode>> =
        const { RefCell::new(None) };
    /// Fallback `ScriptProcessorNode` ring (consumer is its main-thread
    /// callback). Also the brief staging buffer before a worklet attaches.
    static STAGING: Rc<RefCell<VecDeque<f32>>> =
        Rc::new(RefCell::new(VecDeque::with_capacity(AUDIO_RING_CAP)));
    /// Main-thread audio/DRC state + health counters.
    static STATE: RefCell<State> = const { RefCell::new(State::new()) };
}

/// `AudioContext` sample rate as a `u32`. Web Audio rates are always positive
/// tens-of-kHz (44100 / 48000), so the `f32`->`u32` cast is exact.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn ctx_sample_rate(ctx: &AudioContext) -> u32 {
    ctx.sample_rate() as u32
}

/// v3.8.3 — start a context that the browser has stopped: one made outside a gesture, or
/// stopped by a call, another program or a sleeping machine. Until then nothing did, and
/// the page stayed silent until it was loaded again. A stopped emulator does not stop the
/// context, so there is nothing here to undo.
fn resume_if_silent() {
    AUDIO.with(|slot| {
        if let Some(ctx) = &*slot.borrow()
            // Not `== Suspended`: a call or another program leaves a state of its own.
            && !matches!(
                ctx.state(),
                web_sys::AudioContextState::Running | web_sys::AudioContextState::Closed
            )
            && let Ok(resumed) = ctx.resume()
        {
            // The browser may say no, which is no error of the page: the next key asks again.
            wasm_bindgen_futures::spawn_local(async move {
                let _ = wasm_bindgen_futures::JsFuture::from(resumed).await;
            });
        }
    });
}

/// Browsers let a page make sound only from the player's own click, touch or key, so each
/// of these asks. The listeners stay for the page's life.
pub fn resume_on_gestures(document: &web_sys::Document) {
    use wasm_bindgen::JsCast as _;
    let ask = wasm_bindgen::closure::Closure::<dyn FnMut()>::new(resume_if_silent);
    for event in ["pointerdown", "pointerup", "keydown"] {
        // Before the canvas, which keeps some of them to itself.
        let _ = document.add_event_listener_with_callback_and_bool(
            event,
            ask.as_ref().unchecked_ref(),
            true,
        );
    }
    ask.forget();
}

/// Lazily create the Web Audio context and attach an output node.
///
/// AudioWorklet preferred, `ScriptProcessorNode` fallback. Idempotent.
/// Returns the context's sample rate (so the `Nes` is created to match,
/// avoiding resampling) or `None` if Web Audio is unavailable (the emulator
/// then runs silently). MUST be called from within a user-gesture call chain.
pub fn ensure_audio() -> Option<u32> {
    let already = STATE.with(|s| {
        let s = s.borrow();
        (s.mode != Mode::Uninit || s.sample_rate != 0).then_some(s.sample_rate)
    });
    if let Some(rate) = already {
        resume_if_silent();
        return Some(rate);
    }

    let ctx = AUDIO.with(|slot| {
        if slot.borrow().is_none() {
            *slot.borrow_mut() = AudioContext::new().ok();
        }
        slot.borrow().clone()
    })?;
    let sample_rate = ctx_sample_rate(&ctx);
    // Resume here — inside the user gesture — before any async work.
    let _ = ctx.resume();

    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.sample_rate = sample_rate;
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        {
            s.latency_samples = (WASM_LATENCY_MS / 1000.0 * f64::from(sample_rate)) as usize;
        }
        // DRC on by default on wasm (the in-memory config default), mirroring
        // native. There is no purist toggle in the browser build.
        s.drc = Some(HermiteResampler::new());
    });

    // Prefer AudioWorklet; fall back to ScriptProcessorNode if unavailable.
    if let Ok(worklet) = ctx.audio_worklet() {
        // `addModule` is async; attach the node when it resolves. The
        // gesture-critical `resume()` already ran above.
        let blob_url = make_worklet_blob_url();
        spawn_local(async move {
            let module = blob_url
                .as_deref()
                .map(|url| worklet.add_module(url))
                .transpose();
            let ok = if let Ok(Some(promise)) = module {
                JsFuture::from(promise).await.is_ok()
            } else {
                false
            };
            // v2.7.3 (frontend audit DESK-07) — `addModule` has fetched the
            // module by the time its promise settles, so the object URL is no
            // longer needed. Unrevoked, each audio (re)arm kept one more Blob
            // alive for the life of the tab.
            if let Some(url) = blob_url.as_deref() {
                let _ = web_sys::Url::revoke_object_url(url);
            }
            if ok && attach_worklet_node(&ctx) {
                log("Web Audio armed (AudioWorklet)");
            } else {
                // Module load or node construction failed — fall back.
                setup_script_processor(&ctx);
                log("Web Audio armed (ScriptProcessorNode fallback)");
            }
        });
    } else {
        setup_script_processor(&ctx);
        log("Web Audio armed (ScriptProcessorNode; no AudioWorklet)");
    }
    Some(sample_rate)
}

/// Build a `Blob:` object URL wrapping [`WORKLET_JS`] (a JS module). Returns
/// `None` if the Blob/URL APIs are unavailable.
fn make_worklet_blob_url() -> Option<String> {
    let parts = js_sys::Array::new();
    parts.push(&JsValue::from_str(WORKLET_JS));
    let bag = web_sys::BlobPropertyBag::new();
    bag.set_type("application/javascript");
    let blob = web_sys::Blob::new_with_str_sequence_and_options(&parts, &bag).ok()?;
    web_sys::Url::create_object_url_with_blob(&blob).ok()
}

/// Construct the `AudioWorkletNode` for the registered `nes-audio` processor,
/// wire its occupancy-feedback `onmessage`, and connect it to the
/// destination. Returns `true` on success.
fn attach_worklet_node(ctx: &AudioContext) -> bool {
    let base: &web_sys::BaseAudioContext = ctx.unchecked_ref();
    let Ok(node) = web_sys::AudioWorkletNode::new(base, "nes-audio") else {
        return false;
    };
    // The worklet posts back `Float64Array[occupancy, underruns, dropped, clear]`.
    let on_msg = Closure::<dyn FnMut(MessageEvent)>::new(move |ev: MessageEvent| {
        if let Ok(arr) = ev.data().dyn_into::<js_sys::Float64Array>()
            && arr.length() >= 4
        {
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let occ = arr.get_index(0) as usize;
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let und = arr.get_index(1) as u64;
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let dropped = arr.get_index(2) as u64;
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let clears = arr.get_index(3) as u32;
            STATE.with(|s| {
                let mut s = s.borrow_mut();
                // Of the last game: on its way when the ring was cleared.
                if clears != s.worklet_clears {
                    return;
                }
                s.occupancy = occ;
                s.underruns = und;
                s.worklet_dropped = dropped;
            });
        }
    });
    match node.port() {
        Ok(p) => p.set_onmessage(Some(on_msg.as_ref().unchecked_ref())),
        Err(e) => log(&format!("audio: no reports from the worklet: {e:?}")),
    }
    on_msg.forget();

    if node.connect_with_audio_node(&ctx.destination()).is_err() {
        return false;
    }
    WORKLET.with(|w| *w.borrow_mut() = Some(node));
    STATE.with(|s| s.borrow_mut().mode = Mode::Worklet);
    // Drop the handful of samples buffered into STAGING during the brief
    // pre-attach (Uninit) window — only the SPN callback drains STAGING, so
    // on the worklet path they would otherwise orphan. An inaudible
    // ~tens-of-ms startup transient.
    STAGING.with(|ring| ring.borrow_mut().clear());
    true
}

/// Set up the deprecated `ScriptProcessorNode` fallback: a main-thread
/// callback draining the [`STAGING`] ring.
fn setup_script_processor(ctx: &AudioContext) {
    let Ok(node) = ctx
        .create_script_processor_with_buffer_size_and_number_of_input_channels_and_number_of_output_channels(2048, 0, 1)
    else {
        return;
    };
    let on_audio =
        Closure::<dyn FnMut(AudioProcessingEvent)>::new(move |ev: AudioProcessingEvent| {
            let Ok(out_buf) = ev.output_buffer() else {
                return;
            };
            let len = out_buf.length() as usize;
            let mut chunk = vec![0.0f32; len];
            let mut under = false;
            STAGING.with(|ring| {
                let mut ring = ring.borrow_mut();
                for slot in &mut chunk {
                    match ring.pop_front() {
                        Some(s) => *slot = s,
                        None => under = true,
                    }
                }
            });
            STATE.with(|s| {
                let mut s = s.borrow_mut();
                s.occupancy = STAGING.with(|r| r.borrow().len());
                if under {
                    s.underruns += 1;
                }
            });
            let _ = out_buf.copy_to_channel(&chunk, 0);
        });
    node.set_onaudioprocess(Some(on_audio.as_ref().unchecked_ref()));
    on_audio.forget();
    if node.connect_with_audio_node(&ctx.destination()).is_ok() {
        STATE.with(|s| s.borrow_mut().mode = Mode::ScriptProcessor);
    }
}

/// The established `AudioContext` sample rate, or `None` if [`ensure_audio`]
/// hasn't successfully run. Callers fall back to `44_100`.
pub fn sample_rate() -> Option<u32> {
    STATE.with(|s| {
        let r = s.borrow().sample_rate;
        (r != 0).then_some(r)
    })
}

/// Push a frame's worth of APU samples to the audio backend.
///
/// Goes through the DRC resampler stage (occupancy-servoed, mirroring
/// native). On the worklet path the resampled batch is `postMessage`d to the
/// audio thread; on the fallback path it lands in the staging ring; before
/// any node is live (or if the ring is full) the excess is dropped (counted
/// as overruns).
pub fn push_samples(samples: &[f32]) {
    if samples.is_empty() {
        return;
    }
    // DRC: set the ratio from the reported occupancy, then resample. The
    // resampled batch is what actually reaches the device. It is made in a buffer
    // kept from frame to frame, taken out of the state while it is used (v3.8.2: it
    // was cloned for that).
    let (mode, batch) = STATE.with(|s| {
        let mut s = s.borrow_mut();
        let fill = if s.latency_samples > 0 {
            #[allow(clippy::cast_precision_loss)]
            {
                s.occupancy as f64 / (2.0 * s.latency_samples as f64)
            }
        } else {
            0.5
        };
        let mut buf = std::mem::take(&mut s.resample_buf);
        buf.clear();
        if let Some(rs) = s.drc.as_mut() {
            rs.set_ratio(drc_ratio(fill));
            rs.process(samples, &mut buf);
        } else {
            buf.extend_from_slice(samples);
        }
        apply_gain(&mut buf, s.gain);
        (s.mode, buf)
    });

    match mode {
        Mode::Worklet => post_to_worklet(&batch),
        Mode::ScriptProcessor | Mode::Uninit => push_to_staging(&batch),
    }
    STATE.with(|s| s.borrow_mut().resample_buf = batch);
}

/// v3.8.2 — play what is pushed from now on at `gain`, 0 to 1.
///
/// No number is silence. What is waiting in the ring
/// keeps its volume, so a change is heard after about 80 ms.
pub fn set_gain(gain: f32) {
    STATE.with(|s| s.borrow_mut().gain = crate::config::bounded_gain(gain));
}

fn apply_gain(samples: &mut [f32], gain: f32) {
    // At full volume, the default, the samples are left exactly as they are.
    if gain < 1.0 {
        for s in samples {
            *s *= gain;
        }
    }
}

/// `postMessage` the batch to the worklet (a `Float32Array` copy; ~3 KB at
/// 60 Hz, negligible). If the node vanished, drop + count an overrun.
fn post_to_worklet(batch: &[f32]) {
    WORKLET.with(|w| {
        if let Some(node) = w.borrow().as_ref()
            && let Ok(port) = node.port()
        {
            let arr = js_sys::Float32Array::from(batch);
            if port.post_message(&arr).is_ok() {
                return;
            }
        }
        STATE.with(|s| s.borrow_mut().overruns += batch.len() as u64);
    });
}

/// Push the batch into the staging ring (the `ScriptProcessorNode` consumer,
/// or the pre-attach buffer). Capped — excess is dropped as overruns.
fn push_to_staging(batch: &[f32]) {
    STAGING.with(|ring| {
        let mut ring = ring.borrow_mut();
        let mut dropped = 0u64;
        for &s in batch {
            if ring.len() < AUDIO_RING_CAP {
                ring.push_back(s);
            } else {
                dropped += 1;
            }
        }
        if dropped > 0 {
            STATE.with(|s| s.borrow_mut().overruns += dropped);
        }
    });
}

/// Clear buffered samples on ROM (re)load so stale audio from the previous
/// cartridge doesn't bleed into the new one. Resets the DRC + counters.
///
/// v3.8.2 (S4.15) — the worklet's ring too, which is where the sound waits on
/// every current browser. Only the fallback's was emptied, so up to half a second
/// of the last game played on into the next. Messages arrive in order, so nothing
/// the new game posts is thrown away with it.
pub fn clear_ring() {
    STAGING.with(|ring| ring.borrow_mut().clear());
    // Numbered, so that a report from before it is known for one. Counted only if it
    // went out: the worklet's reports carry the last number it got.
    let clears = STATE.with(|s| s.borrow().worklet_clears) + 1;
    let cleared = WORKLET.with(|w| {
        let sent = w.borrow().as_ref().map(|node| {
            node.port()
                .and_then(|port| port.post_message(&JsValue::from(clears)))
        });
        if let Some(Err(e)) = &sent {
            log(&format!("audio: the ring was not cleared: {e:?}"));
        }
        matches!(sent, Some(Ok(())))
    });
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.occupancy = 0;
        s.underruns = 0;
        s.overruns = 0;
        s.worklet_dropped = 0;
        if cleared {
            s.worklet_clears = clears;
        }
        if s.drc.is_some() {
            s.drc = Some(HermiteResampler::new());
        }
    });
}

/// Audio-queue health for the debugger Performance panel (Phase 6 wiring):
/// `(queued_samples, sample_rate, underruns, overrun_dropped)`. Zeroed until
/// [`ensure_audio`] runs.
#[must_use]
pub fn audio_health() -> (usize, u32, u64, u64) {
    STATE.with(|s| {
        let s = s.borrow();
        (
            s.occupancy,
            s.sample_rate,
            s.underruns,
            s.overruns + s.worklet_dropped,
        )
    })
}

/// `console.log` shim (the `console` namespace needs no web-sys feature).
fn log(msg: &str) {
    web_sys::console::log_1(&JsValue::from_str(msg));
}
