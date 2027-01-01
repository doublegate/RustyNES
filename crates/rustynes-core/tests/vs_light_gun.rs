//! v3.8.4 — the Vs. System's light gun, played by a program: `tests/roms/vs/gun.nes`
//! (our own, CC0-1.0, `tests/roms/vs/build.py`) leaves what it read in the cabinet's RAM.
//!
//! What a game must read is from the nesdev wiki ("Zapper", section "Vs. System": eight
//! bits after a strobe, 0, 0, 0, 0, 1, 0, light, trigger, light being 1 where the gun
//! sees some) and Nocash's Everynes ("VS System Lightguns"), which say the same.

use rustynes_core::{
    Buttons, ExtraInput, FrameInput, InputDevice, Movie, MoviePlayer, MovieRecorder, Nes,
    VsDualSystem, ZapperState, power_on_for_movie,
};

const ROM: &[u8] = include_bytes!("../../../tests/roms/vs/gun.nes");

/// The middle of the white box, and a place in the dark.
const IN_THE_BOX: (u16, u16) = (128, 112);
const IN_THE_DARK: (u16, u16) = (128, 190);

/// What the ROM leaves at `$6000`; the fields are in its `build.py`.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
struct Report {
    bits: [u8; 10],
    late: u8,
    fresh: u8,
    first: u8,
    polls: u8,
    left_stick: u8,
}

fn report(nes: &mut Nes) -> Report {
    let at = |nes: &mut Nes, addr| nes.cpu_bus_peek(addr);
    assert!(at(nes, 0x6000) > 3, "the ROM runs");
    Report {
        bits: std::array::from_fn(|i| at(nes, 0x6001 + u16::try_from(i).unwrap())),
        late: at(nes, 0x600B),
        fresh: at(nes, 0x600C),
        first: at(nes, 0x600D),
        polls: at(nes, 0x600E),
        left_stick: at(nes, 0x600F),
    }
}

fn play(frames: u32, mut input: impl FnMut(&mut Nes)) -> Nes {
    let mut nes = Nes::from_rom(ROM).expect("the ROM loads");
    for _ in 0..frames {
        input(&mut nes);
        nes.run_frame();
    }
    nes
}

fn aimed((x, y): (u16, u16), trigger: bool) -> Report {
    report(&mut play(20, |nes| nes.set_light_gun(x, y, trigger)))
}

#[test]
fn the_gun_reports_in_series_on_4016() {
    for trigger in [false, true] {
        for aim in [IN_THE_BOX, IN_THE_DARK] {
            let r = aimed(aim, trigger);
            // In vertical blanking there is no light, wherever the gun points.
            let shot = u8::from(trigger);
            assert_eq!(
                r.bits,
                [0, 0, 0, 0, 1, 0, 0, shot, 1, 1],
                "{aim:?} {trigger}"
            );
            assert_eq!(r.left_stick, 0, "the other port is the other stick's");
        }
    }
}

#[test]
fn it_sees_the_box_while_the_beam_is_there_and_nothing_else() {
    let lit = aimed(IN_THE_BOX, false);
    // A photodiode holds for 22 lines here, and a poll takes about 1.02 lines.
    assert!((20..=23).contains(&lit.polls), "{lit:?}");
    // The first poll is about three lines into the blanking of 20, the light on line 113.
    assert!((125..=135).contains(&lit.first), "{lit:?}");
    let dark = aimed(IN_THE_DARK, false);
    assert_eq!((dark.polls, dark.first), (0, 0xFF), "{dark:?}");
    let away = aimed((u16::MAX, u16::MAX), false);
    assert_eq!((away.polls, away.first), (0, 0xFF), "{away:?}");
}

#[test]
fn the_strobe_takes_the_light_and_the_read_does_not() {
    let r = aimed(IN_THE_BOX, false);
    assert_eq!((r.late, r.fresh), (0, 1), "{r:?}");
}

/// `$30` is black on the RP2C04-0001 the header names and white on a 2C03, `$08` white
/// on the one and dark on the other: the gun sees the picture the cabinet shows.
#[test]
fn light_is_judged_in_the_colours_of_the_cabinets_chip() {
    let wrong = {
        let mut nes = Nes::from_rom(ROM).unwrap();
        nes.set_vs_ppu_type(rustynes_core::rustynes_mappers::VsPpuType::Rp2C03);
        for _ in 0..20 {
            nes.set_light_gun(IN_THE_DARK.0, IN_THE_DARK.1, false);
            nes.run_frame();
        }
        report(&mut nes)
    };
    assert!(wrong.polls > 0, "on a 2C03 the ground is white: {wrong:?}");
    assert_eq!(aimed(IN_THE_DARK, false).polls, 0);
}

#[test]
fn the_older_light_model_reaches_the_serial_report_too() {
    let mut nes = play(20, |nes| {
        nes.set_zapper_temporal_light(false);
        nes.set_light_gun(IN_THE_BOX.0, IN_THE_BOX.1, false);
    });
    assert_eq!(
        report(&mut nes).bits[6],
        1,
        "one answer for the whole frame"
    );
}

/// Without a gun the header's word changes nothing: the pad is on `$4016`.
#[test]
fn the_core_attaches_nothing_by_itself() {
    let mut nes = play(20, |nes| nes.set_buttons(0, Buttons::A | Buttons::DOWN));
    assert!(nes.wants_vs_zapper(), "the header names the gun");
    assert!(nes.expansion_device(0).is_none());
    assert_eq!(report(&mut nes).bits, [1, 0, 0, 0, 0, 1, 0, 0, 1, 1]);
}

#[test]
fn only_a_vs_header_that_names_the_gun_asks_for_it() {
    let with = |change: fn(&mut Vec<u8>)| {
        let mut rom = ROM.to_vec();
        change(&mut rom);
        Nes::from_rom(&rom).expect("the ROM loads")
    };
    assert!(!with(|r| r[15] = 0x08).wants_vs_zapper(), "the NES Zapper");
    // An iNES 1.0 header has no such byte, whatever is there.
    assert!(!with(|r| r[7] &= 0xF3).wants_vs_zapper(), "iNES 1.0");
    // The same byte on a home console (mapper 0).
    let mut home = with(|r| {
        r[6] = 0;
        r[7] = 0x08;
        r[8] = 0;
    });
    assert!(!home.wants_vs_zapper(), "no Vs. System");
    // Elsewhere "the light gun" is the NES Zapper, on the other port.
    home.set_light_gun(1, 2, true);
    assert!(home.expansion_device(0).is_none());
    assert!(matches!(home.expansion_device(1), Some(InputDevice::Zapper(z)) if !z.is_vs()));
}

#[test]
fn the_two_guns_do_not_take_each_others_place_unnoticed() {
    let mut nes = Nes::from_rom(ROM).unwrap();
    let is_vs =
        |nes: &Nes| matches!(nes.expansion_device(0), Some(InputDevice::Zapper(z)) if z.is_vs());
    nes.set_vs_zapper(0, 1, 1, false);
    assert!(is_vs(&nes));
    nes.set_zapper(0, 1, 1, false);
    assert!(!is_vs(&nes));
    nes.set_vs_zapper(0, 1, 1, false);
    assert!(is_vs(&nes));
}

/// A state taken between any two instructions of a report goes on with the same report.
#[test]
fn a_save_state_in_the_middle_of_a_report_goes_on_with_it() {
    let mut nes = play(20, |nes| {
        nes.set_light_gun(IN_THE_BOX.0, IN_THE_BOX.1, true);
    });
    let mut seen = std::collections::BTreeSet::new();
    for _ in 0..12_000 {
        nes.step_instruction();
        if !seen.insert(format!("{:?}", nes.expansion_device(0))) {
            continue;
        }
        let state = nes.snapshot();
        let mut other = Nes::from_rom(ROM).unwrap();
        other.restore(&state).expect("the state loads");
        assert_eq!(
            format!("{:?}", other.expansion_device(0)),
            format!("{:?}", nes.expansion_device(0))
        );
        assert_eq!(state, other.snapshot());
    }
    assert!(seen.len() > 10, "the register moved: {seen:?}");
}

#[test]
fn a_state_of_the_nes_zapper_is_what_it_was() {
    let mut nes = Nes::from_rom(ROM).unwrap();
    nes.set_zapper(1, 40, 50, true);
    let len = nes.snapshot().len();
    nes.set_expansion_device(1, Some(InputDevice::Zapper(ZapperState::new_vs())));
    // Buttons, shift, strobe and pending shift: four bytes, and no other change.
    assert_eq!(nes.snapshot().len(), len + 4);
}

#[test]
fn a_movie_records_and_replays_the_gun() {
    let aim = |frame: u64| {
        if frame % 7 < 4 {
            IN_THE_BOX
        } else {
            IN_THE_DARK
        }
    };
    let mut nes = Nes::from_rom(ROM).unwrap();
    power_on_for_movie(&mut nes);
    let mut recorder = MovieRecorder::power_on(&nes);
    let mut pictures = Vec::new();
    for frame in 0..40 {
        let (x, y) = aim(frame);
        nes.set_light_gun(x, y, frame % 5 == 0);
        recorder.capture(&nes);
        nes.run_frame();
        pictures.push(nes.framebuffer().to_vec());
    }
    let bytes = recorder.finish().serialize();
    let movie = Movie::deserialize(&bytes).expect("the movie loads");
    let mut again = Nes::from_rom(ROM).unwrap();
    movie.seek_to_start(&mut again).expect("it is this ROM");
    let mut player = MoviePlayer::new(&movie);
    for (frame, picture) in pictures.iter().enumerate() {
        assert!(player.apply_next(&mut again));
        again.run_frame();
        assert_eq!(again.framebuffer(), picture.as_slice(), "frame {frame}");
    }
    assert_eq!(again.snapshot(), nes.snapshot());
}

/// What the header says of a copy protection that is not here reaches the player.
#[test]
fn a_missing_protection_has_a_notice() {
    let of = |hardware: u8| {
        let mut rom = ROM.to_vec();
        rom[13] |= hardware << 4;
        Nes::from_rom(&rom)
            .expect("the ROM loads")
            .vs_protection_notice()
    };
    let missing: Vec<u8> = (0..=15).filter(|&t| of(t).is_some()).collect();
    assert_eq!(missing, [1, 2, 3, 4, 6]);
}

/// A console that is left with `gun` on `port`, in each way one can be.
fn left_with(rom: &[u8], way: &str, gun: InputDevice, port: usize) -> Nes {
    let mut nes = Nes::from_rom(rom).expect("it loads");
    let mut with_gun = Nes::from_rom(rom).unwrap();
    with_gun.set_expansion_device(port, Some(gun));
    match way {
        "a state" => nes.restore(&with_gun.snapshot()).unwrap(),
        "a movie's end" => {
            let mut movie = MovieRecorder::power_on(&nes).finish();
            let mut input = FrameInput::default();
            input.extra = Some(ExtraInput::capture(&with_gun));
            movie.frames = vec![input];
            movie.seek_to_start(&mut nes).unwrap();
            let mut player = MoviePlayer::new(&movie);
            while player.apply_next(&mut nes) {
                nes.run_frame();
            }
        }
        "a reset" => {
            nes = with_gun;
            nes.reset();
        }
        "a change of device" => nes = with_gun,
        _ => unreachable!(),
    }
    nes
}

const WAYS: [&str; 4] = ["a state", "a movie's end", "a reset", "a change of device"];
const HELD: [[bool; 2]; 4] = [[false, false], [true, false], [false, true], [true, true]];

/// The one rule for a gun that is left over: where it came from, what the host holds, and
/// which console it is on. Each row has whether it stays for [`HELD`] in turn.
#[test]
fn only_a_gun_that_is_held_stays() {
    let home = include_bytes!("../../../tests/roms/nestest/nestest.nes");
    let cabinets = InputDevice::Zapper(ZapperState::new_vs());
    let zapper = InputDevice::Zapper(ZapperState::new());
    let (no, yes) = (false, true);
    for (rom, what, gun, port, stays) in [
        (ROM, "the cabinet's gun", cabinets, 0, [no, yes, yes, yes]),
        (ROM, "the cabinet's gun", cabinets, 1, [no; 4]),
        (ROM, "an NES Zapper in a cabinet", zapper, 0, [no; 4]),
        (ROM, "an NES Zapper in a cabinet", zapper, 1, [no; 4]),
        (home, "the cabinet's gun at home", cabinets, 0, [no; 4]),
        (home, "the cabinet's gun at home", cabinets, 1, [no; 4]),
        (home, "the Zapper", zapper, 0, [no, yes, no, yes]),
        (home, "the Zapper", zapper, 1, [no, no, yes, yes]),
    ] {
        for way in WAYS {
            for (held, stays) in HELD.into_iter().zip(stays) {
                let mut nes = left_with(rom, way, gun, port);
                let said = format!("{what} on port {port} from {way}, held {held:?}");
                let whole = |nes: &Nes| format!("{:?}", nes.expansion_device(port));
                let before = whole(&nes);
                assert!(nes.expansion_device(port).is_some(), "{said}: left over");
                nes.settle_light_guns(held);
                assert_eq!(nes.expansion_device(port).is_some(), stays, "{said}");
                if stays {
                    assert_eq!(whole(&nes), before, "{said}: as it was");
                }
            }
        }
    }
}

/// The same for two consoles, each with its own two ports.
#[test]
fn each_console_of_a_cabinet_is_settled() {
    let mut rom = ROM.to_vec();
    rom[13] |= 5 << 4;
    let gun = Some(InputDevice::Zapper(ZapperState::new_vs()));
    for way in ["a state", "a reset", "a change of device"] {
        for held in 0..16_u8 {
            let held = [0, 1, 2, 3].map(|port| held >> port & 1 != 0);
            let mut dual = VsDualSystem::from_rom(&rom).expect("a cabinet");
            dual.main_mut().set_expansion_device(0, gun);
            dual.sub_mut().set_expansion_device(0, gun);
            match way {
                "a state" => {
                    let state = dual.snapshot();
                    dual = VsDualSystem::from_rom(&rom).unwrap();
                    dual.restore(&state).unwrap();
                }
                "a reset" => {
                    dual.main_mut().reset();
                    dual.sub_mut().reset();
                }
                _ => {}
            }
            let guns = |dual: &VsDualSystem| {
                [dual.main(), dual.sub()].map(|nes| nes.expansion_device(0).is_some())
            };
            assert_eq!(guns(&dual), [true; 2], "{way}: left over");
            dual.settle_light_guns(held);
            let stays = [held[0] || held[1], held[2] || held[3]];
            assert_eq!(guns(&dual), stays, "{way}, held {held:?}");
        }
    }
}

/// Nothing but a gun is taken off.
#[test]
fn other_devices_are_not_the_rules_business() {
    let home = include_bytes!("../../../tests/roms/nestest/nestest.nes");
    for rom in [ROM, &home[..]] {
        let mut nes = Nes::from_rom(rom).unwrap();
        nes.set_network_controller(0, 0);
        nes.set_paddle(1, 7, true);
        nes.settle_light_guns([false; 2]);
        assert!(matches!(
            nes.expansion_device(0),
            Some(InputDevice::NetworkController(_))
        ));
        assert!(matches!(
            nes.expansion_device(1),
            Some(InputDevice::Vaus(_))
        ));
    }
}
