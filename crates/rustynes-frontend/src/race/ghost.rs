// SPDX-License-Identifier: GPL-3.0-or-later
//! The ghost: a second console replaying a recorded run, and the cut-out of its
//! player sprites (`T-GHOST-RACE`, ADR 0053).
//!
//! # It runs on a thread of its own
//!
//! Until v3.8.2 the ghost's console ran after the player's, on the emulation
//! thread and under the emulator lock, so a race frame cost two consoles
//! (10.4 ms against 5.0 on a Core i9-10850K) and a busy machine could not keep
//! up. Now a [`Console`] runs ahead on a worker thread and hands finished frames
//! over in blocks; [`Ghost`] is the race's end of that queue. Replaying is
//! deterministic and the console shares nothing with the player's, so what is
//! drawn on a given frame does not depend on when the worker made it.
//!
//! **The race never waits for the worker.** A frame that is not there in time is
//! skipped ([`Step::Late`]): the ghost is not drawn, the race goes on at full
//! speed, and the ghost is back, at the right frame, once the worker has caught
//! up. A late frame is never drawn over another.
//!
//! # It cannot touch the player's run
//!
//! The ghost owns its [`Nes`]. The only things that cross between the two
//! consoles are RAM bytes read from the player's through the side-effect-free
//! peek, and pixels written to a copy of the player's picture after the frame
//! is finished, sampled for the speakers and folded into the recording's
//! attestation. `race::tests::the_players_run_is_identical_with_and_without_a_ghost`
//! holds that to account.
//!
//! # Never a wrong ghost
//!
//! A run from another emulation epoch may not play back. When the run has a
//! [`RunRecord`] the worker hands over no frame until the next checkpoint
//! ([`INTERVAL`](super::record::INTERVAL)) has matched, so every frame drawn was
//! confirmed by a checkpoint after it. At the first mismatch the frames since
//! the last good checkpoint are dropped unseen and the ghost stops with
//! [`Step::Diverged`]. A run with no record is replayed as it comes.
//!
//! # Why the sprites are cut from the ghost's picture
//!
//! The obvious way to draw a ghost is to read its OAM and pattern tables and
//! render the sprites again. That would be a second, worse PPU: wrong for
//! every game that switches CHR banks or palettes during the frame. The ghost
//! has already been drawn by the real one, so [`Overlay::cut`] copies the
//! finished pixels. The PPU's sprite-owner capture says which of the 64 sprites
//! drew each of them, so the player's are kept and nothing else: not even an enemy of
//! the same look standing on the same spot, which until v3.8.2 lost its pixels to the
//! ghost. A ghost behind a pillar is hidden by its own pillar.

use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, SyncSender, TryRecvError};
use std::sync::mpsc::{channel, sync_channel};
use std::time::{Duration, Instant};

use rustynes_core::rustynes_ppu::SpriteOwnerPixel;
use rustynes_core::{Movie, Nes};

use super::Machine;
use super::camera::{self, Eye, View};
use super::challenge::GoalClock;
use super::map::{GhostMap, RamSample, RamSampler};
use super::player::{Follower, Sprite};
use super::record::{RunRecord, interval, state_hash};
use crate::config::GhostTint;
use crate::perf::Cost;

const WIDTH: i32 = 256;
const HEIGHT: i32 = 240;

/// The player's pixels of one ghost frame, at the ghost's screen positions. The colour
/// is the PPU's number for it, which becomes one of the player's own palette when it is
/// drawn: the ghost's console has never heard of their settings, which can change while
/// the race runs.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Overlay {
    pixels: Vec<(u8, u8, u16)>,
}

impl Overlay {
    /// Collect the visible pixels of OAM `slots` from the frame `nes` just ran,
    /// with its sprite-owner capture armed.
    ///
    /// `oam` is the sprite table as the frame began and `tall` the sprite height. A slot
    /// that the game gave to another sprite in the middle of the picture drew that one
    /// too, under the same number, so a pixel must also be where the slot's sprite was.
    ///
    /// What the overlay held is replaced, and its memory kept.
    fn cut(&mut self, nes: &Nes, oam: &[u8; 256], tall: bool, slots: u64) {
        self.pixels.clear();
        if slots == 0 {
            return;
        }
        let Some(frame) = nes.sprite_owner_frame().filter(|f| f.is_whole()) else {
            return;
        };
        // Each pixel is there once. One whose sprite is not known is nobody's.
        let height = if tall { 16 } else { 8 };
        let mine = |p: &&SpriteOwnerPixel| {
            if p.owner > 63 || slots >> p.owner & 1 == 0 {
                return false;
            }
            let at = usize::from(p.owner) * 4;
            // OAM holds the line above the sprite.
            let (left, top) = (oam[at + 3], u16::from(oam[at]) + 1);
            p.x.checked_sub(left).is_some_and(|x| x < 8)
                && (top..top + height).contains(&u16::from(p.y))
        };
        self.pixels.extend(
            frame
                .pixels()
                .iter()
                .filter(mine)
                .map(|p| (p.x, p.y, p.index)),
        );
    }

    /// Blend the pixels into `frame` (256x240 RGBA) as `look` says, moved by
    /// `shift`, in the colours `palette` gives them.
    fn blend(
        &self,
        frame: &mut [u8],
        shift: (i32, i32),
        look: Look,
        field: Option<[u16; 4]>,
        palette: impl Fn(u16) -> [u8; 4],
    ) {
        let [left, top, right, bottom] = field.map_or([0, 0, WIDTH, HEIGHT], |f| f.map(i32::from));
        for &(x, y, index) in &self.pixels {
            let (x, y) = (i32::from(x) + shift.0, i32::from(y) + shift.1);
            if !(left..right).contains(&x) || !(top..bottom).contains(&y) {
                continue;
            }
            let i = ((y * WIDTH + x) * 4) as usize;
            if let Some(dst) = frame.get_mut(i..i + 3) {
                let [red, green, blue, _] = palette(index);
                look.over(dst, [red, green, blue]);
            }
        }
    }
}

/// How strongly a ghost is drawn, and in what tint. The player's choice; it changes
/// nothing but the picture, and at once.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Look {
    /// The ghost's share of a pixel, of 256.
    share: i32,
    /// What its colours are mixed with, half and half.
    tint: Option<[u8; 3]>,
}

impl Look {
    /// `percent` is taken into 10 to 100: a ghost that cannot be seen is turned off, not
    /// made faint.
    #[must_use]
    pub fn new(percent: u8, tint: GhostTint) -> Self {
        Self {
            share: (i32::from(percent.clamp(10, 100)) * 256 + 50) / 100,
            tint: match tint {
                GhostTint::None => None,
                GhostTint::Red => Some([255, 40, 40]),
                GhostTint::Green => Some([40, 255, 40]),
                GhostTint::Blue => Some([60, 90, 255]),
                GhostTint::White => Some([255; 3]),
            },
        }
    }

    /// One of the ghost's colours over what is there.
    fn over(self, there: &mut [u8], mut colour: [u8; 3]) {
        if let Some(tint) = self.tint {
            for (c, t) in colour.iter_mut().zip(tint) {
                *c = c.midpoint(t);
            }
        }
        for (d, s) in there.iter_mut().zip(colour) {
            let there = i32::from(*d);
            // At a half this is `midpoint`, which is what it was before v3.8.2.
            *d = (there + (((i32::from(s) - there) * self.share) >> 8)) as u8;
        }
    }
}

impl Default for Look {
    fn default() -> Self {
        Self::new(50, GhostTint::None)
    }
}

/// A frame of the ghost, with what says where it goes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Frame {
    overlay: Overlay,
    ram: RamSample,
    /// What it showed of the world, for a map whose camera is found by looking.
    view: Option<View>,
}

/// Confirmed blocks that may wait in the queue. With a record a block is one
/// checkpoint's worth, so the worker is at most four of them, two seconds, ahead
/// of the race; that is what it has to ride out a stall.
const BLOCKS_AHEAD: usize = 4;

/// How long a real-time worker sleeps after every frame it makes, about a fiftieth
/// of the time the frame took. A thread at real-time priority (`raise_ghost_priority`)
/// that runs on without a blocking system call for longer than `RLIMIT_RTTIME`,
/// often 200 ms on a desktop set up for audio, gets the whole process killed.
const BREATH: Duration = Duration::from_micros(100);

/// The frames in a block of a run with no record, which has nothing to wait for.
/// Small, so that the race can begin after a few frames.
const UNCHECKED_BLOCK: usize = 10;

/// How many frames the race may be held for its ghost: two seconds. A machine
/// that has not made the first block by then races without it, until it has.
const READY_LIMIT: u32 = 120;

/// How the recording ended, sent once, after its last confirmed frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum End {
    /// Every frame was replayed.
    Over,
    /// The checkpoint at this frame did not match (0: the record has none that
    /// covers the last frames).
    Diverged(usize),
    /// The CPU stopped for good in this frame, counting from 1.
    Crashed(usize),
}

/// What the worker hands over: frames that follow the ones before, and the end
/// if there are no more.
struct Block {
    frames: Vec<Frame>,
    end: Option<End>,
}

/// What [`Ghost::step`] did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Step {
    /// There is a frame to draw.
    Shown,
    /// The frame is not ready. The race goes on without it.
    Late,
    /// The recording is over.
    Over,
    /// The next frame could not be confirmed: the run does not play back. The
    /// frame of the checkpoint that did not match.
    Diverged(usize),
    /// The ghost's CPU has stopped for good, part-way through this frame.
    Crashed(usize),
}

/// Whether the race is to wait for its ghost ([`Ghost::get_ready`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Ready {
    /// It may begin, or has begun.
    Yes,
    /// It waits, and this is the first time it was asked.
    First,
    /// It still waits.
    Waiting,
}

/// What the worker does, for the performance log: measured only while one is written, read
/// by whoever writes it, and waited for by nobody. Without a log a frame costs one relaxed
/// load.
#[derive(Debug, Default)]
struct Work {
    /// How far the console is, told once a block, also without a log.
    made: AtomicU32,
    /// Which log this is for, the frames since the last look, the longest of them and the
    /// microseconds they took, in one number ([`Self::pack`]): so no look has a part of a
    /// frame, and no log one that began before it. The log's number is odd while one is
    /// written.
    spent: AtomicU64,
}

impl Work {
    /// Bits of the log's number; of the count, a second's worth of frames many times
    /// over; and of the longest, 16 seconds. The sum has the other 26, over a minute.
    /// What does not fit stays at the most there is; of more frames than can be counted the
    /// first ones are, so that the mean is one.
    const LOG: u32 = 4;
    const COUNT: u32 = 10;
    const LONGEST: u32 = 24;

    const fn most(bits: u32) -> u64 {
        (1 << bits) - 1
    }

    /// The log, the count, the longest and the sum.
    const fn unpack(spent: u64) -> [u64; 4] {
        [
            spent & Self::most(Self::LOG),
            spent >> Self::LOG & Self::most(Self::COUNT),
            spent >> (Self::LOG + Self::COUNT) & Self::most(Self::LONGEST),
            spent >> (Self::LOG + Self::COUNT + Self::LONGEST),
        ]
    }

    fn pack([log, count, longest, sum]: [u64; 4]) -> u64 {
        let rest = 64 - Self::LOG - Self::COUNT - Self::LONGEST;
        log & Self::most(Self::LOG)
            | count.min(Self::most(Self::COUNT)) << Self::LOG
            | longest.min(Self::most(Self::LONGEST)) << (Self::LOG + Self::COUNT)
            | sum.min(Self::most(rest)) << (Self::LOG + Self::COUNT + Self::LONGEST)
    }

    /// The log that is written, if one is.
    fn log(&self) -> Option<u64> {
        let [log, ..] = Self::unpack(self.spent.load(Ordering::Relaxed));
        (log % 2 == 1).then_some(log)
    }

    /// When a frame begins: for which log and now, if anybody wants to know.
    fn begin(&self) -> Option<(u64, Instant)> {
        self.log().map(|log| (log, Instant::now()))
    }

    /// It is made.
    fn frame(&self, (log, began): (u64, Instant)) {
        self.add(log, began.elapsed());
    }

    /// Nothing, if `log` is not the one written now.
    fn add(&self, log: u64, took: Duration) {
        let took = u64::try_from(took.as_micros()).unwrap_or(u64::MAX);
        self.spent
            .update(Ordering::Relaxed, Ordering::Relaxed, |spent| {
                let [now, count, longest, sum] = Self::unpack(spent);
                if now != log {
                    return spent;
                }
                let longest = longest.max(took);
                if count == Self::most(Self::COUNT) {
                    // There is no room to count it, and its time alone would raise the mean.
                    return Self::pack([log, count, longest, sum]);
                }
                Self::pack([log, count + 1, longest, sum.saturating_add(took)])
            });
    }

    /// Measure from now on, for a new log, or no more.
    fn set(&self, on: bool) {
        if self.log().is_some() != on {
            self.spent
                .update(Ordering::Relaxed, Ordering::Relaxed, |spent| {
                    Self::pack([Self::unpack(spent)[0] + 1, 0, 0, 0])
                });
        }
    }

    /// The cost of a frame since this was last asked.
    fn cost(&self) -> Cost {
        let spent = self
            .spent
            .update(Ordering::Relaxed, Ordering::Relaxed, |spent| {
                Self::pack([Self::unpack(spent)[0], 0, 0, 0])
            });
        let [_, count, longest, sum] = Self::unpack(spent);
        Cost::of(
            count as u32,
            Duration::from_micros(sum),
            Duration::from_micros(longest),
        )
    }
}

/// A map's `hidden_when`: whether the game has no player to show.
struct Hidden {
    when: GoalClock,
    /// What it came to at the last frame.
    last: bool,
}

/// The console that replays the run. It is the worker's alone.
struct Console {
    nes: Box<Nes>,
    movie: Arc<Movie>,
    record: Option<Arc<RunRecord>>,
    map: Arc<GhostMap>,
    /// Frames the console has run.
    cursor: usize,
    ram: RamSampler,
    /// Follows the player, for a map that says what it looks like.
    follower: Follower,
    /// Follows the camera, for a map that does not say where it is.
    eye: Eye,
    audio: Vec<f32>,
    /// The race has let go ([`Ghost`]'s drop): make nothing more.
    gone: Arc<AtomicBool>,
    work: Arc<Work>,
    hidden: Option<Hidden>,
}

impl Console {
    /// Build a console from `rom` and put it at `movie`'s start.
    fn new(
        rom: &[u8],
        movie: Arc<Movie>,
        record: Option<Arc<RunRecord>>,
        map: Arc<GhostMap>,
    ) -> Result<Self, String> {
        let mut nes =
            Box::new(crate::hdpack_off::console(Nes::from_rom(rom)).map_err(|e| e.to_string())?);
        movie
            .seek_to_start_any_epoch(&mut nes)
            .map_err(|e| e.to_string())?;
        nes.set_sprite_owner_capture(true);
        let hidden = map
            .hidden_when
            .as_deref()
            .map(|when| GoalClock::new(when).map(|when| Hidden { when, last: false }))
            .transpose()?;
        Ok(Self {
            hidden,
            nes,
            movie,
            record,
            map,
            cursor: 0,
            ram: RamSampler::default(),
            follower: Follower::default(),
            eye: Eye::default(),
            audio: Vec::new(),
            gone: Arc::default(),
            work: Arc::default(),
        })
    }

    /// Run one recorded frame and cut the player out of it, into `overlay`.
    ///
    /// # Errors
    ///
    /// The recording is over, or the CPU stopped in this frame.
    fn run_one(&mut self, mut overlay: Overlay) -> Result<Frame, End> {
        let Some(input) = self.movie.frames.get(self.cursor) else {
            return Err(End::Over);
        };
        self.ram.sample(&self.map, &mut self.nes);
        // Asked of the same RAM as where the sprites are.
        let hidden = self.hidden.as_mut().is_some_and(|hidden| {
            let now = hidden.when.reached(&mut self.nes);
            let before = std::mem::replace(&mut hidden.last, now);
            if RamSampler::sprites_lag(&self.map) {
                before
            } else {
                now
            }
        });
        let oam = self.nes.oam();
        let tall = self.nes.ppu_snapshot().sprite_size_16;
        input.apply_to(&mut self.nes);
        self.nes.run_frame();
        if self.nes.is_jammed() {
            // `run_frame` came back early, so there is no frame to count or show.
            return Err(End::Crashed(self.cursor + 1));
        }
        // Never played; drained so the buffer does not grow.
        super::discard_audio(&mut self.nes, &mut self.audio);
        // With `ram_delay = 1` the first frame has no RAM to go by: no picture.
        let view = if self.map.has_seen_camera() {
            self.eye.look(&mut self.nes)
        } else {
            None
        };
        let ram = self.ram.shown(&self.map);
        let slots = ram.filter(|_| !hidden).map_or(0, |ram| {
            // Where the camera was: by the map, or else as it was just seen.
            let camera = if self.map.has_seen_camera() {
                view.as_ref().map(View::gone)
            } else {
                Some(ram.camera)
            };
            self.slots(&ram, camera, &oam)
        });
        overlay.cut(&self.nes, &oam, tall, slots);
        self.cursor += 1;
        Ok(Frame {
            overlay,
            ram: ram.unwrap_or_default(),
            view,
        })
    }

    /// The player's OAM slots in the frame that just ran, which began with `oam`.
    fn slots(&mut self, ram: &RamSample, camera: Option<(i32, i32)>, oam: &[u8; 256]) -> u64 {
        let parts = self.map.parts();
        if parts.is_empty() {
            return self.map.slots(ram);
        }
        let sprites = Sprite::table(oam);
        self.follower
            .step(parts, self.cursor, &ram.player, camera, &sprites)
    }

    /// Whether the frames run so far may be shown: `None` while the next
    /// checkpoint is still ahead, `Some(false)` when it did not match.
    fn confirmed(&self, since: usize) -> Option<bool> {
        let Some(record) = &self.record else {
            return (since >= UNCHECKED_BLOCK).then_some(true);
        };
        let want = record.at(self.cursor)?;
        Some(want == state_hash(&self.nes))
    }

    /// Make the next block. `spare` gives an overlay whose memory can be used
    /// again.
    fn block(&mut self, mut spare: impl FnMut() -> Overlay) -> Block {
        let mut frames = Vec::with_capacity(interval().max(UNCHECKED_BLOCK));
        let end = loop {
            if self.gone.load(Ordering::Relaxed) {
                break End::Over;
            }
            let overlay = spare();
            let began = self.work.begin();
            match self.run_one(overlay) {
                Ok(frame) => {
                    if let Some(began) = began {
                        self.work.frame(began);
                    }
                    frames.push(frame);
                }
                Err(end) => break end,
            }
            match self.confirmed(frames.len()) {
                Some(true) => return Block { frames, end: None },
                Some(false) => break End::Diverged(self.cursor),
                // A record that does not cover its run is refused when it is
                // read. Were there one, the rest of the run would be made into
                // one block that is then thrown away.
                None if self.record.is_some() && frames.len() >= interval() => {
                    break End::Diverged(0);
                }
                None => {}
            }
        };
        // Frames after the last good checkpoint are confirmed by nothing. A run
        // with no record promises nothing, so its last ones are shown.
        let unconfirmed = self.record.is_some() && !frames.is_empty();
        if unconfirmed {
            frames.clear();
        }
        let end = match end {
            End::Over if unconfirmed => End::Diverged(0),
            end => end,
        };
        Block {
            frames,
            end: Some(end),
        }
    }

    /// The worker: make blocks until the run ends or the race has gone.
    fn work(mut self, blocks: &SyncSender<Block>, spares: &Receiver<Overlay>, real_time: bool) {
        loop {
            let block = self.block(|| {
                if real_time {
                    std::thread::sleep(BREATH);
                }
                spares.try_recv().unwrap_or_default()
            });
            let last = block.end.is_some();
            let made = u32::try_from(self.cursor).unwrap_or(u32::MAX);
            self.work.made.store(made, Ordering::Relaxed);
            // Waits while the queue is full; an error means the race let go.
            if blocks.send(block).is_err() || last {
                return;
            }
        }
    }
}

/// The race's end of the ghost: the queue of finished frames, one of which goes
/// with each frame of the race.
pub(super) struct Ghost {
    blocks: Receiver<Block>,
    /// Overlays that have been shown, back to the worker.
    spares: Sender<Overlay>,
    /// Confirmed frames not yet shown, oldest first.
    queue: VecDeque<Frame>,
    /// The frame of the run, counting from 0, at the front of `queue`.
    front: usize,
    /// Frames of the race: the next one it will ask for.
    due: usize,
    end: Option<End>,
    /// The frame on show.
    now: Option<Frame>,
    /// The race has begun.
    begun: bool,
    /// Frames the race has been held.
    held: u32,
    /// Tells the worker to stop within a frame, rather than at the end of its block.
    gone: Arc<AtomicBool>,
    work: Arc<Work>,
    /// Wait for the worker instead of going on without it, so that a test sees
    /// every frame whatever the machine is doing.
    #[cfg(test)]
    pub(super) patient: bool,
}

impl Ghost {
    /// Build a console from `rom`, put it at `movie`'s start and set it going. Returns
    /// what it is a console of too.
    ///
    /// # Errors
    ///
    /// The image does not load, whatever `Movie::seek_to_start`
    /// refuses other than the epoch (another ROM, region or board, or a start
    /// state this version cannot load), or there is no thread to be had.
    pub(super) fn new(
        rom: &[u8],
        movie: Arc<Movie>,
        record: Option<Arc<RunRecord>>,
        map: Arc<GhostMap>,
    ) -> Result<(Machine, Self), String> {
        let console = Console::new(rom, movie, record, map)?;
        let machine = Machine::of(&console.nes);
        let (send, blocks) = sync_channel(BLOCKS_AHEAD);
        let (spares, used) = channel();
        #[cfg(test)]
        let every = interval();
        let gone = Arc::clone(&console.gone);
        let work = Arc::clone(&console.work);
        // Not joined, because the drop happens under the emulator lock. It ends
        // within a frame (`gone`), so ghosts started one after another do not pile up.
        std::thread::Builder::new()
            .name("rustynes-ghost".into())
            .spawn(move || {
                #[cfg(test)]
                super::record::set_interval(every);
                let real_time = super::raise_priority();
                console.work(&send, &used, real_time);
            })
            .map_err(|e| format!("the ghost could not be started: {e}"))?;
        Ok((machine, Self::over(blocks, spares, gone, work)))
    }

    /// The race's end of a queue.
    const fn over(
        blocks: Receiver<Block>,
        spares: Sender<Overlay>,
        gone: Arc<AtomicBool>,
        work: Arc<Work>,
    ) -> Self {
        Self {
            blocks,
            spares,
            queue: VecDeque::new(),
            front: 0,
            due: 0,
            end: None,
            now: None,
            begun: false,
            held: 0,
            gone,
            work,
            #[cfg(test)]
            patient: true,
        }
    }

    /// The race has not begun, because its ghost is not ready.
    pub(super) const fn is_getting_ready(&self) -> bool {
        !self.begun
    }

    /// Take a block from the queue if one is there, waiting at most `patience`.
    fn take(&mut self, patience: Duration) -> bool {
        if self.end.is_some() {
            return false;
        }
        #[cfg(test)]
        let patience = if self.patient {
            Duration::from_secs(60)
        } else {
            patience
        };
        let block = if patience.is_zero() {
            self.blocks
                .try_recv()
                .map_err(|e| e == TryRecvError::Disconnected)
        } else {
            self.blocks
                .recv_timeout(patience)
                .map_err(|e| e == RecvTimeoutError::Disconnected)
        };
        match block {
            Ok(block) => {
                self.queue.extend(block.frames);
                self.end = block.end;
                true
            }
            Err(gone) => {
                if gone {
                    // The worker is gone without a word: it panicked. The race
                    // is the player's and goes on.
                    self.end = Some(End::Crashed(self.front + self.queue.len() + 1));
                }
                gone
            }
        }
    }

    /// Ask, once a frame until the race has begun, whether it may begin: when
    /// the ghost's first block is here, or after [`READY_LIMIT`] frames.
    pub(super) fn get_ready(&mut self) -> Ready {
        if self.begun {
            return Ready::Yes;
        }
        self.held += 1;
        if self.held == 1 {
            return Ready::First;
        }
        self.begun = self.take(Duration::ZERO) || self.held > READY_LIMIT;
        if self.begun {
            Ready::Yes
        } else {
            Ready::Waiting
        }
    }

    /// Wait for the first block here and now, for a frame advance: that is one
    /// frame of the game, and the paused player is waiting for nothing else.
    pub(super) fn finish_getting_ready(&mut self) {
        if !self.begun {
            self.take(Duration::from_secs(2));
            self.begun = true;
        }
    }

    /// Go on to the race's next frame. Never waits.
    pub(super) fn step(&mut self) -> Step {
        let want = self.due;
        self.due += 1;
        if let Some(frame) = self.now.take() {
            // The worker may have finished, and then nobody wants it.
            let _ = self.spares.send(frame.overlay);
        }
        loop {
            // Frames the race went on without.
            while self.front < want && !self.queue.is_empty() {
                let late = self.queue.pop_front();
                self.front += 1;
                if let Some(frame) = late {
                    let _ = self.spares.send(frame.overlay);
                }
            }
            if self.front == want
                && let Some(frame) = self.queue.pop_front()
            {
                self.front += 1;
                self.now = Some(frame);
                return Step::Shown;
            }
            match self.end {
                Some(End::Over) => return Step::Over,
                Some(End::Diverged(at)) => return Step::Diverged(at),
                Some(End::Crashed(at)) => return Step::Crashed(at),
                None => {}
            }
            if !self.take(Duration::ZERO) {
                return Step::Late;
            }
        }
    }

    /// Whether a performance log is written, which wants [`Self::cost`].
    pub(super) fn measure(&self, on: bool) {
        self.work.set(on);
    }

    /// How many frames the worker is ahead of the race, and what one has cost it since
    /// this was last asked.
    pub(super) fn cost(&self) -> (u32, Cost) {
        let made = self.work.made.load(Ordering::Relaxed);
        let due = u32::try_from(self.due).unwrap_or(u32::MAX);
        (made.saturating_sub(due), self.work.cost())
    }

    /// Tells whether the worker has ended, also after this ghost has gone: the drop does
    /// not wait for it. For measurements, which must not run beside it.
    pub(super) fn worker_has_ended(&self) -> impl Fn() -> bool + 'static {
        // The race's end and the worker's console hold it, and nobody else.
        let gone = Arc::downgrade(&self.gone);
        move || gone.strong_count() == 0
    }

    /// Draw the ghost into the player's picture, where the player's camera would see
    /// it. Nothing is drawn while the two are in different scenes, nor, for a map
    /// whose camera is found by looking (`view` is what the player's console
    /// showed), when nothing says that they are in one place. `nes` is the player's
    /// console, for its palette.
    pub(super) fn draw(
        &self,
        map: &GhostMap,
        player: &RamSample,
        view: Option<&View>,
        nes: &Nes,
        look: Look,
        frame: &mut [u8],
    ) {
        let Some(ghost) = &self.now else { return };
        let shift = ghost.ram.shift_to(player, map).and_then(|named| {
            if map.has_seen_camera() {
                camera::shift(ghost.view.as_ref()?, view?)
            } else {
                Some(named)
            }
        });
        if let Some(shift) = shift {
            ghost
                .overlay
                .blend(frame, shift, look, map.playfield, |index| {
                    nes.index_to_rgba(index)
                });
        }
    }
}

impl Drop for Ghost {
    fn drop(&mut self) {
        self.gone.store(true, Ordering::Relaxed);
    }
}

#[cfg(test)]
impl Ghost {
    pub(super) fn measures(&self) -> bool {
        self.work.log().is_some()
    }

    /// The worker has come to nothing and will not be waited for.
    pub(super) fn stall(&mut self) {
        self.patient = false;
        // A queue nobody fills, whose other end is kept so that it stays open.
        let (send, blocks) = sync_channel(1);
        std::mem::forget(send);
        self.blocks = blocks;
        self.queue.clear();
        self.end = None;
    }

    /// Whether `frame` is the one on show.
    pub(super) fn shows(&self, frame: &Frame) -> bool {
        self.now.as_ref() == Some(frame)
    }
}

/// Replay `movie` here, on a console driven one frame per call, checking the
/// machine against a plain replay as it goes.
#[cfg(test)]
pub(super) fn replay(
    rom: &[u8],
    movie: &Arc<Movie>,
    map: Arc<GhostMap>,
) -> impl FnMut() -> Frame + use<> {
    let mut console = Console::new(rom, movie.clone(), None, map).expect("stands");
    let mut plain = crate::hdpack_off::console(Nes::from_rom(rom)).expect("loads");
    movie.seek_to_start(&mut plain).expect("seeks");
    move || {
        let input = console.movie.frames[console.cursor];
        let frame = console.run_one(Overlay::default()).expect("a frame");
        input.apply_to(&mut plain);
        plain.run_frame();
        let _ = plain.drain_audio();
        assert_eq!(console.nes.framebuffer(), plain.framebuffer());
        assert!(console.nes.snapshot() == plain.snapshot(), "state");
        frame
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A frame the CPU stopped in is not one: the ghost ends before it.
    #[test]
    fn a_ghost_whose_game_crashes_stops_there() {
        let mut rom = b"NES\x1A\x01\x01\0\0\0\0\0\0\0\0\0\0".to_vec();
        let mut prg = vec![0xEAu8; 0x4000];
        // Count X and Y down for about eleven frames, then JAM ($02).
        prg[..7].copy_from_slice(&[0xCA, 0xD0, 0xFD, 0x88, 0xD0, 0xFA, 0x02]);
        prg[0x3FFC..0x3FFE].copy_from_slice(&[0x00, 0xC0]);
        rom.extend_from_slice(&prg);
        rom.resize(rom.len() + 0x2000, 0);
        let mut nes = Nes::from_rom(&rom).expect("loads");
        let mut good = 0;
        loop {
            nes.run_frame();
            if nes.is_jammed() {
                break;
            }
            good += 1;
            assert!(good < 60, "it jams");
        }
        let mut movie =
            rustynes_core::MovieRecorder::power_on(&Nes::from_rom(&rom).expect("loads")).finish();
        movie.frames = vec![rustynes_core::FrameInput::default(); 60];
        let map = Arc::new(GhostMap::fallback());
        let (_, mut ghost) = Ghost::new(&rom, Arc::new(movie), None, map).expect("stands");
        for n in 0..good {
            assert_eq!(ghost.step(), Step::Shown, "{n} of {good}");
        }
        assert_eq!(ghost.step(), Step::Crashed(good + 1));
    }

    /// A one-pixel frame that says which it is.
    fn marked(n: u8) -> Frame {
        let pixels = vec![(n, 0, u16::from(n))];
        Frame {
            overlay: Overlay { pixels },
            ..Frame::default()
        }
    }

    fn mark(ghost: &Ghost) -> Option<u8> {
        ghost.now.as_ref().map(|f| f.overlay.pixels[0].0)
    }

    fn by_hand() -> (SyncSender<Block>, Receiver<Overlay>, Ghost) {
        let (send, blocks) = sync_channel(BLOCKS_AHEAD);
        let (spares, used) = channel();
        let mut ghost = Ghost::over(blocks, spares, Arc::default(), Arc::default());
        ghost.patient = false;
        (send, used, ghost)
    }

    fn block(frames: std::ops::Range<u8>, end: Option<End>) -> Block {
        let frames = frames.map(marked).collect();
        Block { frames, end }
    }

    /// The race goes on without a late ghost, and what is drawn when it is back is
    /// the frame that belongs to the race's, never the one that was late.
    #[test]
    fn a_late_ghost_is_skipped_and_comes_back_at_the_right_frame() {
        let (send, used, mut ghost) = by_hand();
        send.send(block(0..2, None)).expect("room");
        assert_eq!((ghost.step(), mark(&ghost)), (Step::Shown, Some(0)));
        assert_eq!((ghost.step(), mark(&ghost)), (Step::Shown, Some(1)));
        for _ in 2..5 {
            assert_eq!((ghost.step(), mark(&ghost)), (Step::Late, None));
        }
        // Frames 2 to 6: the race is at 5.
        send.send(block(2..7, None)).expect("room");
        assert_eq!((ghost.step(), mark(&ghost)), (Step::Shown, Some(5)));
        assert_eq!((ghost.step(), mark(&ghost)), (Step::Shown, Some(6)));
        assert_eq!(ghost.step(), Step::Late);
        // A block that ends before the race's frame is skipped whole.
        send.send(block(7..8, None)).expect("room");
        send.send(block(8..10, Some(End::Over))).expect("room");
        assert_eq!((ghost.step(), mark(&ghost)), (Step::Shown, Some(8)));
        assert_eq!((ghost.step(), mark(&ghost)), (Step::Shown, Some(9)));
        assert_eq!((ghost.step(), mark(&ghost)), (Step::Over, None));
        assert_eq!(ghost.step(), Step::Over, "and stays over");
        assert_eq!(used.try_iter().count(), 10, "every overlay goes back");
    }

    /// The end is told when the race reaches it, not when the worker does.
    #[test]
    fn frames_before_the_end_are_shown_first() {
        for (end, told) in [
            (End::Diverged(30), Step::Diverged(30)),
            (End::Crashed(3), Step::Crashed(3)),
        ] {
            let (send, _used, mut ghost) = by_hand();
            send.send(block(0..2, None)).expect("room");
            send.send(block(0..0, Some(end))).expect("room");
            assert_eq!((ghost.step(), ghost.step()), (Step::Shown, Step::Shown));
            assert_eq!(ghost.step(), told);
        }
    }

    /// A worker that dies takes the ghost with it and not the race.
    #[test]
    fn a_worker_that_is_gone_ends_the_ghost() {
        let (send, _used, mut ghost) = by_hand();
        send.send(block(0..1, None)).expect("room");
        drop(send);
        assert_eq!(ghost.step(), Step::Shown);
        assert_eq!(ghost.step(), Step::Crashed(2));
    }

    #[test]
    fn a_race_is_held_for_its_ghost_but_not_for_ever() {
        let (send, _used, mut ghost) = by_hand();
        assert_eq!(ghost.get_ready(), Ready::First);
        assert_eq!(ghost.get_ready(), Ready::Waiting);
        send.send(block(0..1, None)).expect("room");
        assert_eq!(ghost.get_ready(), Ready::Yes);
        assert!(!ghost.is_getting_ready());
        let (_send, _used, mut ghost) = by_hand();
        let mut held = 0;
        while ghost.get_ready() != Ready::Yes {
            held += 1;
        }
        assert_eq!(held, READY_LIMIT);
        assert_eq!(ghost.step(), Step::Late, "and races without it");
    }

    /// Letting go of a ghost does not wait for its worker; who needs to can tell when
    /// it has ended.
    #[test]
    fn a_worker_ends_after_its_ghost_and_says_so() {
        let rom = super::super::tests::rom();
        let nes = Nes::from_rom(&rom).expect("loads");
        let mut movie = rustynes_core::MovieRecorder::power_on(&nes).finish();
        movie.frames = vec![rustynes_core::FrameInput::default(); 100 * interval()];
        let map = Arc::new(GhostMap::fallback());
        let (_, ghost) = Ghost::new(&rom, Arc::new(movie), None, map).expect("starts");
        let ended = ghost.worker_has_ended();
        assert!(!ended(), "it waits for room in its queue");
        drop(ghost);
        let begun = std::time::Instant::now();
        while !ended() {
            assert!(begun.elapsed().as_secs() < 60, "it never ends");
            std::thread::yield_now();
        }
    }

    /// More frames between two rows than can be counted: the mean is of those that were.
    #[test]
    fn a_count_that_is_full_leaves_the_mean_alone() {
        let work = Work::default();
        work.set(true);
        let log = work.log().expect("on");
        for _ in 0..3000 {
            work.add(log, Duration::from_micros(500));
        }
        work.add(log, Duration::from_micros(900));
        let [_, count, longest, sum] = Work::unpack(work.spent.load(Ordering::Relaxed));
        assert_eq!((count, sum / count), (Work::most(Work::COUNT), 500));
        assert_eq!(longest, 900, "and the longest is of all");
    }

    /// The ghost's thread reads no clock unless a performance log is written; what was
    /// measured for one log is no part of the next; and a look at it takes the frames and
    /// their time together.
    #[test]
    fn the_ghost_measures_only_for_a_log() {
        let rom = super::super::tests::rom();
        let nes = Nes::from_rom(&rom).expect("loads");
        let mut movie = rustynes_core::MovieRecorder::power_on(&nes).finish();
        movie.frames = vec![rustynes_core::FrameInput::default(); 60];
        let map = Arc::new(GhostMap::fallback());
        let mut console = Console::new(&rom, Arc::new(movie), None, map).expect("stands");
        let work = Arc::clone(&console.work);
        assert_eq!(work.begin(), None);
        console.block(Overlay::default);
        assert_eq!(work.cost(), Cost::default(), "no log");
        work.set(true);
        console.block(Overlay::default);
        work.set(true);
        let cost = work.cost();
        assert_eq!(cost.times(), UNCHECKED_BLOCK as u32, "still the same log");
        assert!(cost.ms().0 > 0.0 && cost.ms().1 >= cost.ms().0);
        console.block(Overlay::default);
        work.set(false);
        work.set(true);
        assert_eq!(work.cost(), Cost::default(), "another log");
        let log = work.log().expect("one is written");
        for ms in [3, 9, 6] {
            work.add(log, Duration::from_millis(ms));
        }
        let cost = work.cost();
        assert_eq!((cost.times(), cost.ms()), (3, (6.0, 9.0)));
        // More than there is room for is the most there is, and spoils no neighbour.
        for _ in 0..3 {
            work.add(log, Duration::from_secs(1000));
        }
        let cost = work.cost();
        assert_eq!(cost.times(), 3);
        assert!(cost.ms().1 > 16_000.0 && cost.ms().1 < 17_000.0);
    }

    /// A frame that was begun for one log and ends under the next belongs to neither.
    #[test]
    fn a_frame_from_the_last_log_is_not_in_the_next() {
        let work = Work::default();
        for _ in 0..20 {
            work.set(true);
            let begun = work.begin().expect("measured");
            work.set(false);
            work.frame(begun);
            assert_eq!(work.cost(), Cost::default(), "no log");
            work.set(true);
            work.frame(begun);
            assert_eq!(work.cost(), Cost::default(), "another log");
            work.frame(work.begin().expect("measured"));
            assert_eq!(work.cost().times(), 1);
            work.set(false);
        }
    }

    /// Every look has whole frames, whatever the ghost's thread is at: here each takes the
    /// same, so the mean is the longest at every look that has any.
    #[test]
    fn a_look_never_has_a_part_of_a_frame() {
        let work = Arc::new(Work::default());
        work.set(true);
        let (theirs, done) = (Arc::clone(&work), Arc::new(AtomicBool::new(false)));
        let told = Arc::clone(&done);
        let writer = std::thread::spawn(move || {
            for _ in 0..200_000 {
                theirs.add(1, Duration::from_micros(8));
            }
            told.store(true, Ordering::Release);
        });
        while !done.load(Ordering::Acquire) {
            let cost = work.cost();
            if cost.times() < 1000 {
                let (mean, longest) = cost.ms();
                assert!((mean - longest).abs() < 1e-6, "{mean} {longest}");
            }
        }
        writer.join().expect("ran");
    }

    /// A race that is given up stops its worker within a frame, in the middle of a
    /// block, and a record that covers less than its run is not replayed to the end.
    #[test]
    fn a_block_ends_when_the_race_lets_go_or_nothing_can_confirm_it() {
        let rom = super::super::tests::rom();
        let nes = Nes::from_rom(&rom).expect("loads");
        let mut movie = rustynes_core::MovieRecorder::power_on(&nes).finish();
        movie.frames = vec![rustynes_core::FrameInput::default(); 4 * interval()];
        let short = {
            let mut start = movie.clone();
            start.frames.truncate(2 * interval());
            RunRecord::replayed(&rom, &start)
        };
        let movie = Arc::new(movie);
        let map = Arc::new(GhostMap::fallback());
        let new = |r| Console::new(&rom, movie.clone(), r, map.clone()).expect("stands");
        let mut console = new(Some(Arc::new(short)));
        for _ in 0..2 {
            let block = console.block(Overlay::default);
            assert_eq!((block.frames.len(), block.end), (interval(), None));
        }
        let block = console.block(Overlay::default);
        assert_eq!((block.frames.len(), block.end), (0, Some(End::Diverged(0))));
        assert_eq!(console.cursor, 3 * interval(), "not to the end");
        let mut console = new(None);
        let gone = Arc::clone(&console.gone);
        let mut made = 0;
        console.block(|| {
            made += 1;
            gone.store(made == 3, Ordering::Relaxed);
            Overlay::default()
        });
        assert_eq!(console.cursor, 3);
    }

    /// Gate: what the thread hands over is what the console makes when it is run
    /// here, frame for frame, however full the queue is.
    #[test]
    fn the_thread_changes_nothing() {
        let rom = super::super::tests::rom();
        let nes = Nes::from_rom(&rom).expect("loads");
        let mut movie = rustynes_core::MovieRecorder::power_on(&nes).finish();
        let mut right = rustynes_core::FrameInput::default();
        right.p1 = rustynes_core::Buttons::RIGHT;
        movie.frames = vec![right; 137];
        let movie = Arc::new(movie);
        let map = super::super::tests::example_map();
        for record in [None, Some(Arc::new(RunRecord::replayed(&rom, &movie)))] {
            let new = || Console::new(&rom, movie.clone(), record.clone(), map.clone());
            let mut here = new().expect("stands");
            let mut want = Vec::new();
            let end = loop {
                let b = here.block(Overlay::default);
                want.extend(b.frames);
                if let Some(end) = b.end {
                    break end;
                }
            };
            assert_eq!((want.len(), end), (movie.len(), End::Over));
            assert!(want.iter().filter(|f| !f.overlay.pixels.is_empty()).count() > 100);
            let (_, mut ghost) =
                Ghost::new(&rom, movie.clone(), record, map.clone()).expect("stands");
            for (n, want) in want.iter().enumerate() {
                assert_eq!(ghost.step(), Step::Shown);
                assert!(ghost.now.as_ref() == Some(want), "frame {n}");
            }
            assert_eq!(ghost.step(), Step::Over);
        }
    }

    #[test]
    fn blending_is_half_strength_and_clips_at_the_edges() {
        let overlay = Overlay {
            pixels: vec![(0, 0, 1), (255, 239, 2)],
        };
        let palette = |i| [[0; 4], [200, 100, 0, 0], [10, 10, 10, 0]][usize::from(i)];
        let mut frame = vec![100u8; 256 * 240 * 4];
        overlay.blend(&mut frame, (0, 0), Look::default(), None, palette);
        assert_eq!(frame[..4], [150, 100, 50, 100], "alpha is left alone");
        assert_eq!(frame[(256 * 240 - 1) * 4], 55);
        let mut moved = vec![100u8; 256 * 240 * 4];
        overlay.blend(&mut moved, (-1, 0), Look::default(), None, palette);
        assert_eq!(moved[..4], [100; 4], "off the left edge, not wrapped");
        assert_eq!(moved[(256 * 240 - 2) * 4], 55);
        let mut below = vec![100u8; 256 * 240 * 4];
        overlay.blend(&mut below, (0, 240), Look::default(), None, palette);
        assert!(below.iter().all(|&b| b == 100));
        // A map's playfield keeps the ghost out of the status bar.
        let mut barred = vec![100u8; 256 * 240 * 4];
        let field = Some([0, 1, 256, 240]);
        overlay.blend(&mut barred, (0, 0), Look::default(), field, palette);
        assert_eq!(barred[..4], [100; 4], "above it");
        assert_eq!(barred[(256 * 240 - 1) * 4], 55);
    }

    /// The strength is the ghost's share of a pixel, the tint half of its colour, and at
    /// the defaults every pair of values comes out as it did before there was a choice.
    #[test]
    fn a_ghost_looks_as_the_player_chose() {
        let over = |percent, tint, there: [u8; 3], colour| {
            let mut there = there;
            Look::new(percent, tint).over(&mut there, colour);
            there
        };
        for d in 0..=255u8 {
            for s in 0..=255u8 {
                let got = over(50, GhostTint::None, [d; 3], [s; 3]);
                assert_eq!(got, [d.midpoint(s); 3], "{s} over {d}");
            }
        }
        assert_eq!(
            over(100, GhostTint::None, [9; 3], [1, 200, 255]),
            [1, 200, 255]
        );
        assert_eq!(
            over(0, GhostTint::None, [0; 3], [250; 3]),
            [25; 3],
            "a tenth at least"
        );
        assert_eq!(over(200, GhostTint::None, [0; 3], [250; 3]), [250; 3]);
        for tint in GhostTint::ALL {
            let got = over(100, tint, [0; 3], [100; 3]);
            assert_eq!(got == [100; 3], tint == GhostTint::None, "{tint:?}");
        }
    }

    /// A map that says where the camera is has its player looked for by that camera, and
    /// not by the scroll. Here it names a byte that holds 120 and is no camera at all, so
    /// only the first of the two finds anybody.
    #[test]
    fn a_player_is_looked_for_by_the_camera_the_map_names() {
        let rom = super::super::tests::rom();
        let nes = Nes::from_rom(&rom).expect("loads");
        let mut movie = rustynes_core::MovieRecorder::power_on(&nes).finish();
        movie.frames = vec![rustynes_core::FrameInput::default(); 12];
        let movie = Arc::new(movie);
        let drawn = |camera: &str| {
            let text = format!(
                "format = 2\nrom_sha256 = \"{}\"\n[[player]]\n\
                 x = {{ ram = [0x10], world = true, offset = 120 }}\n\
                 y = {{ ram = [0x12] }}\ncertain = [[1, 0]]\n{camera}",
                hex::encode(nes.rom_sha256())
            );
            let map = Arc::new(GhostMap::parse(&text).expect("valid"));
            let mut console = Console::new(&rom, movie.clone(), None, map).expect("stands");
            let frames = console.block(Overlay::default).frames;
            let last = frames.last().expect("ten");
            last.overlay.pixels.len()
        };
        assert_eq!(drawn("[camera]\nx = [0x12]\n"), 256);
        assert_eq!(drawn(""), 0, "by the scroll, which is 0");
    }

    /// `hidden_when`: no ghost while it holds in the ghost's game, looked at in the same
    /// RAM as the sprites; and it comes back.
    #[test]
    fn a_player_who_is_not_there_is_not_drawn() {
        let rom = super::super::tests::rom();
        let nes = Nes::from_rom(&rom).expect("loads");
        let mut movie = rustynes_core::MovieRecorder::power_on(&nes).finish();
        let mut right = rustynes_core::FrameInput::default();
        right.p1 = rustynes_core::Buttons::RIGHT;
        movie.frames = vec![right; 30];
        let movie = Arc::new(movie);
        let drawn = |more: &str, delay: u8| -> Vec<bool> {
            let text = format!(
                "format = 2\nrom_sha256 = \"{}\"\nram_delay = {delay}\n{more}\n\
                 [sprites]\nslots = [4, 5, 6, 7]\n[camera]\nx = [0x13, 0x14]\n",
                hex::encode(nes.rom_sha256())
            );
            let map = Arc::new(GhostMap::parse(&text).expect("valid"));
            let mut console = Console::new(&rom, movie.clone(), None, map).expect("stands");
            let mut frames = Vec::new();
            while frames.len() < 30 {
                frames.extend(console.block(Overlay::default).frames);
            }
            frames
                .iter()
                .map(|f| !f.overlay.pixels.is_empty())
                .collect()
        };
        // X, one step a frame from 24 on.
        let when = "hidden_when = \"0xH0010>=30_0xH0010<34_0xH0012=120\"";
        for delay in [0, 1] {
            let (all, some) = (drawn("", delay), drawn(when, delay));
            let gone: Vec<usize> = (0..30).filter(|&n| all[n] && !some[n]).collect();
            assert!((2..=8).contains(&gone.len()), "{gone:?}");
            assert_eq!(
                gone.len(),
                gone[gone.len() - 1] - gone[0] + 1,
                "in one piece"
            );
            assert!(some[29], "and is back");
            assert!((0..30).all(|n| all[n] || !some[n]));
        }
        let first = |delay| drawn(when, delay).iter().skip(10).position(|&d| !d);
        assert_eq!(
            first(1),
            first(0).map(|n| n + 1),
            "with the sprites it is about"
        );
    }

    /// The scroll starts again every 480 pixels and a byte every 256. The player is not
    /// lost there, nor does the place it is looked for in jump.
    #[test]
    fn a_climber_is_not_lost_where_the_scroll_starts_again() {
        let rom = super::super::tests::climbing_rom();
        let nes = Nes::from_rom(&rom).expect("loads");
        let mut movie = rustynes_core::MovieRecorder::power_on(&nes).finish();
        movie.frames = vec![rustynes_core::FrameInput::default(); 500];
        let text = format!(
            "format = 2\nrom_sha256 = \"{}\"\n[[player]]\nx = {{ offset = 100 }}\n\
             y = {{ ram = [0x10], world = true, offset = 68 }}\ncertain = [[1, 0]]\n",
            hex::encode(nes.rom_sha256())
        );
        let map = Arc::new(GhostMap::parse(&text).expect("valid"));
        let mut console = Console::new(&rom, Arc::new(movie), None, map).expect("stands");
        let mut drawn = Vec::new();
        while drawn.len() < 500 {
            let frames = console.block(Overlay::default).frames;
            drawn.extend(frames.iter().map(|f| f.overlay.pixels.len()));
        }
        // From the frame there is a picture: four turns of the scroll. It is first seen
        // at 476, with 252 in the byte and the sprite on line 100.
        assert_eq!(drawn[10..500], [64; 490]);
    }

    /// Which sprite drew a pixel is asked of the PPU, not worked out from what the
    /// sprite looks like: one of the same look on the same spot takes nothing.
    #[test]
    fn a_double_on_the_same_spot_is_not_cut_out() {
        let mut nes = Nes::from_rom(&super::super::tests::rom()).expect("loads");
        nes.set_sprite_owner_capture(true);
        for _ in 0..8 {
            nes.run_frame();
        }
        // Slot 10 a copy of slot 4, the player's first; slot 11 one half over slot 7.
        let copy = |nes: &mut Nes, from: usize, to: usize, dx: u8| {
            for i in 0..4 {
                let v = nes.wram()[0x200 + from * 4 + i];
                nes.wram_mut()[0x200 + to * 4 + i] = if i == 3 { v + dx } else { v };
            }
        };
        copy(&mut nes, 4, 10, 0);
        copy(&mut nes, 7, 11, 4);
        nes.run_frame();
        let oam = nes.oam();
        nes.run_frame();
        let cut = |slots: u64| {
            let mut o = Overlay::default();
            o.cut(&nes, &oam, false, slots);
            o.pixels
        };
        assert_eq!(cut(1 << 4).len(), 64, "one solid 8x8 sprite");
        assert_eq!(cut(1 << 10), [], "covered by slot 4, which has its look");
        assert_eq!(cut(1 << 4 | 1 << 10).len(), 64);
        assert_eq!(cut(1 << 7).len(), 64);
        let half = cut(1 << 11);
        assert_eq!(half.len(), 32);
        let edge = nes.oam()[7 * 4 + 3] + 8;
        assert!(half.iter().all(|&(x, _, _)| x >= edge));
        // Slot 4 as if the game had moved it 3 right and 5 down in mid-picture: only what
        // is where it was when the picture began is the player's.
        let mut before = oam;
        before[4 * 4] += 5;
        before[4 * 4 + 3] += 3;
        let mut o = Overlay::default();
        o.cut(&nes, &before, false, 1 << 4);
        assert_eq!(o.pixels.len(), 5 * 3);
        o.cut(&nes, &before, true, 1 << 4);
        assert_eq!(o.pixels.len(), 5 * 3, "and not above it");
        // And as if it had been 3 to the left.
        before = oam;
        before[4 * 4 + 3] -= 3;
        o.cut(&nes, &before, false, 1 << 4);
        assert_eq!(o.pixels.len(), 8 * 5);
        let fb = nes.framebuffer();
        for (x, y, index) in cut(u64::MAX) {
            let i = (usize::from(y) * 256 + usize::from(x)) * 4;
            assert_eq!(fb[i..i + 3], nes.index_to_rgba(index)[..3]);
        }
    }
}
