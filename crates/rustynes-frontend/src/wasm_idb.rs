//! v1.4.0 Workstream E2 — IndexedDB save-state store (wasm32).
//!
//! This module is gated `#[cfg(target_arch = "wasm32")]`. It moves the
//! browser save-state slots off `localStorage` (a string-only, ~5 MiB,
//! synchronous store that base64-bloats binary blobs by ~33%) and onto
//! **IndexedDB**, which stores raw binary (`Uint8Array`) with a far larger
//! quota and supports the multi-slot + thumbnail-grid UX the native
//! Save-States manager already has.
//!
//! ## Why a fresh module (not folded into `wasm_io`)
//!
//! `wasm_io`'s `localStorage` helpers are **synchronous** — they run inside
//! the F1/F4 hotkey gesture handler and return immediately. IndexedDB is
//! **fully asynchronous**: opening the database, running a transaction, and
//! reading a value each resolve through DOM events. So the IDB API here is
//! `async fn`-shaped (each `IdbRequest` is wrapped in a `Promise` and
//! awaited via `wasm_bindgen_futures::JsFuture`), and callers drive it with
//! `wasm_bindgen_futures::spawn_local` from their gesture handlers. The
//! `localStorage` path stays as a synchronous **fallback** (private-mode /
//! IDB-blocked browsers) and a one-time **migration source**.
//!
//! ## Determinism + native parity
//!
//! Nothing here touches the emulator core or its synthesis. The stored blob
//! is the EXACT `Nes::snapshot()` byte string the native filesystem slots
//! (`<data_dir>/saves/<rom_sha256_hex>/slotN.rns`) and the old wasm
//! `localStorage` slots hold — same format, same thumbnail `THM ` section.
//! Native never compiles this module; the desktop save-state format is
//! unaffected.
//!
//! ## Schema
//!
//! - Database `rustynes` (version 1), one object store `save-states`.
//! - Key = `"<rom_sha256_hex>:slot<N>"` (the per-ROM-per-slot string), so
//!   distinct ROMs + slots never collide — the IDB analogue of the
//!   `localStorage` `save_state_key`.
//! - v2.9.7 — the same store also holds each battery cartridge's save RAM
//!   under `"<rom_sha256_hex>:battery"` (`crate::web_battery::battery_key`),
//!   which keeps the database at version 1; see the battery section below.
//! - Value = the raw snapshot bytes as a `Uint8Array`.
//!
//! Every fallible browser call degrades to a `wasm_io::log(...)` console
//! message and a `None` / early return — nothing here panics on I/O failure.

// `IndexedDB` / `IDB` read as CamelCase "code" to `doc_markdown`, but they're
// the product names of the browser API this module documents; backticking
// every prose mention would hurt readability. The async fns here are ALWAYS
// driven by `wasm_bindgen_futures::spawn_local` (the browser is single-
// threaded), so `JsFuture`'s non-`Send`-ness is irrelevant — silence
// `future_not_send` rather than fake-`Send` the JS handles.
#![allow(clippy::doc_markdown, clippy::future_not_send)]

use crate::ui_shell::StatusMessage;
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::JsFuture;
use web_sys::{
    IdbDatabase, IdbObjectStore, IdbOpenDbRequest, IdbRequest, IdbTransaction, IdbTransactionMode,
};

use crate::save_state::hex_sha256;
use crate::wasm_io::log;

/// IndexedDB database name.
const DB_NAME: &str = "rustynes";
/// IndexedDB schema version.
const DB_VERSION: u32 = 1;
/// The single object store holding the save-state blobs.
const STORE: &str = "save-states";

/// Build the IndexedDB key for a save-state slot: `"<sha256_hex>:slot<N>"`.
///
/// Distinct from the `localStorage` key (`rustynes-save-<hex>-slot<N>`) so a
/// migration can read the old `localStorage` value and write the new IDB one
/// without a key clash.
#[must_use]
pub fn idb_key(rom_sha256: &[u8; 32], slot: u8) -> String {
    format!("{}:slot{slot}", hex_sha256(rom_sha256))
}

/// Wrap an [`IdbRequest`] in a JS `Promise` that resolves with the request's
/// `result` on `success` and rejects on `error`, so it can be `.await`ed.
fn request_to_promise(request: &IdbRequest) -> js_sys::Promise {
    let request = request.clone();
    js_sys::Promise::new(&mut |resolve, reject| {
        // onsuccess -> resolve(request.result)
        let req_ok = request.clone();
        let on_success = Closure::once_into_js(move |_evt: web_sys::Event| {
            let value = req_ok.result().unwrap_or(JsValue::UNDEFINED);
            let _ = resolve.call1(&JsValue::NULL, &value);
        });
        request.set_onsuccess(Some(on_success.unchecked_ref()));

        // onerror -> reject(request.error or UNDEFINED)
        let on_error = Closure::once_into_js(move |_evt: web_sys::Event| {
            let _ = reject.call1(&JsValue::NULL, &JsValue::UNDEFINED);
        });
        request.set_onerror(Some(on_error.unchecked_ref()));
    })
}

/// Wrap a write transaction's outcome in a Promise: resolves on `complete`,
/// rejects on `abort` or `error`.
///
/// A request's `success` is not the write being stored: the transaction can
/// still abort afterwards (a quota or I/O failure at commit), and
/// `complete` is the event IndexedDB fires only after a successful commit
/// (#583 review, CodeRabbit). Call this before awaiting any request in the
/// transaction, so the handlers are in place before the events can fire.
fn transaction_to_promise(tx: &IdbTransaction) -> js_sys::Promise {
    let tx = tx.clone();
    js_sys::Promise::new(&mut |resolve, reject| {
        let on_complete = Closure::once_into_js(move |_evt: web_sys::Event| {
            let _ = resolve.call0(&JsValue::NULL);
        });
        tx.set_oncomplete(Some(on_complete.unchecked_ref()));
        let reject_abort = reject.clone();
        let on_abort = Closure::once_into_js(move |_evt: web_sys::Event| {
            let _ = reject_abort.call0(&JsValue::NULL);
        });
        tx.set_onabort(Some(on_abort.unchecked_ref()));
        let on_error = Closure::once_into_js(move |_evt: web_sys::Event| {
            let _ = reject.call0(&JsValue::NULL);
        });
        tx.set_onerror(Some(on_error.unchecked_ref()));
    })
}

/// Open (and, on first use / version bump, create the object store of) the
/// `rustynes` IndexedDB database. `None` if IndexedDB is unavailable
/// (private mode, blocked by policy, or no `window`).
async fn open_db() -> Option<IdbDatabase> {
    let factory = web_sys::window()?.indexed_db().ok()??;
    let open_req: IdbOpenDbRequest = factory.open_with_u32(DB_NAME, DB_VERSION).ok()?;

    // The `upgradeneeded` handler creates the object store the first time the
    // DB is opened at this version. It fires before `success`.
    let on_upgrade = Closure::<dyn FnMut(web_sys::Event)>::new(move |evt: web_sys::Event| {
        let Some(target) = evt.target() else { return };
        let Ok(req) = target.dyn_into::<IdbOpenDbRequest>() else {
            return;
        };
        let Ok(result) = req.result() else { return };
        let Ok(db) = result.dyn_into::<IdbDatabase>() else {
            return;
        };
        if !db.object_store_names().contains(STORE) {
            let _ = db.create_object_store(STORE);
        }
    });
    open_req.set_onupgradeneeded(Some(on_upgrade.as_ref().unchecked_ref()));

    let promise = request_to_promise(open_req.as_ref());
    let result = JsFuture::from(promise).await;
    // Clear the JS-side callback once the open request has settled, so a
    // kept-alive / cancelled request can't re-enter `on_upgrade` (no reference
    // cycle / late JS exception).
    open_req.set_onupgradeneeded(None);
    let result = result.ok()?;
    // `on_upgrade` is held alive across the await above (it fires before
    // `success`), so it is dropped on return here instead of leaked via
    // `forget()` — avoiding a closure leak on every `open_db()` call.
    drop(on_upgrade);
    result.dyn_into::<IdbDatabase>().ok()
}

/// Persist `blob` to the IDB slot keyed by the ROM SHA-256 + `slot`.
///
/// Async: logs any browser failure. Callers drive this from a gesture
/// handler via `spawn_local`.
///
/// # Errors
///
/// v2.9.9 (NF-19): a short reason when the state was NOT stored, so the
/// caller can show it (the outcome used to reach the browser console only).
pub async fn put_state(rom_sha256: [u8; 32], slot: u8, blob: Vec<u8>) -> Result<(), String> {
    let Some(db) = open_db().await else {
        log("save state: IndexedDB unavailable — falling back to localStorage");
        return if crate::wasm_io::localstorage_save_state(&rom_sha256, slot, &blob) {
            Ok(())
        } else {
            Err("browser storage unavailable or full".into())
        };
    };
    let Ok(tx) = db.transaction_with_str_and_mode(STORE, IdbTransactionMode::Readwrite) else {
        log("save state: IndexedDB transaction failed");
        return Err("IndexedDB transaction failed".into());
    };
    let Ok(store) = tx.object_store(STORE) else {
        log("save state: IndexedDB object store missing");
        return Err("IndexedDB object store missing".into());
    };
    let committed = transaction_to_promise(&tx);
    let key = idb_key(&rom_sha256, slot);
    // Store the raw bytes as a Uint8Array (no base64 — IDB is binary-safe).
    let value = js_sys::Uint8Array::from(blob.as_slice());
    let Ok(req) = store.put_with_key(value.as_ref(), &JsValue::from_str(&key)) else {
        log("save state: IndexedDB put failed");
        return Err("IndexedDB put failed".into());
    };
    if JsFuture::from(request_to_promise(&req)).await.is_err() {
        log("save state: IndexedDB write rejected (quota?)");
        return Err("the browser refused the write (storage full?)".into());
    }
    // The put succeeded; the state is stored only once its transaction
    // commits (see `transaction_to_promise`).
    if JsFuture::from(committed).await.is_err() {
        log("save state: IndexedDB transaction aborted at commit");
        return Err("the browser did not commit the write (storage full?)".into());
    }
    log(&format!(
        "state saved to IndexedDB slot {} ({} bytes)",
        slot + 1,
        blob.len()
    ));
    Ok(())
}

/// Read a save-state blob back from the IDB slot, falling back to (and
/// migrating from) `localStorage` if the IDB slot is empty.
///
/// Async + best-effort: returns `None` on any failure / empty slot.
pub async fn get_state(rom_sha256: [u8; 32], slot: u8) -> Option<Vec<u8>> {
    if let Some(db) = open_db().await {
        if let Some(bytes) = get_state_from_db(&db, &rom_sha256, slot).await {
            return Some(bytes);
        }
        // IDB slot empty — try the old localStorage slot and migrate it.
        if let Some(bytes) = crate::wasm_io::localstorage_load_state(&rom_sha256, slot) {
            log(&format!(
                "migrating slot {} from localStorage -> IndexedDB",
                slot + 1
            ));
            // Best-effort migration: the bytes are returned either way.
            let _ = put_state(rom_sha256, slot, bytes.clone()).await;
            return Some(bytes);
        }
        return None;
    }
    // No IDB at all: pure localStorage fallback.
    crate::wasm_io::localstorage_load_state(&rom_sha256, slot)
}

/// Read one slot's bytes from an already-open DB (no fallback).
async fn get_state_from_db(db: &IdbDatabase, rom_sha256: &[u8; 32], slot: u8) -> Option<Vec<u8>> {
    let store = readonly_store(db)?;
    let key = idb_key(rom_sha256, slot);
    let req = store.get(&JsValue::from_str(&key)).ok()?;
    let value = JsFuture::from(request_to_promise(&req)).await.ok()?;
    if value.is_undefined() || value.is_null() {
        return None;
    }
    let array = value.dyn_into::<js_sys::Uint8Array>().ok()?;
    Some(array.to_vec())
}

/// Open a readonly object-store handle on `db`.
fn readonly_store(db: &IdbDatabase) -> Option<IdbObjectStore> {
    store_of(db, IdbTransactionMode::Readonly)
}

/// The same for a transaction that may write. The browser runs those one after the other.
fn readwrite_store(db: &IdbDatabase) -> Option<IdbObjectStore> {
    store_of(db, IdbTransactionMode::Readwrite)
}

fn store_of(db: &IdbDatabase, mode: IdbTransactionMode) -> Option<IdbObjectStore> {
    let tx = db.transaction_with_str_and_mode(STORE, mode).ok()?;
    tx.object_store(STORE).ok()
}

/// One slot's metadata for the wasm Save-States manager grid: whether the
/// slot is occupied + its 128x120 RGBA thumbnail (if the blob carries one).
pub struct SlotMeta {
    /// `true` if a blob is stored in this slot.
    pub occupied: bool,
    /// The decoded `THM ` thumbnail (RGBA8 128x120), if present.
    pub thumbnail: Option<Vec<u8>>,
}

/// Scan all `slots` for the given ROM and return per-slot metadata for the
/// thumbnail grid. Reads each blob once and extracts its thumbnail without
/// restoring the emulator (`Nes::extract_thumbnail`).
///
/// Async; best-effort (a failed slot reports as empty). Returns a `Vec` of
/// length `slots` (slot 0..slots).
pub async fn scan_slots(rom_sha256: [u8; 32], slots: u8) -> Vec<SlotMeta> {
    let mut out = Vec::with_capacity(slots as usize);
    let db = open_db().await;
    for slot in 0..slots {
        let blob = match db.as_ref() {
            Some(db) => get_state_from_db(db, &rom_sha256, slot)
                .await
                .or_else(|| crate::wasm_io::localstorage_load_state(&rom_sha256, slot)),
            None => crate::wasm_io::localstorage_load_state(&rom_sha256, slot),
        };
        let meta = blob.map_or(
            SlotMeta {
                occupied: false,
                thumbnail: None,
            },
            |bytes| SlotMeta {
                occupied: true,
                thumbnail: rustynes_core::Nes::extract_thumbnail(&bytes).ok().flatten(),
            },
        );
        out.push(meta);
    }
    out
}

// ---------------------------------------------------------------------------
// v2.9.7 "Tandem" (plan item 4) — the battery record.
//
// The decisions (which cartridge persists, when a write is due, whether a
// stored record is usable, what a finished write means) are in
// `crate::web_battery`, where they are tested natively. These functions only
// move bytes between that state machine and the browser, and have no headless
// test: IndexedDB exists only in a browser. The manual check is in the v2.9.7
// notes.
//
// The record lives in the existing `save-states` store under the key
// `"<sha>:battery"` rather than in a store of its own, so the database stays
// at version 1: an open at a new version is blocked by any other tab still
// holding version 1, and the restore that gates emulation would wait on it.
// `crate::web_battery::battery_key` records the reasoning in full.
// ---------------------------------------------------------------------------

/// Read a ROM's battery record: `Ok(Some(bytes))` when one is stored,
/// `Ok(None)` when none is, `Err(reason)` when the store could not be read.
///
/// The distinction between "none" and "could not be read" is the point: a
/// failed read that looked like "no save" would arm the session from power-on
/// RAM, and its first write would replace the player's save with it.
///
/// Where IndexedDB is unavailable, the `localStorage` fallback (base64 under
/// `rustynes-battery-<hex>`) is used for reads and writes alike, as the
/// save-state slots do.
///
/// # Errors
///
/// The IndexedDB request failed, or neither IndexedDB nor `localStorage` is
/// available, or a `localStorage` record is not valid base64.
///
/// v3.8.3: a Datach game gets what the adapter holds, by the table in `docs/mappers.md`.
/// The second value is why it does not, for the player: the shared record cannot be read
/// or used, or what has to be stored first is not. The game's own save is then as it was,
/// and [`crate::web_battery::WebBattery::do_not_share`] is due.
///
/// Its records are read, joined and stored in one transaction, so another game that is
/// opened at the same time finds them as they were before or after, and never founds the
/// shared record a second time. `wanted` says whether the game still waits for its save:
/// for one that has been left nothing is stored.
pub async fn get_battery(
    rom_sha256: [u8; 32],
    sharing: crate::web_battery::Sharing,
    wanted: impl Fn() -> bool,
) -> Result<(Option<Vec<u8>>, Option<String>), String> {
    use crate::web_battery::Record;
    let db = open_db().await;
    // With `localStorage` nothing below waits for anything, so no other task comes between.
    let store = match &db {
        Some(db) if sharing == crate::web_battery::Sharing::default() => {
            Some(readonly_store(db).ok_or("IndexedDB transaction failed")?)
        }
        Some(db) => Some(readwrite_store(db).ok_or("IndexedDB transaction failed")?),
        None => None,
    };
    let get = async |record: Record| {
        let (key, ls_key) = record.keys(&rom_sha256);
        match &store {
            Some(store) => read_indexed(store, &key).await,
            None => read_local(&ls_key),
        }
    };
    let own = get(Record::Own).await?;
    if !sharing.applies(own.as_deref()) {
        return Ok((own, None));
    }
    match join_records(
        &rom_sha256,
        &sharing,
        own.as_deref(),
        get,
        store.as_ref(),
        wanted,
    )
    .await
    {
        Ok(image) => Ok((image, None)),
        Err(why) => Ok((
            own,
            Some(format!(
                "The Datach's shared memory is not used; the game saves its own copy only: {why}"
            )),
        )),
    }
}

/// The save a game starts with that shares a part of it, once what has to be stored first is.
///
/// Nothing but requests of `store` is waited for before they are all made: the browser ends
/// a transaction that has none.
async fn join_records(
    rom_sha256: &[u8; 32],
    sharing: &crate::web_battery::Sharing,
    own: Option<&[u8]>,
    get: impl AsyncFn(crate::web_battery::Record) -> Result<Option<Vec<u8>>, String>,
    store: Option<&IdbObjectStore>,
    wanted: impl Fn() -> bool,
) -> Result<Option<Vec<u8>>, String> {
    use crate::web_battery::Record;
    use rustynes_core::shared_save::Copy;
    let shared = get(Record::Shared).await?;
    let had = get(Record::Had).await.unwrap_or(None);
    let (unit, had) = (shared.as_deref(), had.as_deref());
    let mut set_aside = Vec::new();
    if sharing.copies(own, unit, had) {
        for n in 0..rustynes_core::shared_save::COPIES {
            set_aside.push(match get(Record::SetAside(n)).await {
                Ok(None) => Copy::Free,
                Ok(Some(bytes)) => Copy::Of(bytes),
                // Not to be written over, and no reason not to share.
                Err(_) => Copy::Unknown,
            });
        }
    }
    let settled = sharing.settle(own, unit, had, set_aside)?;
    let records: Vec<_> = settled
        .store
        .iter()
        .map(|(r, b)| (*r, b.as_slice()))
        .collect();
    // For a game that has been left, neither does anybody read the answer.
    if !records.is_empty() && wanted() {
        let stored = match store {
            Some(store) => store_indexed(store, rom_sha256, &records).await,
            None => store_local(rom_sha256, &records),
        };
        if !stored {
            return Err("the browser refused to store them".to_string());
        }
    }
    Ok(settled.image)
}

/// One record of an open transaction. One that is no byte array is only this record's error;
/// a request that the browser fails ends the transaction, and then nothing is stored in it.
async fn read_indexed(store: &IdbObjectStore, key: &str) -> Result<Option<Vec<u8>>, String> {
    let req = store
        .get(&JsValue::from_str(key))
        .map_err(|_| "IndexedDB get failed")?;
    let value = JsFuture::from(request_to_promise(&req))
        .await
        .map_err(|_| "IndexedDB read rejected")?;
    if value.is_undefined() || value.is_null() {
        return Ok(None);
    }
    let array = value
        .dyn_into::<js_sys::Uint8Array>()
        .map_err(|_| "the stored record is not a byte array")?;
    Ok(Some(array.to_vec()))
}

fn read_local(ls_key: &str) -> Result<Option<Vec<u8>>, String> {
    let storage =
        crate::wasm_io::local_storage().ok_or("neither IndexedDB nor localStorage is available")?;
    match storage.get_item(ls_key) {
        Ok(Some(encoded)) => crate::wasm_io::base64_decode(&encoded)
            .map(Some)
            .ok_or_else(|| "the localStorage record is corrupt".to_string()),
        Ok(None) => Ok(None),
        Err(_) => Err("localStorage read failed".to_string()),
    }
}

/// Store one battery write. Returns whether the browser accepted it.
///
/// IndexedDB when available, else the `localStorage` fallback. The outcome is
/// reported back to `crate::web_battery::WebBattery::written`, which moves the
/// baseline only on success, so a rejected write (a full quota) is retried at
/// the next comparison.
pub async fn put_battery(write: &crate::web_battery::WebBatteryWrite) -> bool {
    let records: Vec<_> = write.records().collect();
    put_records(write.rom_sha256(), &records).await
}

/// Store a game's records, into whichever store the browser has.
async fn put_records(
    rom_sha256: &[u8; 32],
    records: &[(crate::web_battery::Record, &[u8])],
) -> bool {
    let Some(db) = open_db().await else {
        return store_local(rom_sha256, records);
    };
    let Some(store) = readwrite_store(&db) else {
        log("battery save: IndexedDB transaction failed");
        return false;
    };
    store_indexed(&store, rom_sha256, records).await
}

/// `localStorage` has no transactions: the records go in order, and a write that stopped half
/// way counts as refused and is done again whole.
fn store_local(rom_sha256: &[u8; 32], records: &[(crate::web_battery::Record, &[u8])]) -> bool {
    let Some(storage) = crate::wasm_io::local_storage() else {
        log("battery save: no browser storage available");
        return false;
    };
    records.iter().all(|(record, bytes)| {
        let encoded = crate::wasm_io::base64_encode(bytes);
        // `base64_encode` returns "" when `btoa` is unavailable. Storing that
        // would report success, move the baseline so no retry follows, and
        // restore next load as a wrong-sized save that switches persistence
        // off (CodeRabbit on #577).
        if encoded.is_empty() && !bytes.is_empty() {
            log("battery save: base64 encoding failed");
            return false;
        }
        storage
            .set_item(&record.keys(rom_sha256).1, &encoded)
            .is_ok()
    })
}

/// Put `records` into the transaction of `store`, and end it: all are stored or none, and
/// they keep their place among other writes.
async fn store_indexed(
    store: &IdbObjectStore,
    rom_sha256: &[u8; 32],
    records: &[(crate::web_battery::Record, &[u8])],
) -> bool {
    let tx = store.transaction();
    for (record, bytes) in records {
        let value = js_sys::Uint8Array::from(*bytes);
        let key = JsValue::from_str(&record.keys(rom_sha256).0);
        let Ok(_request) = store.put_with_key(value.as_ref(), &key) else {
            log("battery save: IndexedDB put failed");
            // The ones before it must not be stored alone.
            let _ = tx.abort();
            return false;
        };
    }
    let committed = transaction_to_promise(&tx);
    // Stored only once the transaction commits (see `transaction_to_promise`):
    // a success reported before that moves the baseline, and a movie or netplay
    // session would then let go of a save the browser goes on to drop. A refused
    // request aborts its transaction, so this one promise covers them all.
    if JsFuture::from(committed).await.is_err() {
        log("battery save: IndexedDB write not committed (quota?)");
        return false;
    }
    true
}

thread_local! {
    /// Finished battery writes, waiting for the frontend to report them to
    /// `WebBattery::written` on its next tick. A queue rather than a callback
    /// into the emulator: a write can be started from inside `EmuCore` (the
    /// sandboxed-session flush), which holds no handle to itself, and the
    /// browser is single-threaded, so a thread-local is the whole channel.
    static BATTERY_DONE: core::cell::RefCell<Vec<(crate::web_battery::WebBatteryWrite, bool)>> =
        const { core::cell::RefCell::new(Vec::new()) };
    /// Status-bar messages raised by the asynchronous battery tasks (a
    /// refused record), waiting for the frontend's next tick.
    static BATTERY_NOTICES: core::cell::RefCell<Vec<String>> =
        const { core::cell::RefCell::new(Vec::new()) };
    /// v2.9.9 (NF-19) — the outcomes of the asynchronous save tasks (states, and since
    /// v3.8.2 movies), waiting for the frontend's next tick.
    static STATE_NOTICES: core::cell::RefCell<Vec<StatusMessage>> =
        const { core::cell::RefCell::new(Vec::new()) };
}

/// Store `write` asynchronously and queue its outcome for
/// [`take_battery_completions`]. The bytes are already a copy, so the caller
/// may keep running the console.
pub fn spawn_battery_write(write: crate::web_battery::WebBatteryWrite) {
    wasm_bindgen_futures::spawn_local(async move {
        let ok = put_battery(&write).await;
        BATTERY_DONE.with(|q| q.borrow_mut().push((write, ok)));
    });
}

/// Take the battery writes that finished since the last call.
#[must_use]
pub fn take_battery_completions() -> Vec<(crate::web_battery::WebBatteryWrite, bool)> {
    BATTERY_DONE.with(|q| core::mem::take(&mut *q.borrow_mut()))
}

/// Queue a status-bar message from an asynchronous battery task.
pub fn push_battery_notice(notice: String) {
    BATTERY_NOTICES.with(|q| q.borrow_mut().push(notice));
}

/// Take the battery status-bar messages raised since the last call.
#[must_use]
pub fn take_battery_notices() -> Vec<String> {
    BATTERY_NOTICES.with(|q| core::mem::take(&mut *q.borrow_mut()))
}

/// v2.9.9 (NF-19) — queue a save-state task's outcome for the status line
/// (`ok` selects success or error styling).
pub fn push_state_notice(ok: bool, text: String) {
    push_status(if ok {
        StatusMessage::success(text)
    } else {
        StatusMessage::error(text)
    });
}

/// v3.8.2 — queue any other outcome for the status line.
pub fn push_status(message: StatusMessage) {
    STATE_NOTICES.with(|q| q.borrow_mut().push(message));
}

/// v2.9.9 (NF-19) — take the save-state outcomes queued since the last call, to be shown
/// now: a page that was in the background has not shown them, however long they waited.
#[must_use]
pub fn take_state_notices() -> Vec<StatusMessage> {
    let waiting = STATE_NOTICES.with(|q| core::mem::take(&mut *q.borrow_mut()));
    waiting.into_iter().map(StatusMessage::from_now).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn idb_key_is_per_rom_per_slot() {
        let a = [0xABu8; 32];
        let b = [0xCDu8; 32];
        assert_ne!(idb_key(&a, 0), idb_key(&b, 0), "distinct ROMs differ");
        assert_ne!(idb_key(&a, 0), idb_key(&a, 1), "distinct slots differ");
        assert!(idb_key(&a, 3).ends_with(":slot3"));
        assert_eq!(idb_key(&a, 0).len(), 64 + ":slot0".len());
    }
}
