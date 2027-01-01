//! v1.6.0 Sprint 4 — shared wasm32 browser I/O helpers.
//!
//! This module is gated `#[cfg(target_arch = "wasm32")]` and collects the
//! browser-host I/O primitives shared by BOTH wasm frontends — the
//! lightweight canvas-2D embed (`wasm.rs`) and the unified winit/wgpu
//! path (`wasm_winit.rs` + `app.rs`):
//!
//! - **`localStorage`** access + a byte-safe base64 codec built on the
//!   browser's `btoa`/`atob` (a UTF-16 string store can't hold raw bytes
//!   directly, so save-state blobs are base64-encoded).
//! - **Save-state persistence** keyed by the ROM SHA-256 + slot, mirroring
//!   the native `save_state` filesystem layout
//!   (`rustynes-save-<rom_sha256_hex>-slot<N>`).
//! - **Blob downloads** (`download_bytes`) — the browser-native equivalent
//!   of the native `rfd` save dialog: build a `Blob`, mint an object URL,
//!   click a synthetic `<a download>`, then revoke the URL.
//!
//! Nothing here panics on I/O failure: every fallible browser call is
//! degraded to a `log(...)` console message, matching the existing wasm
//! code style. Native never compiles this module.

// The File System Access API helper (v1.7.0 H6) drives the browser's
// single-threaded JS futures via `JsFuture`, which is `!Send`. Allow
// `future_not_send` module-wide rather than fake-`Send` the JS handles (the
// same idiom as `wasm_idb` / `wasm_cheevos`).
#![allow(clippy::future_not_send)]

use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;

use crate::save_state::hex_sha256;
use crate::web_store::{Local, Mark, StoreError, decode_local, encode_local};

/// Build the `localStorage` key for a save-state slot, keyed by the ROM
/// SHA-256 (hex) so distinct ROMs never collide — the browser analogue of
/// the native `<data_dir>/saves/<hex>/slotN.rns` layout.
#[must_use]
pub fn save_state_key(rom_sha256: &[u8; 32], slot: u8) -> String {
    format!("rustynes-save-{}-slot{slot}", hex_sha256(rom_sha256))
}

/// `window.localStorage`: `Ok(None)` where the browser has none.
///
/// # Errors
///
/// The page may not use it (the browser's privacy settings). What it holds is then not known,
/// and until v3.8.4 that looked like a page that has none.
fn local_storage() -> Result<Option<web_sys::Storage>, StoreError> {
    let Some(window) = web_sys::window() else {
        return Ok(None);
    };
    window.local_storage().map_err(|_| StoreError::Shut)
}

/// A number for [`Mark::own`], which no other copy has.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // positive, and below 2^53
fn own_number() -> u64 {
    1 + (js_sys::Math::random() * 9e15) as u64
}

/// Write `bytes` to `localStorage` as base64. `newer`: with a [`Mark`], whose
/// [`Mark::seen`] it is.
///
/// # Errors
///
/// The browser's reason, or that there is no such store.
pub fn local_write(key: &str, bytes: &[u8], newer: Option<u64>) -> Result<(), String> {
    let storage = local_storage()
        .map_err(|why| why.to_string())?
        .ok_or("no localStorage")?;
    let encoded = base64_encode(bytes);
    // `base64_encode` returns "" when `btoa` is unavailable. Storing that would
    // report success and be a record of nothing (CodeRabbit on #577).
    if encoded.is_empty() && !bytes.is_empty() {
        return Err("base64 encoding failed".into());
    }
    let mark = newer.map(|seen| Mark {
        seen,
        own: own_number(),
    });
    storage
        .set_item(key, &encode_local(&encoded, mark))
        .map_err(|_| "localStorage refused it".into())
}

/// Whether the page has `localStorage`.
#[must_use]
pub fn has_local_storage() -> bool {
    matches!(local_storage(), Ok(Some(_)))
}

/// Read what [`local_write`] (or an older build) stored under `key`. A page
/// without `localStorage` has nothing in it.
///
/// # Errors
///
/// There is a value, and it could not be read or is not base64.
pub fn local_read(key: &str) -> Result<Option<Local>, StoreError> {
    let Some(value) = local_text(key)? else {
        return Ok(None);
    };
    let (encoded, newer) = decode_local(&value);
    base64_decode(encoded)
        .map(|bytes| Some(Local { bytes, newer }))
        .ok_or_else(|| StoreError::Unusable("the localStorage value is not base64".into()))
}

/// The text under `key`, whatever it is.
pub(crate) fn local_text(key: &str) -> Result<Option<String>, StoreError> {
    let Some(storage) = local_storage()? else {
        return Ok(None);
    };
    Ok(storage
        .get_item(key)
        .map_err(|_| "localStorage read failed")?)
}

/// Move what is under `key` to the first free one of `names`, unless one of them has it:
/// another save is to stand under `key`. A value that is damaged is moved as it is.
///
/// # Errors
///
/// It could not be read or not be put there, or no name is free. `key` must then not be
/// written.
pub fn local_set_aside(key: &str, names: &[String]) -> Result<(), String> {
    use rustynes_core::save_copy::{Copy, place_for};
    let Some(value) = local_text(key).map_err(|why| why.to_string())? else {
        return Ok(());
    };
    let held = names.iter().map(|name| match local_text(name) {
        Ok(None) => Copy::Free,
        Ok(Some(text)) => Copy::Of(text.into_bytes()),
        Err(_) => Copy::Unknown,
    });
    let Some(n) = place_for(value.as_bytes(), held)? else {
        return Ok(());
    };
    let storage = local_storage().map_err(|why| why.to_string())?;
    storage
        .ok_or("no localStorage")?
        .set_item(&names[n], &value)
        .map_err(|_| "localStorage refused it".into())
}

/// Remove `key` from `localStorage`: `IndexedDB` has something later. Whether it is gone:
/// one that stays would be taken for the newer at the next visit.
#[must_use]
pub fn local_remove(key: &str) -> bool {
    match local_storage() {
        Ok(None) => true,
        Ok(Some(storage)) => match storage.remove_item(key) {
            Ok(()) => true,
            Err(e) => {
                log(&format!("localStorage: {key} could not be removed: {e:?}"));
                false
            }
        },
        Err(_) => false,
    }
}

/// Trigger a browser download of `bytes` as `filename`.
///
/// Mints an object URL from a `Blob`, clicks a synthetic `<a download>`,
/// then revokes the URL. MUST be called from a user gesture handler (a
/// hotkey/button callback) per the browser download policy. Best-effort:
/// logs and returns on any failure.
pub fn download_bytes(filename: &str, bytes: &[u8]) {
    let Some(document) = web_sys::window().and_then(|w| w.document()) else {
        log("download: no document");
        return;
    };

    // A Blob is built from a JS array of parts; wrap the bytes in a
    // Uint8Array and pass a single-element array to the Blob ctor. Allocate a
    // sized array and `copy_from` the slice (the canonical, copy-explicit form).
    // wasm32 is a 32-bit target, so `usize`->`u32` cannot truncate here.
    #[allow(clippy::cast_possible_truncation)]
    let array = js_sys::Uint8Array::new_with_length(bytes.len() as u32);
    array.copy_from(bytes);
    let parts = js_sys::Array::new();
    parts.push(&array.into());
    let Ok(blob) = web_sys::Blob::new_with_u8_array_sequence(&parts) else {
        log("download: Blob construction failed");
        return;
    };

    let Ok(url) = web_sys::Url::create_object_url_with_blob(&blob) else {
        log("download: createObjectURL failed");
        return;
    };

    // Build a detached <a download> and click it. `create_element`
    // returns an `Element`; downcast to the anchor for the typed setters.
    let Some(anchor) = document
        .create_element("a")
        .ok()
        .and_then(|el| el.dyn_into::<web_sys::HtmlAnchorElement>().ok())
    else {
        log("download: could not create <a>");
        let _ = web_sys::Url::revoke_object_url(&url);
        return;
    };
    anchor.set_href(&url);
    anchor.set_download(filename);
    anchor.click();

    // The object URL is no longer needed once the click has been queued.
    let _ = web_sys::Url::revoke_object_url(&url);
    log(&format!(
        "download triggered: {filename} ({} bytes)",
        bytes.len()
    ));
}

/// Whether the browser exposes the **File System Access API**.
///
/// v1.7.0 "Forge" beta.5 Workstream H6. Probes `window.showSaveFilePicker`:
/// Chromium-family browsers have it; Firefox / Safari currently do not, in
/// which case callers fall back to the [`download_bytes`] path. (ADR 0021.)
#[must_use]
pub fn fs_access_supported() -> bool {
    web_sys::window().is_some_and(|w| {
        js_sys::Reflect::get(&w, &JsValue::from_str("showSaveFilePicker"))
            .is_ok_and(|f| f.is_function())
    })
}

/// How [`save_file_with_fallback`] ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SaveOutcome {
    /// The file is written, or handed to the browser as a download.
    Saved,
    /// The player closed the dialog.
    Cancelled,
    /// There was a file to write, and it could not be.
    Failed,
}

/// Save `bytes` to a user-chosen file, preferring the File System Access API.
///
/// v1.7.0 "Forge" beta.5 Workstream H6. Drives `showSaveFilePicker` →
/// `createWritable` → `write` → `close`.
///
/// Fallback behavior is **API-presence-gated, not failure-gated**: only when
/// the File System Access API is *absent* (Firefox / Safari) does this fall
/// back to the [`download_bytes`] (synthetic `<a download>`) path. When the API
/// *is* present, a picker cancel or write failure is logged and is a no-op — it
/// deliberately does NOT fall back to a download, since silently downloading a
/// file the user just cancelled would surprise them.
///
/// `suggested_name` seeds the picker's filename; `description` / `accept` set
/// the file-type filter (e.g. `"NES save state"` + `(".rns", "application/octet-stream")`).
/// MUST be called from a user-gesture handler (the picker requires it).
///
/// `done` is told how it ended, when it has (v3.8.2). The browser does not say what became
/// of a download, so that counts as saved.
///
/// Takes ownership of `bytes` (the async picker task needs an owned buffer);
/// callers that already hold a `Vec<u8>` (e.g. `movie.serialize()`) move it in
/// without an extra copy.
///
/// The whole API is reached **dynamically** through `js_sys::Reflect` /
/// `js_sys::Function` rather than `web-sys`'s unstable-gated bindings, so the
/// build needs no `web_sys_unstable_apis` flag (keeping the wasm-bindgen pin +
/// CI surface unchanged). See ADR 0021.
pub fn save_file_with_fallback(
    suggested_name: &str,
    description: &str,
    accept_ext: &str,
    accept_mime: &str,
    bytes: Vec<u8>,
    done: impl FnOnce(SaveOutcome) + 'static,
) {
    if !fs_access_supported() {
        download_bytes(suggested_name, &bytes);
        done(SaveOutcome::Saved);
        return;
    }
    // Drive the async picker on the microtask queue. On ANY failure (including
    // the user cancelling) we log and stop — we deliberately do NOT fall back to
    // a download on cancel, since that would surprise the user with an unwanted
    // file; an unsupported browser already took the fallback path above.
    let name = suggested_name.to_owned();
    let desc = description.to_owned();
    let ext = accept_ext.to_owned();
    let mime = accept_mime.to_owned();
    let data = bytes;
    wasm_bindgen_futures::spawn_local(async move {
        done(
            match save_via_fs_access(&name, &desc, &ext, &mime, &data).await {
                Ok(true) => {
                    log(&format!("saved {name} ({} bytes) to disk", data.len()));
                    SaveOutcome::Saved
                }
                Ok(false) => {
                    log(&format!(
                        "File System Access: {name} was not saved, cancelled"
                    ));
                    SaveOutcome::Cancelled
                }
                Err(e) => {
                    log(&format!("File System Access save failed: {e:?}"));
                    SaveOutcome::Failed
                }
            },
        );
    });
}

thread_local! {
    static UNSAVED_MOVIE: core::cell::RefCell<UnsavedMovie> =
        const { core::cell::RefCell::new(UnsavedMovie { turn: 0, movie: None, failed: false }) };
}

/// The recording that is on its way to a file, or could not be written ([`save_movie`]).
struct UnsavedMovie {
    /// Which save it is of.
    turn: u64,
    movie: Option<Vec<u8>>,
    /// It could not be written. Until then its dialog may be open, and a second one for the
    /// same recording is not wanted.
    failed: bool,
}

/// v3.8.3 — [`save_file_with_fallback`] for a recording, which is kept until it is written.
///
/// One that ends because another game was loaded is not saved from the player's own click
/// or key, and the browser may refuse the dialog then; a write can fail as well. The
/// player's next F6 gets it back by [`take_unsaved_movie`]. A closed dialog is an answer:
/// that one is let go.
pub fn save_movie(bytes: Vec<u8>, done: impl FnOnce(SaveOutcome) + 'static) {
    let turn = UNSAVED_MOVIE.with(|m| {
        let mut m = m.borrow_mut();
        m.turn += 1;
        m.movie = Some(bytes.clone());
        m.failed = false;
        m.turn
    });
    save_file_with_fallback(
        "rustynes-movie.rnm",
        "RustyNES TAS movie",
        ".rnm",
        "application/octet-stream",
        bytes,
        move |outcome| {
            UNSAVED_MOVIE.with(|m| {
                let mut m = m.borrow_mut();
                if m.turn == turn {
                    m.failed = matches!(outcome, SaveOutcome::Failed);
                    if !m.failed {
                        m.movie = None;
                    }
                }
            });
            done(outcome);
        },
    );
}

/// A recording that could not be written, for [`save_movie`] once more.
pub fn take_unsaved_movie() -> Option<Vec<u8>> {
    UNSAVED_MOVIE.with(|m| {
        let mut m = m.borrow_mut();
        if m.failed { m.movie.take() } else { None }
    })
}

/// Async core of [`save_file_with_fallback`]: invoke the FS Access API entirely
/// through dynamic reflection so no `web-sys` unstable binding is needed. `false`: the
/// player closed the dialog. Only the dialog can be cancelled; the writing after it can
/// also end in an `AbortError` (the browser's own check refused the file), and has failed.
async fn save_via_fs_access(
    suggested_name: &str,
    description: &str,
    accept_ext: &str,
    accept_mime: &str,
    bytes: &[u8],
) -> Result<bool, JsValue> {
    use js_sys::{Array, Function, Object, Promise, Reflect};
    use wasm_bindgen_futures::JsFuture;

    let window = web_sys::window().ok_or_else(|| JsValue::from_str("no window"))?;

    // Build the options object:
    //   { suggestedName, types: [{ description, accept: { mime: [ext] } }] }
    let opts = Object::new();
    Reflect::set(
        &opts,
        &JsValue::from_str("suggestedName"),
        &JsValue::from_str(suggested_name),
    )?;
    let accept = Object::new();
    let exts = Array::new();
    exts.push(&JsValue::from_str(accept_ext));
    Reflect::set(&accept, &JsValue::from_str(accept_mime), &exts)?;
    let type_entry = Object::new();
    Reflect::set(
        &type_entry,
        &JsValue::from_str("description"),
        &JsValue::from_str(description),
    )?;
    Reflect::set(&type_entry, &JsValue::from_str("accept"), &accept)?;
    let types = Array::new();
    types.push(&type_entry);
    Reflect::set(&opts, &JsValue::from_str("types"), &types)?;

    // handle = await window.showSaveFilePicker(opts)
    let picker: Function = Reflect::get(&window, &JsValue::from_str("showSaveFilePicker"))?
        .dyn_into()
        .map_err(|_| JsValue::from_str("showSaveFilePicker not a function"))?;
    let handle = match JsFuture::from(Promise::resolve(&picker.call1(&window, &opts)?)).await {
        Ok(handle) => handle,
        Err(e) => {
            let name = Reflect::get(&e, &JsValue::from_str("name"));
            return if name.is_ok_and(|n| n == "AbortError") {
                Ok(false)
            } else {
                Err(e)
            };
        }
    };

    // writable = await handle.createWritable()
    let create_writable: Function = Reflect::get(&handle, &JsValue::from_str("createWritable"))?
        .dyn_into()
        .map_err(|_| JsValue::from_str("createWritable not a function"))?;
    let writable = JsFuture::from(Promise::resolve(&create_writable.call0(&handle)?)).await?;

    // await writable.write(uint8array)
    let write: Function = Reflect::get(&writable, &JsValue::from_str("write"))?
        .dyn_into()
        .map_err(|_| JsValue::from_str("write not a function"))?;
    // wasm32 is a 32-bit target, so `usize`->`u32` cannot truncate here.
    #[allow(clippy::cast_possible_truncation)]
    let array = js_sys::Uint8Array::new_with_length(bytes.len() as u32);
    array.copy_from(bytes);
    JsFuture::from(Promise::resolve(&write.call1(&writable, &array)?)).await?;

    // await writable.close()
    let close: Function = Reflect::get(&writable, &JsValue::from_str("close"))?
        .dyn_into()
        .map_err(|_| JsValue::from_str("close not a function"))?;
    JsFuture::from(Promise::resolve(&close.call0(&writable)?)).await?;

    Ok(true)
}

/// Click a hidden `<input type="file">` by element id.
///
/// Opens the browser file picker — used to drive the movie-`.rnm` upload
/// from a hotkey, so it MUST be called from a user gesture handler. No-op
/// if the element is absent.
pub fn click_file_input(id: &str) {
    let Some(input) = web_sys::window()
        .and_then(|w| w.document())
        .and_then(|d| d.get_element_by_id(id))
        .and_then(|el| el.dyn_into::<web_sys::HtmlElement>().ok())
    else {
        log(&format!("file input '{id}' not found"));
        return;
    };
    input.click();
}

/// Base64-encode via the browser's `btoa` (operating on a Latin-1 string
/// built from the raw bytes — `btoa` is byte-safe for code points 0-255).
/// Avoids pulling in a base64 crate.
#[must_use]
pub fn base64_encode(bytes: &[u8]) -> String {
    let mut latin1 = String::with_capacity(bytes.len());
    for &b in bytes {
        latin1.push(b as char);
    }
    web_sys::window()
        .and_then(|w| w.btoa(&latin1).ok())
        .unwrap_or_default()
}

/// Inverse of [`base64_encode`] via `atob`. `None` if `atob` rejects the
/// input (not valid base64).
#[must_use]
pub fn base64_decode(s: &str) -> Option<Vec<u8>> {
    let latin1 = web_sys::window()?.atob(s).ok()?;
    // Each char is a byte (0-255); narrow back to u8.
    Some(latin1.chars().map(|c| c as u8).collect())
}

/// v1.7.0 "Forge" beta.5 Workstream H6 — URL-safe base64 (RFC 4648 §5) for the
/// `?settings=` share-link blob.
///
/// Standard base64 uses `+` / `/` and `=` padding, all of which are unsafe (or
/// ambiguous) inside a URL query string. This maps `+`→`-`, `/`→`_`, and strips
/// the trailing `=` padding so the blob is a single URL-clean token.
#[must_use]
pub fn base64url_encode(bytes: &[u8]) -> String {
    let mut s = base64_encode(bytes);
    s = s.replace('+', "-").replace('/', "_");
    // Strip `=` padding (it is reconstructable from the length on decode).
    s.trim_end_matches('=').to_string()
}

/// Inverse of [`base64url_encode`]. Restores the standard alphabet + `=`
/// padding, then decodes via `atob`. `None` on malformed input.
#[must_use]
pub fn base64url_decode(s: &str) -> Option<Vec<u8>> {
    let mut std = s.replace('-', "+").replace('_', "/");
    // Re-pad to a multiple of 4 so `atob` accepts it.
    match std.len() % 4 {
        2 => std.push_str("=="),
        3 => std.push('='),
        0 => {}
        // A length of `% 4 == 1` is never a valid base64 encoding.
        _ => return None,
    }
    base64_decode(&std)
}

/// `console.log` shim.
pub fn log(msg: &str) {
    web_sys::console::log_1(&JsValue::from_str(msg));
}

/// v3.8.3 — say on the page that this browser cannot draw the game, where the picture would
/// be. Until then there was a black canvas and a line in the console.
pub fn no_graphics() {
    if let Some(note) = web_sys::window()
        .and_then(|w| w.document())
        .and_then(|d| d.get_element_by_id("no-graphics"))
    {
        let _ = note.remove_attribute("hidden");
    }
}
