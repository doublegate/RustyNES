//! A host that saves the disk while a game is writing to it.
//!
//! Hosts save the FDS disk when it is dirty, on a timer, and then clear the
//! mark. A save that lands in the middle of a write gets the image from before
//! it. If the game then finishes the block and leaves the drive running, the
//! disk must be dirty again, or closing the program loses the write.
//!
//! Built from synthetic data only: no FDS BIOS and no disk image.

use rustynes_core::{ConsoleModel, HardwareOptions, Movie, Nes, PowerOnRam, StartPoint};

const SIDE: usize = 65_500;
/// The file data the program writes, and what stood there.
const NEW: u8 = 0xE5;
const OLD: u8 = 0xA1;
const SIZE: usize = 0x300;

/// A one-side disk with one file of `SIZE` bytes.
fn disk() -> Vec<u8> {
    let mut d = vec![0x01];
    d.extend_from_slice(b"*NINTENDO-HVC*");
    d.resize(56, 0x00);
    d.extend_from_slice(&[0x02, 0x01, 0x03]);
    d.resize(56 + 2 + 13, 0x00);
    d.extend_from_slice(&u16::try_from(SIZE).unwrap().to_le_bytes());
    d.extend_from_slice(&[0x00, 0x04]);
    d.resize(d.len() + SIZE, OLD);
    d.resize(SIDE, 0x00);
    d
}

/// Reads up to the file's data, writes it over, and idles at `IDLE` with the
/// motor still on.
const IDLE: u16 = 0xE062;
fn bios() -> Vec<u8> {
    #[rustfmt::skip]
    let program = [
        0xA9, 0x01, 0x8D, 0x23, 0x40, // LDA #$01, STA $4023
        0xA9, 0x65, 0x8D, 0x25, 0x40, // LDA #$65, STA $4025: read
        // 324 bytes: blocks 1 to 3 with their CRCs, gaps and marks.
        0xA0, 0x44, 0xA2, 0x02, // LDY #68, LDX #2
        0x2C, 0x30, 0x40, 0x10, 0xFB, // $E00E BIT $4030, BPL $E00E
        0xAD, 0x31, 0x40, // LDA $4031
        0x88, 0xD0, 0xF5, 0xCA, 0xD0, 0xF2, // DEY, BNE, DEX, BNE $E00E
        0xA9, 0x25, 0x8D, 0x25, 0x40, // CRC unit off and on: the next block
        0xA9, 0x65, 0x8D, 0x25, 0x40,
        0x2C, 0x30, 0x40, 0x10, 0xFB, 0xAD, 0x31, 0x40, // its code byte
        0xA9, 0x61, 0x8D, 0x25, 0x40, // LDA #$61, STA $4025: write
        0xA2, 0x03, 0xA0, 0x00, // LDX #3, LDY #0: 768 bytes
        0xA9, NEW, 0x8D, 0x24, 0x40, // $E037 LDA #NEW, STA $4024
        0x2C, 0x30, 0x40, 0x10, 0xFB, // BIT $4030, BPL
        0x88, 0xD0, 0xF3, 0xCA, 0xD0, 0xF0, // DEY, BNE, DEX, BNE $E037
        0x8D, 0x24, 0x40, // STA $4024
        0xA9, 0x71, 0x8D, 0x25, 0x40, // LDA #$71, STA $4025: the CRC
        0x2C, 0x30, 0x40, 0x10, 0xFB, 0x8D, 0x24, 0x40, // its low byte
        0x2C, 0x30, 0x40, 0x10, 0xFB, // its high byte
        0xA9, 0x25, 0x8D, 0x25, 0x40, // LDA #$25, STA $4025: motor still on
        0xEA, 0x4C, 0x62, 0xE0, // NOP, JMP $E062
    ];
    let mut bios = vec![0u8; 0x2000];
    bios[..program.len()].copy_from_slice(&program);
    bios[0x80] = 0x40; // RTI
    bios[0x1FFA..].copy_from_slice(&[0x80, 0xE0, 0x00, 0xE0, 0x80, 0xE0]);
    bios
}

#[test]
fn a_save_in_the_middle_of_a_write_does_not_lose_it() {
    let mut nes = Nes::from_disk(&disk(), &bios()).expect("the disk opens");
    let mut file = None;
    let mut saves = 0;
    let mut steps = 0;
    // The worst host: it saves after every instruction that leaves the disk dirty.
    while nes.cpu_snapshot().pc != IDLE {
        nes.step_instruction();
        if nes.disk_is_dirty() {
            file = Some(nes.disk_image_bytes());
            nes.clear_disk_dirty();
            saves += 1;
        }
        steps += 1;
        assert!(steps < 2_000_000, "fixture: the program never finished");
    }
    assert!(saves > SIZE, "fixture: {saves} saves during the write");
    // The program is closed here, with nothing more to save.
    assert!(!nes.disk_is_dirty());
    let file = file.expect("saved");
    let data = &file[56 + 2 + 16 + 1..][..SIZE];
    assert!(data.iter().all(|&b| b == NEW), "the write is in the file");
    assert_eq!(nes.take_disk_save_refusal(), None);
}

/// The host's question "is there something to store?" outlives a loaded state, which
/// knows only what was so when it was made (v3.8.3).
#[test]
fn a_loaded_state_does_not_forget_what_is_to_be_stored() {
    let mut nes = Nes::from_disk(&disk(), &bios()).expect("the disk opens");
    let start = nes.snapshot();
    let old = nes.disk_image_bytes();
    while nes.cpu_snapshot().pc != IDLE {
        nes.step_instruction();
    }
    let waiting = nes.snapshot();
    assert!(nes.disk_is_dirty());
    let new = nes.disk_image_bytes();
    assert!(new != old, "fixture: it wrote");

    // Stored, and a state made: the same disk again is nothing new.
    nes.clear_disk_dirty();
    let stored = nes.snapshot();
    nes.restore(&stored).expect("its own");
    assert!(!nes.disk_is_dirty());

    // A write waits, and a state with the same disk is loaded, or one is refused.
    nes.restore_quiet(&waiting).expect("its own");
    nes.restore(&stored[..stored.len() / 2]).unwrap_err();
    assert!(nes.disk_is_dirty(), "refused");
    nes.restore(&stored).expect("its own");
    assert!(nes.disk_is_dirty(), "the same disk");
    assert!(nes.snapshot() == stored, "and it is in no state");
    nes.clear_disk_dirty();
    nes.restore(&stored[..stored.len() / 2]).unwrap_err();
    assert!(!nes.disk_is_dirty(), "a refusal brings nothing either");

    // Back to before the write, which is in the file by now.
    nes.restore(&start).expect("its own");
    assert!(nes.disk_image_bytes() == old);
    assert!(
        nes.disk_is_dirty(),
        "the file has the write that is no more"
    );
    nes.clear_disk_dirty();

    // Frames that are taken back by the machine itself say nothing of their own.
    nes.restore_quiet(&stored).expect("its own");
    assert!(nes.disk_image_bytes() == new);
    assert!(!nes.disk_is_dirty());
    nes.mark_disk_dirty();
    nes.restore_quiet(&stored).expect("its own");
    assert!(nes.disk_is_dirty(), "nor do they answer for the host");
}

/// A step back in the rewind buffer to before a write that the host has stored: the file has
/// a write that is no more.
#[test]
fn a_step_back_over_a_stored_write_is_to_be_stored() {
    let mut nes = Nes::from_disk(&disk(), &bios()).expect("the disk opens");
    nes.enable_rewind();
    let old = nes.disk_image_bytes();
    for _ in 0..2_000 {
        nes.run_frame();
        if nes.disk_image_bytes() != old {
            break;
        }
    }
    assert!(nes.disk_image_bytes() != old, "fixture: it wrote");
    nes.clear_disk_dirty();
    while nes.disk_image_bytes() != old {
        assert!(nes.rewind_step_back(), "fixture: to before the write");
    }
    assert!(nes.disk_is_dirty());
}

/// The program's write loop, where a byte is on its way to the disk.
fn in_the_middle_of_the_write() -> Nes {
    let mut nes = Nes::from_disk(&disk(), &bios()).expect("the disk opens");
    for _ in 0..2_000_000 {
        nes.step_instruction();
        let pc = nes.cpu_snapshot().pc;
        if nes.disk_is_dirty() && (0xE037..0xE047).contains(&pc) {
            return nes;
        }
    }
    panic!("fixture: the program never wrote");
}

/// v3.8.2 (`T-FDS-REFUSAL-REPORT`): the motor is on, so the drive has recorded
/// nothing, but the game is closed here and the half block is lost.
#[test]
fn a_game_closed_in_the_middle_of_a_write_says_so() {
    let mut nes = in_the_middle_of_the_write();
    let image = nes.disk_image_bytes();
    assert_eq!(nes.take_disk_save_refusal(), None, "the drive still turns");
    assert!(nes.take_last_disk_save_refusal().is_some());
    assert!(nes.disk_image_bytes() == image, "the same image either way");
    assert_eq!(nes.take_last_disk_save_refusal(), None, "told already");
}

/// v3.8.2: a state that does not load leaves the console as it was, with what
/// the drive had to tell. One that does load belongs to another run.
#[test]
fn a_state_that_does_not_load_keeps_the_reason() {
    let mut nes = in_the_middle_of_the_write();
    let earlier = nes.snapshot();
    nes.set_disk_side(None);
    assert!(nes.restore(&earlier[..earlier.len() / 2]).is_err());
    assert!(nes.restore(b"not a state").is_err());
    let untold = nes.disk_refusal();
    assert!(nes.take_disk_save_refusal().is_some());
    nes.set_disk_refusal(untold);
    nes.restore(&earlier).expect("its own state");
    assert_eq!(nes.take_disk_save_refusal(), None, "of the other run");
}

type Attempt<'a> = (&'a str, &'a dyn Fn(&mut Nes));

/// v3.8.3: so does the bus on its own, a movie that cannot start and a player's options
/// put back after one. Each puts a state of the console's own back, which is a load.
#[test]
fn a_rollback_keeps_the_reason_and_the_sound() {
    let mut nes = in_the_middle_of_the_write();
    nes.set_disk_side(None);
    let mut unstartable = Movie::new(
        nes.region(),
        *nes.rom_sha256(),
        HardwareOptions::capture(&nes),
        None,
        StartPoint::SaveState(b"not a state".to_vec()),
        Vec::new(),
    );
    unstartable.options.console_model = ConsoleModel::Famicom;
    let mut others = HardwareOptions::capture(&nes);
    others.power_on_ram = PowerOnRam::Filled(0x55);
    let state = nes.snapshot();
    let map = state.windows(4).position(|w| w == b"MAP ").unwrap();
    let mut bad_board = state;
    bad_board[map + 9] ^= 0xFF;

    let attempts: [Attempt; 3] = [
        ("the bus", &|nes| {
            assert!(nes.bus_mut().restore(&bad_board).is_err());
        }),
        ("a movie", &|nes| {
            assert!(unstartable.seek_to_start(nes).is_err());
        }),
        ("the options", &|nes| {
            others.restore_after_playback(nes).expect("no codes");
        }),
    ];
    for (what, attempt) in attempts {
        // The refusal and the sound of one more frame wait for the host.
        let mut twin = in_the_middle_of_the_write();
        let mut nes = in_the_middle_of_the_write();
        for n in [&mut twin, &mut nes] {
            n.set_disk_side(None);
            n.run_frame();
        }
        attempt(&mut nes);
        assert!(nes.take_disk_save_refusal().is_some(), "{what}: the reason");
        let heard = nes.drain_audio();
        assert!(!heard.is_empty(), "{what}: the sound");
        assert!(heard == twin.drain_audio(), "{what}: the same sound");
        // The head of a drive with no disk goes back to the start in any load.
        let own = twin.snapshot();
        twin.restore_quiet(&own).expect("its own");
        assert!(nes.snapshot() == twin.snapshot(), "{what}: the console");
    }
}
