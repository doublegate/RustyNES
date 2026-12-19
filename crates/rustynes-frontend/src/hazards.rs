//! v3.8.0 (`T-HOMEBREW-HAZARDS`) — `rustynes hazards`: the first read whose
//! result depends on how the console happened to power on.
//!
//! An emulator starts every program from the same state, so a program that
//! leans on that state works there and fails on some consoles, some of the
//! time. This runs a ROM from several power-on states side by side and reports
//! where the runs stop agreeing, for three causes, each varied alone:
//!
//! - **Uninitialised RAM.** Work RAM is filled differently in each run. Reading
//!   a byte nobody wrote is not a fault in itself: the 6502 makes dummy reads
//!   ([`is_dummy_read`]; every `STA $0200,X` clear loop does), and an interrupt
//!   handler may save such a byte and put it back. The fault is the byte that
//!   reaches something: a branch, an address, or a write to anything but RAM.
//!   Which byte that was is found by replaying with fewer and fewer of them
//!   changed.
//! - **Open bus.** Where nothing drives a data line the CPU reads what was left
//!   on it. Each run flips the undriven bits of every read. Again only a read
//!   whose bits reach something is a fault: part of every controller read is
//!   undriven, and a correct program masks it. Which read that was is found by
//!   replaying with the flip starting later and later.
//! - **Clock alignment.** The CPU's clock can lie in several positions against
//!   the PPU's and the APU's, fixed at power-on. Two alignments disagree about
//!   timing from the first frame, so the runs cannot be compared step by step.
//!   What is compared is what the program *writes*, in order, with the main
//!   program and the interrupt handlers followed separately: waiting one loop
//!   longer for vblank changes neither. See `Effects`.
//!
//! Everything here runs on the deterministic core with no window, audio device
//! or host input, so a report is reproducible anywhere. **A clean report is not
//! a certificate**: it says these runs, for these frames and this input, did
//! not depend on these causes. `docs/hazards.md` has the limits.

use std::collections::VecDeque;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use rustynes_core::{AccessRec, FrameInput, Movie, Nes, PowerOnConfig, PowerOnRam, StartPoint};

/// Exit status: no hazard found.
pub const EXIT_CLEAN: u8 = 0;
/// Exit status: an error (a file, the ROM, the movie).
pub const EXIT_ERROR: u8 = 1;
/// Exit status: at least one hazard found, as `dump-check` reports a finding.
pub const EXIT_FOUND: u8 = 4;

/// Frames run when neither `--frames` nor a movie is given: five seconds.
pub const DEFAULT_FRAMES: u64 = 300;
/// The most frames a run may ask for: ten minutes, so a mistyped number cannot
/// hold a CI job until its time limit.
pub const MAX_FRAMES: u64 = 36_000;
/// RAM patterns tried when `--seeds` is not given.
pub const DEFAULT_SEEDS: u32 = 4;
/// The most RAM patterns a run may ask for. Each is a whole console.
pub const MAX_SEEDS: u32 = 64;

/// The bit patterns flipped into undriven data lines. The first changes every
/// bit; the others catch a comparison that fails with every bit changed too.
const OPEN_BUS_FLIPS: [u8; 3] = [0xFF, 0x55, 0xAA];

/// What a hazard depends on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Work RAM nothing had written.
    Ram,
    /// The CPU's clock alignment against the PPU and the APU.
    Alignment,
    /// Data lines nothing drives.
    OpenBus,
}

impl Kind {
    /// The kind's name in the JSON report.
    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Self::Ram => "ram",
            Self::Alignment => "alignment",
            Self::OpenBus => "open-bus",
        }
    }

    const fn title(self) -> &'static str {
        match self {
            Self::Ram => "uninitialised RAM",
            Self::Alignment => "CPU/PPU/APU clock alignment",
            Self::OpenBus => "open bus",
        }
    }
}

/// A place in a run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Place {
    /// The instruction's address.
    pub pc: u16,
    /// Frames completed before it.
    pub frame: u64,
    /// The CPU cycle it started on.
    pub cycle: u64,
}

/// One reported read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hazard {
    /// What the read depends on.
    pub kind: Kind,
    /// The address read.
    pub address: u16,
    /// Where, in the reference run.
    pub place: Place,
    /// No read explains the difference (alignment only): the address is that of
    /// the first write that differed, and the bytes are what was written.
    pub written: bool,
    /// The byte the reference run read.
    pub value: u8,
    /// The byte the other run read.
    pub other: u8,
    /// The power-on state of the other run.
    pub configuration: String,
    /// The read was made by OAM DMA; `place` is the `$4014` write.
    pub dma: bool,
    /// The two runs read the same byte there a different number of times, so
    /// what differs is how long the program waited: the two counts.
    pub waited: Option<(u64, u64)>,
    /// Where the dependence first showed in what the program did, when that is
    /// not the read itself.
    pub shown: Option<Place>,
}

/// What to run.
#[derive(Clone, Debug)]
pub struct Options {
    /// Frames per run.
    pub frames: u64,
    /// RAM patterns to compare with zeroed RAM.
    pub seeds: u32,
    /// Controller input, one entry per frame from power-on; released after it.
    pub inputs: Vec<FrameInput>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            frames: DEFAULT_FRAMES,
            seeds: DEFAULT_SEEDS,
            inputs: Vec::new(),
        }
    }
}

/// What a run found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Report {
    /// Frames each run covered.
    pub frames: u64,
    /// Power-on states compared with the reference, per cause.
    pub configurations: [(Kind, usize); 3],
    /// The first hazard of each cause, earliest first.
    pub hazards: Vec<Hazard>,
    /// With no RAM hazard, the first read of RAM nobody had written that
    /// nothing came of, such as a handler saving it and putting it back. Worth
    /// knowing; not a fault.
    pub harmless: Option<Hazard>,
    /// The reference run's CPU jammed here, so no run went further.
    pub jammed: Option<Place>,
}

/// One executed step: an instruction, or an interrupt's entry sequence.
#[derive(Clone, Debug)]
struct Step {
    place: Place,
    /// `pc` after it.
    next: u16,
    /// The stack pointer after it.
    stack: u8,
    accesses: Vec<AccessRec>,
}

impl Step {
    /// The entry sequence fetches the same address twice, then pushes three
    /// bytes. An instruction never reads one address in its first two cycles.
    fn is_interrupt(&self) -> bool {
        self.accesses.len() > 4
            && self.accesses[0].addr == self.accesses[1].addr
            && self.accesses[2..5].iter().all(|a| a.write)
    }

    /// The opcode, unless this is an interrupt entry.
    fn opcode(&self) -> Option<u8> {
        (!self.is_interrupt())
            .then(|| self.accesses.first().map(|a| a.value))
            .flatten()
    }

    /// The page an OAM DMA was started from.
    fn dma_page(&self) -> Option<u8> {
        self.accesses
            .iter()
            .find(|a| a.write && a.addr == 0x4014)
            .map(|a| a.value)
    }
}

/// A console with its RAM filled as `ram` says.
fn console(rom: &[u8], ram: PowerOnRam) -> Result<Nes, String> {
    Nes::from_rom_with_power_on_config(rom, PowerOnConfig { ram }).map_err(|e| e.to_string())
}

/// A console being run one step at a time.
struct Run<'a> {
    nes: Nes,
    inputs: &'a [FrameInput],
    frame: u64,
    steps: u64,
    step: Step,
    started: bool,
}

impl<'a> Run<'a> {
    const fn new(mut nes: Nes, inputs: &'a [FrameInput]) -> Self {
        nes.set_access_logging(true);
        Self {
            nes,
            inputs,
            frame: 0,
            steps: 0,
            step: Step {
                place: Place {
                    pc: 0,
                    frame: 0,
                    cycle: 0,
                },
                next: 0,
                stack: 0,
                accesses: Vec::new(),
            },
            started: false,
        }
    }

    /// Execute one step into [`Self::step`]. `false` once the CPU has jammed.
    fn advance(&mut self) -> bool {
        if self.nes.cpu().is_jammed() {
            return false;
        }
        if !self.started {
            self.started = true;
            self.begin_frame();
        }
        self.step.place = Place {
            pc: self.nes.cpu().pc,
            frame: self.frame,
            cycle: self.nes.cycle(),
        };
        self.nes.step_instruction();
        self.nes.drain_accesses(&mut self.step.accesses);
        self.step.next = self.nes.cpu().pc;
        self.step.stack = self.nes.cpu().s;
        self.steps += 1;
        // The same latch `Nes::run_frame` ends on, so a movie's input lands on
        // the frame it was recorded for.
        if self.nes.take_frame_complete() {
            self.frame += 1;
            self.begin_frame();
        }
        true
    }

    fn begin_frame(&mut self) {
        // Nothing plays it, and the core keeps every sample until drained.
        drop(self.nes.drain_audio());
        let index = usize::try_from(self.frame).unwrap_or(usize::MAX);
        if !self.inputs.is_empty() {
            let input = self.inputs.get(index).copied().unwrap_or_default();
            input.apply_to(&mut self.nes);
        }
    }

    /// The first byte that differs from `other`'s in a RAM page an OAM DMA is
    /// about to copy. A sprite hidden below the screen in both runs (`Y` of
    /// `$EF` or more, the usual way to switch one off) may hold anything.
    fn dma_difference(&mut self, other: &mut Run<'_>) -> Option<(u16, u8, u8)> {
        let page = self.step.dma_page().filter(|&p| p < 0x20)?;
        let mut peek = |low: u8| {
            let addr = u16::from_be_bytes([page, low]);
            (self.nes.cpu_bus_peek(addr), other.nes.cpu_bus_peek(addr))
        };
        (0..=0xFF).find_map(|low| {
            let (a, b) = peek(low);
            let (y, other_y) = peek(low & 0xFC);
            (a != b && (y < 0xEF || other_y < 0xEF)).then_some((
                u16::from_be_bytes([page, low]),
                a,
                b,
            ))
        })
    }
}

/// Whether access `i` of an instruction is a dummy read: a cycle the 6502
/// spends on the bus without using the byte.
///
/// From the cycle tables of the 6502 (nesdev wiki, "CPU addressing modes" and
/// "6502 cycle times"): the un-indexed zero-page address of `zp,X`, `zp,Y` and
/// `(zp,X)`; the un-carried address of `abs,X`, `abs,Y` and `(zp),Y` whenever
/// another access follows it; the stack read before a pull or `JSR`'s pushes;
/// and the operands of the unofficial `NOP`s, which read and discard.
#[must_use]
pub const fn is_dummy_read(opcode: u8, i: usize, accesses: usize) -> bool {
    let discards = matches!(
        opcode,
        0x04 | 0x44
            | 0x64
            | 0x0C
            | 0x14
            | 0x34
            | 0x54
            | 0x74
            | 0xD4
            | 0xF4
            | 0x1C
            | 0x3C
            | 0x5C
            | 0x7C
            | 0xDC
            | 0xFC
    );
    if discards {
        return i >= 1;
    }
    if matches!(opcode, 0x20 | 0x28 | 0x40 | 0x60 | 0x68) {
        return i == 2 || (opcode == 0x60 && i == 5);
    }
    match opcode & 0x1F {
        0x01 | 0x03 | 0x14..=0x17 => i == 2,
        0x11 | 0x13 => i == 4 && accesses > 5,
        0x19 | 0x1B..=0x1F => i == 3 && accesses > 4,
        _ => false,
    }
}

/// The first read of `a` that returned something else in `b` and whose byte the
/// instruction used: its index. `None` too if the steps part before one.
fn first_changed_read(a: &Step, b: &Step) -> Option<usize> {
    let opcode = a.opcode()?;
    a.accesses
        .iter()
        .zip(&b.accesses)
        .take_while(|(x, y)| (x.write, x.addr) == (y.write, y.addr))
        .enumerate()
        .find(|(i, (x, y))| {
            !x.write && x.value != y.value && !is_dummy_read(opcode, *i, a.accesses.len())
        })
        .map(|(i, _)| i)
}

/// The power-on RAM patterns compared with zeroed RAM: all ones first, then
/// seeded noise.
fn ram_patterns(seeds: u32) -> impl Iterator<Item = (String, PowerOnRam)> {
    (0..seeds).map(|n| match n {
        0 => ("RAM filled with $FF".to_owned(), PowerOnRam::Filled(0xFF)),
        n => (
            format!("RAM filled from seed {n}"),
            PowerOnRam::Seeded(u64::from(n)),
        ),
    })
}

/// Whether a write there only stores the byte. Cartridge RAM counts: a board
/// with registers at `$6000` acts on the byte, but the bank it selects shows in
/// the next fetch.
const fn is_ram(addr: u16) -> bool {
    matches!(addr, 0x0000..=0x1FFF | 0x6000..=0x7FFF)
}

/// Whether two runs in step have visibly parted: a different instruction, a
/// different address, or a different byte sent anywhere but RAM. Registers and
/// RAM may differ for as long as nothing comes of it: a handler that saves a
/// byte nobody wrote and puts it back has done nothing wrong.
fn parted(x: &Step, y: &Step) -> bool {
    let same = x.place.pc == y.place.pc
        && x.next == y.next
        && x.accesses.len() == y.accesses.len()
        && x.accesses.first().map(|r| r.value) == y.accesses.first().map(|r| r.value)
        && x.accesses.iter().zip(&y.accesses).all(|(r, s)| {
            (r.write, r.addr) == (s.write, s.addr)
                && (!r.write || r.value == s.value || is_ram(r.addr))
        });
    !same
}

/// How the second console of a pair differs from the first, which is always
/// the default one.
#[derive(Clone, Copy)]
enum Change<'a> {
    /// These RAM bytes hold these values at power-on instead of zero.
    Ram(&'a [(u16, u8)]),
    /// These bits are flipped in every undriven read from step `from` on.
    OpenBus { flip: u8, from: u64 },
}

/// A read that returned something else in the second console.
#[derive(Clone, Copy)]
struct Touch {
    /// The step it was made in.
    at: u64,
    place: Place,
    addr: u16,
    value: u8,
    other: u8,
}

/// What running a pair showed.
#[derive(Default)]
struct Pair {
    /// The step the runs parted at.
    parted: Option<(u64, Place)>,
    /// They parted at an OAM DMA, over this byte.
    dma: Option<(u16, u8, u8)>,
    /// The reads that could be at fault. For RAM, one per byte nobody had
    /// written when it was first read, in that order, each holding its latest
    /// read. For open bus, every read of a flipped bit, in order.
    touched: Vec<Touch>,
    /// The first of them as it was first made.
    first: Option<Touch>,
    /// The reference run's CPU jammed here.
    jammed: Option<Place>,
}

/// Run the default console beside a changed one, in step, until they part,
/// `until` steps have run, the CPU jams or the frames are done.
fn run_pair(rom: &[u8], opts: &Options, change: Change<'_>, until: u64) -> Result<Pair, String> {
    let mut base = Run::new(console(rom, PowerOnRam::Zeroed)?, &opts.inputs);
    let mut other = Run::new(console(rom, PowerOnRam::Zeroed)?, &opts.inputs);
    let mut pair = Pair::default();
    let mut written = [false; 0x0800];
    if let Change::Ram(bytes) = change {
        for &(addr, value) in bytes {
            other.nes.poke_ram(addr, value);
        }
    }
    while base.frame < opts.frames && base.steps < until {
        let at = base.steps;
        if let Change::OpenBus { flip, from } = change
            && at == from
        {
            other.nes.set_open_bus_flip(flip);
        }
        if !base.advance() {
            pair.jammed = Some(base.step.place);
            break;
        }
        other.advance();
        if let Some(i) = first_changed_read(&base.step, &other.step) {
            let (a, b) = (base.step.accesses[i], other.step.accesses[i]);
            let read = Touch {
                at,
                place: base.step.place,
                addr: a.addr,
                value: a.value,
                other: b.value,
            };
            let before = pair.touched.len();
            match change {
                Change::Ram(_) => {
                    let known = pair.touched.iter_mut().find(|t| t.addr == a.addr);
                    if let Some(known) = known {
                        *known = read;
                    } else if a.addr < 0x2000 && !written[usize::from(a.addr & 0x07FF)] {
                        pair.touched.push(read);
                    }
                }
                // RAM can differ too, by holding undriven bits the program
                // stored; those are not where they came from.
                Change::OpenBus { .. } => {
                    if base.nes.undriven_read_bits(a.addr) != 0
                        || (0x2000..0x6000).contains(&a.addr)
                    {
                        match pair.touched.last_mut() {
                            // A wait loop: only its last pass can matter.
                            Some(t) if (t.place.pc, t.addr) == (read.place.pc, read.addr) => {
                                *t = read;
                            }
                            _ => pair.touched.push(read),
                        }
                    }
                }
            }
            if before == 0 && !pair.touched.is_empty() {
                pair.first = Some(read);
            }
        }
        for a in base
            .step
            .accesses
            .iter()
            .filter(|a| a.write && a.addr < 0x2000)
        {
            written[usize::from(a.addr & 0x07FF)] = true;
        }
        pair.dma = base.dma_difference(&mut other);
        if pair.dma.is_some() || parted(&base.step, &other.step) {
            pair.parted = Some((at, base.step.place));
            break;
        }
    }
    Ok(pair)
}

/// The earlier of two hazards.
fn earlier(a: Option<Hazard>, b: Hazard) -> Hazard {
    match a {
        Some(a) if a.place.cycle <= b.place.cycle => a,
        _ => b,
    }
}

/// What the RAM comparison found.
struct RamResult {
    hazard: Option<Hazard>,
    /// A read of a byte nobody wrote that nothing came of.
    harmless: Option<Hazard>,
    jammed: Option<Place>,
}

/// Find the uninitialised byte that mattered, over every RAM pattern.
fn find_ram(rom: &[u8], opts: &Options) -> Result<RamResult, String> {
    let mut out = RamResult {
        hazard: None,
        harmless: None,
        jammed: None,
    };
    for (configuration, ram) in ram_patterns(opts.seeds) {
        let mut filled = console(rom, ram)?;
        let bytes: Vec<(u16, u8)> = (0..0x0800).map(|a| (a, filled.cpu_bus_peek(a))).collect();
        let pair = run_pair(rom, opts, Change::Ram(&bytes), u64::MAX)?;
        out.jammed = out.jammed.or(pair.jammed);
        let report = |t: Touch, dma, shown: Option<Place>| Hazard {
            kind: Kind::Ram,
            address: t.addr,
            place: t.place,
            value: t.value,
            other: t.other,
            configuration: configuration.clone(),
            dma,
            written: false,
            waited: None,
            shown: shown.filter(|&p| p != t.place),
        };
        let Some((at, place)) = pair.parted else {
            if let Some(t) = pair.first {
                out.harmless = Some(earlier(out.harmless, report(t, false, None)));
            }
            continue;
        };
        let touch = if let Some((addr, value, other)) = pair.dma {
            Touch {
                at,
                place,
                addr,
                value,
                other,
            }
        } else {
            // The byte at fault is the one that completes the smallest set of
            // bytes, in the order they were first read, that parts the runs at
            // the same step when only those differ at power-on.
            let parts_with = |count: usize| -> Result<bool, String> {
                let some: Vec<(u16, u8)> = pair.touched[..count]
                    .iter()
                    .map(|t| (t.addr, bytes[usize::from(t.addr & 0x07FF)].1))
                    .collect();
                let again = run_pair(rom, opts, Change::Ram(&some), at + 1)?;
                Ok(again.parted.is_some_and(|p| p.0 == at))
            };
            let (mut low, mut high) = (0, pair.touched.len());
            while high - low > 1 {
                let middle = low + (high - low) / 2;
                if parts_with(middle)? {
                    high = middle;
                } else {
                    low = middle;
                }
            }
            match pair.touched.get(low) {
                Some(&t) => t,
                None => {
                    return Err(format!(
                        "the RAM comparison parted at ${:04X} with no uninitialised read",
                        place.pc
                    ));
                }
            }
        };
        let hazard = report(touch, pair.dma.is_some(), Some(place));
        out.hazard = Some(earlier(out.hazard, hazard));
    }
    if out.hazard.is_some() {
        out.harmless = None;
    }
    Ok(out)
}

/// Find the open-bus read that mattered, over every flip pattern.
fn find_open_bus(rom: &[u8], opts: &Options) -> Result<Option<Hazard>, String> {
    let mut first = None;
    for flip in OPEN_BUS_FLIPS {
        let pair = run_pair(rom, opts, Change::OpenBus { flip, from: 0 }, u64::MAX)?;
        let (Some((at, place)), Some(last)) = (pair.parted, pair.touched.len().checked_sub(1))
        else {
            continue;
        };
        // Flipping from step `n` on still parts the runs at the same step as
        // long as the read at fault is not before `n`. So the read at fault is
        // the last one whose own step, used as the start, still does. It is
        // usually a recent one: double back from the end, then bisect.
        let still = |index: usize| -> Result<bool, String> {
            let from = pair.touched[index].at;
            let again = run_pair(rom, opts, Change::OpenBus { flip, from }, at + 1)?;
            Ok(again.parted.is_some_and(|p| p.0 == at))
        };
        let (mut low, mut high, mut back) = (last, last + 1, 1);
        while low > 0 && !still(low)? {
            high = low;
            low = low.saturating_sub(back);
            back *= 2;
        }
        while high - low > 1 {
            let middle = low + (high - low) / 2;
            if still(middle)? {
                low = middle;
            } else {
                high = middle;
            }
        }
        let touch = pair.touched[low];
        let hazard = Hazard {
            kind: Kind::OpenBus,
            address: touch.addr,
            place: touch.place,
            value: touch.value,
            other: touch.other,
            configuration: format!("undriven bits flipped by ${flip:02X}"),
            dma: false,
            written: false,
            waited: None,
            shown: Some(place).filter(|&p| p != touch.place),
        };
        first = Some(earlier(first, hazard));
    }
    Ok(first)
}

/// Interrupt nesting levels followed apart; deeper ones share the last.
const LEVELS: usize = 4;
/// Reads kept for explaining a write: a wait loop makes far more, and only the
/// latest can have fed a register.
const RECENT_READS: usize = 64;

/// A read the program used, in an [`Effects`] stream.
#[derive(Clone, Copy, Debug)]
struct Read {
    pc: u16,
    addr: u16,
    value: u8,
    place: Place,
    /// How many times this instruction read this address, so a wait loop that
    /// ran longer can be told from one that did not.
    count: u64,
}

/// Add a read to a list that keeps one entry per instruction and address, in
/// the order each was last made: a wait loop is the last thing its reads saw.
fn remember(reads: &mut Vec<Read>, mut read: Read) {
    let key = (read.pc, read.addr);
    if let Some(i) = reads.iter().rposition(|r| (r.pc, r.addr) == key) {
        read.count += reads.remove(i).count;
    } else if reads.len() == RECENT_READS {
        reads.remove(0);
    }
    reads.push(read);
}

/// A write, with the reads made since the one before it.
#[derive(Clone, Debug)]
struct Effect {
    place: Place,
    addr: u16,
    value: u8,
    reads: Vec<Read>,
    /// Not a write: the program writing this stream was abandoned here, by a
    /// handler that went on as the main program. How much of its work was done
    /// by then is a matter of timing, so what one run did more of is skipped.
    cut: bool,
}

/// What a program does, in an order its timing does not change.
///
/// Two runs with different clock alignments are never in step: one waits a loop
/// longer for vblank, and an interrupt arrives an instruction later. Neither
/// is a hazard. So the main program's writes and each interrupt level's are
/// separate streams, and a hazard is a stream whose `n`th write differs.
///
/// Some writes depend on timing in every correct program, and are not recorded:
///
/// - what goes on the stack: a return address or flags pushed by an interrupt,
///   or the calls a wait loop makes. What is pushed matters when it is pulled,
///   and pulls are followed as reads;
/// - a register an interrupt handler saves before it has loaded it, which holds
///   whatever the interrupted program had there;
/// - a RAM byte given the value the same level last gave it, so that a wait
///   loop which stores something may go round once more.
struct Effects {
    /// The stack pointer each interrupt still being handled was taken at,
    /// outermost first; their number is the level.
    entered: Vec<u8>,
    /// Per level and RAM byte, the value it was last given ([`Self::UNSET`]
    /// before that).
    stored: Vec<u16>,
    /// Per level: A, X and Y still hold the interrupted program's values.
    foreign: [[bool; 3]; LEVELS],
    /// Reads made since the level's last write.
    pending: [Vec<Read>; LEVELS],
    writes: [VecDeque<Effect>; LEVELS],
}

impl Default for Effects {
    fn default() -> Self {
        Self {
            entered: Vec::new(),
            stored: vec![Self::UNSET; LEVELS * Self::RAM_BYTES],
            foreign: Default::default(),
            pending: Default::default(),
            writes: Default::default(),
        }
    }
}

impl Effects {
    /// Work RAM, then the 8 KiB cartridge window.
    const RAM_BYTES: usize = 0x0800 + 0x2000;
    /// Not a byte, so it equals none.
    const UNSET: u16 = 0x100;

    /// Note a store; whether it gives a RAM byte the value this level last gave
    /// it. Never so outside RAM, where storing is what matters.
    fn repeats(&mut self, slot: usize, addr: u16, value: u8) -> bool {
        let byte = match addr {
            0x0000..=0x1FFF => usize::from(addr & 0x07FF),
            0x6000..=0x7FFF => 0x0800 + usize::from(addr - 0x6000),
            _ => return false,
        };
        let stored = &mut self.stored[slot * Self::RAM_BYTES + byte];
        std::mem::replace(stored, u16::from(value)) == u16::from(value)
    }

    fn slot(&self) -> usize {
        self.entered.len().min(LEVELS - 1)
    }

    /// Note that a handler was entered by a step that pushed three bytes.
    fn enter(&mut self, step: &Step) {
        self.entered.push(step.stack.wrapping_add(3));
        let slot = self.slot();
        self.foreign[slot] = [true; 3];
    }

    fn record(&mut self, step: &Step) {
        self.record_step(step);
        // A handler is over once what its entry pushed is off the stack. That
        // is so after `RTI`, and also when a program abandons what it
        // interrupted by pulling it off or resetting the stack pointer, after
        // which the handler is the main program. Counting entries against
        // `RTI`s left such a program, and every later interrupt of it, at the
        // deepest level for good, in one stream.
        let from = self.slot();
        while self.entered.last().is_some_and(|&at| step.stack >= at) {
            self.entered.pop();
        }
        if self.slot() < from && step.opcode() != Some(0x40) {
            self.abandon(step, from);
        }
    }

    /// The handler at `from` has become the program it interrupted: end the
    /// streams of what it abandoned, and carry its own state down.
    fn abandon(&mut self, step: &Step, from: usize) {
        let to = self.slot();
        for slot in to..from {
            self.pending[slot].clear();
            self.writes[slot].push_back(Effect {
                place: step.place,
                addr: 0,
                value: 0,
                reads: Vec::new(),
                cut: true,
            });
            self.stored[slot * Self::RAM_BYTES..(slot + 1) * Self::RAM_BYTES].fill(Self::UNSET);
        }
        self.foreign[to] = self.foreign[from];
        self.pending[to] = std::mem::take(&mut self.pending[from]);
    }

    fn record_step(&mut self, step: &Step) {
        let Some(opcode) = step.opcode() else {
            self.enter(step);
            return;
        };
        let slot = self.slot();
        match opcode {
            // BRK pushes the flags and enters a handler.
            0x00 => {
                self.enter(step);
                return;
            }
            // RTI takes back what the entry pushed.
            0x40 => return,
            _ => {}
        }
        let operand = |addr: u16| addr.wrapping_sub(step.place.pc) < 3;
        for (i, a) in step.accesses.iter().enumerate() {
            if a.write {
                let kept = !self.is_timing(slot, opcode);
                if kept && !self.repeats(slot, a.addr, a.value) {
                    self.writes[slot].push_back(Effect {
                        place: step.place,
                        addr: a.addr,
                        value: a.value,
                        reads: std::mem::take(&mut self.pending[slot]),
                        cut: false,
                    });
                }
            } else if !operand(a.addr) && !is_dummy_read(opcode, i, step.accesses.len()) {
                let read = Read {
                    pc: step.place.pc,
                    addr: a.addr,
                    value: a.value,
                    place: step.place,
                    count: 1,
                };
                remember(&mut self.pending[slot], read);
            }
        }
        self.track_registers(slot, opcode);
    }

    /// Whether what `opcode` stores depends on timing in a correct program: a
    /// push, or a register the handler has not loaded yet.
    const fn is_timing(&self, slot: usize, opcode: u8) -> bool {
        let [a, x, y] = self.foreign[slot];
        match opcode {
            0x08 | 0x20 | 0x48 => true,                          // PHP, JSR, PHA
            0x81 | 0x85 | 0x8D | 0x91 | 0x95 | 0x99 | 0x9D => a, // STA
            0x86 | 0x8E | 0x96 => x,                             // STX
            0x84 | 0x8C | 0x94 => y,                             // STY
            _ => false,
        }
    }

    /// Follow which registers still hold the interrupted program's values.
    const fn track_registers(&mut self, slot: usize, opcode: u8) {
        let f = &mut self.foreign[slot];
        match opcode {
            0xA1 | 0xA5 | 0xA9 | 0xAD | 0xB1 | 0xB5 | 0xB9 | 0xBD | 0x68 => f[0] = false,
            0xA2 | 0xA6 | 0xAE | 0xB6 | 0xBE | 0xBA => f[1] = false,
            0xA0 | 0xA4 | 0xAC | 0xB4 | 0xBC => f[2] = false,
            0x8A => f[0] = f[1],
            0x98 => f[0] = f[2],
            0xAA => f[1] = f[0],
            0xA8 => f[2] = f[0],
            _ => {}
        }
    }
}

/// The read behind two writes that differ. `a` and `b` are each run's latest
/// reads. In order of preference:
///
/// 1. the last one that returned something else before the two programs took
///    different paths;
/// 2. the last one made as often in both runs that returned something else,
///    when an interrupt fell elsewhere in a loop and the lists are out of step;
/// 3. the last wait that ended after a different number of reads.
///
/// This names the likeliest read, not a proven one: what a register was
/// computed from is not followed.
fn blame(a: &[Read], b: &[Read]) -> Option<(Read, Read)> {
    let shared = a
        .iter()
        .zip(b)
        .take_while(|(x, y)| (x.pc, x.addr) == (y.pc, y.addr))
        .count();
    let last = |differs: fn(&Read, &Read) -> bool| {
        (0..shared)
            .rev()
            .map(|i| (a[i], b[i]))
            .find(|(x, y)| differs(x, y))
    };
    let made_as_often = || {
        a.iter().rev().find_map(|x| {
            let same = |y: &&Read| (y.pc, y.addr, y.count) == (x.pc, x.addr, x.count);
            let y = b.iter().find(same)?;
            (x.value != y.value).then_some((*x, *y))
        })
    };
    last(|x, y| x.value != y.value)
        .or_else(made_as_often)
        .or_else(|| last(|x, y| x.count != y.count))
}

/// One alignment being compared with the default one.
struct Aligned<'a> {
    name: String,
    run: Run<'a>,
    effects: Effects,
    /// Per level, how many of the reference's kept writes it has matched.
    matched: [usize; LEVELS],
    /// Per level, the latest reads of the reference and of this run.
    reads: [[Vec<Read>; 2]; LEVELS],
}

impl Aligned<'_> {
    /// Match this run's new writes against the reference's, up to the first
    /// that differs.
    fn compare(&mut self, base: &Effects) -> Option<(Effect, Effect, usize)> {
        for level in 0..LEVELS {
            while let Some(ours) = base.writes[level].get(self.matched[level])
                && let Some(theirs) = self.effects.writes[level].front()
            {
                // One run was cut off here and the other did more first: skip
                // to its cut, or wait until it gets there.
                if ours.cut && !theirs.cut {
                    let theirs = &mut self.effects.writes[level];
                    let Some(at) = theirs.iter().position(|e| e.cut) else {
                        break;
                    };
                    theirs.drain(..at);
                    continue;
                }
                if theirs.cut && !ours.cut {
                    let rest = base.writes[level].iter().skip(self.matched[level]);
                    let Some(more) = rest.map(|e| e.cut).position(|cut| cut) else {
                        break;
                    };
                    self.matched[level] += more;
                    continue;
                }
                let Some(theirs) = self.effects.writes[level].pop_front() else {
                    break;
                };
                let [a, b] = &mut self.reads[level];
                ours.reads.iter().for_each(|r| remember(a, *r));
                theirs.reads.iter().for_each(|r| remember(b, *r));
                if (ours.place.pc, ours.addr, ours.value)
                    != (theirs.place.pc, theirs.addr, theirs.value)
                {
                    return Some((ours.clone(), theirs, level));
                }
                self.matched[level] += 1;
            }
        }
        None
    }

    /// The hazard behind two writes that differ.
    fn hazard(&self, level: usize, ours: &Effect, theirs: &Effect) -> Hazard {
        // With no read to explain it, name the write.
        let write = (
            (ours.addr, ours.value, ours.place),
            theirs.value,
            None,
            true,
        );
        let [a, b] = &self.reads[level];
        let ((address, value, place), other, waited, written) =
            blame(a, b).map_or(write, |(x, y)| {
                let waited = (x.value == y.value).then_some((x.count, y.count));
                ((x.addr, x.value, x.place), y.value, waited, false)
            });
        Hazard {
            kind: Kind::Alignment,
            address,
            place,
            value,
            other,
            configuration: self.name.clone(),
            dma: false,
            written,
            waited,
            shown: (ours.place != place).then_some(ours.place),
        }
    }
}

/// Compare the default alignment with every other one.
fn find_alignment(rom: &[u8], opts: &Options) -> Result<(Option<Hazard>, usize), String> {
    let mut base = Run::new(console(rom, PowerOnRam::Zeroed)?, &opts.inputs);
    let mut base_effects = Effects::default();
    let mut others = Vec::new();
    for ppu in 0..base.nes.ppu_alignments() {
        for apu in 0..2 {
            if (ppu, apu) == (0, 0) {
                continue;
            }
            let mut nes = console(rom, PowerOnRam::Zeroed)?;
            nes.power_cycle_aligned(ppu, apu);
            others.push(Aligned {
                name: format!("PPU clock offset {ppu}, APU phase {apu}"),
                run: Run::new(nes, &opts.inputs),
                effects: Effects::default(),
                matched: [0; LEVELS],
                reads: Default::default(),
            });
        }
    }
    let mut first: Option<Hazard> = None;
    let mut jammed = false;
    while first.is_none() && base.frame < opts.frames && !jammed {
        let target = base.frame + 1;
        while base.frame < target && !jammed {
            jammed = !base.advance();
            if !jammed {
                base_effects.record(&base.step);
            }
        }
        for other in &mut others {
            while other.run.frame < target && other.run.advance() {
                other.effects.record(&other.run.step);
            }
            if let Some((ours, theirs, level)) = other.compare(&base_effects) {
                first = Some(earlier(first, other.hazard(level, &ours, &theirs)));
            }
        }
        // Drop the reference writes every run has matched.
        for (level, writes) in base_effects.writes.iter_mut().enumerate() {
            let done = others.iter().map(|o| o.matched[level]).min().unwrap_or(0);
            writes.drain(..done);
            for other in &mut others {
                other.matched[level] -= done;
            }
        }
    }
    Ok((first, others.len()))
}

/// Run every comparison.
///
/// # Errors
/// The image does not load as a cartridge.
pub fn find(rom: &[u8], opts: &Options) -> Result<Report, String> {
    // Three independent comparisons, each deterministic on its own, so running
    // them side by side changes only how long it takes.
    let (ram, open_bus, alignment) = std::thread::scope(|s| {
        let ram = s.spawn(|| find_ram(rom, opts));
        let open_bus = s.spawn(|| find_open_bus(rom, opts));
        let alignment = find_alignment(rom, opts);
        let join = "the comparison does not panic";
        (
            ram.join().expect(join),
            open_bus.join().expect(join),
            alignment,
        )
    });
    let ram = ram?;
    let (alignment, alignments) = alignment?;
    let mut hazards: Vec<Hazard> = [ram.hazard, open_bus?, alignment]
        .into_iter()
        .flatten()
        .collect();
    hazards.sort_by_key(|h| h.place.cycle);
    Ok(Report {
        frames: opts.frames,
        configurations: [
            (Kind::Ram, opts.seeds as usize),
            (Kind::Alignment, alignments),
            (Kind::OpenBus, OPEN_BUS_FLIPS.len()),
        ],
        hazards,
        harmless: ram.harmless,
        jammed: ram.jammed,
    })
}

/// Render a report for a person.
#[must_use]
pub fn render(name: &str, report: &Report) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "{name}: {} frames", report.frames);
    for (kind, configurations) in report.configurations {
        let Some(h) = report.hazards.iter().find(|h| h.kind == kind) else {
            let _ = writeln!(
                out,
                "  {}: no dependence found ({configurations} compared)",
                kind.title()
            );
            continue;
        };
        let _ = writeln!(
            out,
            "  {}: HAZARD\n    ${:04X}{} at PC ${:04X}, frame {}, cycle {}",
            kind.title(),
            h.address,
            match h {
                Hazard { dma: true, .. } => " copied by OAM DMA",
                Hazard { written: true, .. } => " written",
                _ => " read",
            },
            h.place.pc,
            h.place.frame,
            h.place.cycle
        );
        let _ = match h.waited {
            Some((a, b)) => writeln!(
                out,
                "    read {a} times before it moved on in the reference run and {b} with {}",
                h.configuration
            ),
            None => writeln!(
                out,
                "    ${:02X} in the reference run and ${:02X} with {}",
                h.value, h.other, h.configuration
            ),
        };
        if let Some(p) = h.shown {
            let _ = writeln!(
                out,
                "    first showed at PC ${:04X}, frame {}, cycle {}",
                p.pc, p.frame, p.cycle
            );
        }
    }
    if let Some(h) = &report.harmless {
        let _ = writeln!(
            out,
            "  note: ${:04X}, which nothing had written, was read at PC ${:04X}, frame {}; \
             nothing came of it",
            h.address, h.place.pc, h.place.frame
        );
    }
    if let Some(p) = report.jammed {
        let _ = writeln!(
            out,
            "  the CPU jammed at PC ${:04X}, frame {}: nothing after that was checked",
            p.pc, p.frame
        );
    }
    out
}

/// The report as JSON. Addresses are strings (`"$0345"`), as in the text
/// report; `schema` rises when a field changes meaning.
#[must_use]
pub fn to_json(name: &str, report: &Report) -> String {
    let place = |p: Place| {
        serde_json::json!({
            "pc": format!("${:04X}", p.pc),
            "frame": p.frame,
            "cycle": p.cycle,
        })
    };
    let hazard = |h: &Hazard| {
        serde_json::json!({
            "kind": h.kind.id(),
            "address": format!("${:04X}", h.address),
            "read": place(h.place),
            "oam_dma": h.dma,
            "written": h.written,
            "value": h.value,
            "other_value": h.other,
            "other_configuration": h.configuration,
            "waited": h.waited.map(<[u64; 2]>::from),
            "shown": h.shown.map(place),
        })
    };
    let hazards: Vec<_> = report.hazards.iter().map(hazard).collect();
    let configurations: serde_json::Map<_, _> = report
        .configurations
        .iter()
        .map(|&(kind, n)| (kind.id().to_owned(), n.into()))
        .collect();
    let doc = serde_json::json!({
        "schema": 1,
        "rom": name,
        "emulation_epoch": rustynes_core::EMULATION_EPOCH,
        "frames": report.frames,
        "configurations_compared": configurations,
        "jammed": report.jammed.map(place),
        "hazards": hazards,
        "harmless": report.harmless.as_ref().map(hazard),
    });
    format!("{doc:#}\n")
}

/// `rustynes hazards` arguments (parsed by `cli.rs`).
#[derive(Clone, Debug)]
pub struct HazardArgs {
    /// The cartridge ROM.
    pub rom: PathBuf,
    /// Frames per run; the movie's length, or [`DEFAULT_FRAMES`], if not given.
    pub frames: Option<u64>,
    /// RAM patterns to try.
    pub seeds: u32,
    /// A movie whose input to play.
    pub movie: Option<PathBuf>,
    /// Print JSON instead of text.
    pub json: bool,
}

/// The input of a movie recorded on this ROM from power-on.
fn movie_input(path: &Path, rom: &[u8]) -> Result<Vec<FrameInput>, String> {
    let what = path.display();
    let movie = Movie::deserialize(&crate::dump_check::read_capped(path)?)
        .map_err(|e| format!("{what} is not a valid movie: {e}"))?;
    if !matches!(movie.start, StartPoint::PowerOn) {
        return Err(format!("{what} starts from a save-state, not power-on"));
    }
    let nes = console(rom, PowerOnRam::Zeroed)?;
    if movie.rom_sha256 != *nes.rom_sha256() {
        return Err(format!("{what} was recorded on another ROM"));
    }
    Ok(movie.frames)
}

/// Run `rustynes hazards`; returns the exit status.
#[must_use]
pub fn run(args: &HazardArgs) -> u8 {
    let inner = || -> Result<Report, String> {
        let rom = crate::dump_check::read_capped(&args.rom)?;
        let inputs = match &args.movie {
            Some(path) => movie_input(path, &rom)?,
            None => Vec::new(),
        };
        let whole_movie = match inputs.len() as u64 {
            0 => DEFAULT_FRAMES,
            frames => frames.min(MAX_FRAMES),
        };
        let frames = args.frames.unwrap_or(whole_movie);
        find(
            &rom,
            &Options {
                frames,
                seeds: args.seeds,
                inputs,
            },
        )
        .map_err(|e| format!("cannot load {}: {e}", args.rom.display()))
    };
    match inner() {
        Ok(report) => {
            let name = args.rom.display().to_string();
            if args.json {
                print!("{}", to_json(&name, &report));
            } else {
                print!("{}", render(&name, &report));
            }
            if report.hazards.is_empty() {
                EXIT_CLEAN
            } else {
                EXIT_FOUND
            }
        }
        Err(e) => {
            eprintln!("rustynes hazards: {e}");
            EXIT_ERROR
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A ROM built by `tests/roms/hazards/build.py`.
    fn rom(name: &str) -> Vec<u8> {
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/roms/hazards");
        std::fs::read(dir.join(format!("{name}.nes"))).expect("the hazard ROMs are committed")
    }

    /// `(kind, pc, address)` the build recorded for a ROM.
    fn expected(name: &str) -> (String, u16, u16) {
        include_str!("../../../tests/roms/hazards/expected.txt")
            .lines()
            .find_map(|line| {
                let mut f = line.split(' ');
                (f.next() == Some(name)).then(|| {
                    let kind = f.next().unwrap().to_owned();
                    let mut hex = || u16::from_str_radix(f.next().unwrap(), 16).unwrap();
                    (kind, hex(), hex())
                })
            })
            .expect("the ROM is listed")
    }

    fn short() -> Options {
        Options {
            frames: 20,
            ..Options::default()
        }
    }

    /// The ROM has exactly the hazard its source plants, at the read the
    /// linker says it is at, and no other.
    fn only_the_planted_hazard(name: &str) -> Hazard {
        let report = find(&rom(name), &short()).unwrap();
        let [hazard] = report.hazards.as_slice() else {
            panic!("{name}: one hazard expected: {}", render(name, &report));
        };
        let found = (hazard.kind.id().to_owned(), hazard.place.pc, hazard.address);
        assert_eq!(found, expected(name), "{}", render(name, &report));
        hazard.clone()
    }

    #[test]
    fn a_clean_rom_is_not_flagged() {
        let report = find(&rom("clean"), &short()).unwrap();
        assert_eq!(report.hazards, [], "{}", render("clean", &report));
        assert_eq!(report.jammed, None);
        // It does read a byte nobody wrote, to save it and put it back.
        let harmless = report.harmless.unwrap();
        assert_eq!((harmless.address, harmless.shown), (0x0344, None));
        assert_eq!(
            report.configurations,
            [(Kind::Ram, 4), (Kind::Alignment, 7), (Kind::OpenBus, 3)]
        );
    }

    /// An NMI handler that resets the stack and carries on as the main program
    /// is not nested inside it for ever. Counting entries against `RTI`s put
    /// such a program and its later handlers in one stream, whose order is a
    /// matter of timing.
    #[test]
    fn a_handler_that_never_returns_is_not_a_hazard() {
        let rom = rom("restart");
        let opts = Options {
            frames: 40,
            ..Options::default()
        };
        let report = find(&rom, &opts).unwrap();
        assert_eq!(report.hazards, [], "{}", render("restart", &report));
        // The program got as far as being interrupted while it counts.
        let mut nes = console(&rom, PowerOnRam::Zeroed).unwrap();
        for _ in 0..40 {
            nes.run_frame();
        }
        assert!(nes.cpu_bus_peek(0x10) > 30 && nes.cpu_bus_peek(0x13) > 30);
    }

    /// What an abandoned program last stored says nothing about what its
    /// successor stores: one run got as far as storing the byte the successor
    /// starts with and the other did not, and both must record the successor's.
    #[test]
    fn an_abandoned_programs_stores_do_not_hide_its_successors() {
        let step = |stack, accesses: &[(bool, u16, u8)]| Step {
            place: Place {
                pc: 0x8000,
                frame: 0,
                cycle: 0,
            },
            next: 0x8002,
            stack,
            accesses: accesses
                .iter()
                .map(|&(write, addr, value)| AccessRec { write, addr, value })
                .collect(),
        };
        let store = |value| {
            let code = [(false, 0x8000, 0x85), (false, 0x8001, 0x15)];
            step(0xF0, &[code[0], code[1], (true, 0x0015, value)])
        };
        let after_the_cut = |last_stored: &[u8]| {
            let mut effects = Effects::default();
            for &value in last_stored {
                effects.record(&store(value));
            }
            let (pc, push) = ((false, 0x8000, 0x85), (true, 0x01F0, 0));
            effects.record(&step(0xED, &[pc, pc, push, push, push]));
            effects.record(&step(0xFF, &[(false, 0x8000, 0x9A), (false, 0x8001, 0)]));
            effects.record(&store(0)); // A still holds what was interrupted
            effects.record(&step(0xFF, &[(false, 0x8000, 0xA9), (false, 0x8001, 0)]));
            effects.record(&store(0));
            let cut = effects.writes[0].iter().position(|e| e.cut);
            let after = effects.writes[0].iter().skip(cut.expect("a cut") + 1);
            after.map(|e| (e.addr, e.value)).collect::<Vec<_>>()
        };
        assert_eq!(after_the_cut(&[1]), [(0x0015, 0)]);
        assert_eq!(after_the_cut(&[1, 0]), [(0x0015, 0)]);
    }

    /// The clean ROM must reach the code its verdict is about, or "clean" says
    /// nothing: its NMI handler runs and its main loop polls the controller.
    #[test]
    fn the_clean_rom_runs_its_main_loop() {
        let rom = rom("clean");
        let mut nes = console(&rom, PowerOnRam::Zeroed).unwrap();
        for _ in 0..20 {
            nes.run_frame();
        }
        let frames = nes.cpu_bus_peek(0x11);
        assert!((10..20).contains(&frames), "NMI handler runs: {frames}");
        assert!(nes.was_input_polled_this_frame());
    }

    #[test]
    fn a_read_of_uninitialised_ram_is_flagged() {
        let h = only_the_planted_hazard("uninit_ram");
        assert_eq!((h.value, h.other, h.dma), (0x00, 0xFF, false));
        assert_eq!(h.shown.unwrap().pc, h.place.pc + 8, "at the branch");
        assert_eq!(h.configuration, "RAM filled with $FF");
    }

    #[test]
    fn uninitialised_ram_copied_by_oam_dma_is_flagged() {
        let h = only_the_planted_hazard("uninit_oam");
        assert!(h.dma);
        assert_eq!((h.value, h.other), (0x00, 0xFF));
    }

    #[test]
    fn an_open_bus_read_that_matters_is_flagged() {
        let h = only_the_planted_hazard("open_bus");
        assert_eq!((h.value, h.other), (0x50, 0xAF));
        assert_eq!(h.shown.unwrap().pc, h.place.pc + 17, "at the branch");
    }

    #[test]
    fn a_read_that_depends_on_the_clock_alignment_is_flagged() {
        let h = only_the_planted_hazard("alignment");
        assert_ne!(h.value & 0x80, h.other & 0x80, "the vblank flag");
        assert_eq!(h.shown.unwrap().pc, h.place.pc + 3, "at the store");
    }

    /// The APU's phase alone: an OAM DMA takes 513 or 514 cycles by it.
    #[test]
    fn a_read_that_depends_on_the_dma_phase_is_flagged() {
        let h = only_the_planted_hazard("dma_phase");
        assert_eq!(h.configuration, "PPU clock offset 0, APU phase 1");
    }

    /// An idle loop that sums RAM to be random, with an NMI landing one
    /// instruction earlier in one run. Its latest reads are then rotated
    /// against the other run's, so no position in the two lists corresponds; the
    /// read at fault is the one that had been made equally often and returned
    /// something else. Taken from a trace.
    #[test]
    fn a_rotated_loop_is_compared_read_by_read() {
        let read = |pc, addr, value, count, cycle| Read {
            pc,
            addr,
            value,
            place: Place {
                pc,
                frame: 7,
                cycle,
            },
            count,
        };
        let reference = [
            read(0xC0E9, 0x003A, 0x11, 1546, 10),
            read(0xC0F1, 0x0000, 0x3E, 1454, 20),
            read(0xC0E7, 0x003A, 0x11, 1547, 30),
        ];
        let other = [
            read(0xC0E7, 0x003A, 0x12, 1546, 5),
            read(0xC0E9, 0x003A, 0x11, 1546, 11),
            read(0xC0F1, 0x0000, 0x3D, 1454, 19),
        ];
        let (a, b) = blame(&reference, &other).expect("a read explains it");
        assert_eq!((a.addr, a.value, b.value), (0x0000, 0x3E, 0x3D));
    }

    /// A program that measures how long a wait took reads the same byte every
    /// time; what depends on the alignment is how often.
    #[test]
    fn a_wait_whose_length_matters_is_flagged() {
        let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let rom = std::fs::read(manifest.join("../../tests/roms/dpcmletterbox/dpcmletterbox.nes"))
            .expect("the ROM is committed");
        let (found, _) = find_alignment(&rom, &short()).unwrap();
        let h = found.expect("it times its own interrupt");
        let (a, b) = h.waited.expect("a wait");
        assert_ne!(a, b);
        assert_eq!((h.address, h.value), (0x0010, h.other));
    }

    /// A program that stops being run is reported as such, not as clean.
    #[test]
    fn a_jam_is_reported() {
        let mut jams = rom("clean");
        jams[16] = 0x02; // the first instruction
        let report = find(&jams, &short()).unwrap();
        assert_eq!(report.jammed.map(|p| p.pc), Some(0x8000));
        assert!(render("x", &report).contains("the CPU jammed at PC $8000"));
    }

    /// The dummy reads, against the core itself: run every documented opcode
    /// with every byte of RAM distinct, then again with the RAM a dummy read
    /// touches changed; only a real read can change the result.
    #[test]
    fn dummy_reads_are_the_ones_the_core_discards() {
        // (opcode bytes, accesses, the dummy ones)
        let cases: &[(&[u8], &[usize])] = &[
            (&[0xA5, 0x20], &[]),        // LDA zp
            (&[0xB5, 0x20], &[2]),       // LDA zp,X
            (&[0xB6, 0x20], &[2]),       // LDX zp,Y
            (&[0xA1, 0x20], &[2]),       // LDA (zp,X)
            (&[0xBD, 0x20, 0x03], &[]),  // LDA abs,X, no carry
            (&[0xBD, 0xF8, 0x03], &[3]), // LDA abs,X, carry
            (&[0xB9, 0xF8, 0x03], &[3]), // LDA abs,Y, carry
            (&[0x9D, 0x20, 0x03], &[3]), // STA abs,X
            (&[0xFE, 0x20, 0x03], &[3]), // INC abs,X
            (&[0xFE, 0xF8, 0x03], &[3]), // INC abs,X, carry
            (&[0xB1, 0x40], &[]),        // LDA (zp),Y, no carry
            (&[0xB1, 0x42], &[4]),       // LDA (zp),Y, carry
            (&[0x91, 0x40], &[4]),       // STA (zp),Y
            (&[0x68], &[2]),             // PLA
            (&[0x28], &[2]),             // PLP
            (&[0x1C, 0x20, 0x03], &[3]), // NOP abs,X, which discards
        ];
        for (code, dummies) in cases {
            let mut image = rom("clean");
            image[16..16 + code.len()].copy_from_slice(code);
            let run = |poke: Option<u16>| {
                let mut nes = console(&image, PowerOnRam::Seeded(7)).unwrap();
                // ($40),Y stays in its page; ($42),Y leaves it; ($20,X) is
                // the pointer at $2B.
                for (addr, value) in [
                    (0x2B, 0x20),
                    (0x2C, 3),
                    (0x40, 0x20),
                    (0x41, 3),
                    (0x42, 0xF8),
                    (0x43, 3),
                ] {
                    nes.poke_ram(addr, value);
                }
                nes.debug_set_cpu_state(0x11, 0x0B, 0x0B, 0xF0, 0x24, 0x8000);
                if let Some(addr) = poke {
                    let old = nes.cpu_bus_peek(addr);
                    nes.poke_ram(addr, old ^ 0xFF);
                }
                let mut run = Run::new(nes, &[]);
                run.advance();
                let cpu = run.nes.cpu();
                let state = (cpu.a, cpu.x, cpu.y, cpu.s, cpu.p.bits(), cpu.pc);
                let writes: Vec<_> = run
                    .step
                    .accesses
                    .iter()
                    .filter(|a| a.write)
                    .copied()
                    .collect();
                (run.step.accesses, state, writes)
            };
            let (accesses, state, writes) = run(None);
            for (i, a) in accesses.iter().enumerate() {
                if a.write || a.addr >= 0x2000 {
                    continue;
                }
                let dummy = is_dummy_read(code[0], i, accesses.len());
                assert_eq!(dummy, dummies.contains(&i), "{code:02X?} access {i}");
                // Without a carry the dummy and the real read share an address.
                if accesses
                    .iter()
                    .filter(|b| !b.write && b.addr == a.addr)
                    .count()
                    > 1
                {
                    continue;
                }
                let (_, changed, written) = run(Some(a.addr));
                assert_eq!(
                    dummy,
                    (state, &writes) == (changed, &written),
                    "{code:02X?} access {i}: whether the byte is used"
                );
            }
        }
    }

    #[test]
    fn the_json_report_carries_every_field() {
        let report = find(&rom("open_bus"), &short()).unwrap();
        let doc: serde_json::Value = serde_json::from_str(&to_json("a\"b", &report)).unwrap();
        assert_eq!(doc["schema"], 1);
        assert_eq!(doc["rom"], "a\"b");
        assert_eq!(doc["frames"], 20);
        assert_eq!(doc["emulation_epoch"], rustynes_core::EMULATION_EPOCH);
        assert_eq!(doc["configurations_compared"]["open-bus"], 3);
        let h = &doc["hazards"][0];
        let (kind, pc, address) = expected("open_bus");
        assert_eq!(h["kind"], kind);
        assert_eq!(h["address"], format!("${address:04X}"));
        assert_eq!(h["read"]["pc"], format!("${pc:04X}"));
        assert!(h["read"]["frame"].is_u64() && h["read"]["cycle"].is_u64());
        assert_eq!(h["oam_dma"], false);
        assert!(h["shown"]["pc"].is_string());
    }

    /// The command's exit codes, from files.
    #[test]
    fn the_exit_code_says_what_was_found() {
        let dir = tempfile::tempdir().unwrap();
        let run_on = |name: &str, bytes: &[u8]| {
            let path = dir.path().join(name);
            std::fs::write(&path, bytes).unwrap();
            run(&HazardArgs {
                rom: path,
                frames: Some(10),
                seeds: 1,
                movie: None,
                json: true,
            })
        };
        assert_eq!(run_on("clean.nes", &rom("clean")), EXIT_CLEAN);
        assert_eq!(run_on("ram.nes", &rom("uninit_ram")), EXIT_FOUND);
        assert_eq!(run_on("bad.nes", b"not a ROM"), EXIT_ERROR);
    }

    /// Input from a movie lands on the frames it was recorded for: the run
    /// stays the movie's own.
    #[test]
    fn a_movies_input_is_played_on_its_own_frames() {
        let rom = rom("clean");
        let mut a = FrameInput::default();
        a.p1 = rustynes_core::Buttons::A;
        let inputs: Vec<_> = (0..12)
            .map(|f| if f >= 8 { a } else { FrameInput::default() })
            .collect();
        let mut straight = console(&rom, PowerOnRam::Zeroed).unwrap();
        for input in &inputs {
            input.apply_to(&mut straight);
            straight.run_frame();
        }
        let mut stepped = Run::new(console(&rom, PowerOnRam::Zeroed).unwrap(), &inputs);
        while stepped.frame < 12 {
            assert!(stepped.advance());
        }
        assert_eq!(stepped.nes.cycle(), straight.cycle());
        for addr in 0..0x0800 {
            assert_eq!(
                stepped.nes.cpu_bus_peek(addr),
                straight.cpu_bus_peek(addr),
                "${addr:04X}"
            );
        }
        assert_ne!(straight.cpu_bus_peek(0x0302), 0, "the presses were seen");
    }
}
