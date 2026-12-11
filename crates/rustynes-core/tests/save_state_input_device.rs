//! A save state restores the input device it was recorded with (v3.7.4, IN-6).
//!
//! The BUS section of a `.rns` state carries each port's expansion device
//! (a tag byte plus the device's fields, `bus_snapshot::encode_expansion_device`)
//! and the Four Score flag, and `decode_bus` re-attaches exactly that device on
//! restore. So a state recorded with a Zapper or a Four Score, loaded into a
//! session that has standard controllers, returns `Ok` and switches the
//! session to the state's device.
//!
//! That is the decided behavior (maintainer, 2026-12-10), not a gap: the state
//! is a whole-machine snapshot, so replays, rewind, run-ahead and netplay
//! rollback stay deterministic, and refusing would break ordinary loads. It is
//! the opposite of Stella, which refuses a state whose controller differs.
//! These tests pin it so a change to either side is a deliberate decision.

use rustynes_core::Nes;
use rustynes_core::input_device::{InputDevice, ZapperState};

/// A minimal NROM image: 32 KiB of `NOP`s with the reset vector at `$8000`,
/// and 8 KiB of CHR.
fn nrom() -> Vec<u8> {
    let mut rom = vec![0u8; 16 + 0x8000 + 0x2000];
    rom[..4].copy_from_slice(b"NES\x1a");
    rom[4] = 2; // 2 x 16 KiB PRG
    rom[5] = 1; // 1 x 8 KiB CHR
    rom[16..16 + 0x8000].fill(0xEA);
    let reset = 16 + 0x7FFC;
    rom[reset] = 0x00;
    rom[reset + 1] = 0x80;
    rom
}

fn standard_session() -> Nes {
    let nes = Nes::from_rom(&nrom()).expect("synthetic NROM parses");
    assert!(nes.expansion_device(1).is_none(), "port 2 starts unplugged");
    assert!(!nes.four_score(), "Four Score starts off");
    nes
}

#[test]
fn zapper_state_loads_into_a_standard_session_and_brings_its_zapper() {
    let mut recorded = Nes::from_rom(&nrom()).unwrap();
    recorded.set_expansion_device(1, Some(InputDevice::Zapper(ZapperState::new())));
    recorded.run_frame();
    let state = recorded.snapshot();

    let mut session = standard_session();
    session
        .restore(&state)
        .expect("a state with a different input device still loads");
    assert!(
        matches!(session.expansion_device(1), Some(InputDevice::Zapper(_))),
        "the session takes the state's device, got {:?}",
        session.expansion_device(1)
    );
    assert!(session.expansion_device(0).is_none());
}

#[test]
fn four_score_state_loads_into_a_standard_session_and_turns_it_on() {
    let mut recorded = Nes::from_rom(&nrom()).unwrap();
    recorded.set_four_score(true);
    recorded.run_frame();
    let state = recorded.snapshot();

    let mut session = standard_session();
    session
        .restore(&state)
        .expect("a Four Score state loads into a standard session");
    assert!(
        session.four_score(),
        "the session takes the state's Four Score"
    );
}

#[test]
fn standard_state_loads_into_a_zapper_session_and_unplugs_it() {
    // The reverse direction: the state's "nothing on port 2" wins too.
    let mut recorded = standard_session();
    recorded.run_frame();
    let state = recorded.snapshot();

    let mut session = Nes::from_rom(&nrom()).unwrap();
    session.set_expansion_device(1, Some(InputDevice::Zapper(ZapperState::new())));
    session.set_four_score(true);
    session.restore(&state).expect("a standard state loads");
    assert!(session.expansion_device(1).is_none());
    assert!(!session.four_score());
}
