// SPDX-License-Identifier: GPL-3.0-or-later
//! Writes saves with the version it is built against, or reads those of another version, through
//! the desktop's and the phones' own code. Run by `old_files.py`, which explains the method.
//!
//! `old-files-driver write|read IMAGES FILES`. It uses only what v3.8.0 already had. The Datach's
//! shared record came in v3.8.3: `--cfg unit` builds its part.

// Bytes of a pattern: the low eight bits are what is wanted.
#![allow(clippy::cast_possible_truncation)]
use rustynes_core::{Movie, Nes};
use rustynes_frontend::{battery_save::BatterySave, save_state};
use rustynes_mobile::NesController;
use std::{
    fs,
    panic::{AssertUnwindSafe, catch_unwind},
    path::{Path, PathBuf},
};
type R<T> = Result<T, String>;
const RATE: u32 = 48_000;
fn e<E: std::fmt::Display>(e: E) -> String {
    e.to_string()
}
fn hx(b: &[u8]) -> String {
    b.iter().map(|b| format!("{b:02x}")).collect()
}
/// Bytes that no fill makes, another at each place.
fn pat(len: usize) -> Vec<u8> {
    (0..len)
        .map(|i| ((i as u32).wrapping_mul(0x9E37_79B1) >> 24) as u8 ^ 0x5A)
        .collect()
}
fn nes(rom: &[u8], name: &str, bios: &[u8]) -> R<Nes> {
    if name.ends_with(".fds") {
        Nes::from_disk_with_sample_rate(rom, bios, RATE).map_err(e)
    } else if name.ends_with(".nsf") {
        Nes::from_nsf_with_sample_rate(rom, RATE).map_err(e)
    } else {
        Nes::from_rom_with_sample_rate(rom, RATE).map_err(e)
    }
}
fn frames(n: &mut Nes, c: u32) {
    for _ in 0..c {
        n.run_frame();
    }
}
fn write(rom: &[u8], name: &str, bios: &[u8], out: &Path) -> R<()> {
    // Desktop
    let d = out.join("desktop");
    let mut n = nes(rom, name, bios)?;
    let mut save = BatterySave::attach(&mut n, &d).map_err(e)?;
    if save.is_some() {
        let p = pat(n.save_data().len());
        n.save_data_mut().copy_from_slice(&p);
    }
    frames(&mut n, 20);
    if let Some(s) = save.as_mut() {
        s.flush(&mut n, true).map_err(e)?;
    }
    save_state::save_to_slot(&d, n.rom_sha256(), 1, &n.snapshot()).map_err(e)?;
    fs::write(
        out.join(format!("{name}.ram")),
        [n.wram(), n.save_data()].concat(),
    )
    .map_err(e)?;
    if n.disk_side_count() > 0 {
        fs::write(out.join(format!("{name}.disk")), n.disk_image_bytes()).map_err(e)?;
    }
    // Phone
    let c = NesController::new_with_fds_bios(rom.to_vec(), Some(bios.to_vec()), RATE).map_err(e)?;
    let len = c.battery_ram().len();
    if len > 0 {
        c.load_battery_ram(pat(len)).map_err(e)?;
    }
    for _ in 0..20 {
        c.step_frame();
    }
    fs::write(out.join(format!("{name}.msav")), c.battery_ram()).map_err(e)?;
    fs::write(out.join(format!("{name}.mst")), c.save_state()).map_err(e)?;
    if c.disk_side_count() > 0 {
        fs::write(out.join(format!("{name}.mdisk")), c.disk_image_bytes()).map_err(e)?;
    }
    c.movie_record_from_power_on();
    for _ in 0..10 {
        c.step_frame();
    }
    fs::write(out.join(format!("{name}.rnm")), c.movie_stop_recording()).map_err(e)?;
    Ok(())
}
/// What became of a save: the same bytes, or which part of them.
fn same(old: &[u8], now: &[u8]) -> String {
    if old == now {
        "same".into()
    } else if old.is_empty() {
        format!("none then, {} now", now.len())
    } else if old.len() == 0x2000 && now.len() == 0x400 && old[0x1000..0x1400] == *now {
        "its KiB at $7000".into()
    } else if old.len() == 2 * now.len() && old[now.len()..] == *now {
        "second half".into()
    } else if old.len() == 2 * now.len() && old[..now.len()] == *now {
        "first half".into()
    } else if !old.is_empty() && now.len() > old.len() && now.chunks(old.len()).all(|c| c == old) {
        format!("same, in each of {} banks", now.len() / old.len())
    } else if now.len() > old.len() && now[..old.len()] == *old {
        format!("same, and {} more", now.len() - old.len())
    } else {
        let d = old.iter().zip(now).filter(|(a, b)| a != b).count();
        format!("DIFFERENT {} to {}, {d} bytes", old.len(), now.len())
    }
}
fn read(rom: &[u8], name: &str, bios: &[u8], inp: &Path) -> Vec<(&'static str, String)> {
    let mut out = Vec::new();
    let mut go = |what, f: &mut dyn FnMut() -> R<String>| {
        let r = catch_unwind(AssertUnwindSafe(f)).unwrap_or_else(|_| Err("PANIC".into()));
        out.push((
            what,
            match r {
                Ok(s) => s,
                Err(s) => format!("refused: {s}"),
            },
        ));
    };
    let ram = fs::read(inp.join(format!("{name}.ram"))).unwrap_or_default();
    let d = inp.join("desktop-read");
    let old = |sha: &[u8; 32]| inp.join("desktop/battery").join(format!("{}.sav", hx(sha)));
    go("desktop save", &mut || {
        let mut n = nes(rom, name, bios)?;
        let Ok(file) = fs::read(old(n.rom_sha256())) else {
            return Ok("none".into());
        };
        let to = d.join("battery");
        fs::create_dir_all(&to).map_err(e)?;
        fs::write(to.join(format!("{}.sav", hx(n.rom_sha256()))), &file).map_err(e)?;
        let mut s = BatterySave::attach(&mut n, &d)
            .map_err(e)?
            .ok_or("no save now")?;
        let r = same(&file, n.save_data());
        frames(&mut n, 5);
        s.flush(&mut n, true).map_err(e)?;
        Ok(r)
    });
    go("desktop state", &mut || {
        let mut n = nes(rom, name, bios)?;
        let b = save_state::load_from_slot(&inp.join("desktop"), n.rom_sha256(), 1).map_err(e)?;
        n.restore(&b).map_err(e)?;
        if n.wram() != &ram[..0x800] {
            return Ok("DIFFERENT work RAM".into());
        }
        let r = same(&ram[0x800..], n.save_data());
        let back = n.snapshot();
        frames(&mut n, 5);
        n.restore(&back).map_err(e)?;
        Ok(r)
    });
    go("phone save", &mut || {
        let b = fs::read(inp.join(format!("{name}.msav"))).map_err(e)?;
        if b.is_empty() {
            return Ok("none".into());
        }
        let c =
            NesController::new_with_fds_bios(rom.to_vec(), Some(bios.to_vec()), RATE).map_err(e)?;
        if !c.accepts_battery_ram_len(b.len() as u64) {
            return Err(format!("{} bytes, not {}", b.len(), c.battery_ram().len()));
        }
        c.load_battery_ram(b.clone()).map_err(e)?;
        Ok(same(&b, &c.battery_ram()))
    });
    go("phone state", &mut || {
        let b = fs::read(inp.join(format!("{name}.mst"))).map_err(e)?;
        let sav = fs::read(inp.join(format!("{name}.msav"))).map_err(e)?;
        let c =
            NesController::new_with_fds_bios(rom.to_vec(), Some(bios.to_vec()), RATE).map_err(e)?;
        if !sav.is_empty() && c.accepts_battery_ram_len(sav.len() as u64) {
            c.load_battery_ram(sav.clone()).map_err(e)?;
        }
        c.load_state(b).map_err(e)?;
        let r = same(&sav, &c.battery_ram());
        for _ in 0..5 {
            c.step_frame();
        }
        Ok(r)
    });
    go("movie", &mut || {
        let b = fs::read(inp.join(format!("{name}.rnm"))).map_err(e)?;
        if b.is_empty() {
            return Ok("none".into());
        }
        let c =
            NesController::new_with_fds_bios(rom.to_vec(), Some(bios.to_vec()), RATE).map_err(e)?;
        let m = Movie::deserialize(&b).map(|_| ()).map_err(e);
        match (c.movie_play(b), m) {
            (Ok(()), Ok(())) => Ok("plays".into()),
            (a, b) => Err(format!(
                "{} / core: {}",
                a.err().map_or("taken".into(), e),
                b.err().unwrap_or("taken".into())
            )),
        }
    });
    if name.ends_with(".fds") {
        for (what, f) in [("desktop disk", "disk"), ("phone disk", "mdisk")] {
            go(what, &mut || {
                let b = fs::read(inp.join(format!("{name}.{f}"))).map_err(e)?;
                let bytes = if f == "disk" {
                    let n = rustynes_frontend::emu::boot_saved_disk(&b, bios, RATE, [7; 32])
                        .map_err(e)?;
                    n.disk_image_bytes()
                } else {
                    NesController::new_with_fds_bios(b.clone(), Some(bios.to_vec()), RATE)
                        .map_err(e)?
                        .disk_image_bytes()
                };
                Ok(format!(
                    "{}{}",
                    same(&b, &bytes),
                    if b == rom { ", NEVER WRITTEN" } else { "" }
                ))
            });
        }
    }
    #[cfg(unit)]
    let unit = inp.join("desktop/battery/datach-main-unit.sav");
    #[cfg(unit)]
    if name == "datach.nes"
        && let Ok(held) = fs::read(&unit)
    {
        let to = d.join("unit/battery");
        fs::create_dir_all(&to).unwrap();
        fs::copy(&unit, to.join("datach-main-unit.sav")).unwrap();
        go("phone Datach record", &mut || {
            let c = NesController::new(rom.to_vec(), RATE).map_err(e)?;
            c.open_main_unit(to.join("datach.sav").display().to_string())
                .map_or(Ok(()), Err)?;
            let s = c.save_state();
            Ok(if s.windows(held.len()).any(|w| w == held) {
                "same".into()
            } else {
                "DIFFERENT".into()
            })
        });
        go("desktop Datach record", &mut || {
            let mut n = nes(rom, name, bios)?;
            BatterySave::attach(&mut n, &d.join("unit"))
                .map_err(e)?
                .ok_or("no save")?;
            Ok(same(&held, &n.save_data()[..held.len()]))
        });
    }
    out
}
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let (mode, roms, dir) = (a[1].as_str(), PathBuf::from(&a[2]), PathBuf::from(&a[3]));
    let bios = fs::read(roms.join("../disksys.rom")).unwrap();
    std::panic::set_hook(Box::new(|i| eprintln!("PANIC {i}")));
    fs::create_dir_all(&dir).unwrap();
    let mut names: Vec<_> = fs::read_dir(&roms)
        .unwrap()
        .map(|f| f.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    for n in names {
        let rom = fs::read(roms.join(&n)).unwrap();
        if mode == "write" {
            let r = catch_unwind(AssertUnwindSafe(|| write(&rom, &n, &bios, &dir)))
                .unwrap_or_else(|_| Err("PANIC".into()));
            if let Err(w) = r {
                println!("{n}\twrite\t{w}");
            }
        } else if dir.join(format!("{n}.mst")).exists() {
            for (what, r) in read(&rom, &n, &bios, &dir) {
                println!("{n}\t{what}\t{r}");
            }
        }
    }
}
