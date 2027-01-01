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

use std::rc::Rc;

use crate::ui_shell::StatusMessage;
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::JsFuture;
use web_sys::{
    IdbDatabase, IdbObjectStore, IdbOpenDbRequest, IdbRequest, IdbTransaction, IdbTransactionMode,
};

use crate::save_state::hex_sha256;
use crate::wasm_io::log;
use crate::web_battery::Home;
use crate::web_keep::{Found, InLine, Keeper, NoDb, Over, Stores};
use crate::web_store::{Session, StoreError};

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

/// Await `promise` with `handlers` alive, then take them off again with `clear`.
///
/// Until v3.8.3 each operation leaked the handlers that did not fire, because a
/// `Closure::once_into_js` is only freed by its one call. A game that writes its
/// save RAM all the time saves once a second.
async fn settled<H>(
    promise: js_sys::Promise,
    handlers: H,
    clear: impl FnOnce(),
) -> Result<JsValue, String> {
    let outcome = JsFuture::from(promise).await;
    clear();
    drop(handlers);
    outcome.map_err(|why| {
        why.dyn_ref::<web_sys::DomException>()
            .map_or_else(|| "refused".into(), web_sys::DomException::name)
    })
}

/// A handler that settles a promise through `settle` with what `value` gives.
fn handler(
    settle: js_sys::Function,
    value: impl Fn() -> JsValue + 'static,
) -> Closure<dyn FnMut(web_sys::Event)> {
    Closure::new(move |_: web_sys::Event| {
        let _ = settle.call1(&JsValue::NULL, &value());
    })
}

/// The result of `request`, once it has one, or the browser's reason.
async fn request_done(request: &IdbRequest) -> Result<JsValue, String> {
    let mut handlers = None;
    let promise = js_sys::Promise::new(&mut |resolve, reject| {
        let (ok, failed) = (request.clone(), request.clone());
        let on_success = handler(resolve, move || ok.result().unwrap_or(JsValue::UNDEFINED));
        let on_error = handler(reject, move || {
            failed
                .error()
                .ok()
                .flatten()
                .map_or(JsValue::NULL, Into::into)
        });
        request.set_onsuccess(Some(on_success.as_ref().unchecked_ref()));
        request.set_onerror(Some(on_error.as_ref().unchecked_ref()));
        handlers = Some((on_success, on_error));
    });
    settled(promise, handlers, || {
        request.set_onsuccess(None);
        request.set_onerror(None);
    })
    .await
}

/// Whether `tx` was stored: `Ok` on `complete`, the reason on `abort`.
///
/// A request's `success` is not the write being stored: the transaction can
/// still abort afterwards (a quota or I/O failure at commit), and
/// `complete` is the event IndexedDB fires only after a successful commit
/// (#583 review, CodeRabbit). A refused request aborts its transaction, so this
/// covers both. Call it in the same turn as the requests.
async fn committed(tx: &IdbTransaction) -> Result<(), String> {
    let mut handlers = None;
    let promise = js_sys::Promise::new(&mut |resolve, reject| {
        let failed = tx.clone();
        let on_complete = handler(resolve, || JsValue::UNDEFINED);
        let on_abort = handler(reject, move || {
            failed.error().map_or(JsValue::NULL, Into::into)
        });
        tx.set_oncomplete(Some(on_complete.as_ref().unchecked_ref()));
        tx.set_onabort(Some(on_abort.as_ref().unchecked_ref()));
        handlers = Some((on_complete, on_abort));
    });
    settled(promise, handlers, || {
        tx.set_oncomplete(None);
        tx.set_onabort(None);
    })
    .await
    .map(|_| ())
}

/// An open connection, closed when it is dropped: the browser finishes the
/// transactions that run first. One that stays open blocks every later version of
/// the database for as long as its tab lives.
struct Db(IdbDatabase);

impl Drop for Db {
    fn drop(&mut self) {
        self.0.close();
    }
}

/// Open (and, on first use / version bump, create the object store of) the
/// `rustynes` IndexedDB database.
async fn open_db() -> Result<Db, NoDb> {
    let window = web_sys::window().ok_or(NoDb::Absent)?;
    // A browser that throws here has one, and does not let this page use it now (v3.8.4).
    let factory = window
        .indexed_db()
        .map_err(|_| NoDb::NotOpened)?
        .ok_or(NoDb::Absent)?;
    let open_req: IdbOpenDbRequest = factory
        .open_with_u32(DB_NAME, DB_VERSION)
        .map_err(|_| NoDb::NotOpened)?;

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
    let opened = request_done(open_req.as_ref()).await;
    open_req.set_onupgradeneeded(None);
    drop(on_upgrade);
    match opened.map(JsCast::dyn_into::<IdbDatabase>) {
        Ok(Ok(db)) => Ok(Db(db)),
        Ok(Err(_)) => Err(NoDb::NotOpened),
        Err(why) => {
            log(&format!("IndexedDB did not open ({why})"));
            Err(NoDb::NotOpened)
        }
    }
}

/// Begin a transaction of `mode`.
fn begin(db: &Db, mode: IdbTransactionMode) -> Result<(IdbTransaction, IdbObjectStore), String> {
    let tx =
        db.0.transaction_with_str_and_mode(STORE, mode)
            .map_err(|_| "IndexedDB transaction failed")?;
    let store = tx
        .object_store(STORE)
        .map_err(|_| "IndexedDB object store missing")?;
    Ok((tx, store))
}

/// Read the record `key`. `Ok(None)` only when there is none.
async fn read_record(db: &Db, key: &str) -> Result<Option<Vec<u8>>, StoreError> {
    let (_tx, store) = begin(db, IdbTransactionMode::Readonly)?;
    stored_bytes(&store, key).await
}

/// The same in an open transaction.
async fn stored_bytes(store: &IdbObjectStore, key: &str) -> Result<Option<Vec<u8>>, StoreError> {
    let request = store
        .get(&JsValue::from_str(key))
        .map_err(|_| "IndexedDB get failed")?;
    let value = request_done(&request).await?;
    if value.is_undefined() || value.is_null() {
        return Ok(None);
    }
    value
        .dyn_into::<js_sys::Uint8Array>()
        .map(|array| Some(array.to_vec()))
        .map_err(|_| StoreError::Unusable("not a byte array".into()))
}

/// Store raw bytes under each key (no base64: IndexedDB is binary-safe), all of them in one
/// transaction: all are stored or none, and what [`Over`] asks is asked in it.
///
/// This is the place for further records of one step, such as a copy of a save that goes
/// with its first write in a new form.
async fn write_records(db: &Db, records: &[(&str, &[u8], Over)]) -> Result<(), String> {
    let (tx, store) = begin(db, IdbTransactionMode::Readwrite)?;
    for (key, bytes, over) in records {
        // Nothing but requests of `store` may be waited for here: the browser ends a
        // transaction that has none.
        let written = match over {
            Over::SameLength => match stored_bytes(&store, key).await {
                Ok(held) if held.as_ref().is_none_or(|h| h.len() == bytes.len()) => Ok(()),
                Ok(_) => Err("the record there has another length and is not replaced".into()),
                Err(why) => Err(format!("the record there is not replaced: {why}")),
            },
            Over::Anything | Over::Nothing => Ok(()),
        }
        .and_then(|()| {
            let (value, key) = (js_sys::Uint8Array::from(*bytes), JsValue::from_str(key));
            if *over == Over::Nothing {
                store.add_with_key(value.as_ref(), &key)
            } else {
                store.put_with_key(value.as_ref(), &key)
            }
            .map_err(|_| "IndexedDB write failed".to_string())
        });
        if let Err(why) = written {
            // The ones before it must not be stored alone.
            let _ = tx.abort();
            return Err(why);
        }
    }
    committed(&tx).await
}

/// [`write_records`] for one.
async fn write_record(db: &Db, key: &str, bytes: &[u8], over: Over) -> Result<(), String> {
    write_records(db, &[(key, bytes, over)]).await
}

/// `bytes` as the browser's stores take them, for [`Keeper`].
struct Browser;

impl Stores for Browser {
    type Db = Db;

    async fn open(&self) -> Result<Db, NoDb> {
        open_db().await
    }

    async fn read_both(
        &self,
        db: &Db,
        key: &str,
        other: &str,
    ) -> Result<(Option<Vec<u8>>, Option<Vec<u8>>), StoreError> {
        let (_tx, store) = begin(db, IdbTransactionMode::Readonly)?;
        let first = stored_bytes(&store, key).await?;
        Ok((first, stored_bytes(&store, other).await?))
    }

    async fn amend(
        &self,
        db: &Db,
        key: &str,
        change: impl FnOnce(Option<Vec<u8>>) -> Vec<u8>,
    ) -> Result<Vec<u8>, String> {
        let (tx, store) = begin(db, IdbTransactionMode::Readwrite)?;
        // Nothing but requests of `store` may be waited for here: the browser ends a
        // transaction that has none.
        let last = stored_bytes(&store, key)
            .await
            .map_err(|why| why.to_string())?;
        let new = change(last);
        let value = js_sys::Uint8Array::from(new.as_slice());
        store
            .put_with_key(value.as_ref(), &JsValue::from_str(key))
            .map_err(|_| "IndexedDB write failed")?;
        committed(&tx).await?;
        Ok(new)
    }

    async fn read(&self, db: &Db, key: &str) -> Result<Option<Vec<u8>>, StoreError> {
        read_record(db, key).await
    }

    async fn write(&self, db: &Db, key: &str, bytes: &[u8], over: Over) -> Result<(), String> {
        write_record(db, key, bytes, over).await
    }

    fn has_local(&self) -> bool {
        crate::wasm_io::has_local_storage()
    }

    fn local_text(&self, key: &str) -> Result<Option<String>, StoreError> {
        crate::wasm_io::local_text(key)
    }

    fn local_put(&self, key: &str, text: &str) -> Result<(), String> {
        crate::wasm_io::local_put(key, text)
    }

    fn local_remove(&self, key: &str) -> bool {
        crate::wasm_io::local_remove(key)
    }

    fn encode(&self, bytes: &[u8]) -> Option<String> {
        // `btoa` that is not there gives "". Storing that would report success and be a
        // record of nothing (CodeRabbit on #577).
        Some(crate::wasm_io::base64_encode(bytes)).filter(|s| bytes.is_empty() || !s.is_empty())
    }

    fn decode(&self, text: &str) -> Option<Vec<u8>> {
        crate::wasm_io::base64_decode(text)
    }

    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // positive, below 2^53
    fn number(&self) -> u64 {
        1 + (js_sys::Math::random() * 9e15) as u64
    }

    fn log(&self, what: &str) {
        log(what);
    }

    fn tell(&self, what: String) {
        push_battery_notice(what);
    }
}

thread_local! {
    /// What this page knows of its saves, and every step it takes with them.
    static KEEPER: Rc<Keeper<Browser>> = Rc::new(Keeper::new(Browser));
}

/// The same, to be held while the browser works.
fn keeper() -> Rc<Keeper<Browser>> {
    KEEPER.with(Rc::clone)
}

/// Persist `blob` to the IDB slot keyed by the ROM SHA-256 + `slot`.
///
/// Async: logs any browser failure. Callers drive this from a gesture
/// handler via `spawn_local`. Its turn with this slot is taken at the call, so a state that is
/// saved or loaded after it comes after it.
///
/// # Errors
///
/// v2.9.9 (NF-19): a short reason when the state was NOT stored, so the
/// caller can show it (the outcome used to reach the browser console only).
pub fn put_state(
    rom_sha256: [u8; 32],
    slot: u8,
    blob: Vec<u8>,
) -> impl Future<Output = Result<Option<&'static str>, String>> {
    let (key, local_key) = state_keys(&rom_sha256, slot);
    let keeper = keeper();
    let place = keeper.take_place(key.clone());
    async move {
        let doubt = keeper.put_state(place, &key, &local_key, &blob).await?;
        let (slot, size) = (slot + 1, blob.len());
        log(&format!("state saved to slot {slot} ({size} bytes)"));
        Ok(doubt)
    }
}

/// The keys of a slot in the two stores.
fn state_keys(rom_sha256: &[u8; 32], slot: u8) -> (String, String) {
    (
        idb_key(rom_sha256, slot),
        crate::wasm_io::save_state_key(rom_sha256, slot),
    )
}

/// Read a save-state blob back ([`Keeper::get_state`]): `Ok(None)` when the slot is empty.
/// As in [`put_state`], its turn is taken at the call.
///
/// # Errors
///
/// The slot could not be read, or holds something else than a state.
pub fn get_state(
    rom_sha256: [u8; 32],
    slot: u8,
) -> impl Future<Output = Result<Option<Vec<u8>>, String>> {
    let (key, local_key) = state_keys(&rom_sha256, slot);
    let keeper = keeper();
    let place = keeper.take_place(key.clone());
    async move { keeper.get_state(place, &key, &local_key).await }
}

/// One slot's metadata for the wasm Save-States manager grid: whether the
/// slot is occupied + its 128x120 RGBA thumbnail (if the blob carries one).
pub struct SlotMeta {
    /// The slot could not be read: what it holds is not known, and it is not shown
    /// as empty.
    pub unread: bool,
    /// `true` if a blob is stored in this slot.
    pub occupied: bool,
    /// The decoded `THM ` thumbnail (RGBA8 128x120), if present.
    pub thumbnail: Option<Vec<u8>>,
}

/// Scan all `slots` for the given ROM and return per-slot metadata for the
/// thumbnail grid. Reads each blob once and extracts its thumbnail without
/// restoring the emulator (`Nes::extract_thumbnail`).
///
/// Returns a `Vec` of length `slots` (slot 0..slots). Reads only: nothing is moved
/// between the stores.
pub async fn scan_slots(rom_sha256: [u8; 32], slots: u8) -> Vec<SlotMeta> {
    let keys: Vec<_> = (0..slots).map(|n| state_keys(&rom_sha256, n)).collect();
    let found = keeper().scan_states(&keys).await;
    let meta = |found: Result<Option<Vec<u8>>, StoreError>| {
        let unread = found.is_err();
        let blob = found.ok().flatten();
        SlotMeta {
            unread,
            occupied: blob.is_some(),
            thumbnail: blob
                .and_then(|bytes| rustynes_core::Nes::extract_thumbnail(&bytes).ok().flatten()),
        }
    };
    found.into_iter().map(meta).collect()
}

// ---------------------------------------------------------------------------
// v2.9.7 "Tandem" (plan item 4) — the battery record.
//
// The decisions (which cartridge persists, when a write is due, whether a
// stored record is usable, what a finished write means) are in
// `crate::web_battery`, and what a read or a write does step by step in
// `crate::web_keep`; both are tested natively. These functions only move bytes
// (`tests/web/test_saves.py` runs them in two browsers).
//
// The record lives in the existing `save-states` store under the key
// `"<sha>:battery"` rather than in a store of its own, so the database stays
// at version 1: an open at a new version is blocked by any other tab still
// holding version 1, and the restore that gates emulation would wait on it.
// `crate::web_battery::battery_key` records the reasoning in full.
// ---------------------------------------------------------------------------

/// A place in the line of `home`'s record, for [`get_battery`]. Take it where the load begins.
#[must_use]
pub fn battery_place(home: Home) -> InLine {
    keeper().take_place(home.key())
}

/// Read a battery record ([`Keeper::get_battery`]).
///
/// # Errors
///
/// The store could not be read, or what it holds is no save.
pub async fn get_battery(
    place: InLine,
    home: Home,
    held: Option<&[u8]>,
    longer: Option<usize>,
) -> Result<Found, StoreError> {
    keeper().get_battery(place, home, held, longer).await
}

/// The game goes on from the read of `home` that `session` came with.
pub fn begin_session(home: Home, session: Session) {
    keeper().begin_session(home, session);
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
    /// States read from the store, waiting for the frontend's next tick
    /// ([`LoadedState`]).
    static LOADED: core::cell::RefCell<Vec<LoadedState>> =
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
    let keeper = keeper();
    let place = keeper.take_place(write.home().key());
    wasm_bindgen_futures::spawn_local(async move {
        let ok = keeper.put_battery(place, &write).await;
        BATTERY_DONE.with(|q| q.borrow_mut().push((write, ok)));
    });
}

/// Take the battery writes that finished since the last call.
#[must_use]
pub fn take_battery_completions() -> Vec<(crate::web_battery::WebBatteryWrite, bool)> {
    BATTERY_DONE.with(|q| core::mem::take(&mut *q.borrow_mut()))
}

/// A state that was asked for, and what the store gave.
pub struct LoadedState {
    /// The game it was read for.
    pub sha: [u8; 32],
    /// Its slot.
    pub slot: u8,
    /// What [`get_state`] returned.
    pub found: Result<Option<Vec<u8>>, String>,
}

/// Read a slot, for [`take_loaded_states`].
///
/// The state is not restored by this task: a movie or a netplay session can begin
/// while the browser reads, and whether a state may be loaded is the frontend's
/// question, asked where it is loaded (v3.8.3).
pub fn spawn_state_read(sha: [u8; 32], slot: u8) {
    let state = get_state(sha, slot);
    wasm_bindgen_futures::spawn_local(async move {
        let found = state.await;
        LOADED.with(|q| q.borrow_mut().push(LoadedState { sha, slot, found }));
    });
}

/// Take the states that were read since the last call.
#[must_use]
pub fn take_loaded_states() -> Vec<LoadedState> {
    LOADED.with(|q| core::mem::take(&mut *q.borrow_mut()))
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
