//! Regression tests for the C side of the crate: the vendored rcheevos patches
//! (`vendor/PATCHES.md`) and the two places where our wrapper handed rcheevos
//! something it could not read safely.
//!
//! Each test drives the library the way the application does wherever that is
//! possible: a [`RaClient`] whose server is a scripted fake over the HTTP seam
//! ([`crate::http::Fetch`]), so the bytes that reach the C code are the ones a
//! server, or a progress file on disk, could really contain. The rest call the
//! C API directly and say why.
//!
//! **What a failure looks like.** Several of these defects were memory errors,
//! so on an unpatched library the test process dies (a segmentation fault)
//! instead of reporting an assertion. A few cannot be seen at all without a
//! sanitizer; those tests say so, and `vendor/PATCHES.md` gives the command
//! ("Running the tests with sanitizers").

use crate::client::RaClient;
use crate::events::RaEvent;
use crate::http::{Fetch, Request};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// How long a scripted exchange may take before the test gives up. Generous:
/// nothing here waits on a network, only on the worker thread.
const LIMIT: Duration = Duration::from_secs(60);

const LOGIN: &str = r#"{"Success":true,"User":"User","AvatarUrl":"","Token":"ApiToken","Score":0,"SoftcoreScore":0,"Messages":0}"#;
const SESSION: &str = r#"{"Success":true,"Unlocks":[],"HardcoreUnlocks":[]}"#;
const AWARD: &str = r#"{"Success":true,"Score":15,"SoftcoreScore":0,"AchievementID":5501,"AchievementsRemaining":0}"#;

/// The scripted server: a reply per API method, and optionally a gate the
/// worker thread waits at before it answers that method, so a test can act
/// while the request is in flight.
#[derive(Default)]
struct Server {
    replies: HashMap<&'static str, (Vec<u8>, i32)>,
    gates: HashMap<&'static str, Receiver<()>>,
    /// Every method asked for, in order.
    seen: Vec<String>,
}

type Shared = Arc<Mutex<Server>>;

/// The `r=` method of a request (in the POST body, or the URL for a GET).
fn method(url: &str, post: &str) -> String {
    url.split(['?', '&'])
        .chain(post.split('&'))
        .find_map(|kv| kv.strip_prefix("r="))
        .unwrap_or_default()
        .to_owned()
}

/// A client in casual mode whose server calls are answered by `server`.
fn client_with(server: &Shared) -> RaClient {
    let state = Arc::clone(server);
    let fetch: Fetch = Box::new(move |req: &Request<'_>| {
        let post = req
            .post
            .map_or_default(|p| String::from_utf8_lossy(p).into_owned());
        let name = method(req.url, &post);
        let (reply, gate) = {
            let mut st = state.lock().unwrap();
            st.seen.push(name.clone());
            let reply = st
                .replies
                .get(name.as_str())
                .cloned()
                .unwrap_or_else(|| (br#"{"Success":true}"#.to_vec(), 200));
            (reply, st.gates.remove(name.as_str()))
        };
        if let Some(gate) = gate {
            // An error means the test dropped its end: answer anyway.
            let _ = gate.recv_timeout(LIMIT);
        }
        Ok(reply)
    });
    let mut client = RaClient::with_fetch(fetch);
    client.set_hardcore_enabled(false);
    client
}

/// A server that knows the four calls of a normal session, serving `game`.
fn server_for(game: &str) -> Shared {
    let mut st = Server::default();
    for (name, body) in [
        ("login2", LOGIN),
        ("achievementsets", game),
        ("startsession", SESSION),
        ("awardachievement", AWARD),
    ] {
        st.replies.insert(name, (body.as_bytes().to_vec(), 200));
    }
    Arc::new(Mutex::new(st))
}

/// The `achievementsets` reply for one game with the given JSON arrays and
/// rich presence script (already JSON-escaped).
fn game(achievements: &str, leaderboards: &str, script: &str) -> String {
    format!(
        r#"{{"Success":true,"GameId":1234,"Title":"Test","ConsoleId":7,"ImageIconUrl":"","RichPresenceGameId":1234,"RichPresencePatch":"{script}","Sets":[{{"AchievementSetId":1111,"GameId":1234,"Title":null,"Type":"core","ImageIconUrl":"","Achievements":[{achievements}],"Leaderboards":[{leaderboards}]}}]}}"#
    )
}

/// One achievement (id 5501) with the given trigger definition.
fn achievement(definition: &str) -> String {
    format!(
        r#"{{"ID":5501,"Title":"One","Description":"d","Flags":3,"Points":5,"MemAddr":"{definition}","Author":"a","BadgeName":"00001","Created":1,"Modified":1}}"#
    )
}

/// The outcomes a completion callback reported, in order.
type Outcomes = Rc<RefCell<Vec<Result<(), String>>>>;

fn recorder() -> (Outcomes, impl FnOnce(Result<(), String>) + 'static) {
    let log: Outcomes = Rc::default();
    let sink = Rc::clone(&log);
    (log, move |r| sink.borrow_mut().push(r))
}

/// Run frames, with `ram` as the console's memory, until `done` holds.
/// Returns the events raised; panics with `what` after [`LIMIT`].
fn run_until(
    client: &mut RaClient,
    ram: &[u8],
    what: &str,
    mut done: impl FnMut(&mut RaClient) -> bool,
) -> Vec<RaEvent> {
    let start = Instant::now();
    let mut events = Vec::new();
    loop {
        client.poll_http_completions();
        client.do_frame(&mut |a| ram.get(usize::from(a)).copied().unwrap_or(0));
        events.extend(client.take_events());
        if done(client) {
            return events;
        }
        assert!(start.elapsed() < LIMIT, "timed out: {what}");
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// Run exactly `n` frames; returns the events raised.
fn frames(client: &mut RaClient, ram: &[u8], n: usize) -> Vec<RaEvent> {
    let mut events = Vec::new();
    for _ in 0..n {
        client.do_frame(&mut |a| ram.get(usize::from(a)).copied().unwrap_or(0));
        events.extend(client.take_events());
    }
    events
}

fn login(client: &mut RaClient) -> Result<(), String> {
    let (log, done) = recorder();
    client.begin_login_token("User", "ApiToken", done);
    run_until(client, &[], "login", |_| !log.borrow().is_empty());
    assert_eq!(log.borrow().len(), 1, "one completion per request");
    log.borrow_mut().remove(0)
}

/// Any 16-byte header + PRG image identifies; the fake ignores the hash.
fn rom() -> Vec<u8> {
    let mut rom = vec![0u8; 16 + 0x4000];
    rom[..5].copy_from_slice(b"NES\x1a\x01");
    rom
}

/// Load the scripted game and wait for the load to finish either way.
fn load(client: &mut RaClient, ram: &[u8]) -> Result<(), String> {
    let (log, done) = recorder();
    client.begin_load_game(&rom(), done);
    run_until(client, ram, "game load", |_| !log.borrow().is_empty());
    assert_eq!(log.borrow().len(), 1, "one completion per request");
    log.borrow_mut().remove(0)
}

/// A logged-in client with the scripted game loaded.
fn loaded(server: &Shared, ram: &[u8]) -> RaClient {
    let mut client = client_with(server);
    login(&mut client).expect("the scripted login succeeds");
    load(&mut client, ram).expect("the scripted game loads");
    client
}

// ---- Our wrapper (no patch involved) --------------------------------------

/// A progress blob is a file on disk, so it can be cut short. The wrapper used
/// to call `rc_client_deserialize_progress`, which takes no length and tells
/// the library that 4 GiB are readable: a truncated blob was read past its end.
///
/// The slice here ends inside the blob, so the bytes behind it are valid memory
/// and the old call succeeds by reading them: a deterministic failure, where a
/// real file would have run into whatever follows the allocation.
#[test]
fn a_progress_blob_is_never_read_past_its_length() {
    let ram = [0u8; 8];
    let server = server_for(&game(&achievement("0xH0000=1"), "", ""));
    let mut client = loaded(&server, &ram);
    frames(&mut client, &ram, 4);

    let blob = client.serialize_progress();
    let mut read = |_: u16| 0u8;
    assert_eq!(client.deserialize_progress(&blob, &mut read), Ok(()));
    for cut in 1..blob.len() {
        assert!(
            client
                .deserialize_progress(&blob[..blob.len() - cut], &mut read)
                .is_err(),
            "a blob {cut} byte(s) short was accepted: the missing bytes were read"
        );
    }
    assert!(
        client.deserialize_progress(&[], &mut read).is_err(),
        "an empty blob is refused"
    );
}

/// A server, a proxy or a dropped connection can answer with no body at all.
/// rcheevos v12.5.0 looks at the body's first byte without checking its length,
/// and the pointer of an empty `Vec` is dangling (address 1), so the process
/// died with a segmentation fault. The wrapper now always passes a pointer to at
/// least one readable byte.
#[test]
fn an_empty_http_body_is_an_error_not_a_crash() {
    for status in [200, 204, 502, 504] {
        let server = server_for("");
        server
            .lock()
            .unwrap()
            .replies
            .insert("login2", (Vec::new(), status));
        let mut client = client_with(&server);
        let outcome = login(&mut client);
        assert!(
            outcome.is_err(),
            "HTTP {status} without a body: {outcome:?}"
        );
    }
}

// ---- 0001, rcheevos #554 --------------------------------------------------

/// The MD5 routines rcheevos links, to sign a hand-made progress blob the way
/// the library signs its own.
fn md5(data: &[u8]) -> [u8; 16] {
    // `md5_state_t`: count[2], abcd[4] (32-bit words), buf[64].
    #[repr(C)]
    struct State {
        count: [u32; 2],
        abcd: [u32; 4],
        buf: [u8; 64],
    }
    unsafe extern "C" {
        fn md5_init(state: *mut State);
        fn md5_append(state: *mut State, data: *const u8, len: std::os::raw::c_int);
        fn md5_finish(state: *mut State, digest: *mut u8);
    }
    let mut state = State {
        count: [0; 2],
        abcd: [0; 4],
        buf: [0; 64],
    };
    let mut digest = [0u8; 16];
    let len = i32::try_from(data.len()).expect("a small blob");
    // SAFETY: `State` mirrors the C struct, `data` is valid for `len` bytes and
    // `digest` for the 16 the routine writes.
    unsafe {
        md5_init(&raw mut state);
        md5_append(&raw mut state, data.as_ptr(), len);
        md5_finish(&raw mut state, digest.as_mut_ptr());
    }
    digest
}

/// The chunks of a progress blob, `(id, payload)`, after its 4-byte marker.
fn chunks(blob: &[u8]) -> Vec<([u8; 4], Vec<u8>)> {
    let mut out = Vec::new();
    let mut at = 4;
    while at < blob.len() {
        let id = blob[at..at + 4].try_into().unwrap();
        let size = u32::from_le_bytes(blob[at + 4..at + 8].try_into().unwrap()) as usize;
        out.push((id, blob[at + 8..at + 8 + size].to_vec()));
        at += 8 + size;
    }
    out
}

/// Put a blob back together, with a correct checksum.
fn assemble(marker: &[u8], parts: &[([u8; 4], Vec<u8>)]) -> Vec<u8> {
    let mut blob = marker.to_vec();
    for (id, payload) in parts {
        blob.extend_from_slice(id);
        if id == b"DONE" {
            blob.extend_from_slice(&16u32.to_le_bytes());
            let digest = md5(&blob);
            blob.extend_from_slice(&digest);
        } else {
            blob.extend_from_slice(&u32::try_from(payload.len()).unwrap().to_le_bytes());
            blob.extend_from_slice(payload);
        }
    }
    blob
}

/// A chunk that is shorter than what it must hold used to be completed from the
/// bytes of the next chunk, or from beyond the blob, because only the chunk's
/// own size was checked and never the reads inside it. The checksum does not
/// help: it is an MD5 of the same editable file.
#[test]
fn a_progress_chunk_cannot_read_beyond_itself() {
    let ram = [0u8; 8];
    let server = server_for(&game(&achievement("0xH0000=1.5._0xH0001=2"), "", ""));
    let mut client = loaded(&server, &ram);
    frames(&mut client, &ram, 4);
    let blob = client.serialize_progress();
    let parts = chunks(&blob);
    assert_eq!(
        assemble(&blob[..4], &parts),
        blob,
        "taking a blob apart and putting it together is the identity"
    );
    let mut read = |_: u16| 0u8;
    assert_eq!(client.deserialize_progress(&blob, &mut read), Ok(()));

    let mut tried = 0;
    for (i, (id, payload)) in parts.iter().enumerate() {
        // MREF holds whole records, so a shorter one is a valid shorter list.
        if id == b"DONE" || id == b"MREF" {
            continue;
        }
        for keep in 0..payload.len() {
            let mut cut = parts.clone();
            cut[i].1.truncate(keep);
            let forged = assemble(&blob[..4], &cut);
            tried += 1;
            assert!(
                client.deserialize_progress(&forged, &mut read).is_err(),
                "chunk {} cut to {keep} of {} bytes was accepted",
                String::from_utf8_lossy(id),
                payload.len()
            );
        }
    }
    assert!(tried > 0, "the blob held no chunk to cut: {parts:?}");
}

/// A chunk size near 4 GiB wrapped the 32-bit offset of the next chunk around
/// to a small number, which then passed the check against the blob's length.
#[test]
fn a_huge_progress_chunk_size_is_refused() {
    let ram = [0u8; 8];
    let server = server_for(&game(&achievement("0xH0000=1"), "", ""));
    let mut client = loaded(&server, &ram);
    frames(&mut client, &ram, 4);
    let blob = client.serialize_progress();
    let mut read = |_: u16| 0u8;
    for size in [u32::MAX, u32::MAX - 7, u32::MAX - 11, 0x8000_0000] {
        let mut forged = blob.clone();
        forged[8..12].copy_from_slice(&size.to_le_bytes());
        assert!(
            client.deserialize_progress(&forged, &mut read).is_err(),
            "a first chunk of {size} bytes was accepted"
        );
    }
}

// ---- 0002, rcheevos #553 --------------------------------------------------

/// An array of numbers where the API sends an array of objects. The parser
/// stopped at the first element but kept the array's length, so the caller went
/// on to use records that were never filled in (null titles, null definitions).
#[test]
fn an_array_of_numbers_is_not_an_array_of_achievements() {
    let bad_games = [
        game("1,2,3", "", ""),
        game(&achievement("0xH0000=1"), "7,8", ""),
        r#"{"Success":true,"GameId":1234,"Title":"T","ConsoleId":7,"ImageIconUrl":"","RichPresenceGameId":1234,"RichPresencePatch":"","Sets":[4,5]}"#.to_owned(),
    ];
    for bad in &bad_games {
        let server = server_for(bad);
        let mut client = client_with(&server);
        login(&mut client).unwrap();
        let outcome = load(&mut client, &[]);
        assert!(outcome.is_err(), "loaded {bad}: {outcome:?}");
    }

    for session in [
        r#"{"Success":true,"Unlocks":[1],"HardcoreUnlocks":[]}"#,
        r#"{"Success":true,"Unlocks":[],"HardcoreUnlocks":[2,3]}"#,
    ] {
        let server = server_for(&game(&achievement("0xH0000=1"), "", ""));
        server
            .lock()
            .unwrap()
            .replies
            .insert("startsession", (session.as_bytes().to_vec(), 200));
        let mut client = client_with(&server);
        login(&mut client).unwrap();
        let outcome = load(&mut client, &[]);
        assert!(outcome.is_err(), "accepted {session}: {outcome:?}");
    }
}

// ---- 0004, rcheevos #568, and 0005 (ours) ----------------------------------

fn state_of(client: &mut RaClient, id: u32) -> Option<u8> {
    client
        .achievement_list()
        .iter()
        .find(|a| a.id == id)
        .map(|a| a.state)
}

/// `count` conditions on as many different addresses.
fn wide_definition(count: usize) -> String {
    let conditions: Vec<String> = (0..count).map(|i| format!("0xH{i:05x}=1")).collect();
    conditions.join("_")
}

fn wide_leaderboard(count: usize) -> String {
    format!(
        r#"{{"ID":77,"Title":"L","Description":"d","Mem":"STA:{}::CAN:0=1::SUB:0=1::VAL:0xH0000","Format":"VALUE","LowerIsBetter":false,"Hidden":false}}"#,
        wide_definition(count)
    )
}

/// A list's capacity is a 16-bit number. For more than 32,768 new addresses the
/// next power of two is 65,536, which was stored as 0: the list was allocated
/// empty and the records were written past the end of the definition's buffer, a
/// heap overflow of server-chosen length.
#[test]
fn a_definition_with_33000_addresses_loads() {
    let server = server_for(&game(&achievement(&wide_definition(33_000)), "", ""));
    let mut client = loaded(&server, &[]);
    assert_eq!(
        state_of(&mut client, 5501),
        Some(1),
        "the achievement is active"
    );
}

/// More than 65,535 cannot be represented, so the definition is refused and the
/// rest of the game still loads. Upstream's change alone reports the error and
/// then parses into a null pointer at the two places in `rc_client` that load a
/// game (checked against its development branch); patch 0005 guards them.
#[test]
fn a_definition_with_65600_addresses_is_unsupported_not_a_crash() {
    let server = server_for(&game(&achievement(&wide_definition(65_600)), "", ""));
    let mut client = loaded(&server, &[]);
    assert_eq!(
        state_of(&mut client, 5501),
        Some(3),
        "the achievement is disabled"
    );

    let server = server_for(&game(
        &achievement("0xH0000=1"),
        &wide_leaderboard(65_600),
        "",
    ));
    let mut client = loaded(&server, &[]);
    assert_eq!(state_of(&mut client, 5501), Some(1));
    let boards = client.leaderboard_list();
    assert!(
        matches!(boards.as_slice(), [b] if b.id == 77 && b.state == 3),
        "the leaderboard is disabled: {boards:?}"
    );
}

// ---- 0006, rcheevos #570 --------------------------------------------------

/// Hold the worker at `name` until the returned sender is used or dropped.
fn gate(server: &Shared, name: &'static str) -> std::sync::mpsc::Sender<()> {
    let (tx, rx) = std::sync::mpsc::channel();
    server.lock().unwrap().gates.insert(name, rx);
    tx
}

/// Closing the game while its last unlock is on the way to the server: the
/// reply says that no achievements remain, and the library looked the set up in
/// a game that was gone (a null pointer).
#[test]
fn the_last_unlock_may_be_confirmed_after_the_game_is_closed() {
    let server = server_for(&game(&achievement("0xH0000=1"), "", ""));
    let answer = gate(&server, "awardachievement");
    let mut client = loaded(&server, &[0]);
    frames(&mut client, &[0], 4);
    run_until(&mut client, &[1], "the unlock is sent", |_| {
        server
            .lock()
            .unwrap()
            .seen
            .iter()
            .any(|m| m == "awardachievement")
    });
    client.unload_game();
    answer.send(()).unwrap();
    // The reply also carries the new score, which tells us it was handled.
    run_until(&mut client, &[1], "the reply arrives", |c| {
        c.user_info().is_some_and(|u| u.score == 15)
    });
}

// ---- 0007, rcheevos #577 --------------------------------------------------

/// `null` for a string the API always sends. It counted as present, and the null
/// pointer went on to `strlen` and the definition parser.
#[test]
fn a_null_title_or_definition_is_refused() {
    let whole = achievement("0xH0000=1");
    for (field, value) in [
        ("Title", r#""One""#),
        ("Description", r#""d""#),
        ("MemAddr", r#""0xH0000=1""#),
    ] {
        let bad = whole.replace(
            &format!(r#""{field}":{value}"#),
            &format!(r#""{field}":null"#),
        );
        assert_ne!(bad, whole);
        let server = server_for(&game(&bad, "", ""));
        let mut client = client_with(&server);
        login(&mut client).unwrap();
        let outcome = load(&mut client, &[]);
        assert!(outcome.is_err(), "{field} null: {outcome:?}");
    }
}

/// A deleted author is a real case, and stays accepted.
#[test]
fn a_null_author_still_loads() {
    let bad = achievement("0xH0000=1").replace(r#""Author":"a""#, r#""Author":null"#);
    let server = server_for(&game(&bad, "", ""));
    let mut client = loaded(&server, &[]);
    assert_eq!(state_of(&mut client, 5501), Some(1));
}

/// The JSON parser recurses for each nested array or object, with no limit: a
/// deep enough reply exhausted the stack.
#[test]
fn a_deeply_nested_reply_is_refused() {
    for open in ["[", r#"{"a":"#] {
        let server = server_for("");
        let body = format!(r#"{{"Success":true,"x":{}"#, open.repeat(400_000));
        server
            .lock()
            .unwrap()
            .replies
            .insert("login2", (body.into_bytes(), 200));
        let mut client = client_with(&server);
        assert!(login(&mut client).is_err());
    }
}

// ---- 0008, rcheevos #569 (one hunk) ----------------------------------------

/// A rich presence script that names a macro which does not exist prints
/// `[Unknown macro]` and the name. The length used for the copy was the length
/// the whole text would have had, not what fits the 256-byte scratch buffer it
/// was printed into, so a long name copied the stack behind that buffer into the
/// message.
///
/// Called directly with a 1024-byte buffer. [`RaClient::rich_presence`] and the
/// library's own ping both use 256 bytes, which hides the defect; a larger
/// buffer in either would have sent stack bytes to the server.
#[test]
fn a_long_unknown_macro_name_does_not_copy_the_stack() {
    let script = format!(r"Display:\n@{}(0xH0000)", "M".repeat(700));
    let server = server_for(&game(&achievement("0xH0000=1"), "", &script));
    let client = loaded(&server, &[]);
    let mut out = [0u8; 1024];
    // SAFETY: a valid client, and a buffer of the length passed.
    let len = unsafe {
        crate::ffi::rc_client_get_rich_presence_message(
            client.raw(),
            out.as_mut_ptr().cast(),
            out.len(),
        )
    };
    let text = String::from_utf8_lossy(&out[..len.min(out.len())]).into_owned();
    let shown = text.strip_prefix("[Unknown macro]").expect("the message");
    assert!(shown.bytes().all(|b| b == b'M'), "stack bytes: {text:?}");
    assert_eq!(len, 255, "what fits the scratch buffer");
}

// ---- 0009, rcheevos #581 --------------------------------------------------

/// The reply to an unlock was never freed. Most replies fit a buffer inside the
/// record and cost nothing; one with a long text leaked it. Twenty unlocks with
/// a 1 MiB reply each show it in glibc's own count of bytes in use.
///
/// That count covers the whole process and the other tests allocate megabytes
/// at the same time, so the measurement runs in a process of its own: this test
/// starts its own executable again, for this test alone.
///
/// The same patch frees the reply to a leaderboard entry, and 0010 frees the
/// ping request; those two were checked with a leak sanitizer only.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
#[test]
fn replies_to_unlocks_are_freed() {
    const CHILD: &str = "RUSTYNES_CHEEVOS_LEAK_CHILD";
    if std::env::var_os(CHILD).is_some() {
        measure_replies_to_unlocks();
        return;
    }
    let name = std::thread::current()
        .name()
        .expect("a test's name")
        .to_owned();
    let out = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", &name, "--test-threads=1", "--nocapture"])
        .env(CHILD, "1")
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success() && text.contains("1 passed"),
        "{}\n{text}\n{}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
}

#[cfg(all(target_os = "linux", target_env = "gnu"))]
fn measure_replies_to_unlocks() {
    const UNLOCKS: usize = 20;
    const REPLY: usize = 1 << 20;
    fn in_use() -> usize {
        // `mallinfo` and not `mallinfo2`, which needs glibc 2.33. Its counters
        // are 32-bit, far above the 20 MiB in question.
        // SAFETY: it only reads the allocator's counters.
        let info = unsafe { libc::mallinfo() };
        usize::try_from(info.uordblks).unwrap() + usize::try_from(info.hblkhd).unwrap()
    }

    let list: Vec<String> = (0..UNLOCKS)
        .map(|i| achievement("0xH0000=1").replace("5501", &(6000 + i).to_string()))
        .collect();
    let server = server_for(&game(&list.join(","), "", ""));
    let reply = AWARD.replace(
        r#""Success":true"#,
        &format!(r#""Success":true,"Error":"{}""#, "e".repeat(REPLY)),
    );
    server
        .lock()
        .unwrap()
        .replies
        .insert("awardachievement", (reply.into_bytes(), 200));
    let mut client = loaded(&server, &[0]);
    frames(&mut client, &[0], 4);
    let before = in_use();
    frames(&mut client, &[1], 1);
    // One worker answers in order, so when this login's reply has been handled
    // all replies to the unlocks before it have been too.
    login(&mut client).unwrap();
    let sent = {
        let st = server.lock().unwrap();
        st.seen.iter().filter(|m| *m == "awardachievement").count()
    };
    assert_eq!(sent, UNLOCKS, "every unlock was sent before the login");
    let grown = in_use().saturating_sub(before);
    assert!(
        grown < UNLOCKS * REPLY / 2,
        "{grown} bytes still in use after {UNLOCKS} replies of {REPLY}"
    );
}

// ---- 0011, rcheevos #582 --------------------------------------------------

/// A negative floating point value read as an unsigned one. The direct cast is
/// undefined in C: x86-64 happens to wrap, and 64-bit ARM (Apple silicon, every
/// phone) gives 0, so the same definition decided differently there. This test
/// can only fail on such a machine, or on any with
/// `-fsanitize=float-cast-overflow`.
#[test]
fn a_negative_float_wraps_when_read_as_unsigned() {
    /// `rc_typed_value_t`: a 4-byte union, then the type.
    #[repr(C)]
    struct TypedValue {
        bits: u32,
        kind: std::os::raw::c_char,
    }
    const UNSIGNED: std::os::raw::c_char = 1; // RC_VALUE_TYPE_UNSIGNED
    const SIGNED: std::os::raw::c_char = 2; // RC_VALUE_TYPE_SIGNED
    const FLOAT: std::os::raw::c_char = 3; // RC_VALUE_TYPE_FLOAT
    unsafe extern "C" {
        fn rc_typed_value_convert(value: *mut TypedValue, new_type: std::os::raw::c_char);
    }
    // The last rows are 0017 (ours): no integer of either kind holds them, and
    // the result is the one x86-64 always gave.
    const LOWEST: u32 = 0x8000_0000;
    for (float, to, wanted) in [
        (-1.0f32, UNSIGNED, u32::MAX),
        (-2.5, UNSIGNED, u32::MAX - 1),
        (3.75, UNSIGNED, 3),
        (4_000_000_000.0, UNSIGNED, 4_000_000_000),
        (-2.5, SIGNED, u32::MAX - 1),
        (1e20, UNSIGNED, 0),
        (f32::NEG_INFINITY, UNSIGNED, 0),
        (f32::NAN, UNSIGNED, 0),
        (4_000_000_000.0, SIGNED, LOWEST),
        (f32::INFINITY, SIGNED, LOWEST),
        (f32::NAN, SIGNED, LOWEST),
    ] {
        let mut value = TypedValue {
            bits: float.to_bits(),
            kind: FLOAT,
        };
        // SAFETY: `TypedValue` mirrors the C struct.
        unsafe { rc_typed_value_convert(&raw mut value, to) };
        assert_eq!(value.bits, wanted, "{float} to type {to}");
    }
}

// ---- 0012, rcheevos #586 --------------------------------------------------

/// Restoring progress recomputed the running sum of an `AddSource` chain
/// without its earlier terms, so the first frame after a restore compared the
/// wrong number: here the achievement was awarded, and sent to the server,
/// without being earned. Two chains, as in upstream's own tests.
#[test]
fn restored_progress_does_not_award_a_chained_condition() {
    let ram = [0u8, 1, 1, 1];
    for definition in [
        // delta(1) + delta(2) + delta(3) < 3, while each of them stays 1
        "A:d0xH0001_A:d0xH0002_d0xH0003<3",
        // delta(1) - delta(2) + delta(3) = 2, while the sum stays 1
        "A:d0xH0001_B:d0xH0002_d0xH0003=2",
    ] {
        let server = server_for(&game(&achievement(definition), "", ""));
        let mut first = loaded(&server, &ram);
        let events = frames(&mut first, &ram, 5);
        assert!(events.is_empty(), "{definition}: {events:?}");
        let blob = first.serialize_progress();
        drop(first);

        let mut second = loaded(&server, &ram);
        second
            .deserialize_progress(&blob, &mut |a| {
                ram.get(usize::from(a)).copied().unwrap_or(0)
            })
            .unwrap();
        let events = frames(&mut second, &ram, 3);
        assert!(events.is_empty(), "{definition} was awarded: {events:?}");
        assert!(
            !server
                .lock()
                .unwrap()
                .seen
                .iter()
                .any(|m| m == "awardachievement"),
            "{definition}: an unlock was sent"
        );
    }
}

// ---- 0013, rcheevos #588 --------------------------------------------------

/// A definition that ends in a bare `h` was read one byte past its end. The
/// result is the same error either way, so this shows only under an address
/// sanitizer, which the exact-size allocation of the `CString` lets it see.
#[test]
fn a_definition_ending_in_a_hex_marker_is_refused() {
    unsafe extern "C" {
        fn rc_trigger_size(definition: *const std::os::raw::c_char) -> std::os::raw::c_int;
    }
    for text in ["h", "H", "0xH0000=h"] {
        let definition = std::ffi::CString::new(text).unwrap();
        // SAFETY: a valid NUL-terminated string.
        let size = unsafe { rc_trigger_size(definition.as_ptr()) };
        assert!(size < 0, "{text} parsed ({size})");
    }
}

// ---- 0014, rcheevos #595 --------------------------------------------------

/// `@name`, a reference to a Lua function, was never implemented, yet it parsed
/// into an operand whose value was never set. Two of them in one definition were
/// then compared through that uninitialised pointer. It is an error now, and the
/// achievement is reported as unsupported instead of never triggering.
#[test]
fn a_function_reference_is_unsupported() {
    let server = server_for(&game(
        &achievement("A:@first_0xH0000=1_A:@second_0xH0001=1"),
        "",
        "",
    ));
    let mut client = loaded(&server, &[]);
    assert_eq!(state_of(&mut client, 5501), Some(3));
}

// ---- 0015 (ours) -----------------------------------------------------------

/// An unlock and a leaderboard entry wait to be sent again, and the user logs
/// out. The next attempt cannot be built without a user and is dropped, and the
/// record that had scheduled it leaked. Only a leak sanitizer sees that; this
/// also checks that nothing is sent for a user who has logged out.
///
/// Nothing here waits for time to pass: the one worker answers in order, so a
/// login that has completed shows that everything asked before it was handled,
/// and the back-off is ended by moving the library's clock.
#[test]
fn a_retry_after_logout_is_dropped() {
    use crate::ffi::rc_client_t;
    unsafe extern "C" {
        fn rc_client_set_get_time_millisecs_function(
            client: *mut rc_client_t,
            handler: extern "C" fn(*const rc_client_t) -> u64,
        );
        fn rc_client_enable_logging(
            client: *mut rc_client_t,
            level: std::os::raw::c_int,
            callback: extern "C" fn(*const std::os::raw::c_char, *const rc_client_t),
        );
    }
    const ERRORS: std::os::raw::c_int = 1; // RC_CLIENT_LOG_LEVEL_ERROR
    thread_local! {
        static LOG: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    }
    /// What the library reports, on the thread that called it.
    extern "C" fn keep(message: *const std::os::raw::c_char, _: *const rc_client_t) {
        LOG.with_borrow_mut(|log| log.push(crate::util::cstr_to_string(message)));
    }
    /// Later than any retry the real clock can have scheduled.
    extern "C" fn far_future(_: *const rc_client_t) -> u64 {
        u64::MAX / 2
    }
    /// Log in, handling replies but running no frame: a frame would send a retry
    /// that has become due.
    fn flush(client: &mut RaClient) {
        let (log, done) = recorder();
        client.begin_login_token("User", "ApiToken", done);
        let start = Instant::now();
        while log.borrow().is_empty() {
            assert!(start.elapsed() < LIMIT, "timed out: a login");
            client.poll_http_completions();
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(*log.borrow(), [Ok(())]);
    }

    let board = r#"{"ID":77,"Title":"L","Description":"d","Mem":"STA:0xH0001=1::CAN:0=1::SUB:0xH0001=2::VAL:0xH0000","Format":"VALUE","LowerIsBetter":false,"Hidden":false}"#;
    let server = server_for(&game(&achievement("0xH0000=1"), board, ""));
    for name in ["awardachievement", "submitlbentry"] {
        server
            .lock()
            .unwrap()
            .replies
            .insert(name, (b"busy".to_vec(), 503));
    }
    let sent = || {
        let st = server.lock().unwrap();
        ["awardachievement", "submitlbentry"].map(|n| st.seen.iter().filter(|m| *m == n).count())
    };
    let mut client = client_with(&server);
    client.set_hardcore_enabled(true); // casual mode submits no entries
    login(&mut client).unwrap();
    load(&mut client, &[0, 0]).unwrap();
    frames(&mut client, &[0, 0], 4);
    frames(&mut client, &[0, 1], 2);
    frames(&mut client, &[1, 2], 1);
    // The first flush handles the first refusals, each of which is retried at
    // once; the second handles the refusals of those, which schedules the next.
    flush(&mut client);
    flush(&mut client);
    assert_eq!(sent(), [2, 2]);

    client.logout();
    // SAFETY: a valid client, and two functions of the types rcheevos calls.
    unsafe {
        rc_client_enable_logging(client.raw(), ERRORS, keep);
        rc_client_set_get_time_millisecs_function(client.raw(), far_future);
    }
    client.idle(&mut |_| 0);
    let mut dropped = LOG.take();
    dropped.sort();
    assert!(
        matches!(dropped.as_slice(), [entry, unlock]
            if entry.starts_with("Error constructing submit leaderboard entry for leaderboard 77")
                && unlock.starts_with("Error constructing unlock request for achievement 5501")),
        "each retry was taken up and dropped: {dropped:?}"
    );
    flush(&mut client);
    assert_eq!(sent(), [2, 2], "and neither was sent");
}

// ---- 0017 (ours) -----------------------------------------------------------

/// A definition can read four bytes of memory as a floating point number, so a
/// game's RAM decides whether that is a number an integer can hold. Casting one
/// that is not (1e20 here, infinity, NaN) is undefined in C, and 64-bit ARM
/// gives another integer than x86-64. As with 0011, only such a machine or
/// `-fsanitize=float-cast-overflow` can fail this.
#[test]
fn a_float_no_integer_can_hold_reads_the_same_everywhere() {
    let script = r"Lookup:L\n0=zero\n*=other\n\nDisplay:\n@L(fF0000)";
    let server = server_for(&game(&achievement("0xH0005=1"), "", script));
    for value in [1e20f32, -1e20, f32::INFINITY, f32::NEG_INFINITY] {
        let ram = value.to_le_bytes();
        let mut client = loaded(&server, &ram);
        frames(&mut client, &ram, 2);
        assert_eq!(client.rich_presence(), "zero", "{value}");
    }
}
