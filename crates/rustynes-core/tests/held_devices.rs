//! v3.8.4 — `Nes::hold_devices`, the one rule of what is plugged into a console: after it
//! both ports hold what the same call gives a console that was just opened, whatever was
//! there before. Whole: every device that can be on a port, on either or both, against
//! every pair that a host can hold, on a home console, a Vs. System and two consoles. The
//! desktop runs the same table through its own input, over the ways a device is left
//! (`the_first_live_frame_has_what_the_setting_says`).

use rustynes_core::{DeviceInput, ExtraInput, InputDevice, Nes, VsDualSystem};

const HOME: &[u8] = include_bytes!("../../../tests/roms/nestest/nestest.nes");
const VS: &[u8] = include_bytes!("../../../tests/roms/vs/gun.nes");

/// Each device and none, held in a way that is not its rest.
const DEVICES: [DeviceInput; 13] = [
    DeviceInput::None,
    DeviceInput::Zapper {
        x: 5,
        y: 6,
        trigger: true,
    },
    DeviceInput::VsZapper {
        x: 7,
        y: 8,
        trigger: true,
    },
    DeviceInput::Vaus {
        position: 9,
        fire: true,
    },
    DeviceInput::PowerPad(0x0F0),
    DeviceInput::FamilyTrainer(0x0F0),
    DeviceInput::SnesMouse {
        dx: 3,
        dy: -4,
        left: true,
        right: true,
        sensitivity: 1,
    },
    DeviceInput::FamilyKeyboard([1; 9]),
    DeviceInput::SuborKeyboard([1; 9]),
    DeviceInput::KonamiHyperShot(5),
    DeviceInput::BandaiHyperShot(5),
    DeviceInput::HoriTrack {
        buttons: 5,
        axis1: 3,
        axis2: -3,
        speed_lo: true,
        rotation_l: true,
    },
    DeviceInput::NetworkController(0x0012_3456),
];

type Ports = [Option<InputDevice>; 2];

fn ports(nes: &Nes) -> Ports {
    [0, 1].map(|port| *nes.expansion_device(port))
}

/// With the inner state, which `DeviceInput` leaves out.
fn whole(ports: Ports) -> [String; 2] {
    ports.map(|device| format!("{device:?}"))
}

const fn kind(device: Option<InputDevice>) -> core::mem::Discriminant<DeviceInput> {
    core::mem::discriminant(&DeviceInput::capture(&device))
}

/// Every device, as it is in the middle of being read: strobed, and then read three times.
fn in_use() -> Vec<Option<InputDevice>> {
    DEVICES
        .into_iter()
        .map(|device| {
            let mut nes = Nes::from_rom(HOME).unwrap();
            device.apply(&mut nes, 1);
            let mut device = *nes.expansion_device(1);
            if let Some(device) = &mut device {
                device.write_strobe(1);
                device.write_strobe(0);
                for _ in 0..3 {
                    device.read();
                }
            }
            device
        })
        .collect()
}

#[test]
fn both_ports_hold_what_is_held_and_nothing_else() {
    let in_use = in_use();
    let mut cells = 0;
    for rom in [HOME, VS] {
        let mut nes = Nes::from_rom(rom).unwrap();
        for held_1 in DEVICES {
            for held_2 in DEVICES {
                let held = [held_1, held_2];
                let mut fresh = Nes::from_rom(rom).unwrap();
                fresh.hold_devices(held);
                let wanted = ports(&fresh);
                for first in &in_use {
                    for second in &in_use {
                        let left = [*first, *second];
                        for (port, device) in left.into_iter().enumerate() {
                            nes.set_expansion_device(port, device);
                        }
                        nes.hold_devices(held);
                        let found = ports(&nes);
                        let said = || format!("held {held:?}, left {left:?}");
                        assert_eq!(
                            ExtraInput::capture(&nes).devices,
                            ExtraInput::capture(&fresh).devices,
                            "{}",
                            said()
                        );
                        for port in 0..2 {
                            // One that is there already stays as it was; any other is new.
                            let same = kind(left[port]) == kind(wanted[port]);
                            let expected = if same {
                                let mut other = Nes::from_rom(rom).unwrap();
                                other.set_expansion_device(port, left[port]);
                                DeviceInput::capture(&wanted[port]).apply(&mut other, port);
                                whole(ports(&other))[port].clone()
                            } else {
                                whole(wanted)[port].clone()
                            };
                            assert_eq!(whole(found)[port], expected, "port {port}, {}", said());
                        }
                        cells += 1;
                    }
                }
            }
        }
    }
    assert_eq!(cells, 2 * 13 * 13 * 13 * 13, "the whole table");
}

/// What a console that was just opened gets: the devices as they are held, but for the
/// guns. Without this the table would also pass if all of them gave nothing.
#[test]
fn a_gun_is_the_one_the_console_takes() {
    let is_gun =
        |d: DeviceInput| matches!(d, DeviceInput::Zapper { .. } | DeviceInput::VsZapper { .. });
    let aim = |d: DeviceInput| match d {
        DeviceInput::Zapper { x, y, trigger } | DeviceInput::VsZapper { x, y, trigger } => {
            (x, y, trigger)
        }
        _ => unreachable!(),
    };
    for held_1 in DEVICES {
        for held_2 in DEVICES {
            let held = [held_1, held_2];
            let got = |rom| {
                let mut nes = Nes::from_rom(rom).unwrap();
                nes.hold_devices(held);
                ExtraInput::capture(&nes).devices
            };
            // At home each port has its own, and a gun is the NES Zapper.
            let home = held.map(|d| {
                if is_gun(d) {
                    let (x, y, trigger) = aim(d);
                    DeviceInput::Zapper { x, y, trigger }
                } else {
                    d
                }
            });
            assert_eq!(got(HOME), home, "{held:?}");
            // A cabinet has one gun, on port 1, and the other port keeps what it holds.
            let mut cabinet = held.map(|d| if is_gun(d) { DeviceInput::None } else { d });
            if let Some(gun) = held.into_iter().find(|&d| is_gun(d)) {
                let (x, y, trigger) = aim(gun);
                cabinet[0] = DeviceInput::VsZapper { x, y, trigger };
            }
            assert_eq!(got(VS), cabinet, "{held:?}");
        }
    }
}

/// Two consoles: the first two ports are the main console's, the others the second's.
#[test]
fn each_console_of_a_cabinet_has_its_own_two_ports() {
    let mut rom = VS.to_vec();
    rom[13] |= 5 << 4;
    let mut dual = VsDualSystem::from_rom(&rom).expect("a cabinet");
    let in_use = in_use();
    for (n, &device) in DEVICES.iter().enumerate() {
        let others = [1, 4, 9].map(|by| DEVICES[(n + by) % DEVICES.len()]);
        let held = [device, others[0], others[1], others[2]];
        for left in &in_use {
            for port in 0..2 {
                dual.main_mut().set_expansion_device(port, *left);
                dual.sub_mut().set_expansion_device(port, *left);
            }
            dual.hold_devices(held);
            for (nes, held) in [
                (dual.main(), [held[0], held[1]]),
                (dual.sub(), [held[2], held[3]]),
            ] {
                let mut alone = Nes::from_rom(VS).unwrap();
                alone.hold_devices(held);
                assert_eq!(
                    ExtraInput::capture(nes).devices,
                    ExtraInput::capture(&alone).devices,
                    "{held:?}, left {left:?}"
                );
            }
        }
    }
}
