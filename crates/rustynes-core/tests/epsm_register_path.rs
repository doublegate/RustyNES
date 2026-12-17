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
    let end = damaged.len().min(at + 1600);
    damaged[at + 16..end].fill(0xFF);
    assert!(nes.restore(&damaged).is_err());
    assert!(nes.snapshot() == before);
}
