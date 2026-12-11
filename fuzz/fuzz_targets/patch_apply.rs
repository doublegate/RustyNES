//! Fuzz target for the ROM soft-patch appliers — untrusted **file input**.
//!
//! The frontend applies IPS, UPS and BPS patches a user downloads to the raw
//! ROM bytes before the core sees them (`rustynes-frontend/src/patch.rs`).
//! Each applier must reject a malformed, truncated or hostile patch with its
//! typed `PatchError`: never panic, index out of bounds, overflow an offset or
//! allocate without bound (`MAX_PATCH_OUTPUT` caps the declared UPS/BPS output
//! size; an IPS record can address at most 16 MiB plus a 64 KiB run). None of
//! the three had a target until v3.7.4 (TI-1).
//!
//! `patch.rs` is compiled into this target by `#[path]` rather than through a
//! dependency on `rustynes-frontend`: the module depends only on `thiserror`,
//! while the frontend crate pulls in wgpu, winit and cpal, which would make
//! every sanitizer build of the fuzz crate build a GPU stack. The fuzzed code
//! is the frontend's own source file, byte for byte.
//!
//! UPS and BPS check a CRC-32 of the patch itself and of the source ROM before
//! they decode a single action, so raw input almost never reaches the decode
//! loops. The "framed" modes therefore prepend the encoded source size and
//! append a valid footer: source CRC over
//! the ROM, a target CRC taken from the input (so the final output check can
//! pass or fail), and the patch CRC over everything before it. The raw modes
//! keep the header and footer checks themselves under the fuzzer.
//!
//! Input layout: `data[0]` selects the mode, `data[1..3]` is a little-endian
//! ROM length (clamped to what is left), `data[3..7]` is the target CRC the
//! framed modes write into their footer, then the ROM, then the patch body.
//! The target CRC has its own bytes so that the fuzzer can steer the final
//! output check without mutating the action stream it is checking.
//!
//! | `data[0] % 7` | applier | patch bytes |
//! |---|---|---|
//! | 0 | `apply_ips` | as given |
//! | 1 | `apply_ips` | `PATCH` + body + `EOF` (+ `c0 c1 c2`, the CRC bytes mode 1 does not otherwise use, as a 3-byte truncation length when bit 3 of `data[0]` is set) |
//! | 2 | `apply_ups` | as given |
//! | 3 | `apply_ups` | `UPS1` + source size + body + valid footer |
//! | 4 | `apply_bps` (and `bps_metadata`) | as given |
//! | 5 | `apply_bps` (and `bps_metadata`) | `BPS1` + source size + body + valid footer |
//! | 6 | `detect_and_apply` | as given, extension from `data[0] / 7 % 4` (`ips`, `UPS`, `bps`, unknown) |
//!
//! Mode 1 is the one that reaches IPS RLE records (a record with length 0)
//! quickly, since the fuzzer no longer has to discover the magic.
//!
//! Any patch that applies must produce output no larger than the bound its
//! format allows.
//!
//! Run with:
//!     cargo +nightly fuzz run patch_apply
//!
//! Per `docs/testing-strategy.md` §Layer 5.

#![no_main]

use libfuzzer_sys::fuzz_target;

#[allow(dead_code)]
#[path = "../../crates/rustynes-frontend/src/patch.rs"]
mod patch;

/// The bound `patch.rs` enforces on declared UPS/BPS output sizes (its own
/// constant, not a copy).
const MAX_PATCH_OUTPUT: usize = patch::MAX_PATCH_OUTPUT;

/// IPS can only grow a ROM to its largest addressable byte: a 24-bit offset
/// plus a 16-bit length (or RLE run).
const MAX_IPS_OUTPUT: usize = 0xFF_FFFF + 0xFFFF;

/// Standard reflected CRC-32 (IEEE, polynomial `0xEDB8_8320`), the checksum UPS
/// and BPS footers carry. `patch.rs` keeps its own copy private, so the
/// harness computes the footers itself.
fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFF_u32;
    for &byte in data {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

/// Append `n` in the UPS/BPS variable-width encoding (base 128, little
/// endian, with the "subtract one after each continuation" step and the high
/// bit marking the LAST byte).
fn push_vlv(mut n: u64, out: &mut Vec<u8>) {
    loop {
        let low = (n & 0x7F) as u8;
        n >>= 7;
        if n == 0 {
            out.push(0x80 | low);
            return;
        }
        out.push(low);
        n -= 1;
    }
}

/// `magic` + the encoded source size (`rom.len()`) + `body` + a footer the
/// UPS/BPS header checks accept: source CRC over `rom`, `target_crc`, then
/// the CRC of everything before it. Prepending the source size means the
/// fuzzer does not have to rediscover it inside `body` before any source
/// read, copy or XOR is reachable.
fn framed(magic: &[u8], body: &[u8], rom: &[u8], target_crc: u32) -> Vec<u8> {
    let mut p = Vec::with_capacity(magic.len() + 10 + body.len() + 12);
    p.extend_from_slice(magic);
    push_vlv(rom.len() as u64, &mut p);
    p.extend_from_slice(body);
    p.extend_from_slice(&crc32(rom).to_le_bytes());
    p.extend_from_slice(&target_crc.to_le_bytes());
    let patch_crc = crc32(&p);
    p.extend_from_slice(&patch_crc.to_le_bytes());
    p
}

fuzz_target!(|data: &[u8]| {
    let [sel, lo, hi, c0, c1, c2, c3, rest @ ..] = data else {
        return;
    };
    // At most 65,535 bytes: enough for every code path, small enough to keep
    // each run fast.
    let rom_len = usize::from(u16::from_le_bytes([*lo, *hi])).min(rest.len());
    let (rom, body) = rest.split_at(rom_len);
    let target_crc = u32::from_le_bytes([*c0, *c1, *c2, *c3]);

    let (result, bound) = match sel % 7 {
        0 => (patch::apply_ips(rom, body), MAX_IPS_OUTPUT),
        1 => {
            let mut p = Vec::with_capacity(body.len() + 11);
            p.extend_from_slice(b"PATCH");
            p.extend_from_slice(body);
            p.extend_from_slice(b"EOF");
            if sel & 0x08 != 0 {
                // Its own three bytes, not the body's last three (v3.7.4
                // audit of #705's final Antigravity round): those coupled the
                // truncation length to the final IPS record, and gave fewer
                // than three bytes when the body was shorter.
                p.extend_from_slice(&[*c0, *c1, *c2]);
            }
            (patch::apply_ips(rom, &p), MAX_IPS_OUTPUT)
        }
        2 => (patch::apply_ups(rom, body), MAX_PATCH_OUTPUT),
        3 => {
            let p = framed(b"UPS1", body, rom, target_crc);
            (patch::apply_ups(rom, &p), MAX_PATCH_OUTPUT)
        }
        4 => {
            let _ = patch::bps_metadata(body);
            (patch::apply_bps(rom, body), MAX_PATCH_OUTPUT)
        }
        5 => {
            let p = framed(b"BPS1", body, rom, target_crc);
            let _ = patch::bps_metadata(&p);
            (patch::apply_bps(rom, &p), MAX_PATCH_OUTPUT)
        }
        _ => {
            let ext = ["ips", "UPS", "bps", "xdelta"][usize::from(sel / 7 % 4)];
            // `detect_and_apply` dispatches on the extension alone, so an
            // `ips` result is held to IPS's own, tighter bound (v3.7.4 audit
            // of #705's final Antigravity round).
            let bound = if ext.eq_ignore_ascii_case("ips") {
                MAX_IPS_OUTPUT
            } else {
                MAX_PATCH_OUTPUT
            };
            (patch::detect_and_apply(rom, body, ext), bound)
        }
    };

    if let Ok(out) = result {
        assert!(
            out.len() <= bound,
            "patched output of {} bytes exceeds the format bound {bound}",
            out.len()
        );
    }
});
