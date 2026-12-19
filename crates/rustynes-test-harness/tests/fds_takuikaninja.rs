//! BIOS-gated smoke tests against `TakuikaNinja`'s FDS hardware-verification
//! probes (`FDS-Mirroring-Test`, `FDS-4023-Test`, `FDS-Audio-Registers`,
//! `FDS-4030D1-Addr` — see the `NESdev` Wiki "Emulator tests" page).
//!
//! None of these four ROMs carries an explicit permissive license (no
//! `LICENSE` file, nothing stated in any README as of this writing), so
//! unlike the rest of `tests/roms/` they are **not committed** — they live
//! gitignored under `tests/roms/external/fds-takuikaninja/`, the same
//! copyright-ambiguous staging convention used for commercial ROM dumps.
//! Every test here is a no-op skip (with a printed notice) unless both the
//! real FDS BIOS (`RUSTYNES_FDS_BIOS`, mirroring `fds.rs`) and the specific
//! probe disk are present on disk, so CI stays clean by default.
//!
//! These check `crates/rustynes-mappers/src/fds.rs` against a second,
//! hardware-verified oracle. Since v3.7.6 the mirroring probe's three verdicts
//! are asserted, and the `$4023` probe's start-up dump is compared with the
//! author's capture from a Twin Famicom; both had shown real gaps. The audio
//! probe shows values that change by the frame, so it is only run.
//!
//! `FDS-4030D1-Addr` in particular probes the FDS DRAM-refresh-watchdog IRQ
//! (`$4030.D1`). Before v3.7.4 `RustyNES` did not model the watchdog and the
//! probe printed `XXXX` (no watchdog IRQ observed) in its address fields.
//! v3.7.4 wave 3C (AO-5 / ACC-05) implements it from the `NESdev` Wiki text,
//! and [`fds_4030d1_addr_with_real_bios`] now asserts that the fields hold
//! real addresses: four hex digits each (no `X`), inside PRG-RAM (the
//! watchdog only fires while code runs from `$6000-$DFFF`). The exact
//! addresses are this core's output, not a hardware capture, so they are
//! printed and recorded, not pinned.
//!
//! Run all four (real BIOS + all four probe disks present):
//! ```text
//! RUSTYNES_FDS_BIOS=/path/to/disksys.rom \
//!   cargo test -p rustynes-test-harness --features test-roms --test fds_takuikaninja -- --nocapture
//! ```

#![cfg(feature = "test-roms")]

use rustynes_core::Nes;

const BIOS_LEN: usize = 0x2000;

/// Shared skip-gated runner: reads the BIOS + the named probe disk from
/// `tests/roms/external/fds-takuikaninja/`, constructs, runs `frames`
/// frames, and prints a diagnostic. Returns early (with an `eprintln!` skip
/// notice) if either file is absent — the CI convention already established
/// by `fds_irq_tests_with_real_bios`.
fn run_probe(test_name: &str, rom_filename: &str, frames: u64) -> Option<Nes> {
    let Ok(bios_path) = std::env::var("RUSTYNES_FDS_BIOS") else {
        eprintln!(
            "SKIP {test_name}: set RUSTYNES_FDS_BIOS=/path/to/disksys.rom to run the \
             TakuikaNinja FDS probes (BIOS is never committed)."
        );
        return None;
    };
    let bios = match std::fs::read(&bios_path) {
        Ok(b) if b.len() == BIOS_LEN => b,
        Ok(b) => {
            eprintln!(
                "SKIP {test_name}: BIOS at {bios_path} is {} bytes, expected {BIOS_LEN}.",
                b.len()
            );
            return None;
        }
        Err(e) => {
            eprintln!("SKIP {test_name}: cannot read {bios_path}: {e}");
            return None;
        }
    };

    let disk_path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/roms/external/fds-takuikaninja")
        .join(rom_filename);
    let disk = match std::fs::read(&disk_path) {
        Ok(d) => d,
        Err(e) => {
            eprintln!(
                "SKIP {test_name}: cannot read {}: {e} (fetch it from the TakuikaNinja \
                 GitHub release and place it there — see this file's module doc).",
                disk_path.display()
            );
            return None;
        }
    };

    let mut nes = Nes::from_disk(&disk, &bios).expect("FDS construct with real BIOS");
    for _ in 0..frames {
        nes.run_frame();
    }
    eprintln!(
        "{test_name}: ran {frames} frames with real BIOS ({rom_filename}). Mapper debug: {:?}",
        nes.mapper_info()
    );
    Some(nes)
}

/// `FDS-Mirroring-Test`: `$4025.D3` write, `$4030.D3` read, and the
/// previously-undocumented `$4023.D0=0` nametable-arrangement reset. Its README
/// says original hardware passes all three. `RustyNES` passed only the first
/// until v3.7.6.
#[test]
fn fds_mirroring_test_with_real_bios() {
    let Some(nes) = run_probe(
        "fds_mirroring_test_with_real_bios",
        "mirroring-test.fds",
        600,
    ) else {
        return;
    };
    // The probe prints with ASCII tiles, one verdict per line.
    for (row, line) in [(8, "$4025.D3 W"), (10, "$4030.D3 R"), (12, "$4023.D0=0")] {
        let verdict = &nes.vram()[row * 32 + 20..row * 32 + 24];
        assert_eq!(verdict, b"Pass", "{line}");
    }
}

/// `FDS-4023-Test`: read-only register states ($4020-$409F) while toggling
/// bits 0/1 of `$4023`. Its start-up screen is compared with the author's
/// capture from a Twin Famicom (`NESdev` forum thread 26313) at the addresses
/// nothing drives, which read the open bus, `$40`.
#[test]
fn fds_4023_test_with_real_bios() {
    let Some(nes) = run_probe("fds_4023_test_with_real_bios", "4023-test.fds", 600) else {
        return;
    };
    // Eight rows of sixteen bytes, each drawn as the tile of that number.
    let vram = nes.vram();
    let dump = |addr: usize| vram[(12 + (addr - 0x4020) / 16) * 32 + 8 + addr % 16];
    for addr in 0x4020..=0x409F {
        match addr {
            0x4030 => assert_eq!(dump(addr), 0x08, "$4030: only D3 set"),
            0x4033 => assert_eq!(dump(addr), 0xFF, "$4033"),
            0x4032 => assert_eq!(dump(addr), 0x42, "$4032: motor off, disk in"),
            // $4031 is whatever byte came last, and $4091-$4097 depend on what
            // the sound unit powered up with.
            0x4031 | 0x4091..=0x4097 => {}
            0x4040..=0x407F | 0x4090 => {
                assert_eq!(dump(addr) & 0xC0, 0x40, "${addr:04X}: bits 7-6");
            }
            _ => assert_eq!(dump(addr), 0x40, "${addr:04X}: the open bus"),
        }
    }
}

/// `FDS-Audio-Registers`: FDS audio register readback while toggling
/// `$4023.D1` during wavetable playback.
#[test]
fn fds_audio_registers_with_real_bios() {
    run_probe(
        "fds_audio_registers_with_real_bios",
        "audio-registers.fds",
        600,
    );
}

/// The FDS BIOS font the probe prints with: `$00-$09` are `0-9`, `$0A-$23`
/// are `A-Z`, so `X` is `$21`; `$24` is the blank tile.
const TILE_X: u8 = 0x21;

/// Where the probe prints its two 4-digit address fields: nametable rows 14
/// and 15, columns 14-17 (read from the screen this core renders; the same
/// cells held `XXXX` before the watchdog existed).
const ADDR_ROWS: [usize; 2] = [14, 15];
const ADDR_COL: usize = 14;

/// `FDS-4030D1-Addr`: the return addresses of the DRAM-refresh-watchdog
/// IRQs the probe observes through `$4030.D1`. `XXXX` in a field means no
/// watchdog IRQ was seen, i.e. the watchdog is absent (v3.7.4 wave 3C,
/// AO-5 / ACC-05: it is not any more).
#[test]
fn fds_4030d1_addr_with_real_bios() {
    let Some(nes) = run_probe("fds_4030d1_addr_with_real_bios", "4030d1-addr.fds", 600) else {
        return;
    };
    // The probe never scrolls, so the visible screen is CIRAM page 0.
    let nt = &nes.vram()[..0x3C0];
    for row in ADDR_ROWS {
        let cells = &nt[row * 32 + ADDR_COL..row * 32 + ADDR_COL + 4];
        assert!(
            !cells.contains(&TILE_X),
            "row {row}: `X` in the address field, the probe saw no watchdog IRQ (XXXX)"
        );
        assert!(
            cells.iter().all(|&t| t <= 0x0F),
            "row {row}: address field is not four hex digits: {cells:02X?}"
        );
        let addr = cells.iter().fold(0u16, |a, &t| (a << 4) | u16::from(t));
        eprintln!("fds_4030d1_addr_with_real_bios: row {row} address ${addr:04X}");
        assert!(
            (0x6000..=0xDFFF).contains(&addr),
            "row {row}: ${addr:04X} is outside PRG-RAM, where the watchdog fires"
        );
    }
}
