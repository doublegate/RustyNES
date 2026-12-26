//! G2, the EPSM register path (v3.7.5 plan, deliverable D5).
//!
//! Drives the committed `tests/roms/epsm/` ROMs (CC0-1.0, rebuilt by
//! `tests/roms/epsm/build.py`) through the whole emulator and reads the
//! `YMF288`'s registers afterwards:
//!
//! * `epsm_direct.nes` writes a fixed table through `$401C-$401F`;
//! * `epsm_universal.nes` writes the same table through the universal `$4016`
//!   `OUT1` protocol, every store a long write, so it must arrive intact on
//!   either CPU/APU parity;
//! * `epsm_parity.nes` aligns the CPU with the nesdev wiki's OAM DMA sync,
//!   then makes short (not long) `$4016` stores whose write cycle is on a
//!   known parity. GET-cycle stores must be latched as written; PUT-cycle
//!   stores must be latched from the next cycle's opcode fetch. `DEC` and
//!   `ASL $4016` check that a PUT-cycle value replaced on the next cycle
//!   never reaches the OUT1 pin.
//! * `epsm_parity_dmc.nes` is the same experiment after the wiki's DMC DMA
//!   sync, padded by three cycles: the wiki says that sync leaves a PUT
//!   cycle, but `MesenCE` 2.2.1 and `RustyNES` both leave a GET cycle
//!   (`T-EPSM-DMC-SYNC-PARITY`; hardware not yet checked).
//! * `epsm_sync_probe.nes` measures which parity each sync leaves without
//!   the EPSM, by the wiki's controller-strobe method; `MesenCE` 2.2.1, run
//!   as a black box, gives `00 0F 00 0F`.
//!
//! The expected writes come from the `.txt` tables `build.py` writes next to
//! the ROMs, so they live in one place. Also: the chip is attached only for a
//! valid NES 2.0 header naming the EPSM.

use rustynes_core::Nes;
use rustynes_core::rustynes_apu::ymf288::{Bank, Ymf288};

const DIRECT: &[u8] = include_bytes!("../../../tests/roms/epsm/epsm_direct.nes");
const UNIVERSAL: &[u8] = include_bytes!("../../../tests/roms/epsm/epsm_universal.nes");
const PARITY: &[u8] = include_bytes!("../../../tests/roms/epsm/epsm_parity.nes");
const PARITY_DMC: &[u8] = include_bytes!("../../../tests/roms/epsm/epsm_parity_dmc.nes");
const SYNC_PROBE: &[u8] = include_bytes!("../../../tests/roms/epsm/epsm_sync_probe.nes");
const WRITES: &str = include_str!("../../../tests/roms/epsm/epsm_writes.txt");
const PARITY_WRITES: &str = include_str!("../../../tests/roms/epsm/epsm_parity_writes.txt");

/// Parse a `bank register value` table (`A 40 5A` per line).
fn table(text: &str) -> Vec<(Bank, u8, u8)> {
    text.lines()
        .map(|line| {
            let mut parts = line.split_whitespace();
            let bank = match parts.next() {
                Some("A") => Bank::A,
                Some("B") => Bank::B,
                other => panic!("bad bank {other:?} in {line:?}"),
            };
            let mut hex = || u8::from_str_radix(parts.next().expect(line), 16).expect(line);
            (bank, hex(), hex())
        })
        .collect()
}

/// Run `rom` long enough for every write (a few frames) and return a copy
/// of its chip.
fn run(rom: &[u8]) -> Ymf288 {
    let mut nes = Nes::from_rom(rom).expect("the EPSM ROM loads");
    for _ in 0..8 {
        nes.run_frame();
    }
    nes.epsm().expect("the header names the EPSM").clone()
}

/// The last value written to each register, as the table says.
fn assert_table(chip: &Ymf288, writes: &[(Bank, u8, u8)], rom: &str) {
    assert!(!writes.is_empty(), "{rom}: empty table");
    for &(bank, register, _) in writes {
        let last = writes
            .iter()
            .rev()
            .find(|&&(b, r, _)| b == bank && r == register)
            .map(|&(_, _, v)| v)
            .unwrap();
        // Bank B $10 keeps only its mask bits (D7 is a command).
        let stored = if bank == Bank::B && register == 0x10 {
            last & 0x03
        } else {
            last
        };
        assert_eq!(
            chip.register(bank, register),
            stored,
            "{rom}: {bank:?} ${register:02X}"
        );
    }
}

#[test]
fn direct_addresses_deliver_every_write() {
    assert_table(&run(DIRECT), &table(WRITES), "epsm_direct");
}

#[test]
fn universal_long_writes_deliver_every_write() {
    assert_table(&run(UNIVERSAL), &table(WRITES), "epsm_universal");
}

#[test]
fn both_access_methods_leave_the_same_registers() {
    let (direct, universal) = (run(DIRECT), run(UNIVERSAL));
    for bank in [Bank::A, Bank::B] {
        for register in 0..=0xFF_u8 {
            assert_eq!(
                direct.register(bank, register),
                universal.register(bank, register),
                "{bank:?} ${register:02X}"
            );
        }
    }
}

/// GET-cycle stores are latched as written; PUT-cycle stores are latched
/// from the next opcode fetch, so their stored write ($40 = $5A) never
/// arrives and the followers' bits ($A8 = $6E) do instead.
#[test]
fn out1_timing_follows_the_cpu_apu_parity() {
    parity_experiment(PARITY, "epsm_parity");
}

/// The same experiment after the DMC DMA sync plus a 3-cycle pad, which is
/// where the reference emulator puts the next PUT cycle (see the sync probe
/// below; `T-EPSM-DMC-SYNC-PARITY` records that the wiki says otherwise).
#[test]
fn out1_timing_after_the_dmc_dma_sync() {
    parity_experiment(PARITY_DMC, "epsm_parity_dmc");
}

fn parity_experiment(rom: &[u8], name: &str) {
    let chip = run(rom);
    let expected = table(PARITY_WRITES);
    assert_table(&chip, &expected, name);
    assert!(expected.contains(&(Bank::A, 0x41, 0x3C)), "GET experiment");
    assert!(expected.contains(&(Bank::A, 0xA8, 0x6E)), "PUT experiment");
    // DEC $4016, OUT1 high: $40 on a PUT cycle, then $3F on the GET cycle.
    // The pin is updated on GET cycles only, so it never falls, and the next
    // store completes address $45 from the first rise.
    assert!(expected.contains(&(Bank::A, 0x45, 0x55)), "DEC experiment");
    // ASL $4016, OUT1 high: $40 then $80, both low: one falling edge, from
    // the second write, so the address is $48.
    assert!(expected.contains(&(Bank::A, 0x48, 0x66)), "ASL experiment");
    for (bank, register, wrong) in [
        (Bank::A, 0x43, "DEC: a replaced PUT write reached the pin"),
        (Bank::B, 0x00, "DEC: the replaced write made a second rise"),
        (Bank::A, 0x44, "RMW: the dummy write was latched"),
    ] {
        assert_eq!(chip.register(bank, register), 0x00, "{wrong}");
    }
    assert_eq!(
        chip.register(Bank::A, 0x40),
        0x00,
        "the PUT-cycle stored write leaked"
    );
}

/// The chip is attached only for a valid NES 2.0 header with console type 3
/// and extended console type `$4` (docs/epsm.md, "Header and attachment").
#[test]
fn attachment_needs_the_nes2_epsm_header() {
    assert!(Nes::from_rom(DIRECT).unwrap().epsm().is_some());
    // Extended console type other than $4.
    let mut other = DIRECT.to_vec();
    other[13] = 0x03;
    assert!(
        Nes::from_rom(&other).unwrap().epsm().is_none(),
        "ext type 3"
    );
    // Console type 0 (NES) with the byte-13 nibble still $4.
    let mut plain = DIRECT.to_vec();
    plain[7] &= !0x03;
    assert!(
        Nes::from_rom(&plain).unwrap().epsm().is_none(),
        "console type 0"
    );
    // An iNES 1.0 header whose byte 7 has bits 0-1 = 3: never the EPSM.
    let mut ines = DIRECT.to_vec();
    ines[7] = 0x03;
    for byte in &mut ines[8..16] {
        *byte = 0;
    }
    assert!(Nes::from_rom(&ines).unwrap().epsm().is_none(), "iNES 1.0");
}

/// No EPSM header, no writes: `$401C-$401F` stay inert and a ROM without the
/// chip runs as before.
#[test]
fn a_rom_without_the_epsm_has_no_chip() {
    let mut plain = DIRECT.to_vec();
    plain[7] = 0x08; // NES 2.0, console type 0
    plain[13] = 0x00;
    let mut nes = Nes::from_rom(&plain).unwrap();
    for _ in 0..8 {
        nes.run_frame();
    }
    assert!(nes.epsm().is_none());
}

/// The chip runs at exactly 8 MHz against the NES master clock: over any
/// interval, chip cycles = CPU cycles * 12 master clocks * 352 / 945 on
/// NTSC (8 MHz over 236.25/11 MHz), within the one cycle the integer
/// accumulator can owe.
#[test]
fn the_chip_is_clocked_at_8_mhz_against_the_master_clock() {
    let mut nes = Nes::from_rom(DIRECT).unwrap();
    for _ in 0..4 {
        nes.run_frame();
    }
    let (c1, e1) = (nes.cycle(), nes.epsm().unwrap().elapsed_cycles());
    for _ in 0..60 {
        nes.run_frame();
    }
    let (c2, e2) = (nes.cycle(), nes.epsm().unwrap().elapsed_cycles());
    let want = (c2 - c1) * 12 * 352 / 945;
    assert!(
        (e2 - e1).abs_diff(want) <= 1,
        "chip ran {} cycles, want {want}",
        e2 - e1
    );
    // About one second of NTSC time is about eight million chip cycles.
    assert!((7_900_000..8_100_000).contains(&(e2 - e1)), "{}", e2 - e1);
}

/// Every register of both banks, for comparing two chips.
fn registers(chip: &Ymf288) -> Vec<u8> {
    [Bank::A, Bank::B]
        .into_iter()
        .flat_map(|bank| (0..=255).map(move |i| (bank, i)))
        .map(|(bank, i)| chip.register(bank, i))
        .collect()
}

/// A power cycle equals a fresh boot for the EPSM too: registers, clock and
/// the universal protocol's half-finished state all return to power-on.
#[test]
fn a_power_cycle_returns_the_epsm_to_its_power_on_state() {
    let fresh = Nes::from_rom(UNIVERSAL).unwrap();
    let mut nes = Nes::from_rom(UNIVERSAL).unwrap();
    for _ in 0..8 {
        nes.run_frame();
    }
    assert_ne!(
        registers(nes.epsm().unwrap()),
        registers(fresh.epsm().unwrap()),
        "the ROM wrote something to clear"
    );
    nes.power_cycle();
    let (chip, want) = (nes.epsm().unwrap(), fresh.epsm().unwrap());
    assert_eq!(registers(chip), registers(want), "registers survived");
    assert_eq!(
        chip.elapsed_cycles(),
        want.elapsed_cycles(),
        "clock survived"
    );
    // And the second boot runs exactly as the first did.
    for _ in 0..8 {
        nes.run_frame();
    }
    let once = run(UNIVERSAL);
    let twice = nes.epsm().unwrap();
    assert_eq!(registers(twice), registers(&once));
    assert_eq!(twice.elapsed_cycles(), once.elapsed_cycles());
}

/// The CPU overclock keeps both access methods working and leaves the chip
/// at 8 MHz. A long write holds its bits for the store and the next CPU
/// access, so the delayed edge must latch the next access, not a later one.
#[test]
fn the_overclock_keeps_every_write_and_the_chip_clock() {
    let writes = table(WRITES);
    for k in 2..=4 {
        for (rom, name) in [(DIRECT, "direct"), (UNIVERSAL, "universal")] {
            let mut nes = Nes::from_rom(rom).unwrap();
            nes.set_cpu_overclock(k);
            for _ in 0..8 {
                nes.run_frame();
            }
            let chip = nes.epsm().unwrap();
            assert_table(chip, &writes, &format!("{name} at {k}x"));
            let stock = run(rom).elapsed_cycles();
            // Frame ends differ by at most an instruction or two.
            assert!(
                chip.elapsed_cycles().abs_diff(stock) < 500,
                "{name} at {k}x: {} chip cycles, stock {stock}",
                chip.elapsed_cycles()
            );
        }
    }
}

/// The reset button does not reach the chip: its registers and clock run on.
#[test]
fn the_reset_button_leaves_the_epsm_alone() {
    let mut nes = Nes::from_rom(DIRECT).unwrap();
    for _ in 0..8 {
        nes.run_frame();
    }
    let before = nes.epsm().unwrap().clone();
    nes.reset();
    let after = nes.epsm().unwrap();
    assert_eq!(registers(after), registers(&before));
    let at_reset = after.elapsed_cycles();
    assert!(at_reset >= before.elapsed_cycles());
    nes.run_frame();
    let frame = nes.epsm().unwrap().elapsed_cycles() - at_reset;
    // A frame is a sixtieth of a second of the 8 MHz clock.
    assert!((130_000..136_000).contains(&frame), "{frame} cycles");
}

/// The CPU's own reads of `$401C-$401F`: `LDA $401C` leaves the last byte it
/// fetched, `$40`, on the bus, and that is what it reads.
#[test]
fn cpu_reads_of_the_direct_addresses_are_open_bus() {
    let mut rom = DIRECT.to_vec();
    let end = 16 + usize::from(rom[4]) * 0x4000;
    let base = end - 0x4000;
    let mut program = vec![0x78]; // SEI
    for n in 0..4_u8 {
        program.extend([0xAD, 0x1C + n, 0x40, 0x8D, n, 0x03]); // LDA $401C+n, STA $0300+n
    }
    let here = 0xC000 + u16::try_from(program.len()).unwrap();
    let [lo, hi] = here.to_le_bytes();
    program.extend([0x4C, lo, hi]); // loop here
    rom[base..base + program.len()].copy_from_slice(&program);
    rom[end - 4..end - 2].copy_from_slice(&0xC000_u16.to_le_bytes());
    let mut nes = Nes::from_rom(&rom).unwrap();
    nes.run_frame();
    nes.run_frame();
    let read: Vec<u8> = (0x0300..0x0304).map(|a| nes.cpu_bus_peek(a)).collect();
    assert_eq!(read, [0x40; 4]);
}

/// The debugger's view of `$401C-$401F` is the same with the chip attached as
/// without it.
#[test]
fn the_direct_addresses_read_as_open_bus() {
    let mut plain = DIRECT.to_vec();
    plain[7] = 0x08;
    plain[13] = 0x00;
    let mut with = Nes::from_rom(DIRECT).unwrap();
    let mut without = Nes::from_rom(&plain).unwrap();
    for _ in 0..8 {
        with.run_frame();
        without.run_frame();
    }
    for addr in 0x401C..=0x401F {
        assert_eq!(with.cpu_bus_peek(addr), without.cpu_bus_peek(addr));
    }
}

/// PAL (16 master clocks per CPU cycle) and Dendy (15): 8 MHz over
/// 26.6017125 MHz.
#[test]
fn the_chip_is_clocked_at_8_mhz_on_pal_and_dendy() {
    clocked_at_8_mhz(1, 16);
    clocked_at_8_mhz(3, 15);
}

fn clocked_at_8_mhz(timing: u8, divider: u64) {
    let mut rom = DIRECT.to_vec();
    rom[12] = timing; // NES 2.0 byte 12
    let mut nes = Nes::from_rom(&rom).unwrap();
    nes.run_frame();
    let (c1, e1) = (nes.cycle(), nes.epsm().unwrap().elapsed_cycles());
    for _ in 0..50 {
        nes.run_frame();
    }
    let (c2, e2) = (nes.cycle(), nes.epsm().unwrap().elapsed_cycles());
    let want = (c2 - c1) * divider * 640_000 / 2_128_137;
    assert!((e2 - e1).abs_diff(want) <= 1, "{} vs {want}", e2 - e1);
}

/// Which CPU/APU parity each documented sync leaves, measured without the
/// EPSM by the wiki's controller-strobe method: `INC $4016` raises OUT0 for
/// one cycle, which the controller sees only when that first write lands on
/// a GET cycle (on a PUT cycle the second write replaces it before the pin
/// is updated, the rule the EPSM's OUT1 follows). Four cases: the raw OAM
/// sync with a 0- and a 3-cycle pad, then the raw DMC sync likewise. `00` =
/// seen, `0F` = not seen. Seen with no pad means the sync leaves a GET
/// cycle, so both do. `MesenCE` 2.2.1, run as a black box (`--testrunner`),
/// gives exactly these values; the OAM cases agree with the wiki, the DMC
/// cases are one cycle from the wiki's wording.
#[test]
fn sync_probe_matches_the_reference_emulator() {
    let mut nes = Nes::from_rom(SYNC_PROBE).unwrap();
    for _ in 0..120 {
        nes.run_frame();
    }
    let got: Vec<u8> = (0..5).map(|i| nes.peek(0x0300 + i)).collect();
    assert_eq!(got, [0x00, 0x0F, 0x00, 0x0F, 0xA5]);
}

/// A program that starts the chip's timer A, enables CPU interrupts and counts
/// the ones it gets in `$0300`, acknowledging each through `$27`. A game uses
/// this to find out whether an EPSM is there.
fn timer_rom(irq_enable: u8, control: u8, acknowledge: u8, epsm: bool) -> Vec<u8> {
    let mut rom = DIRECT.to_vec();
    if !epsm {
        rom[7] = 0x08;
        rom[13] = 0x00;
    }
    let end = 16 + usize::from(rom[4]) * 0x4000;
    let mut program = vec![0x78, 0xA2, 0xFF, 0x9A]; // SEI, LDX #$FF, TXS
    let mut store = |value: u8, addr: u16| {
        let [lo, hi] = addr.to_le_bytes();
        program.extend([0xA9, value, 0x8D, lo, hi]); // LDA #value, STA addr
    };
    store(0x40, 0x4017); // no frame interrupt
    store(0x00, 0x0300);
    for (register, value) in [
        (0x29, irq_enable),
        (0x24, 0x80),
        (0x25, 0),
        (0x26, 0xF0),
        (0x27, control),
    ] {
        store(register, 0x401C);
        store(value, 0x401D);
    }
    let here = 0xC000 + u16::try_from(program.len()).unwrap() + 1;
    let [lo, hi] = here.to_le_bytes();
    program.extend([0x58, 0x4C, lo, hi]); // CLI, then loop here
    let handler = [
        0xEE,
        0x00,
        0x03, // INC $0300
        0xA9,
        0x27,
        0x8D,
        0x1C,
        0x40, // $27:
        0xA9,
        acknowledge,
        0x8D,
        0x1D,
        0x40, // clear the flags
        0x40, // RTI
    ];
    // The unused NMI returns at once, through the handler's last byte.
    let return_only = 0xC200 + u16::try_from(handler.len()).unwrap() - 1;
    let base = end - 0x4000;
    rom[base..base + program.len()].copy_from_slice(&program);
    rom[base + 0x200..base + 0x200 + handler.len()].copy_from_slice(&handler);
    for (vector, target) in [(6, return_only), (4, 0xC000), (2, 0xC200)] {
        rom[end - vector..end - vector + 2].copy_from_slice(&target.to_le_bytes());
    }
    rom
}

/// Run [`timer_rom`] for ten frames: interrupts counted, chip cycles elapsed.
fn timer_irqs(irq_enable: u8, control: u8, acknowledge: u8, epsm: bool) -> (u8, u64) {
    let rom = timer_rom(irq_enable, control, acknowledge, epsm);
    let mut nes = Nes::from_rom(&rom).unwrap();
    for _ in 0..10 {
        nes.run_frame();
    }
    let cycles = nes.epsm().map_or(0, Ymf288::elapsed_cycles);
    (nes.cpu_bus_peek(0x0300), cycles)
}

/// The chip's `/IRQ` reaches the CPU, once per acknowledged timer overflow.
#[test]
fn the_chips_irq_reaches_the_cpu() {
    const STOP: u8 = 0x30;
    // `$27`: 0x05 loads timer A and lets it raise its flag, 0x0A timer B.
    assert_eq!(timer_irqs(0x81, 0x05, STOP, true).0, 1, "timer A");
    assert_eq!(timer_irqs(0x82, 0x0A, STOP, true).0, 1, "timer B");
    // Not when `$29` masks the timer, with or without the other one's mask.
    assert_eq!(timer_irqs(0x80, 0x05, STOP, true).0, 0);
    assert_eq!(timer_irqs(0x82, 0x05, STOP, true).0, 0);
    assert_eq!(timer_irqs(0x81, 0x0A, STOP, true).0, 0);
    // Not without the chip.
    assert_eq!(timer_irqs(0x81, 0x05, STOP, false).0, 0);
}

/// Cleared but left running, timer A interrupts again and again: the line drops
/// at each acknowledgement and comes back with the next overflow.
#[test]
fn a_running_timer_keeps_interrupting() {
    // `$24` = 0x80 is NA = 512, so timer A overflows every 72 x (1024 - 512)
    // master cycles. The program starts it within the chip's first few.
    let (count, cycles) = timer_irqs(0x81, 0x05, 0x35, true);
    let want = cycles / (72 * 512);
    assert!(want > 20);
    assert!(
        want.abs_diff(u64::from(count)) <= 1,
        "{count} interrupts, want {want}"
    );
}

/// The user's rhythm ROM stays through a power cycle and a reset.
#[test]
fn the_rhythm_rom_survives_power_and_reset() {
    let mut nes = Nes::from_rom(DIRECT).unwrap();
    assert!(!nes.epsm().unwrap().has_rhythm_rom());
    nes.set_epsm_rhythm_rom(Some(std::sync::Arc::new([0x5A; 8192])));
    for step in [Nes::reset, Nes::power_cycle] {
        step(&mut nes);
        assert!(nes.epsm().unwrap().has_rhythm_rom());
    }
    nes.set_epsm_rhythm_rom(None);
    assert!(!nes.epsm().unwrap().has_rhythm_rom());
}

/// A busy EPSM program: timer A interrupts about 36 times in ten frames.
fn running_timer() -> Nes {
    let mut nes = Nes::from_rom(&timer_rom(0x81, 0x05, 0x35, true)).unwrap();
    for _ in 0..10 {
        nes.run_frame();
    }
    nes
}

/// Run ten frames; what the program counted, and the whole machine's state.
fn ten_frames(nes: &mut Nes) -> (u8, Vec<u8>) {
    for _ in 0..10 {
        nes.run_frame();
    }
    (nes.cpu_bus_peek(0x0300), nes.snapshot())
}

/// The chip is part of the save state: the same frames follow a load as
/// followed the save, interrupts included.
#[test]
fn a_restore_continues_the_chip_exactly() {
    let mut nes = running_timer();
    let state = nes.snapshot();
    let first = ten_frames(&mut nes);
    for _ in 0..7 {
        nes.run_frame();
    }
    nes.restore(&state).unwrap();
    assert_eq!(nes.snapshot(), state);
    assert!(first == ten_frames(&mut nes), "diverged after a restore");
}

/// Run-ahead saves and loads every frame, with `restore_quiet`. The timer must
/// not notice; a game that detects the board through it depends on that.
#[test]
fn run_ahead_does_not_disturb_the_chips_timers() {
    let mut plain = running_timer();
    let mut ahead = running_timer();
    for _ in 0..10 {
        plain.run_frame();
        ahead.run_frame();
        let state = ahead.snapshot();
        ahead.run_frame();
        ahead.restore_quiet(&state).unwrap();
    }
    assert_eq!(ahead.cpu_bus_peek(0x0300), plain.cpu_bus_peek(0x0300));
    assert!(ahead.snapshot() == plain.snapshot());
}

/// A state that is refused leaves the chip exactly as it was.
#[test]
fn a_refused_restore_leaves_the_chip_alone() {
    let mut nes = running_timer();
    let whole = nes.snapshot();
    for cut in [0, 10, whole.len() / 2, whole.len() - 1] {
        assert!(nes.restore(&whole[..cut]).is_err(), "cut at {cut}");
        assert!(nes.snapshot() == whole, "cut at {cut}");
    }
}

fn find(state: &[u8], tag: &[u8]) -> Option<usize> {
    state.windows(tag.len()).position(|w| w == tag)
}

/// Other games' states have no EPSM section. A state of an EPSM game from before
/// v3.7.5 has none either: it loads, with the chip as after power-on.
#[test]
fn the_section_is_optional() {
    let mut plain = DIRECT.to_vec();
    plain[7] = 0x08;
    plain[13] = 0x00;
    let mut nes = Nes::from_rom(&plain).unwrap();
    nes.run_frame();
    assert_eq!(find(&nes.snapshot(), b"EPSM"), None);

    let mut nes = running_timer();
    let mut old = nes.snapshot();
    let at = find(&old, b"EPSM").unwrap();
    // An unknown tag is skipped, which is how the section is left out here.
    old[at..at + 4].copy_from_slice(b"????");
    nes.restore(&old).unwrap();
    let fresh = Nes::from_rom(DIRECT).unwrap();
    assert_eq!(
        registers(nes.epsm().unwrap()),
        registers(fresh.epsm().unwrap())
    );
}

/// The port's own fields: values it cannot have, and combinations it cannot be
/// in, refuse the whole state. The user's ROM stays through a load.
#[test]
fn the_ports_fields_are_checked() {
    let mut nes = running_timer();
    nes.set_epsm_rhythm_rom(Some(std::sync::Arc::new([0x5A; 8192])));
    let good = nes.snapshot();
    // Tag, version and length, then the clock phase (8 bytes), OUT1, the latched
    // bits, and the delayed edge: waiting, rising, countdown.
    let port = find(&good, b"EPSM").unwrap() + 4 + 1 + 4;
    let edge = port + 10;
    let refused = |nes: &mut Nes, at: usize, bytes: &[u8]| {
        let mut damaged = good.clone();
        damaged[at..at + bytes.len()].copy_from_slice(bytes);
        assert!(
            nes.restore(&damaged).is_err(),
            "{bytes:02X?} at +{}",
            at - port
        );
        assert!(nes.snapshot() == good);
    };
    refused(&mut nes, port, &[0xFF; 8]);
    refused(&mut nes, port + 8, &[2]);
    refused(&mut nes, edge, &[2, 0, 1]);
    refused(&mut nes, edge, &[1, 2, 1]);
    refused(&mut nes, edge, &[1, 0, 3]);
    refused(&mut nes, edge, &[1, 1, 0]);
    refused(&mut nes, edge, &[0, 1, 0]);
    refused(&mut nes, edge, &[0, 0, 1]);
    for edge_state in [[0, 0, 0], [1, 0, 1], [1, 1, 2]] {
        let mut valid = good.clone();
        valid[edge..edge + 3].copy_from_slice(&edge_state);
        nes.restore(&valid).unwrap();
        assert!(nes.snapshot() == valid, "{edge_state:?}");
    }
    assert!(nes.epsm().unwrap().has_rhythm_rom());
}

/// A chip field the hardware cannot hold refuses the whole state.
#[test]
fn a_damaged_section_is_refused() {
    let mut nes = running_timer();
    let before = nes.snapshot();
    let mut damaged = before.clone();
    let at = find(&damaged, b"EPSM").unwrap();
    // The section's length field, then its last bytes, which are the chip's:
    // the drums' parts of the latest sample, here far beyond any drum's reach.
    let len = u32::from_le_bytes(damaged[at + 5..at + 9].try_into().unwrap());
    let end = at + 9 + usize::try_from(len).unwrap();
    damaged[end - 12..end].fill(0x7F);
    let refused = nes.restore(&damaged).unwrap_err();
    assert!(format!("{refused}").contains("drum"), "{refused}");
    assert!(nes.snapshot() == before);
}

// --- D6: the chip in the console's sound -----------------------------------

/// The same program with and without the board: `prelude` bytes of code, then an
/// endless loop.
fn tone_rom(writes: &[(u16, u8)], epsm: bool) -> Vec<u8> {
    let mut rom = DIRECT.to_vec();
    if !epsm {
        rom[7] = 0x08;
        rom[13] = 0x00;
    }
    let end = 16 + usize::from(rom[4]) * 0x4000;
    let mut program = vec![0x78]; // SEI
    for &(addr, value) in writes {
        let [lo, hi] = addr.to_le_bytes();
        program.extend([0xA9, value, 0x8D, lo, hi]);
    }
    let here = 0xC000 + u16::try_from(program.len()).unwrap();
    let [lo, hi] = here.to_le_bytes();
    program.extend([0x4C, lo, hi]);
    rom[end - 0x4000..end - 0x4000 + program.len()].copy_from_slice(&program);
    rom[end - 4..end - 2].copy_from_slice(&0xC000_u16.to_le_bytes());
    rom
}

/// Chip register writes as CPU writes to `$401C`/`$401D`.
fn chip_writes(registers: &[(u8, u8)]) -> Vec<(u16, u8)> {
    registers
        .iter()
        .flat_map(|&(r, v)| [(0x401C, r), (0x401D, v)])
        .collect()
}

/// One FM sine on channel 1 at full level and about 440 Hz; `pan` is `$B4`.
fn fm_sine(pan: u8) -> Vec<(u16, u8)> {
    chip_writes(&[
        (0x40, 127),
        (0x44, 127),
        (0x48, 127),
        (0x3C, 1),
        (0x4C, 0),
        (0x5C, 31),
        (0x8C, 0x0F),
        (0xB0, 7),
        (0xB4, pan),
        (0xA4, 0x24),
        (0xA0, 0x0D),
        (0x28, 0xF0),
    ])
}

/// Audio after the first twenty frames, `frames` long.
fn sound(nes: &mut Nes, frames: usize) -> Vec<f32> {
    for _ in 0..20 {
        nes.run_frame();
    }
    nes.drain_audio();
    for _ in 0..frames {
        nes.run_frame();
    }
    nes.drain_audio()
}

fn peak_to_peak(samples: &[f32]) -> f32 {
    let max = samples.iter().copied().fold(f32::MIN, f32::max);
    let min = samples.iter().copied().fold(f32::MAX, f32::min);
    max - min
}

/// One operator at full level swings 2 x 8168 / 2 of the chip's 65,536 steps, and
/// comes out that large: the console's filters do not touch it.
#[test]
fn the_chip_is_heard_at_its_level() {
    use rustynes_core::EPSM_MIX_LEVEL;
    let mut both = Nes::from_rom(&tone_rom(&fm_sine(0xC0), true)).unwrap();
    let samples = sound(&mut both, 30);
    let want = 2.0 * 4084.0 / 32_768.0 * EPSM_MIX_LEVEL;
    let got = peak_to_peak(&samples);
    assert!((got - want).abs() < 0.01 * want, "{got}, want {want}");
    // On one side only it is half as loud: the console's output is mono.
    let mut left = Nes::from_rom(&tone_rom(&fm_sine(0x80), true)).unwrap();
    let half = peak_to_peak(&sound(&mut left, 30));
    assert!((half - want / 2.0).abs() < 0.01 * want, "{half}");
    // Without the board the same program is silent.
    let mut none = Nes::from_rom(&tone_rom(&fm_sine(0xC0), false)).unwrap();
    assert!(peak_to_peak(&sound(&mut none, 30)) < 1e-6);
}

/// The note's pitch survives the resampling: F-number 0x40D, block 4 at 8 MHz.
#[test]
fn the_chips_pitch_is_right() {
    let mut nes = Nes::from_rom(&tone_rom(&fm_sine(0xC0), true)).unwrap();
    let samples = sound(&mut nes, 120);
    let crossings = samples
        .windows(2)
        .filter(|w| w[0] < 0.0 && w[1] >= 0.0)
        .count();
    let seconds = 120.0 / 60.098_8;
    let hz = nes.epsm().unwrap().fm_channel_hz(0);
    let want = hz * seconds;
    assert!(
        (f64::from(u32::try_from(crossings).unwrap()) - want).abs() <= 2.0,
        "{crossings} cycles, want {want:.1} ({hz:.1} Hz)"
    );
}

/// The SSG's sound is one-sided; the steady part is taken out.
#[test]
fn a_steady_level_fades_away() {
    let writes = chip_writes(&[(0x07, 0x3F), (0x08, 0x0F)]);
    let mut nes = Nes::from_rom(&tone_rom(&writes, true)).unwrap();
    let samples = sound(&mut nes, 30);
    assert!(samples.iter().all(|s| s.abs() < 1e-3));
}

/// An attached board that is not used changes nothing in the console's sound.
#[test]
fn an_idle_chip_leaves_the_consoles_sound_alone() {
    let pulse = [(0x4015, 1), (0x4000, 0xBF), (0x4002, 0xFD), (0x4003, 0)];
    let mut with = Nes::from_rom(&tone_rom(&pulse, true)).unwrap();
    let mut without = Nes::from_rom(&tone_rom(&pulse, false)).unwrap();
    let (a, b) = (sound(&mut with, 30), sound(&mut without, 30));
    assert!(peak_to_peak(&a) > 0.05);
    // Not `assert_eq!`, which would print both streams in full.
    let same = a == b;
    assert!(same);
}

/// The expansion channel's mute and volume apply to the board.
#[test]
fn the_expansion_volume_applies() {
    let full = {
        let mut nes = Nes::from_rom(&tone_rom(&fm_sine(0xC0), true)).unwrap();
        peak_to_peak(&sound(&mut nes, 30))
    };
    let mut nes = Nes::from_rom(&tone_rom(&fm_sine(0xC0), true)).unwrap();
    nes.set_apu_channel_gain([1.0, 1.0, 1.0, 1.0, 1.0, 0.5]);
    let half = peak_to_peak(&sound(&mut nes, 30));
    assert!((half - full / 2.0).abs() < 0.01 * full, "{half} of {full}");
    nes.set_apu_channel_mask(0x1F);
    assert!(peak_to_peak(&sound(&mut nes, 30)) < 1e-3);
}

/// The sound goes on exactly after a load, sample for sample, with no click.
#[test]
fn the_sound_continues_after_a_restore() {
    let mut nes = Nes::from_rom(&tone_rom(&fm_sine(0xC0), true)).unwrap();
    sound(&mut nes, 5);
    let state = nes.snapshot();
    let play = |nes: &mut Nes| {
        for _ in 0..5 {
            nes.run_frame();
        }
        nes.drain_audio()
    };
    let first = play(&mut nes);
    nes.restore(&state).unwrap();
    nes.drain_audio();
    let same = first == play(&mut nes);
    assert!(same, "differs after a load");
    // And in a machine that has been off.
    let mut other = Nes::from_rom(&tone_rom(&fm_sine(0xC0), true)).unwrap();
    other.restore(&state).unwrap();
    other.drain_audio();
    let same = first == play(&mut other);
    assert!(same, "differs in another machine");
    other.power_cycle();
    other.drain_audio();
    other.run_frame();
    // The program starts the note again at once, which swings about 0.25; a
    // burst left over from before the power cycle would add to it.
    assert!(
        peak_to_peak(&other.drain_audio()) < 0.3,
        "no burst from before"
    );
}

/// The louder balance is 1.5 times the default. It is the listener's setting: it
/// stays through a load of a state saved without it, a reset and a power cycle.
#[test]
fn the_louder_setting_stays() {
    use rustynes_core::{EPSM_LOUDER_LEVEL, EPSM_MIX_LEVEL};
    let rom = tone_rom(&fm_sine(0xC0), true);
    let mut nes = Nes::from_rom(&rom).unwrap();
    let normal = peak_to_peak(&sound(&mut nes, 30));
    let state = nes.snapshot();
    let want = normal * EPSM_LOUDER_LEVEL / EPSM_MIX_LEVEL;
    nes.set_epsm_louder(true);
    for (name, step) in [
        ("set", (|_, _| {}) as fn(&mut Nes, &[u8])),
        ("load", |nes, state| nes.restore(state).unwrap()),
        ("reset", |nes, _| nes.reset()),
        ("power cycle", |nes, _| nes.power_cycle()),
    ] {
        step(&mut nes, &state);
        let got = peak_to_peak(&sound(&mut nes, 30));
        assert!(
            (got - want).abs() < 0.01 * want,
            "{name}: {got}, want {want}"
        );
    }
    nes.set_epsm_louder(false);
    let back = peak_to_peak(&sound(&mut nes, 30));
    assert!((back - normal).abs() < 0.01 * normal);
}

/// The levels are a listening decision (the maintainer's, 2026-12-17). A change
/// here is audible in every EPSM game and needs the same care.
#[test]
fn the_epsm_levels_are_pinned() {
    use rustynes_core::{EPSM_LOUDER_LEVEL, EPSM_MIX_LEVEL};
    assert_eq!((EPSM_MIX_LEVEL, EPSM_LOUDER_LEVEL), (1.0, 1.5));
}

/// A state from before the EPSM was saved, loaded while the chip is playing:
/// the sound stops, with nothing left over in the resampler.
#[test]
fn a_state_without_the_section_silences_a_playing_chip() {
    let mut nes = Nes::from_rom(&tone_rom(&fm_sine(0xC0), true)).unwrap();
    assert!(peak_to_peak(&sound(&mut nes, 10)) > 0.1);
    let mut old = nes.snapshot();
    let at = find(&old, b"EPSM").unwrap();
    old[at..at + 4].copy_from_slice(b"????");
    nes.restore(&old).unwrap();
    nes.drain_audio();
    for _ in 0..5 {
        nes.run_frame();
    }
    assert!(peak_to_peak(&nes.drain_audio()) < 1e-6);
}

/// A damaged audio part, or a section of another version, refuses the whole state
/// and says why.
#[test]
fn damaged_audio_and_other_versions_are_refused() {
    let mut nes = running_timer();
    let good = nes.snapshot();
    let at = find(&good, b"EPSM").unwrap();
    let audio = at + 4 + 1 + 4 + 13;
    for (offset, bytes, reason) in [
        (at + 4, &[1_u8][..], "version"),
        (at + 4, &[2], "version"),
        (at + 4, &[4], "version"),
        (audio, &[0xFF; 4], "audio"),
        (audio + 4, &[0x7F; 4], "audio"),
    ] {
        let mut damaged = good.clone();
        damaged[offset..offset + bytes.len()].copy_from_slice(bytes);
        let refused = format!("{}", nes.restore(&damaged).unwrap_err());
        assert!(refused.contains(reason), "{refused}");
        assert!(nes.snapshot() == good);
    }
}

/// One section of a state: tag, version, little-endian length, body.
fn section_at(state: &[u8], at: usize) -> std::ops::Range<usize> {
    let len = u32::from_le_bytes(state[at + 5..at + 9].try_into().unwrap());
    at..at + 9 + usize::try_from(len).unwrap()
}

/// The order of the sections does not matter: an `EPSM` section in front of the
/// `APU ` section loads the same.
#[test]
fn the_sections_may_come_in_any_order() {
    let mut nes = Nes::from_rom(&tone_rom(&fm_sine(0xC0), true)).unwrap();
    sound(&mut nes, 5);
    let state = nes.snapshot();
    let epsm = section_at(&state, find(&state, b"EPSM").unwrap());
    let apu = find(&state, b"APU ").unwrap();
    assert!(apu < epsm.start);
    let mut moved = state[..apu].to_vec();
    moved.extend_from_slice(&state[epsm.clone()]);
    moved.extend_from_slice(&state[apu..epsm.start]);
    moved.extend_from_slice(&state[epsm.end..]);
    assert_eq!(moved.len(), state.len());
    nes.restore(&moved).unwrap();
    let same = nes.snapshot() == state;
    assert!(same, "a state with its sections reordered loads the same");
}

/// The user's own rhythm ROM, where they keep it in their checkout
/// (`tests/roms/external/epsm/`, git-ignored; never in the repository): it is
/// recognised by its fingerprint. Skipped, saying so, where it is absent, as on CI.
#[test]
fn a_local_rhythm_rom_is_recognised() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/roms/external/epsm/ym2608_adpcm_rom.bin");
    let Ok(bytes) = std::fs::read(&path) else {
        eprintln!("skipped: no local rhythm ROM at {}", path.display());
        return;
    };
    assert_eq!(
        rustynes_core::rhythm_rom::classify(&bytes),
        rustynes_core::rhythm_rom::RhythmStatus::Recognized
    );
}

/// A state whose `EPSM` section is broken is refused whole: the machine keeps
/// running exactly as it was, even when everything else in the state differs
/// from it. A second `EPSM` section is refused too.
#[test]
fn a_refused_state_leaves_the_machine_as_it_was() {
    let mut nes = Nes::from_rom(&tone_rom(&fm_sine(0xC0), true)).unwrap();
    sound(&mut nes, 5);
    let mut other = nes.snapshot();
    sound(&mut nes, 20);
    let before = nes.snapshot();
    let at = find(&other, b"EPSM").unwrap();
    let mut doubled = other.clone();
    let section = section_at(&other, at);
    doubled.extend_from_slice(&other[section]);
    other[at + 4] = 9;
    for (state, reason) in [(&other, "EPSM"), (&doubled, "twice")] {
        let refused = format!("{}", nes.restore(state).unwrap_err());
        assert!(refused.contains(reason), "{refused}");
        assert!(
            nes.snapshot() == before,
            "{reason}: the machine is unchanged"
        );
    }
}

/// v3.7.5 (D8) — muting the EPSM's voices silences them in the console's sound
/// and changes nothing else: the chip's state, the picture and the cycle count
/// equal an unmuted run's (the resampler's saved state holds the sound played,
/// so it differs), and the mutes outlast a load.
#[test]
fn muted_voices_are_silent_and_change_nothing_else() {
    let rom = tone_rom(&fm_sine(0xC0), true);
    let (mut plain, mut muted) = (Nes::from_rom(&rom).unwrap(), Nes::from_rom(&rom).unwrap());
    // FM1 is the tone; mute only it.
    muted.set_epsm_muted(1);
    assert!(peak_to_peak(&sound(&mut plain, 10)) > 0.1);
    assert!(peak_to_peak(&sound(&mut muted, 10)) < 1e-3);
    let chip = |nes: &Nes| nes.epsm().unwrap().snapshot();
    assert!(chip(&muted) == chip(&plain), "the same chip state");
    assert!(muted.framebuffer() == plain.framebuffer());
    assert_eq!(muted.bus().cycle(), plain.bus().cycle());
    let state = plain.snapshot();
    muted.restore(&state).unwrap();
    assert_eq!(muted.epsm().unwrap().muted(), 1);
    // Another voice muted instead: FM1 is heard again.
    muted.set_epsm_muted(1 << 1);
    assert!(peak_to_peak(&sound(&mut muted, 10)) > 0.1);
}

/// v3.7.5 (D8) — run-ahead loads a state every frame. A muted voice must stay
/// silent through that, with no sample of it after each load.
#[test]
fn a_muted_voice_stays_silent_when_a_state_loads_every_frame() {
    let mut nes = Nes::from_rom(&tone_rom(&fm_sine(0xC0), true)).unwrap();
    sound(&mut nes, 10);
    nes.set_epsm_muted(1);
    sound(&mut nes, 2);
    for _ in 0..30 {
        let state = nes.snapshot();
        nes.restore(&state).unwrap();
        nes.run_frame();
    }
    assert!(peak_to_peak(&nes.drain_audio()) < 1e-6);
}

/// The listener's mutes outlast a reset and a power cycle: they belong to the
/// host, not to the console's state (the rhythm ROM's own test is
/// `the_rhythm_rom_survives_power_and_reset`).
#[test]
fn the_mutes_survive_power_and_reset() {
    let mut nes = Nes::from_rom(UNIVERSAL).unwrap();
    nes.set_epsm_muted(0x0201);
    nes.run_frame();
    for step in [Nes::reset, Nes::power_cycle] {
        step(&mut nes);
        assert_eq!(nes.epsm().unwrap().muted(), 0x0201);
    }
}

// --- G4: determinism -------------------------------------------------------

/// A hash (FNV-1a's, a whole sample at a time) of the note sequence's audio, as played by
/// `the_note_sequence_is_deterministic`. Measured against `MesenCE` by gate G3 on
/// 2026-12-18, and again that day (19 of 19) when the console's 440 Hz high-pass
/// went; update it only after re-running G3. The filter coefficients come
/// from the platform's `sin`, `cos` and `exp`: the value holds on `x86_64` and
/// `aarch64` Linux, which is where CI runs it.
const NOTES_SOUND: u64 = 0x539e_8870_f989_2734;

/// Gate G3's note sequence: every FM, SSG and rhythm voice in turn.
const NOTES: &[u8] = include_bytes!("../../../tests/roms/epsm/epsm_notes.nes");

/// A machine playing the note sequence, with synthetic rhythm data (the real
/// ROM is the user's and never in the repository).
fn notes_machine() -> Nes {
    let mut nes = Nes::from_rom(NOTES).unwrap();
    let rom: [u8; 8192] = core::array::from_fn(|i| (i.to_le_bytes()[0]).wrapping_mul(97) ^ 0x5A);
    nes.set_epsm_rhythm_rom(Some(std::sync::Arc::new(rom)));
    nes
}

fn play(nes: &mut Nes, frames: usize) -> Vec<f32> {
    for _ in 0..frames {
        nes.run_frame();
    }
    nes.drain_audio()
}

/// The samples' bits, so that "identical" does not let `-0.0` equal `0.0`.
fn bits(samples: &[f32]) -> Vec<u32> {
    samples.iter().map(|sample| sample.to_bits()).collect()
}

/// Gate G4: the same ROM and input give byte-identical audio twice, over every
/// voice of the chip; and a save and restore in the middle of a note, of each
/// unit, gives byte-identical audio after it.
#[test]
fn the_note_sequence_is_deterministic() {
    let manifest = include_str!("../../../tests/roms/epsm/epsm_notes.json");
    let last: usize = manifest
        .rsplit("\"start_frame\": ")
        .next()
        .and_then(|tail| tail.split(',').next())
        .and_then(|n| n.trim().parse().ok())
        .unwrap();
    let (mut one, mut two) = (notes_machine(), notes_machine());
    let whole = play(&mut one, last + 40);
    assert!(peak_to_peak(&whole) > 0.1, "the sequence sounds");
    let same = bits(&whole) == bits(&play(&mut two, last + 40));
    assert!(same, "two runs differ");
    // The sequence's sound, pinned. CI cannot run MesenCE, so gate G3's
    // comparison is made by hand; this is what makes a change to the EPSM's
    // sound visible to CI, so that G3 is re-run before the value is updated.
    let fingerprint = whole
        .iter()
        .fold(0xcbf2_9ce4_8422_2325_u64, |hash, sample| {
            (hash ^ u64::from(sample.to_bits())).wrapping_mul(0x0100_0000_01b3)
        });
    // Only where the value is known to hold: another platform's `exp` may round
    // a filter coefficient differently without anything having changed.
    let pinned = cfg!(all(
        target_os = "linux",
        target_env = "gnu",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ));
    assert!(
        !pinned || fingerprint == NOTES_SOUND,
        "the EPSM's sound changed: re-run gate G3 against MesenCE \
         (scripts/epsm/g3_compare.py --gate, see the v3.7.5 plan) before updating NOTES_SOUND \
         (it is now {fingerprint:#018x})"
    );
    // Saved in the middle of an FM note, an SSG tone and a drum: `frame` is in
    // the manifest's numbering, which starts at the first NMI, two frames after
    // power-on.
    for (voice, frame) in [
        ("FM", 600 + 10 + 15),
        ("SSG", 600 + 8 * 55 + 10 + 12),
        ("a drum", 600 + 13 * 55 + 10 + 1),
    ] {
        let mut nes = notes_machine();
        play(&mut nes, frame + 1);
        // The frame just before the save already sounds, so the save is inside
        // the note and not before it.
        let before = play(&mut nes, 1);
        assert!(peak_to_peak(&before) > 0.01, "{voice}: saved mid-note");
        let chip = nes.epsm().unwrap();
        let drum = (0..6).any(|number| chip.drum_playing(number) == Some(true));
        assert_eq!(drum, voice == "a drum", "{voice}");
        let state = nes.snapshot();
        let first = play(&mut nes, 30);
        assert!(
            peak_to_peak(&first) > 0.01,
            "{voice}: sounds after the save"
        );
        nes.restore(&state).unwrap();
        nes.drain_audio();
        let same = bits(&first) == bits(&play(&mut nes, 30));
        assert!(same, "{voice}: differs after a restore");
    }
}

/// What the EPSM costs, and that a change to it is inaudible: `RUSTYNES_EPSM_PROBE`
/// frames (default 600) of the notes ROM, saving a state each frame with
/// `RUSTYNES_EPSM_PROBE_SAVE`. Prints an FNV-1a hash of the sound and the last state.
/// Run it under `perf stat -e instructions:u` with two counts and take the difference.
#[test]
#[ignore = "measurement probe; run explicitly"]
fn epsm_cost_probe() {
    let var = |name| std::env::var(name).ok();
    let frames: u32 = var("RUSTYNES_EPSM_PROBE").map_or(600, |n| n.parse().unwrap());
    let save = var("RUSTYNES_EPSM_PROBE_SAVE").is_some();
    let rom = var("RUSTYNES_EPSM_PROBE_ROM").map_or_else(
        || NOTES.to_vec(),
        |path| std::fs::read(path).expect("the named ROM"),
    );
    let mut nes = Nes::from_rom(&rom).expect("loads");
    let mut hash = 0xCBF2_9CE4_8422_2325_u64;
    let mut take = |bytes: &[u8]| {
        for &b in bytes {
            hash = (hash ^ u64::from(b)).wrapping_mul(0x0100_0000_01B3);
        }
    };
    let mut state = Vec::new();
    for _ in 0..frames {
        nes.run_frame();
        for sample in nes.drain_audio() {
            take(&sample.to_le_bytes());
        }
        if save {
            nes.snapshot_core_into(&mut state);
        }
    }
    take(&nes.snapshot());
    println!("{frames} frames: {hash:016x}");
}
