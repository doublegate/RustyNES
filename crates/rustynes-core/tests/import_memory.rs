// SPDX-License-Identifier: GPL-3.0-or-later
//! What it costs to refuse another emulator's movie for its length (v3.8.4).
//!
//! Some of those formats are dense: four bytes of an `.fcm` stand for 16 million frames, most
//! of a gibibyte once decoded. That a file is refused is not enough. The importers have to
//! know before they build it, and this test measures that they do. One test alone in its
//! file, because the count is the process's.

// The allocator below is the one way to see an allocation that is gone again.
#![allow(unsafe_code)]

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

use rustynes_core::{bk2_interop, legacy_movie, movie_interop};

/// The longest movie that is taken (`movie::MAX_IMPORTED_FRAMES`).
const MAX_IMPORTED_FRAMES: usize = 1 << 22;

/// The system's allocator, with the bytes in use and the most there were counted.
struct Counted;

static NOW: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

// SAFETY: both methods pass their arguments to `System` unchanged and give back what it gives,
// so `System` keeps the contract of `GlobalAlloc` for them; the counters touch no memory of an
// allocation. `realloc` is the trait's own, which goes through these two.
unsafe impl GlobalAlloc for Counted {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let now = NOW.fetch_add(layout.size(), Relaxed) + layout.size();
        PEAK.fetch_max(now, Relaxed);
        // SAFETY: the caller's promises about `layout` are the ones `System` asks for.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        NOW.fetch_sub(layout.size(), Relaxed);
        // SAFETY: `ptr` came from `alloc` above, so from `System`, with this `layout`.
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static ALLOCATOR: Counted = Counted;

/// The most bytes `f` had in use at once, above what there was before.
fn peak_of(f: impl FnOnce()) -> usize {
    let before = NOW.load(Relaxed);
    PEAK.store(before, Relaxed);
    f();
    PEAK.load(Relaxed) - before
}

#[test]
fn a_movie_that_is_too_long_is_refused_before_it_is_built() {
    const SHA: [u8; 32] = [0; 32];
    let too_long = |why: String| assert!(why.contains("19 hours"), "{why}");
    let mut costs = Vec::new();

    // `.fcm`: 36 bytes and a stream, without a frame count in the header, or with too high a
    // one. A delta of 16.7 million frames at once, and one that comes after many short ones.
    let short = [0xC0, 0xFF, 0xFF].repeat(MAX_IMPORTED_FRAMES / 0x1_0000);
    for (name, stream) in [
        ("fcm, one delta", vec![0xE0, 0xFF, 0xFF, 0xFF]),
        ("fcm, many deltas", [&short[..], &[0x80]].concat()),
    ] {
        for count in [0u32, u32::MAX] {
            let mut fcm = vec![0u8; 0x40];
            fcm[..4].copy_from_slice(b"FCM\x1A");
            fcm[4] = 2;
            fcm[8] = 0x02;
            fcm[0x0C..0x10].copy_from_slice(&count.to_le_bytes());
            fcm[0x1C..0x20].copy_from_slice(&0x40u32.to_le_bytes());
            fcm.extend_from_slice(&stream);
            costs.push((
                name,
                peak_of(|| too_long(legacy_movie::import_fcm(&fcm, SHA).unwrap_err().to_string())),
            ));
        }
    }
    // The text formats, a line for each frame.
    let lines = |head: &str, line: &str| head.to_owned() + &line.repeat(MAX_IMPORTED_FRAMES + 1);
    let fm2 = lines("version 3\n", "|0|........|........||\n");
    costs.push((
        "fm2",
        peak_of(|| {
            too_long(
                movie_interop::import_fm2(&fm2, SHA)
                    .unwrap_err()
                    .to_string(),
            );
        }),
    ));
    drop(fm2);
    let log = lines("LogKey:#Reset|#P1 A|\n", "|.|.|\n");
    costs.push((
        "bk2",
        peak_of(|| {
            too_long(
                bk2_interop::import_bk2("Platform NES\n", &log, SHA)
                    .unwrap_err()
                    .to_string(),
            );
        }),
    ));
    for (name, cost) in &costs {
        println!("{name}: {cost} bytes");
    }
    assert!(costs.iter().all(|&(_, cost)| cost < 64 * 1024), "{costs:?}");
}
