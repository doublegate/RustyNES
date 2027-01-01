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
use crate::wasm_io::{local_read, local_remove, local_set_aside, local_text, local_write, log};
use crate::web_battery::{Home, apart_key, longer_key};
use crate::web_store::{
    Copies, Indexed, Local, Mark, Note, Place, Session, StoreError, decode_local, pick,
};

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

/// Why there is no connection to IndexedDB.
#[derive(Clone, Copy, PartialEq, Eq)]
enum NoDb {
    /// This page has no IndexedDB at all.
    Absent,
    /// It has, and it did not open.
    NotOpened,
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

/// What a write may take the place of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Over {
    /// Whatever is there.
    Anything,
    /// Nothing: a record that is there already stays, and that is an error.
    Nothing,
    /// Nothing, or a record as long as the new one. Another one stays, and that is an error:
    /// it is damaged, or not what it is taken for (the Datach's memory, v3.8.3).
    SameLength,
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

/// Where a record's [`Note`] is. Written only when a copy in `localStorage` could not be
/// removed.
fn over_key(key: &str) -> String {
    format!("{key}:local-over")
}

/// The note beside the record at `key`. Without one it is that of number 0.
async fn note_of(db: &Db, key: &str) -> Result<Note, StoreError> {
    let bytes = read_record(db, &over_key(key)).await?;
    Ok(bytes
        .and_then(|bytes| Note::from_bytes(&bytes))
        .unwrap_or_default())
}

/// `localStorage`'s copy of the record at `key`, as that one's note lets it count.
async fn local_copy(
    db: Option<&Db>,
    key: &str,
    local_key: &str,
) -> Result<Option<Local>, StoreError> {
    let copy = local_read(local_key);
    let Some(db) = db.filter(|_| matches!(&copy, Ok(Some(l)) if l.newer.is_some())) else {
        return copy;
    };
    let note = note_of(db, key).await?;
    copy.map(|l| l.map(|l| l.unless_over(note)))
}

/// Which copy in `localStorage` [`retire_copy`] is about.
enum Older {
    /// The one that is there.
    Whatever,
    /// The one of this text, or none, and no other: another page may have saved since.
    This(Option<String>),
    /// One that could not be read, or is damaged. It stays.
    Unseen,
}

/// Something later than `localStorage`'s copy is stored at `key`: remove it, or note that it
/// is over, so that it does not come first at the next visit.
/// Returns the number of the note, if one was made.
///
/// # Errors
///
/// It could not be noted, or the copy there is not the one that `older` names. That one is
/// then neither removed nor noted.
async fn retire_copy(
    db: &Db,
    key: &str,
    local_key: &str,
    older: &Older,
) -> Result<Option<u64>, String> {
    // Nothing waits between the look and the removal, so nothing comes between.
    let (remove, named) = match older {
        Older::Whatever => (true, local_text(local_key).ok().flatten()),
        Older::This(text) => match local_text(local_key) {
            Ok(now) if now != *text => return Err("another page has saved there".into()),
            now => (now.is_ok(), text.clone()),
        },
        Older::Unseen => (false, None),
    };
    if remove && local_remove(local_key) {
        return Ok(None);
    }
    let copy = named.and_then(|text| decode_local(&text).1);
    let last = note_of(db, key).await.map_err(|why| why.to_string())?;
    let note = last.next(copy);
    write_record(db, &over_key(key), &note.to_bytes(), Over::Anything).await?;
    Ok(Some(note.count))
}

/// What IndexedDB says of `key`, and the connection if there is one.
async fn read_indexed(key: &str) -> Result<(Indexed, Option<Db>), StoreError> {
    match open_db().await {
        Ok(db) => Ok((Indexed::Read(read_record(&db, key).await?), Some(db))),
        Err(NoDb::Absent) => Ok((Indexed::Absent, None)),
        Err(NoDb::NotOpened) => Ok((Indexed::NotOpened, None)),
    }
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
    let key = idb_key(&rom_sha256, slot);
    let local_key = crate::wasm_io::save_state_key(&rom_sha256, slot);
    let Ok(db) = open_db().await else {
        log("save state: IndexedDB unavailable, so localStorage takes it");
        // The player has just chosen this state for this slot, so it is newer than
        // whatever IndexedDB has there (`web_store`, rule 2).
        return local_write(&local_key, &blob, Some(Mark::CHOSEN))
            .map_err(|why| format!("browser storage unavailable or full ({why})"));
    };
    if let Err(why) = write_record(&db, &key, &blob, Over::Anything).await {
        log(&format!("save state: not stored ({why})"));
        return Err(format!(
            "the browser did not store it ({why}; is its storage full?)"
        ));
    }
    let unseen = matches!(
        local_read(&local_key),
        Err(StoreError::Shut | StoreError::Unread(_))
    );
    let noted = match retire_copy(&db, &key, &local_key, &Older::Whatever).await {
        Ok(noted) => noted.is_some(),
        Err(why) => {
            log(&format!("save state: an older one stays ({why})"));
            return Err(
                "it is stored, but an older one could not be removed and may come first later"
                    .into(),
            );
        }
    };
    // One that was saved while IndexedDB did not open says "the newest" of itself, and cannot
    // be named in the note while it cannot be read.
    // One that could be removed all the same is no matter.
    if unseen && noted && !UNSEEN_SAID.replace(true) {
        return Err(
            "it is stored, but the browser's other store cannot be read: an older one in it may \
             come first later"
                .into(),
        );
    }
    log(&format!(
        "state saved to IndexedDB slot {} ({} bytes)",
        slot + 1,
        blob.len()
    ));
    Ok(())
}

/// Read a save-state blob back: `Ok(None)` when the slot is empty.
///
/// An old copy in `localStorage` fills an empty IndexedDB slot and is moved there;
/// it never replaces a state that is in it (`web_store`). Until v3.8.3 a FAILED
/// read counted as an empty slot, so the old copy was loaded and then written over
/// the state that had not been read.
///
/// # Errors
///
/// The slot could not be read, or holds something else than a state.
pub async fn get_state(rom_sha256: [u8; 32], slot: u8) -> Result<Option<Vec<u8>>, String> {
    let key = idb_key(&rom_sha256, slot);
    let local_key = crate::wasm_io::save_state_key(&rom_sha256, slot);
    let (indexed, db) = read_indexed(&key).await.map_err(|e| e.to_string())?;
    let indexed = indexed
        .with_a_store(crate::wasm_io::has_local_storage())
        .map_err(|e| e.to_string())?;
    let empty = indexed == Indexed::Read(None);
    let (bytes, session) = pick(indexed, local_copy(db.as_ref(), &key, &local_key).await)
        .map_err(|e| e.to_string())?;
    let Some(bytes) = bytes else {
        return if session.missed() {
            Err("the browser's storage did not open".into())
        } else {
            Ok(None)
        };
    };
    // `only_new`: the player may have saved to the slot since it was read.
    if let Some(db) = db
        && empty
        && write_record(&db, &key, &bytes, Over::Nothing).await.is_ok()
    {
        log(&format!(
            "slot {} moved from localStorage to IndexedDB",
            slot + 1
        ));
        // Unless the player has saved meanwhile and that went to `localStorage`.
        if matches!(local_read(&local_key), Ok(Some(l)) if l.bytes == bytes) {
            // One that stays is the same state.
            let _gone = local_remove(&local_key);
        }
    }
    Ok(Some(bytes))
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
    let mut out = Vec::with_capacity(slots as usize);
    let db = open_db().await;
    for slot in 0..slots {
        let key = idb_key(&rom_sha256, slot);
        let indexed = match &db {
            Ok(db) => read_record(db, &key).await.map(Indexed::Read),
            Err(NoDb::Absent) => Ok(Indexed::Absent),
            Err(NoDb::NotOpened) => Ok(Indexed::NotOpened),
        };
        let local_key = crate::wasm_io::save_state_key(&rom_sha256, slot);
        let local = local_copy(db.as_ref().ok(), &key, &local_key).await;
        let found = indexed
            .and_then(|indexed| indexed.with_a_store(crate::wasm_io::has_local_storage()))
            .and_then(|indexed| pick(indexed, local));
        let unread = match &found {
            Ok((bytes, session)) => bytes.is_none() && session.missed(),
            Err(_) => true,
        };
        let blob = found.ok().and_then(|(bytes, _)| bytes);
        out.push(SlotMeta {
            unread,
            occupied: blob.is_some(),
            thumbnail: blob
                .and_then(|bytes| rustynes_core::Nes::extract_thumbnail(&bytes).ok().flatten()),
        });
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

thread_local! {
    /// The player was told that `localStorage` cannot be read, once a page ([`put_state`]).
    static UNSEEN_SAID: core::cell::Cell<bool> = const { core::cell::Cell::new(false) };
}

thread_local! {
    /// What each game of this page knows about the two stores, from its read on
    /// ([`Session`]). By game, because a write can be tried again after the next
    /// game has been loaded.
    static SESSIONS: core::cell::RefCell<std::collections::HashMap<Home, Session>> =
        core::cell::RefCell::default();
}

/// Read a ROM's battery record: `Ok(Some(bytes))` when one is stored,
/// `Ok(None)` when none is, `Err` when the store could not be read.
///
/// The distinction between "none" and "could not be read" is the point: a
/// failed read that looked like "no save" would arm the session from power-on
/// RAM, and its first write would replace the player's save with it.
///
/// Where IndexedDB does not open, the `localStorage` fallback (base64 under
/// `rustynes-battery-<hex>`) is used for reads and writes alike, as the
/// save-state slots do, and for the rest of this session: `crate::web_store`.
///
/// `held`: what an earlier session of this page could not store and left in memory
/// (`WebBattery::held`). The game goes on from that, unless it does not follow from the
/// record ([`Session::is_apart_from`]): then it is stored beside the record first, and
/// [`Found::apart`] says so.
///
/// `longer`: how long this game's record was in an earlier version (`Nes::longer_save_len`).
/// One of that length is copied before the game gets it, since the next write is shorter.
///
/// What the read found out about the two stores comes with it and is not this game's
/// session yet: another read of the same record may have been faster, and the game then goes on
/// from that one. [`begin_session`] makes it so once the game has accepted the read.
///
/// # Errors
///
/// The IndexedDB request failed, or a record is there that is no byte array or no
/// valid base64.
pub async fn get_battery(
    home: Home,
    held: Option<&[u8]>,
    longer: Option<usize>,
) -> Result<Found, StoreError> {
    let (indexed, db) = read_indexed(&home.key()).await?;
    let indexed = indexed.with_a_store(crate::wasm_io::has_local_storage())?;
    let has_record = matches!(indexed, Indexed::Read(Some(_)));
    let local = local_copy(db.as_ref(), &home.key(), &home.local_key()).await;
    if has_record && matches!(&local, Ok(Some(l)) if l.newer.is_none()) {
        log("battery save: localStorage holds another save of this game; it is left there");
    }
    let (bytes, session) = pick(indexed, local)?;
    let session = match &db {
        Some(db) => session.knowing(note_of(db, &home.key()).await?.count),
        None => session,
    };
    if let Some(own) = bytes.as_deref().filter(|own| Some(own.len()) == longer) {
        keep_copy(db.as_ref(), home, own, longer_key)
            .await
            .map_err(|why| {
                StoreError::Unusable(format!(
                    "it is of an earlier version and no copy of it: {why}"
                ))
            })?;
    }
    let earlier = SESSIONS.with(|s| s.borrow().get(&home).copied().filter(|_| held.is_some()));
    // The same bytes need no copy, and there is nothing to be said of them.
    let apart = held
        .filter(|held| bytes.as_deref() != Some(held))
        .filter(|_| earlier.is_some_and(|e| session.is_apart_from(e, has_record)));
    if let Some(held) = apart {
        keep_copy(db.as_ref(), home, held, apart_key)
            .await
            .map_err(StoreError::Held)?;
        log("battery save: what was played while the store did not open is kept beside the save");
    }
    Ok(Found {
        bytes,
        session: session.going_on_from(earlier),
        apart: apart.is_some(),
    })
}

/// What [`get_battery`] found.
pub struct Found {
    /// The record, if there is one.
    pub bytes: Option<Vec<u8>>,
    /// What the read found out about the two stores.
    pub session: Session,
    /// The held save does not follow from the record, and is stored beside it.
    pub apart: bool,
}

/// Keep a copy of `own`, a save of `home`, under a free one of the names that `name` gives,
/// unless there is one already; returns whether it made one. In `localStorage` only for a browser without the other store.
async fn keep_copy(
    db: Option<&Db>,
    home: Home,
    own: &[u8],
    name: fn(&str, usize) -> String,
) -> Result<bool, String> {
    use rustynes_core::save_copy::{COPIES, Copy, place_for};
    let mut names = Vec::new();
    for n in 0..COPIES {
        let held = match db {
            Some(db) => read_record(db, &name(&home.key(), n)).await,
            None => local_read(&name(&home.local_key(), n)).map(|held| held.map(|held| held.bytes)),
        };
        names.push(match held {
            Ok(None) => Copy::Free,
            Ok(Some(bytes)) => Copy::Of(bytes),
            // Not to be written over; another name may be free.
            Err(_) => Copy::Unknown,
        });
    }
    let Some(n) = place_for(own, names)? else {
        return Ok(false);
    };
    match db {
        // Another page may have taken the name since: that is an error, and nothing is lost.
        Some(db) => write_record(db, &name(&home.key(), n), own, Over::Nothing).await,
        None => local_write(&name(&home.local_key(), n), own, None),
    }
    .map(|()| true)
}

/// `localStorage` did not say what it holds when this game's record was read ([`Copies::Find`]).
/// Keep what it holds by now beside the record. The write that follows is then later.
///
/// Returns the copy that may be removed afterwards. What it still does not say, or
/// is damaged, stays where it is.
async fn find_copy(db: &Db, home: Home) -> Result<Older, String> {
    let Ok(text) = local_text(&home.local_key()) else {
        return Ok(Older::Unseen);
    };
    let Some(value) = &text else {
        return Ok(Older::This(None));
    };
    let Some(own) = crate::wasm_io::base64_decode(decode_local(value).0) else {
        return Ok(Older::Unseen);
    };
    if read_record(db, &home.key())
        .await
        .map_err(|why| why.to_string())?
        .as_ref()
        == Some(&own)
    {
        return Ok(Older::This(text));
    }
    // Said once, and not again when the write that follows fails and is tried again.
    if keep_copy(Some(db), home, &own, apart_key).await? {
        push_battery_notice(
            "The browser's other store has a save of this game that could not be read when the \
             game was loaded. It is kept beside this one"
                .into(),
        );
    }
    Ok(Older::This(text))
}

/// The game goes on from the read of `home` that `session` came with.
pub fn begin_session(home: Home, session: Session) {
    SESSIONS.with(|s| s.borrow_mut().insert(home, session));
    // Said once a game: the Datach's memory has a session beside its own.
    if session.missed() && matches!(home, Home::Game(_)) {
        push_battery_notice(
            "The browser's save store did not open: this session saves in its other store".into(),
        );
    }
}

/// Store one battery write. Returns whether the browser accepted it.
///
/// Where to is `crate::web_store`'s decision. The outcome is
/// reported back to `crate::web_battery::WebBattery::written`, which moves the
/// baseline only on success, so a rejected write (a full quota) is retried at
/// the next comparison.
pub async fn put_battery(write: &crate::web_battery::WebBatteryWrite) -> bool {
    let home = write.home();
    let Some(session) = SESSIONS.with(|s| s.borrow().get(&home).copied()) else {
        log("battery save: the store was never read for this game, so nothing is written");
        return false;
    };
    let db = open_db().await;
    let place = session.place(db.is_ok());
    let local_key = home.local_key();
    let over = match home {
        Home::Game(_) => Over::Anything,
        // Also one that was damaged after the game began (v3.8.3).
        Home::MainUnit => Over::SameLength,
    };
    let stored = match (place, &db) {
        (Place::Indexed { copies }, Ok(db)) => {
            put_indexed(db, home, write.bytes(), over, copies).await
        }
        (Place::Local { newer, keep_first }, _) => {
            // Nothing waits here, so nothing comes between.
            let fits =
                |held: Option<Local>| held.is_none_or(|h| h.bytes.len() == write.bytes().len());
            let names: Vec<_> = (0..rustynes_core::save_copy::COPIES)
                .map(|n| apart_key(&local_key, n))
                .collect();
            if over != Over::Anything && !local_read(&local_key).is_ok_and(fits) {
                Err("the record in localStorage is damaged and is not replaced".into())
            } else if keep_first && let Err(why) = local_set_aside(&local_key, &names) {
                Err(format!("the other save there is not replaced: {why}"))
            } else {
                let seen = newer.then(|| session.seen());
                local_write(&local_key, write.bytes(), seen).map(|()| (true, None))
            }
        }
        (Place::Indexed { .. }, Err(_)) => Err("IndexedDB did not open".into()),
    };
    let (settled, note) = match stored {
        Ok(done) => done,
        Err(why) => {
            log(&format!("battery save: not stored ({why})"));
            return false;
        }
    };
    SESSIONS.with(|s| {
        if let Some(session) = s.borrow_mut().get_mut(&home) {
            session.stored(place, settled);
            if let Some(note) = note {
                *session = session.knowing(note);
            }
        }
    });
    true
}

/// The part of [`put_battery`] that goes to IndexedDB. Returns whether no copy in
/// `localStorage` can come before it any more, and the number of a [`Note`] it made.
async fn put_indexed(
    db: &Db,
    home: Home,
    bytes: &[u8],
    over: Over,
    copies: Copies,
) -> Result<(bool, Option<u64>), String> {
    let mut older = match copies {
        Copies::Find => find_copy(db, home).await?,
        Copies::Leave | Copies::Retire => Older::Whatever,
    };
    write_record(db, &home.key(), bytes, over).await?;
    if copies == Copies::Leave {
        return Ok((true, None));
    }
    // The save is stored whatever becomes of the copy, and the next write tries again.
    let mut retired = retire_copy(db, &home.key(), &home.local_key(), &older).await;
    if retired.is_err() && copies == Copies::Find {
        // What another page has put there since is kept as well, and then this is later.
        if let Ok(found) = find_copy(db, home).await {
            older = found;
            retired = retire_copy(db, &home.key(), &home.local_key(), &older).await;
        }
    }
    if let Err(why) = &retired {
        log(&format!(
            "battery save: an older copy stays in localStorage ({why})"
        ));
    }
    Ok((retired.is_ok(), retired.ok().flatten()))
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
    wasm_bindgen_futures::spawn_local(async move {
        let found = get_state(sha, slot).await;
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
