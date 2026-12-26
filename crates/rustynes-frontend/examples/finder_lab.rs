// SPDX-License-Identifier: GPL-3.0-or-later
//! The lab of "Find my character" (ADR 0058): measure it on your own games.
//!
//! ```text
//! finder_lab record <rom> <out.rec> [<run.rnm> | <seed>]   play a game once, buttons tried
//! finder_lab find <in.rec> <out>                           search it: <out>.toml, <out>.png
//! finder_lab clicks <in.rec> <out>                         mark whom the search finds by clicks
//! finder_lab apply <map.toml> <in.rec> <out>               a rule learnt elsewhere, on it
//! finder_lab race <rom> <map.toml> <out> [<seed> <seed>]   a real race with that map
//! ```
//!
//! Recording takes a minute or so and is done once; searching a recording takes
//! seconds, so a change to `race::search` can be tried on many games at once.
//! `scripts/race/finder-lab.sh` does that. It uses the code the program ships, not a
//! copy: `race::find`, `race::search`, `race::player` and `race::RaceHost`.
//!
//! With no `.rnm` it plays by itself: START and A through the menus, then about at
//! random, mostly to the right. Many games never get going that way; a recording of
//! your own is better.
//!
//! A developer's tool: an example is in no shipped build.

#[cfg(target_arch = "wasm32")]
fn main() {}

#[cfg(not(target_arch = "wasm32"))]
fn main() -> std::process::ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match lab::run(&args.iter().map(String::as_str).collect::<Vec<_>>()) {
        Ok(said) => {
            println!("{said}");
            std::process::ExitCode::SUCCESS
        }
        Err(why) => {
            eprintln!("finder_lab: {why}");
            std::process::ExitCode::FAILURE
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
mod lab {
    #![allow(
        clippy::cast_possible_truncation, // small numbers
        clippy::cast_possible_wrap,
        clippy::cast_sign_loss
    )]

    use std::path::Path;
    use std::sync::Arc;

    use rustynes_core::{Buttons, FrameInput, Movie, MovieRecorder, Nes};
    use rustynes_frontend::movie_ui::MovieUi;
    use rustynes_frontend::race::clicks::{Answer, Marking, Outcome, somebody};
    use rustynes_frontend::race::find::{Candidate, Picture, Played};
    use rustynes_frontend::race::map::GhostMap;
    use rustynes_frontend::race::player::{self, Sprite};
    use rustynes_frontend::race::search::{Play, RAM, Shot, Test, agree, marks, outline};
    use rustynes_frontend::race::{GhostRun, RaceHost, RaceSetup, store};

    type Done<T> = Result<T, String>;

    /// As long as the most the search looks at: 15 seconds of menus and 60 of play.
    const FRAMES: usize = 75 * 60;
    const MENUS: usize = 14 * 60;

    pub fn run(args: &[&str]) -> Done<String> {
        match *args {
            ["record", rom, out] => record(rom, out, "1"),
            ["record", rom, out, how] => record(rom, out, how),
            ["find", rec, out] => find(rec, out),
            ["clicks", rec, out] => clicks(rec, out),
            ["apply", map, rec, out] => apply(map, rec, out),
            ["race", rom, map, out] => race(rom, map, out, 1, 7),
            ["race", rom, map, out, a, b] => race(rom, map, out, seed(a)?, seed(b)?),
            _ => {
                Err("record | find | clicks | apply | race; see the head of the source".to_string())
            }
        }
    }

    fn seed(text: &str) -> Done<u64> {
        text.parse()
            .map_err(|_| format!("{text:?} is not a seed (a number)"))
    }

    fn read(path: &str) -> Done<Vec<u8>> {
        std::fs::read(path).map_err(|e| format!("{path}: {e}"))
    }

    fn write(path: impl AsRef<Path>, bytes: &[u8]) -> Done<()> {
        let path = path.as_ref();
        std::fs::write(path, bytes).map_err(|e| format!("{}: {e}", path.display()))
    }

    /// Take away what an earlier run left at `path`.
    fn forget(path: &str) -> Done<()> {
        match std::fs::remove_file(path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(format!("{path}: {e}")),
            _ => Ok(()),
        }
    }

    fn console(rom: &[u8]) -> Done<Nes> {
        Nes::from_rom(rom).map_err(|e| e.to_string())
    }

    /// Somebody who knows nothing about games.
    fn buttons(seed: u64) -> impl Iterator<Item = Buttons> {
        let mut state = seed.wrapping_mul(0x9E37_79B9) | 1;
        let mut dice = move |sides: u64| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state % sides
        };
        let (mut way, mut act) = (Buttons::empty(), Buttons::empty());
        (0..).map(move |f: usize| {
            if f < MENUS {
                return match (f % 70 >= 60, f / 70 % 4) {
                    (false, _) => Buttons::empty(),
                    (true, 3) => Buttons::A,
                    (true, _) => Buttons::START,
                };
            }
            if f.is_multiple_of(24) {
                way = match dice(12) {
                    0..=5 => Buttons::RIGHT,
                    6 | 7 => Buttons::LEFT,
                    8 => Buttons::UP,
                    9 => Buttons::DOWN,
                    _ => Buttons::empty(),
                };
                act = match dice(6) {
                    0 | 1 => Buttons::A,
                    2 => Buttons::B,
                    _ => Buttons::empty(),
                };
            }
            way | if f % 24 < 14 { act } else { Buttons::empty() }
        })
    }

    fn play_blind(rom: &[u8], seed: u64) -> Done<GhostRun> {
        let mut movie: Movie = MovieRecorder::power_on(&console(rom)?).finish();
        let frame = |b| {
            let mut input = FrameInput::default();
            input.p1 = b;
            input
        };
        movie.frames = buttons(seed).take(FRAMES).map(frame).collect();
        Ok(GhostRun {
            movie: Arc::new(movie),
            record: None,
        })
    }

    fn record(rom: &str, out: &str, how: &str) -> Done<String> {
        let rom = read(rom)?;
        let is_movie = Path::new(how)
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("rnm"));
        let run = if is_movie {
            store::load_run(Path::new(how))?
        } else {
            play_blind(&rom, seed(how)?)?
        };
        let played = Played::new(&rom, &run)?;
        write(out, &pack(&played, console(&rom)?.rom_sha256()))?;
        let (frames, tests) = (played.play.shots.len(), played.play.tests.len());
        Ok(format!("{frames} frames, {tests} tests"))
    }

    fn find(rec: &str, out: &str) -> Done<String> {
        let (played, rom) = unpack(&read(rec)?)?;
        let found = played.candidates(&[], &[], &|| false).unwrap_or_default();
        let rows: Vec<&[Picture]> = found.iter().map(|c| &c.pictures[..]).collect();
        write(format!("{out}.png"), &sheet(&rows)?)?;
        // A rule of an earlier search is not one of this.
        let rule = format!("{out}.toml");
        forget(&rule)?;
        let map = map_of(&found, rom)?;
        if let Some(text) = map.as_ref().and_then(GhostMap::to_toml) {
            write(&rule, text.as_bytes())?;
        }
        let shown = map.map_or(0, |m| percent(&marks(&played.play, m.parts()), |m| *m != 0));
        let rounds: Vec<usize> = found.iter().map(|c| c.round).collect();
        Ok(format!(
            "answers {} rounds {rounds:?} shown {shown}%",
            found.len()
        ))
    }

    /// The map of a player who says yes to the first answer of every round.
    fn map_of(found: &[Candidate], rom: [u8; 32]) -> Done<Option<GhostMap>> {
        let mut parts = Vec::new();
        let mut last = None;
        for c in found {
            if last.replace(c.round) != Some(c.round) {
                player::add(&mut parts, &c.part)?;
            }
        }
        Ok((!parts.is_empty()).then(|| GhostMap::of_player(rom, parts)))
    }

    fn percent<T>(of: &[T], is: impl Fn(&T) -> bool) -> usize {
        of.iter().filter(|t| is(t)).count() * 100 / of.len().max(1)
    }

    /// "Mark my character" by somebody who clicks whom the search finds, a few pixels off,
    /// and skips a frame in which it shows nobody. The search is no judge of who the player
    /// is; what this measures is whether clicks lead to the same rule.
    fn clicks(rec: &str, out: &str) -> Done<String> {
        let sheet_at = format!("{out}.png");
        // Of an earlier run, whatever comes of this one.
        forget(&sheet_at)?;
        let (played, rom) = unpack(&read(rec)?)?;
        let found = played.candidates(&[], &[], &|| false).unwrap_or_default();
        let Some(map) = map_of(&found, rom)? else {
            return Ok("nobody to click".to_string());
        };
        let want = marks(&played.play, map.parts());
        let played = Arc::new(played);
        let mut marking = Marking::new(Arc::clone(&played)).ok_or("no frame to ask about")?;
        let mut dice = 1u32;
        let mut off = move || {
            dice = dice.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            (dice >> 16) as i32 % 11 - 5
        };
        let say = |f: usize| {
            let tall = if played.tall[f] { 16 } else { 8 };
            let at = outline(&played.play.shots[f].sprites, want[f], tall);
            at.map_or(Answer::Skipped, |b| {
                let x = b[0].midpoint(b[2]) + off();
                let y = b[1].midpoint(b[3]) + off();
                Answer::Here(x.clamp(0, 255) as u8, y.clamp(0, 239) as u8)
            })
        };
        let ended = somebody::answers(&mut marking, &[], say);
        let [here, _, skipped] = ended.said;
        let said = format!(
            "{here} clicks, {skipped} skipped, {} asked again",
            ended.more
        );
        let Some(Outcome::Found(solution)) = ended.outcome else {
            return Ok(format!("nothing fits; {said}"));
        };
        let mine = marks(&played.play, &[solution.part]);
        write(sheet_at, &sheet(&[&solution.pictures])?)?;
        let (both, same) = agree(&played.play, &want, &mine);
        Ok(format!(
            "shown {}%, by the search {}%; elsewhere than the search in {} of {both} frames; {said}",
            solution.shown,
            percent(&want, |m| *m != 0),
            both - same,
        ))
    }

    /// How a rule learnt on another recording compares with what this one says itself.
    fn apply(map: &str, rec: &str, out: &str) -> Done<String> {
        let (played, rom) = unpack(&read(rec)?)?;
        let text = String::from_utf8(read(map)?).map_err(|_| "the map is not text")?;
        let map = GhostMap::parse_for(&text, &rom)?;
        let found = played.candidates(&[], &[], &|| false).unwrap_or_default();
        let own = map_of(&found, rom)?;
        let own = own.map_or_else(
            || vec![0; played.play.shots.len()],
            |m| marks(&played.play, m.parts()),
        );
        let rule = marks(&played.play, map.parts());
        let (both, same) = agree(&played.play, &rule, &own);
        let pairs: Vec<(bool, bool)> = rule
            .iter()
            .zip(&own)
            .map(|(a, b)| (*a != 0, *b != 0))
            .collect();
        let rows = [played.pictures_of(&rule), played.pictures_of(&own)];
        write(format!("{out}.png"), &sheet(&[&rows[0], &rows[1]])?)?;
        Ok(format!(
            "both the same {}% both but elsewhere {}% rule only {}% own only {}% neither {}%",
            same * 100 / rule.len().max(1),
            (both - same) * 100 / rule.len().max(1),
            percent(&pairs, |p| *p == (true, false)),
            percent(&pairs, |p| *p == (false, true)),
            percent(&pairs, |p| *p == (false, false)),
        ))
    }

    /// Race the player of one seed against the ghost of another, as the program does,
    /// from the moment play begins. The sheet has 24 frames of the race.
    fn race(rom: &str, map: &str, out: &str, ghost: u64, live: u64) -> Done<String> {
        const ROWS: usize = 6;
        const ACROSS: usize = 4;
        let rom: Arc<[u8]> = read(rom)?.into();
        let mut nes = console(&rom)?;
        let map = store::load_map(Path::new(map), nes.rom_sha256())?;
        let run = play_blind(&rom, ghost)?;
        let ghosts: Vec<FrameInput> = run.movie.frames.clone();
        let (mut host, mut movie) = (RaceHost::default(), MovieUi::default());
        let mut setup = RaceSetup::against(Arc::clone(&rom), run, Arc::new(map));
        (setup.goal, setup.limit_frames) = (None, None);
        host.start(&mut nes, &mut movie, Arc::new(setup))?;
        host.finish_getting_ready();
        // The menus together, so that both are in one place when play begins.
        let apart = MENUS + 8 * 60;
        let every = (FRAMES - apart) / (ROWS * ACROSS);
        let (mut drawn, mut late, mut pictures) = (0usize, 0usize, Vec::new());
        let mut sink = vec![0.0f32; 4096];
        for (f, b) in buttons(live).take(FRAMES).enumerate() {
            let mut input = ghosts[f];
            if f >= apart {
                input.p1 = b;
            }
            input.apply_to(&mut nes);
            movie.before_frame(&mut nes);
            host.before_frame(&mut nes);
            // The ghost is made on its own thread, for a game at 60 frames a second: a
            // race run flat out would leave it behind, and it would not be drawn.
            std::thread::sleep(std::time::Duration::from_millis(8));
            nes.run_frame();
            movie.after_frame(nes.framebuffer());
            while nes.drain_audio_into(&mut sink) == sink.len() {}
            let mut picture = nes.framebuffer().to_vec();
            host.after_frame(&mut nes, &mut movie, &mut picture, false);
            if f < apart {
                continue;
            }
            drawn += usize::from(picture != nes.framebuffer());
            late += usize::from(host.status().ghost_late);
            if (f - apart).is_multiple_of(every) && pictures.len() < ROWS * ACROSS {
                let rgb = picture.chunks(4).flat_map(|p| [p[0], p[1], p[2]]).collect();
                pictures.push(Picture {
                    frame: f,
                    rgb,
                    outline: [0; 4],
                });
            }
        }
        let rows: Vec<&[Picture]> = pictures.chunks(ACROSS).collect();
        write(format!("{out}.png"), &sheet(&rows)?)?;
        let status = host.status();
        Ok(format!(
            "ghost drawn in {}% of the frames, late in {late}; {:?} {}",
            drawn * 100 / (FRAMES - apart),
            status.ghost,
            status.note
        ))
    }

    const PICTURE: (usize, usize) = (256, 240);

    /// Pictures in rows, with what is outlined in a light frame.
    fn sheet(rows: &[&[Picture]]) -> Done<Vec<u8>> {
        let across = rows.iter().map(|r| r.len()).max().unwrap_or(0).max(1) * PICTURE.0;
        let down = rows.len().max(1) * PICTURE.1;
        let mut image = vec![0u8; across * down * 3];
        for (r, row) in rows.iter().enumerate() {
            for (c, p) in row.iter().enumerate() {
                let [left, top, right, bottom] = p.outline;
                for (i, rgb) in p.rgb.chunks(3).enumerate() {
                    let (x, y) = (i % PICTURE.0, i / PICTURE.0);
                    let is_in = |by: i32| {
                        (left - by..right + by).contains(&(x as i32))
                            && (top - by..bottom + by).contains(&(y as i32))
                    };
                    let rim = right > left && is_in(2) && !is_in(0);
                    let at = ((r * PICTURE.1 + y) * across + c * PICTURE.0 + x) * 3;
                    image[at..at + 3].copy_from_slice(if rim { &[255, 0, 255] } else { rgb });
                }
            }
        }
        let mut out = Vec::new();
        let mut png = png::Encoder::new(&mut out, across as u32, down as u32);
        png.set_color(png::ColorType::Rgb);
        png.set_depth(png::BitDepth::Eight);
        png.write_header()
            .and_then(|mut w| w.write_image_data(&image))
            .map_err(|e| e.to_string())?;
        Ok(out)
    }

    /// The first bytes of a recording file. It is read only by the version of this tool
    /// that wrote it: record again after a change to what is recorded.
    const MAGIC: &[u8; 8] = b"RNFIND03";

    fn pack(p: &Played, rom: &[u8; 32]) -> Vec<u8> {
        fn shot(out: &mut Vec<u8>, s: &Shot) {
            // Followed over the seams of the scroll, so it may be negative or large.
            let (x, y) = s.camera.unwrap_or_default();
            out.push(u8::from(s.camera.is_some()));
            out.extend(x.to_le_bytes());
            out.extend(y.to_le_bytes());
            out.push(s.sprites.len() as u8);
            for q in &s.sprites {
                out.extend([q.x, q.y, q.tile, q.attr, q.slot]);
            }
            out.extend(&s.ram[..]);
        }
        let mut out = [&MAGIC[..], rom].concat();
        let number = |out: &mut Vec<u8>, n: usize| out.extend((n as u32).to_le_bytes());
        number(&mut out, p.from);
        number(&mut out, p.play.first);
        number(&mut out, p.play.shots.len());
        for ((s, tall), seen) in p.play.shots.iter().zip(&p.tall).zip(&p.seen) {
            out.push(u8::from(*tall));
            out.extend(seen.to_le_bytes());
            shot(&mut out, s);
        }
        number(&mut out, p.play.tests.len());
        for t in &p.play.tests {
            number(&mut out, t.at);
            t.ends.iter().for_each(|s| shot(&mut out, s));
        }
        number(&mut out, p.pictures.len());
        for (f, rgb) in &p.pictures {
            number(&mut out, *f);
            out.extend(&rgb[..]);
        }
        out
    }

    struct Bytes<'a>(&'a [u8]);

    impl<'a> Bytes<'a> {
        fn take(&mut self, n: usize) -> Done<&'a [u8]> {
            let (now, rest) = self
                .0
                .split_at_checked(n)
                .ok_or("the recording is cut off")?;
            self.0 = rest;
            Ok(now)
        }

        fn array<const N: usize>(&mut self) -> Done<[u8; N]> {
            self.take(N)?.try_into().map_err(|_| "cut off".to_string())
        }

        fn number(&mut self) -> Done<usize> {
            Ok(u32::from_le_bytes(self.array()?) as usize)
        }

        fn shot(&mut self) -> Done<Shot> {
            let [has_camera] = self.array()?;
            let x = i32::from_le_bytes(self.array()?);
            let y = i32::from_le_bytes(self.array()?);
            let [n] = self.array()?;
            let sprites = self.take(usize::from(n) * 5)?.chunks(5);
            Ok(Shot {
                camera: (has_camera != 0).then_some((x, y)),
                sprites: sprites
                    .map(|q| Sprite {
                        x: q[0],
                        y: q[1],
                        tile: q[2],
                        attr: q[3],
                        slot: q[4],
                    })
                    .collect(),
                ram: self.take(RAM)?.into(),
            })
        }
    }

    fn unpack(bytes: &[u8]) -> Done<(Played, [u8; 32])> {
        let mut b = Bytes(bytes);
        if b.take(MAGIC.len())? != MAGIC {
            return Err("not a recording of this version of finder_lab".to_string());
        }
        let rom = b.array()?;
        let mut p = Played {
            from: b.number()?,
            ..Played::default()
        };
        let mut play = Play {
            first: b.number()?,
            ..Play::default()
        };
        for _ in 0..b.number()? {
            p.tall.push(b.array::<1>()? != [0]);
            p.seen.push(u64::from_le_bytes(b.array()?));
            play.shots.push(b.shot()?);
        }
        for _ in 0..b.number()? {
            let at = b.number()?;
            let ends: Vec<Shot> = (0..6).map(|_| b.shot()).collect::<Done<_>>()?;
            let ends = ends.try_into().map_err(|_| "six ends".to_string())?;
            play.tests.push(Test { at, ends });
        }
        for _ in 0..b.number()? {
            let f = b.number()?;
            let rgb = b.take(PICTURE.0 * PICTURE.1 * 3)?;
            p.pictures.push((f, rgb.into()));
        }
        p.play = play;
        let frames = p.play.shots.len();
        if p.pictures.iter().any(|(f, _)| *f >= frames) {
            Err("a picture is of a frame that is not there".to_string())
        } else if !p.play.is_sound() {
            Err("a test or a sprite is somewhere that is not there".to_string())
        } else {
            Ok((p, rom))
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        fn played() -> Played {
            let shot = |x: Option<(i32, i32)>, n: u8| Shot {
                camera: x,
                sprites: (0..n)
                    .map(|i| Sprite {
                        x: i,
                        y: 200,
                        tile: 3,
                        attr: 0xE1,
                        slot: 63 - i,
                    })
                    .collect(),
                ram: (0..RAM).map(|i| (i * 7) as u8 ^ n).collect(),
            };
            let shots = vec![
                shot(None, 0),
                shot(Some((511, 479)), 64),
                shot(Some((0, 0)), 5),
                // Left of and above where it began, and further than 16 bits.
                shot(Some((-1, -1)), 1),
                shot(Some((-70_000, 3)), 1),
                shot(Some((3, 70_000)), 1),
            ];
            let ends = std::array::from_fn(|i| shot(Some((i as i32 - 3, -9)), i as u8));
            Played {
                play: Play {
                    shots,
                    first: 1,
                    tests: vec![Test { at: 2, ends }],
                },
                from: 880,
                tall: vec![true, false, true, false, false, true],
                seen: vec![0, u64::MAX, 0x15, 1, 0, 1 << 63],
                pictures: vec![(1, vec![5; PICTURE.0 * PICTURE.1 * 3].into())],
            }
        }

        #[test]
        fn a_recording_is_read_back_as_it_was_written() {
            let p = played();
            let bytes = pack(&p, &[9; 32]);
            let (again, rom) = unpack(&bytes).expect("whole");
            assert_eq!(rom, [9; 32]);
            assert_eq!(format!("{again:?}"), format!("{p:?}"));
            for n in [0, 7, 8, 50, 3000, bytes.len() - 1] {
                assert!(unpack(&bytes[..n]).is_err(), "{n} bytes");
            }
            let mut p = played();
            p.play.tests[0].at = 6;
            assert!(unpack(&pack(&p, &[9; 32])).is_err(), "a test past the end");
        }

        /// Nor does marking that comes to nothing leave the picture of an earlier one.
        #[test]
        fn clicks_that_lead_nowhere_take_the_old_picture_away() {
            let dir = tempfile::tempdir().expect("a folder");
            let at = |name: &str| dir.path().join(name).display().to_string();
            let mut nobody = played();
            nobody.play.tests.clear();
            write(at("a.rec"), &pack(&nobody, &[9; 32])).expect("written");
            write(at("a.png"), b"of the last run").expect("written");
            let said = clicks(&at("a.rec"), &at("a"));
            assert_eq!(said, Ok("nobody to click".to_string()));
            assert!(!Path::new(&at("a.png")).exists());
        }

        /// A search that finds nobody leaves no rule of an earlier one to be applied.
        #[test]
        fn an_empty_search_takes_the_old_map_away() {
            let dir = tempfile::tempdir().expect("a folder");
            let at = |name: &str| dir.path().join(name).display().to_string();
            let mut nobody = played();
            nobody.play.tests.clear();
            write(at("a.rec"), &pack(&nobody, &[9; 32])).expect("written");
            for _ in 0..2 {
                assert!(
                    find(&at("a.rec"), &at("a"))
                        .expect("searched")
                        .contains("answers 0")
                );
                assert!(!Path::new(&at("a.toml")).exists());
                write(at("a.toml"), b"an older rule").expect("written");
            }
        }

        #[test]
        fn a_slot_there_is_not_is_refused() {
            let mut p = played();
            p.play.shots[1].sprites[0].slot = 64;
            assert!(unpack(&pack(&p, &[9; 32])).is_err());
        }

        #[test]
        fn playing_blind_is_the_same_every_time() {
            let play = |s| buttons(s).take(2000).collect::<Vec<_>>();
            assert_eq!(play(3), play(3));
            assert_eq!(
                play(3)[..MENUS],
                play(4)[..MENUS],
                "the menus are the menus"
            );
            assert_ne!(play(3), play(4));
        }

        #[test]
        fn a_wrong_command_says_what_there_is() {
            assert!(run(&[]).expect_err("nothing").contains("record | find"));
            assert!(run(&["record", "x", "y", "z"]).is_err());
        }
    }
}
