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
//!   changed; if no such byte can be shown, the report says so.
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

use rustynes_core::{
    AccessRec, FrameInput, HardwareOptions, Movie, Nes, PowerOnConfig, PowerOnRam, StartPoint,
};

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

/// What only one of two runs did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// It made a write.
    Write,
    /// Its CPU jammed.
    Jam,
    /// An interrupt handler dropped the program it had interrupted, and went on
    /// as the main program.
    Restart,
}

impl Event {
    /// The name in the JSON report.
    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Self::Write => "write",
            Self::Jam => "jam",
            Self::Restart => "restart",
        }
    }
}

/// What a report points at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Named {
    /// The read at fault: its address and what it returned in both runs.
    Read,
    /// No read explains the difference (alignment only). The write that
    /// differed: its address and what was written.
    Write,
    /// No read explains it, and what one run did has no address or byte: it
    /// jammed, or dropped the program it had interrupted.
    Instruction,
    /// Nothing could be shown to be at fault; only where the runs parted.
    Nothing,
}

impl Named {
    /// The name in the JSON report.
    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Write => "write",
            Self::Instruction => "instruction",
            Self::Nothing => "nothing",
        }
    }
}

/// Which of two runs did something.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum By {
    /// The reference run.
    Reference,
    /// The other run.
    Other,
    /// Both, but not the same thing: they jammed at different instructions.
    Both,
}

impl By {
    /// The name in the JSON report.
    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Self::Reference => "reference",
            Self::Other => "other",
            Self::Both => "both",
        }
    }
}

/// Something two runs did not both do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OneSided {
    /// What it was.
    pub event: Event,
    /// Who did it.
    pub by: By,
}

/// One reported read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hazard {
    /// What the read depends on.
    pub kind: Kind,
    /// What was found. It says what the next four fields are about; use
    /// [`Self::address`] and [`Self::bytes`] to show them.
    pub named: Named,
    /// The address read or written.
    pub address: u16,
    /// Where, in the reference run; in the other one if only it did what is
    /// reported, and no read explains it.
    pub place: Place,
    /// The byte the reference run read or wrote.
    pub value: u8,
    /// The byte the other run read or wrote.
    pub other: u8,
    /// The power-on state of the other run.
    pub configuration: String,
    /// The read was made by OAM DMA; `place` is the `$4014` write.
    pub dma: bool,
    /// The two runs read the same byte there a different number of times, so
    /// what differs is how long the program waited: the two counts.
    pub waited: Option<(u64, u64)>,
    /// Only one of the two runs did what the dependence led to; the other never
    /// did (alignment only).
    pub one_sided: Option<OneSided>,
    /// Where the dependence first showed in what the program did, when that is
    /// not the read itself.
    pub shown: Option<Place>,
}

impl Hazard {
    /// The address this is about, if it is about one.
    #[must_use]
    pub const fn address(&self) -> Option<u16> {
        match self.named {
            Named::Read | Named::Write => Some(self.address),
            Named::Instruction | Named::Nothing => None,
        }
    }

    /// The byte in the reference run and in the other, of those there are: a
    /// write only one run made has one.
    #[must_use]
    pub fn bytes(&self) -> (Option<u8>, Option<u8>) {
        let (ours, theirs) = match (self.named, self.one_sided) {
            (Named::Read, _) | (Named::Write, None) => (true, true),
            (Named::Write, Some(one)) => (one.by != By::Other, one.by != By::Reference),
            (Named::Instruction | Named::Nothing, _) => (false, false),
        };
        (ours.then_some(self.value), theirs.then_some(self.other))
    }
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
    /// The hardware options `inputs` was recorded under, if not the stock
    /// ones. The power-on RAM among them is not used: that is what is varied.
    pub hardware: Option<HardwareOptions>,
}

impl Options {
    /// A console to compare, with its RAM filled as `ram` says, at the start a
    /// movie with these options plays from.
    fn console(&self, rom: &[u8], ram: PowerOnRam) -> Result<Nes, String> {
        let mut nes = console(rom, ram)?;
        if let Some(hardware) = &self.hardware {
            let mut hardware = hardware.clone();
            hardware.power_on_ram = ram;
            hardware.apply(&mut nes)?;
            nes.power_cycle();
        }
        Ok(nes)
    }
}

impl Default for Options {
    fn default() -> Self {
        Self {
            frames: DEFAULT_FRAMES,
            seeds: DEFAULT_SEEDS,
            inputs: Vec::new(),
            hardware: None,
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
    /// Every byte it wrote to `$6000-$7FFF` reads back, so what is there is RAM
    /// and not a board's register (or nothing at all).
    kept: bool,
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

    /// Whether a write it made to `addr` only stored the byte.
    const fn is_ram(&self, addr: u16) -> bool {
        match addr {
            0x0000..=0x1FFF => true,
            0x6000..=0x7FFF => self.kept,
            _ => false,
        }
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
    crate::hdpack_off::console(Nes::from_rom_with_power_on_config(
        rom,
        PowerOnConfig { ram },
    ))
    .map_err(|e| e.to_string())
}

/// A console being run one step at a time.
struct Run<'a> {
    nes: Nes,
    inputs: &'a [FrameInput],
    frame: u64,
    steps: u64,
    step: Step,
    started: bool,
    /// Where the CPU jammed, once it has.
    jammed: Option<Place>,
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
                kept: true,
                accesses: Vec::new(),
            },
            started: false,
            jammed: None,
        }
    }

    /// Execute one step into [`Self::step`]. `false` once the CPU has jammed.
    fn advance(&mut self) -> bool {
        if self.jammed.is_some() {
            return false;
        }
        if !self.started {
            self.started = true;
            self.begin_frame();
            // The core powers on with a frame already complete, so the first
            // `run_frame` executes nothing and takes a movie's first input.
            self.end_frame();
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
        self.step.kept = {
            let (nes, accesses) = (&mut self.nes, &self.step.accesses);
            // Only the last write to an address is there to read back.
            accesses.iter().enumerate().all(|(i, a)| {
                !a.write
                    || !(0x6000..0x8000).contains(&a.addr)
                    || accesses[i + 1..]
                        .iter()
                        .any(|b| b.write && b.addr == a.addr)
                    // Where nothing answers, what floats is the byte just written.
                    || (nes.undriven_read_bits(a.addr) == 0 && nes.cpu_bus_peek(a.addr) == a.value)
            })
        };
        self.steps += 1;
        if self.nes.cpu().is_jammed() {
            self.jammed = Some(self.step.place);
        }
        self.end_frame();
        true
    }

    /// Start the next frame if this one is complete, by the latch
    /// `Nes::run_frame` ends on, so a movie's input lands on the frame it was
    /// recorded for.
    fn end_frame(&mut self) {
        if self.nes.take_frame_complete() {
            self.frame += 1;
            self.begin_frame();
        }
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

    /// The bytes that differ from `other`'s in a RAM page an OAM DMA is about
    /// to copy, of the sprites that could be seen. Work RAM, and cartridge RAM
    /// at `$6000-$7FFF`, where a program may keep its sprite buffer. A sprite
    /// hidden below the screen in both runs (`Y` of `$EF` or more, the usual way
    /// to switch one off) may hold anything.
    ///
    /// Where the cartridge drives nothing there, no difference is found: a peek
    /// then answers what was last on the bus, unflipped, which is the page
    /// number both runs have just written.
    fn dma_differences(&mut self, other: &mut Run<'_>) -> Vec<(u16, u8, u8)> {
        let is_ram = |p: &u8| matches!(p, 0x00..=0x1F | 0x60..=0x7F);
        let Some(page) = self.step.dma_page().filter(is_ram) else {
            return Vec::new();
        };
        let mut peek = |low: u8| {
            let addr = u16::from_be_bytes([page, low]);
            (self.nes.cpu_bus_peek(addr), other.nes.cpu_bus_peek(addr))
        };
        (0..=0xFF)
            .filter_map(|low| {
                let (a, b) = peek(low);
                let (y, other_y) = peek(low & 0xFC);
                (a != b && (y < 0xEF || other_y < 0xEF)).then_some((
                    u16::from_be_bytes([page, low]),
                    a,
                    b,
                ))
            })
            .collect()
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
        // Past the operand: one byte, or two for the absolute ones.
        let operand = if opcode & 0x0C == 0x0C { 2 } else { 1 };
        return i > operand;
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

/// The reads of `a` that returned something else in `b` and whose byte the
/// instruction used, by index: an `RTI` can have three. Those after the point
/// where the steps access different addresses are not compared.
fn changed_reads<'a>(a: &'a Step, b: &'a Step) -> impl Iterator<Item = usize> + 'a {
    let opcode = a.opcode();
    a.accesses
        .iter()
        .zip(&b.accesses)
        .take_while(|(x, y)| (x.write, x.addr) == (y.write, y.addr))
        .enumerate()
        .filter(move |(i, (x, y))| {
            !x.write
                && x.value != y.value
                && opcode.is_some_and(|op| !is_dummy_read(op, *i, a.accesses.len()))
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
                && (!r.write || r.value == s.value || (x.is_ram(r.addr) && y.is_ram(r.addr)))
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
    place: Place,
    addr: u16,
    value: u8,
    other: u8,
    /// Copied by an OAM DMA rather than read by the CPU.
    dma: bool,
}

impl Touch {
    /// The byte of work RAM, whichever mirror was read.
    const fn byte(&self) -> u16 {
        self.addr & 0x07FF
    }
}

/// What running a pair showed.
#[derive(Default)]
struct Pair {
    /// The step the runs parted at.
    parted: Option<(u64, Place)>,
    /// For RAM: one entry per byte that was read before anything wrote it, in
    /// the order they were first read, each holding its last such read. Where
    /// the runs parted at an OAM DMA, the unwritten bytes it copied too.
    touched: Vec<Touch>,
    /// For RAM, the first of them as it was first made. For open bus, the read
    /// made in the step the flip started at, if that step read a flipped bit.
    first: Option<Touch>,
    /// The reference run's CPU jammed here.
    jammed: Option<Place>,
}

impl Pair {
    /// Note a read of a byte of RAM nothing has written.
    fn touch(&mut self, read: Touch) {
        let known = self.touched.iter_mut().find(|t| t.byte() == read.byte());
        if let Some(known) = known {
            *known = read;
        } else {
            self.touched.push(read);
            self.first = self.first.or(Some(read));
        }
    }
}

/// Run the default console beside a changed one, in step, until they part,
/// `until` steps have run, the CPU jams or the frames are done.
fn run_pair(rom: &[u8], opts: &Options, change: Change<'_>, until: u64) -> Result<Pair, String> {
    let mut base = Run::new(opts.console(rom, PowerOnRam::Zeroed)?, &opts.inputs);
    let mut other = Run::new(opts.console(rom, PowerOnRam::Zeroed)?, &opts.inputs);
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
            break;
        }
        other.advance();
        let touch = |i: usize| {
            let (a, b) = (base.step.accesses[i], other.step.accesses[i]);
            Touch {
                place: base.step.place,
                addr: a.addr,
                value: a.value,
                other: b.value,
                dma: false,
            }
        };
        match change {
            Change::Ram(_) => {
                for read in changed_reads(&base.step, &other.step).map(touch) {
                    if read.addr < 0x2000 && !written[usize::from(read.byte())] {
                        pair.touch(read);
                    }
                }
            }
            // The consoles are the same until this step, so whatever differs in
            // it is the flip. A dummy read counts if nothing else does: a board
            // can act on what floats there.
            Change::OpenBus { from, .. } if at == from => {
                pair.first = changed_reads(&base.step, &other.step)
                    .next()
                    .or_else(|| {
                        let both = base.step.accesses.iter().zip(&other.step.accesses);
                        both.into_iter().position(|(x, y)| x.value != y.value)
                    })
                    .map(touch);
            }
            Change::OpenBus { .. } => {}
        }
        for a in base
            .step
            .accesses
            .iter()
            .filter(|a| a.write && a.addr < 0x2000)
        {
            written[usize::from(a.addr & 0x07FF)] = true;
        }
        let copied = base.dma_differences(&mut other);
        if matches!(change, Change::Ram(_)) {
            for &(addr, value, other) in &copied {
                // A cartridge's RAM is not varied, so only what the program
                // put there can differ: it came from somewhere else.
                if addr < 0x2000 && !written[usize::from(addr & 0x07FF)] {
                    pair.touch(Touch {
                        place: base.step.place,
                        addr,
                        value,
                        other,
                        dma: true,
                    });
                }
            }
        }
        if !copied.is_empty() || parted(&base.step, &other.step) {
            pair.parted = Some((at, base.step.place));
            break;
        }
    }
    pair.jammed = base.jammed;
    Ok(pair)
}

/// The hazard to report of two: one whose read was located, then the earlier.
fn earlier(a: Option<Hazard>, b: Hazard) -> Hazard {
    let order = |h: &Hazard| (h.named == Named::Nothing, h.place.cycle);
    match a {
        Some(a) if order(&a) <= order(&b) => a,
        _ => b,
    }
}

/// Narrow down how much has to be changed for two runs to part.
///
/// `parts(n)` changes the first `n` things and answers what it saw if the runs
/// parted. The caller has run both ends: with `low` they do not part, and with
/// `high` they did, which is `found`. The answer is the last thing of the
/// smallest such set this reaches, by index, and what that run saw: with it and
/// those before it the runs part, and without it they do not. Both were run.
/// Where more of a change can undo less of it there are several such points,
/// and this is one of them.
fn narrow<T>(
    mut low: u64,
    mut high: u64,
    mut found: T,
    mut parts: impl FnMut(u64) -> Result<Option<T>, String>,
) -> Result<(u64, T), String> {
    while high - low > 1 {
        let middle = low + (high - low) / 2;
        if let Some(seen) = parts(middle)? {
            (high, found) = (middle, seen);
        } else {
            low = middle;
        }
    }
    Ok((low, found))
}

/// The one of `count` things that makes the runs part, and what the run that
/// showed it saw: see [`narrow`]. `None` if changing all of them does not part
/// the runs, or changing none does, so that nothing can be said of any.
fn locate<T>(
    count: u64,
    mut parts: impl FnMut(u64) -> Result<Option<T>, String>,
) -> Result<Option<(u64, T)>, String> {
    let Some(found) = parts(count)? else {
        return Ok(None);
    };
    if parts(0)?.is_some() {
        return Ok(None);
    }
    narrow(0, count, found, parts).map(Some)
}

/// What a comparison of `kind` found: the read at fault and where the runs
/// parted over it, or only where they parted if no read could be shown to be.
fn pair_hazard(kind: Kind, configuration: String, found: Option<Touch>, parted: Place) -> Hazard {
    let read = found.unwrap_or(Touch {
        place: parted,
        addr: 0,
        value: 0,
        other: 0,
        dma: false,
    });
    Hazard {
        kind,
        named: if found.is_some() {
            Named::Read
        } else {
            Named::Nothing
        },
        address: read.addr,
        place: read.place,
        value: read.value,
        other: read.other,
        configuration,
        dma: read.dma,
        waited: None,
        one_sided: None,
        shown: Some(parted).filter(|&p| p != read.place),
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
        let Some((at, place)) = pair.parted else {
            if let Some(read) = pair.first {
                let harmless = pair_hazard(Kind::Ram, configuration, Some(read), read.place);
                out.harmless = Some(earlier(out.harmless, harmless));
            }
            continue;
        };
        // Change only the first `n` of the bytes that were read, in the order
        // they first were. Fewer may part the runs sooner, never later: what is
        // reported is what the run that showed it saw.
        let candidates: Vec<(u16, u8)> = pair
            .touched
            .iter()
            .map(|t| bytes[usize::from(t.byte())])
            .collect();
        let found = locate(candidates.len() as u64, |count| {
            let count = usize::try_from(count).unwrap_or(usize::MAX);
            let again = run_pair(rom, opts, Change::Ram(&candidates[..count]), at + 1)?;
            Ok(again.parted.map(|(_, place)| (again.touched, place)))
        })?;
        let named = found.and_then(|(index, (touched, place))| {
            let (byte, _) = candidates[usize::try_from(index).ok()?];
            let read = touched.into_iter().find(|t| t.byte() == byte)?;
            Some((read, place))
        });
        let (read, shown) = named.map_or((None, place), |(read, at)| (Some(read), at));
        let hazard = pair_hazard(Kind::Ram, configuration, read, shown);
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
        let Some((at, place)) = pair.parted else {
            continue;
        };
        // Flip only in the last `n` steps. With all of them the runs part, and
        // with none they do not, so there is a step with which they do and
        // without which they do not: its read is at fault. It is usually a
        // recent one, so double back from the end, then narrow it down.
        let steps = at + 1;
        let parts_in_last = |n: u64| -> Result<Option<(Option<Touch>, Place)>, String> {
            let flip = Change::OpenBus {
                flip,
                from: steps - n,
            };
            let again = run_pair(rom, opts, flip, steps)?;
            Ok(again.parted.map(|(_, place)| (again.first, place)))
        };
        let mut found = None;
        if parts_in_last(0)?.is_none() {
            let (mut low, mut high) = (0, 1);
            while found.is_none() && low < steps {
                high = high.min(steps);
                if let Some(seen) = parts_in_last(high)? {
                    found = Some(narrow(low, high, seen, parts_in_last)?.1);
                }
                (low, high) = (high, high.saturating_mul(2));
            }
        }
        let (read, shown) = found.unwrap_or((None, place));
        let configuration = format!("undriven bits flipped by ${flip:02X}");
        let hazard = pair_hazard(Kind::OpenBus, configuration, read, shown);
        first = Some(earlier(first, hazard));
    }
    Ok(first)
}

/// Interrupt nesting levels followed apart; deeper ones share the last.
const LEVELS: usize = 4;
/// Frames one alignment may be behind another before what it has not done counts
/// as not done. A wait that ends one vblank later is one frame, and a game that
/// drops a frame in one run and not in the other gains one each time; a program
/// this far from itself is not the same run any more.
const GRACE: u64 = 8;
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

/// An interrupt being handled.
#[derive(Clone, Copy)]
struct Entry {
    /// The stack pointer it was taken at.
    at: u8,
    /// Its three pushes went past `$00`, so its handler runs at the top.
    wrapped: bool,
}

impl Entry {
    /// Whether what the entry pushed is off the stack when its pointer is here.
    const fn is_over(self, stack: u8) -> bool {
        stack >= self.at && !(self.wrapped && stack >= 0x80)
    }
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
    entered: Vec<Entry>,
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
    fn repeats(&mut self, slot: usize, step: &Step, addr: u16, value: u8) -> bool {
        if !step.is_ram(addr) {
            return false;
        }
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
        let at = step.stack.wrapping_add(3);
        self.entered.push(Entry {
            at,
            wrapped: step.stack > at,
        });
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
        while self.entered.last().is_some_and(|e| e.is_over(step.stack)) {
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
                if kept && !self.repeats(slot, step, a.addr, a.value) {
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
            0x83 | 0x87 | 0x8F | 0x97 => a || x,                 // SAX
            _ => false,
        }
    }

    /// Follow which registers still hold the interrupted program's values.
    const fn track_registers(&mut self, slot: usize, opcode: u8) {
        let f = &mut self.foreign[slot];
        match opcode {
            0xA1 | 0xA5 | 0xA9 | 0xAD | 0xB1 | 0xB5 | 0xB9 | 0xBD | 0x68 => f[0] = false,
            0xA2 | 0xA6 | 0xAE | 0xB6 | 0xBE => f[1] = false,
            // LAX loads both.
            0xA3 | 0xA7 | 0xAF | 0xB3 | 0xB7 | 0xBF => (f[0], f[1]) = (false, false),
            // TSX: how deep the stack is, is the interrupted program's.
            0xBA => f[1] = slot > 0,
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
    /// Per level: a write differed, so what follows it says nothing more. A
    /// level whose first difference came too late to be judged is done, and
    /// must not stand in for the others.
    closed: [bool; LEVELS],
}

/// Something one run did that the other has not, for too long.
struct Overdue {
    level: usize,
    place: Place,
    addr: u16,
    value: u8,
    event: Event,
    by: By,
}

impl Aligned<'_> {
    /// Compare what both runs have done by the end of frame `now`: the earliest
    /// difference that either of them made before frame `limit`. Every level is
    /// looked at, and both for writes that differ and for what only one did.
    fn check(&mut self, base: &Run<'_>, effects: &Effects, now: u64, limit: u64) -> Option<Hazard> {
        let differs = self.compare(effects, limit);
        let overdue = self.overdue(base, effects, now, limit);
        match (differs, overdue) {
            (Some(a), Some(b)) => Some(earlier(Some(a), b)),
            (a, b) => a.or(b),
        }
    }

    /// Something one run did more than [`GRACE`] frames ago that the other still
    /// has not: an [`Event`]. Without this, two runs of which one goes
    /// quiet would have nothing left to compare and look the same.
    fn overdue(&self, base: &Run<'_>, effects: &Effects, now: u64, limit: u64) -> Option<Hazard> {
        let late = |place: Place| place.frame < limit && place.frame + GRACE < now;
        let open = (0..LEVELS).filter(|&level| !self.closed[level]);
        let writes = open.filter_map(|level| {
            let ours = effects.writes[level].get(self.matched[level]);
            let theirs = self.effects.writes[level].front();
            let waiting = |e: Option<&Effect>, by: By| {
                let e = e.filter(|e| late(e.place))?;
                let (addr, value, event) = if e.cut {
                    (e.place.pc, 0, Event::Restart)
                } else {
                    (e.addr, e.value, Event::Write)
                };
                Some(Overdue {
                    level,
                    place: e.place,
                    addr,
                    value,
                    event,
                    by,
                })
            };
            // With both present, one is a cut the other has not come to.
            let ours = waiting(ours, By::Reference);
            let theirs = waiting(theirs, By::Other);
            match &theirs {
                Some(e) if e.event == Event::Restart => theirs,
                _ => ours.or(theirs),
            }
        });
        let jam = |level: usize, place: Place, by: By| Overdue {
            level,
            place,
            addr: place.pc,
            value: 0,
            event: Event::Jam,
            by,
        };
        let jams = match (base.jammed, self.run.jammed) {
            (Some(a), Some(b)) if a.pc == b.pc => None,
            (a, b) => {
                let ours = a.map(|a| jam(effects.slot(), a, By::Reference));
                let theirs = b.map(|b| jam(self.effects.slot(), b, By::Other));
                // A jam after the last frame asked for is not one to speak of.
                let both = [a, b].iter().all(|p| p.is_some_and(|p| p.frame < limit));
                [ours, theirs]
                    .into_iter()
                    .flatten()
                    .filter(|j| late(j.place))
                    .min_by_key(|j| j.place.cycle)
                    .map(|j| Overdue {
                        by: if both { By::Both } else { j.by },
                        ..j
                    })
            }
        };
        writes
            .chain(jams)
            .map(|e| self.overdue_hazard(effects, &e))
            .reduce(|a, b| earlier(Some(a), b))
    }

    /// The hazard behind something only one run did.
    fn overdue_hazard(&self, effects: &Effects, what: &Overdue) -> Hazard {
        let &Overdue {
            level,
            place: at,
            addr,
            value,
            event,
            by,
        } = what;
        // Each run's latest reads: those its writes used, then those since.
        let mut reads = self.reads[level].clone();
        let mut add = |side: usize, more: &[Read]| {
            for read in more {
                remember(&mut reads[side], *read);
            }
        };
        for e in effects.writes[level]
            .iter()
            .skip(self.matched[level])
            .take(1)
        {
            add(0, &e.reads);
        }
        for e in self.effects.writes[level].iter().take(1) {
            add(1, &e.reads);
        }
        if by == By::Reference || event != Event::Write {
            add(1, &self.effects.pending[level]);
        }
        if by == By::Other || event != Event::Write {
            add(0, &effects.pending[level]);
        }
        let read = blame(&reads[0], &reads[1]);
        let (address, place, value, other) = read.map_or((addr, at, value, value), |(x, y)| {
            (x.addr, x.place, x.value, y.value)
        });
        Hazard {
            kind: Kind::Alignment,
            named: match (read, event) {
                (Some(_), _) => Named::Read,
                (None, Event::Write) => Named::Write,
                (None, Event::Jam | Event::Restart) => Named::Instruction,
            },
            address,
            place,
            value,
            other,
            configuration: self.name.clone(),
            dma: false,
            waited: read
                .filter(|(x, y)| x.value == y.value)
                .map(|(x, y)| (x.count, y.count)),
            one_sided: Some(OneSided { event, by }),
            shown: Some(at).filter(|&p| p != place),
        }
    }

    /// Match this run's new writes against the reference's, up to the first
    /// that differs.
    ///
    /// A level is followed to its own first difference, whatever the others
    /// have. One that both runs made at `limit` or later is not reported.
    fn compare(&mut self, base: &Effects, limit: u64) -> Option<Hazard> {
        let mut first = None;
        for level in 0..LEVELS {
            while !self.closed[level]
                && let Some(ours) = base.writes[level].get(self.matched[level])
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
                // Two cuts are the same event, wherever each handler let go.
                if !ours.cut
                    && (ours.place.pc, ours.addr, ours.value)
                        != (theirs.place.pc, theirs.addr, theirs.value)
                {
                    self.closed[level] = true;
                    if ours.place.frame.min(theirs.place.frame) < limit {
                        first = Some(earlier(first, self.hazard(level, ours, &theirs)));
                    }
                    break;
                }
                self.matched[level] += 1;
            }
        }
        first
    }

    /// The hazard behind two writes that differ.
    fn hazard(&self, level: usize, ours: &Effect, theirs: &Effect) -> Hazard {
        // With no read to explain it, name the write.
        let write = (
            (ours.addr, ours.value, ours.place),
            theirs.value,
            None,
            Named::Write,
        );
        let [a, b] = &self.reads[level];
        let ((address, value, place), other, waited, named) =
            blame(a, b).map_or(write, |(x, y)| {
                let waited = (x.value == y.value).then_some((x.count, y.count));
                ((x.addr, x.value, x.place), y.value, waited, Named::Read)
            });
        Hazard {
            kind: Kind::Alignment,
            named,
            address,
            place,
            value,
            other,
            configuration: self.name.clone(),
            dma: false,
            waited,
            one_sided: None,
            shown: (ours.place != place).then_some(ours.place),
        }
    }
}

/// Compare the default alignment with every other one.
fn find_alignment(rom: &[u8], opts: &Options) -> Result<(Option<Hazard>, usize), String> {
    let mut base = Run::new(opts.console(rom, PowerOnRam::Zeroed)?, &opts.inputs);
    let mut base_effects = Effects::default();
    let mut others = Vec::new();
    for ppu in 0..base.nes.ppu_alignments() {
        for apu in 0..2 {
            if (ppu, apu) == (0, 0) {
                continue;
            }
            let mut nes = opts.console(rom, PowerOnRam::Zeroed)?;
            nes.power_cycle_aligned(ppu, apu);
            others.push(Aligned {
                name: format!("PPU clock offset {ppu}, APU phase {apu}"),
                run: Run::new(nes, &opts.inputs),
                effects: Effects::default(),
                matched: [0; LEVELS],
                reads: Default::default(),
                closed: [false; LEVELS],
            });
        }
    }
    let mut first: Option<Hazard> = None;
    // The last frames asked for get as long as any other to be matched.
    for now in 1..=opts.frames.saturating_add(GRACE + 1) {
        while base.frame < now && base.advance() {
            base_effects.record(&base.step);
        }
        for other in &mut others {
            while other.run.frame < now && other.run.advance() {
                other.effects.record(&other.run.step);
            }
            // They were only run on to match those: what is new is not judged.
            if let Some(hazard) = other.check(&base, &base_effects, now, opts.frames) {
                first = Some(earlier(first, hazard));
            }
        }
        if first.is_some() {
            break;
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
        let (title, what) = match h.named {
            Named::Read if h.dma => ("", format!("${:04X} copied by OAM DMA", h.address)),
            Named::Read => ("", format!("${:04X} read", h.address)),
            Named::Write => ("", format!("${:04X} written", h.address)),
            Named::Instruction => (
                "",
                match h.one_sided.map(|one| one.event) {
                    Some(Event::Restart) => "a handler drops what it interrupted",
                    _ => "an instruction jams the CPU",
                }
                .to_owned(),
            ),
            Named::Nothing => (
                ", the read at fault was not located",
                "the runs part".to_owned(),
            ),
        };
        let _ = writeln!(
            out,
            "  {}: HAZARD{title}\n    {what} at PC ${:04X}, frame {}, cycle {}",
            kind.title(),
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
            None => match h.bytes() {
                (Some(a), Some(b)) => writeln!(
                    out,
                    "    ${a:02X} in the reference run and ${b:02X} with {}",
                    h.configuration
                ),
                (Some(byte), None) | (None, Some(byte)) => {
                    writeln!(out, "    ${byte:02X}, compared with {}", h.configuration)
                }
                (None, None) => writeln!(out, "    compared with {}", h.configuration),
            },
        };
        if let Some(one) = h.one_sided {
            let what = match (one.event, h.named == Named::Write) {
                (Event::Jam, _) => "the CPU jammed",
                (Event::Restart, _) => "an interrupt handler went on as the main program",
                (Event::Write, true) => "it was written",
                (Event::Write, false) => "the write it led to was made",
            };
            let whose = match one.by {
                By::Both => "in both runs, at different instructions".to_owned(),
                by => format!("in the {} run only", by.id()),
            };
            let _ = writeln!(out, "    {what} {whose}");
        }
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
            "named": h.named.id(),
            "address": h.address().map(|a| format!("${a:04X}")),
            "read": (h.named == Named::Read).then(|| place(h.place)),
            "oam_dma": h.dma,
            "value": h.bytes().0,
            "other_value": h.bytes().1,
            "other_configuration": h.configuration,
            "waited": h.waited.map(<[u64; 2]>::from),
            "one_sided": h.one_sided.map(|o| serde_json::json!({
                "event": o.event.id(),
                "run": o.by.id(),
            })),
            "shown": h.shown.or_else(|| (h.named != Named::Read).then_some(h.place)).map(place),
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
    /// Also write the JSON report to this file, which must not exist.
    pub json_out: Option<PathBuf>,
    /// Refuse to run unless the build is this emulation epoch.
    pub epoch: Option<u32>,
}

/// The input of a movie recorded on this ROM from power-on, and the hardware
/// options it was recorded under.
fn movie_input(path: &Path, rom: &[u8]) -> Result<(Vec<FrameInput>, HardwareOptions), String> {
    let what = path.display();
    let movie = Movie::deserialize(&crate::dump_check::read_capped(path)?)
        .map_err(|e| format!("{what} is not a valid movie: {e}"))?;
    if !matches!(movie.start, StartPoint::PowerOn) {
        return Err(format!("{what} starts from a save-state, not power-on"));
    }
    let mut nes = console(rom, PowerOnRam::Zeroed)?;
    if movie.rom_sha256 != *nes.rom_sha256() {
        return Err(format!("{what} was recorded on another ROM"));
    }
    // The player's own checks: the region, the board and the epoch.
    movie
        .seek_to_start(&mut nes)
        .map_err(|e| format!("{what}: {e}"))?;
    Ok((movie.frames, movie.options))
}

/// Run `rustynes hazards`; returns the exit status.
#[must_use]
pub fn run(args: &HazardArgs) -> u8 {
    if let Some(epoch) = args.epoch
        && let Err(e) = crate::rom_test::check_epoch(epoch, "--epoch")
    {
        eprintln!("rustynes hazards: {e}");
        return crate::rom_test::EXIT_EPOCH;
    }
    let name = args.rom.display().to_string();
    let inner = || -> Result<Report, String> {
        // Before the analysis, which can take minutes.
        if let Some(path) = &args.json_out {
            crate::output_dir::check_new_file(path)?;
        }
        let rom = crate::dump_check::read_capped(&args.rom)?;
        let (inputs, hardware) = match &args.movie {
            Some(path) => movie_input(path, &rom).map(|(i, h)| (i, Some(h)))?,
            None => (Vec::new(), None),
        };
        let whole_movie = match inputs.len() as u64 {
            0 => DEFAULT_FRAMES,
            frames => frames.min(MAX_FRAMES),
        };
        let frames = args.frames.unwrap_or(whole_movie);
        let report = find(
            &rom,
            &Options {
                frames,
                seeds: args.seeds,
                inputs,
                hardware,
            },
        )
        .map_err(|e| format!("{name}: {e}"))?;
        if let Some(path) = &args.json_out {
            crate::output_dir::write_new_file(path, to_json(&name, &report).as_bytes())?;
        }
        Ok(report)
    };
    match inner() {
        Ok(report) => {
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

    /// `clean.nes` with its program replaced by `code` at `$8000`.
    fn program(code: &[u8]) -> Vec<u8> {
        let mut image = rom("clean");
        image[16..16 + code.len()].copy_from_slice(code);
        image
    }

    /// `alignment.nes` with what follows its `$2002` read replaced.
    fn after_the_race(code: &[u8]) -> Vec<u8> {
        let mut image = rom("alignment");
        let at = 16 + usize::from(expected("alignment").1 - 0x8000) + 3;
        image[at..at + code.len()].copy_from_slice(code);
        image
    }

    /// One alignment stores a byte, the other does not, and both then loop
    /// without writing: there is no later write to compare it with.
    #[test]
    fn a_write_only_one_alignment_makes_is_flagged() {
        // BPL +2, STA $10, JMP to itself.
        let image = after_the_race(&[0x10, 0x02, 0x85, 0x10, 0x4C, 0x25, 0x80]);
        let (found, _) = find_alignment(&image, &short()).unwrap();
        let h = found.expect("a write without a partner is not clean");
        assert_eq!((h.address, h.place.pc), (0x2002, 0x801E));
        let one_sided = h.one_sided.expect("only one run made it");
        assert_eq!(one_sided.event, Event::Write);
        let report = find(&image, &short()).unwrap();
        let text = render("x", &report);
        assert!(
            text.contains("the write it led to was made in the"),
            "{text}"
        );
        let doc: serde_json::Value = serde_json::from_str(&to_json("x", &report)).unwrap();
        assert_eq!(doc["hazards"][0]["one_sided"]["event"], "write");
    }

    /// The same with a JAM in place of the store: no write differs at all.
    #[test]
    fn a_jam_in_only_one_alignment_is_flagged() {
        // BPL +1, JAM, JMP to itself.
        let image = after_the_race(&[0x10, 0x01, 0x02, 0x4C, 0x24, 0x80]);
        let (found, _) = find_alignment(&image, &short()).unwrap();
        let h = found.expect("a jam in one run is not clean");
        assert_eq!((h.address, h.place.pc), (0x2002, 0x801E));
    }

    /// A bank register at `$6000-$7FFF` is not RAM: an unwritten byte sent to
    /// one has reached something, even if no later fetch shows it.
    #[test]
    fn a_mapper_register_in_the_ram_window_is_not_ram() {
        // LDA $10, STA $6004, JMP to itself, at $F000: in the bank both boards
        // power on with.
        let code = [0xA5, 0x10, 0x8D, 0x04, 0x60, 0x4C, 0x05, 0xF0];
        let mut image = program(&[]);
        image[16 + 0x7000..][..code.len()].copy_from_slice(&code);
        image[16 + 0x7FFC..][..2].copy_from_slice(&[0x00, 0xF0]);
        let plain = find(&image, &short()).unwrap();
        assert_eq!(plain.hazards, [], "mapper 0 keeps it in RAM");
        assert_eq!(plain.harmless.unwrap().address, 0x0010);
        let mut board = image;
        board[5] = 1; // 8 KiB of CHR-ROM
        board.extend([0; 0x2000]);
        board[6] = 0x60;
        board[7] = 0xF0; // mapper 246, a CHR bank register at $6004
        let report = find(&board, &short()).unwrap();
        assert_eq!(report.hazards.len(), 1, "{}", render("246", &report));
        assert_eq!(report.hazards[0].address, 0x0010);
    }

    /// Two calls of one subroutine read open bus; the first result is used and
    /// the second thrown away. The same instruction and address, but only one
    /// of the two is at fault.
    #[test]
    fn the_right_one_of_two_reads_by_one_instruction_is_blamed() {
        let mut image = program(&[
            0x20, 0x10, 0x80, // JSR read
            0xA8, // TAY
            0x20, 0x10, 0x80, // JSR read
            0xC0, 0x50, // CPY #$50
            0xD0, 0xFE, // BNE to itself
            0x4C, 0x0B, 0x80, // JMP to itself
        ]);
        image[16 + 0x10..][..4].copy_from_slice(&[0xAD, 0x00, 0x50, 0x60]); // read
        let h = find_open_bus(&image, &short()).unwrap().expect("a hazard");
        let mut nes = console(&image, PowerOnRam::Zeroed).unwrap();
        nes.step_instruction();
        assert_eq!((h.address, h.place.pc), (0x5000, 0x8010));
        assert_eq!(h.place.cycle, nes.cycle(), "the first call");
    }

    /// What the RAM comparison finds in a program, and that its report is true:
    /// with only the bytes it was found among changed the runs part, and
    /// without the named one they do not.
    fn located_in(code: &[u8]) -> Hazard {
        let found = find_ram(&program(code), &short()).unwrap().hazard;
        let h = found.expect("a hazard");
        assert_eq!(h.named, Named::Read, "{h:?}");
        assert!(parts_by(code, &(0..0x0800).collect::<Vec<_>>()));
        h
    }

    /// Whether the runs part when only these bytes of RAM are changed.
    fn parts_by(code: &[u8], changed: &[u16]) -> bool {
        let bytes: Vec<_> = changed.iter().map(|&a| (a, 0xFF)).collect();
        let pair = run_pair(&program(code), &short(), Change::Ram(&bytes), u64::MAX);
        pair.unwrap().parted.is_some()
    }

    /// An `RTI` from a stack nothing pushed on reads three unwritten bytes. The
    /// flags alone change nothing yet; the return address does. Recording one
    /// read per instruction named the flags.
    #[test]
    fn every_read_of_an_instruction_is_a_candidate() {
        // LDX #$F0, TXS, RTI.
        let rti = [0xA2, 0xF0, 0x9A, 0x40];
        let h = located_in(&rti);
        assert_eq!((h.address, h.place.pc), (0x01F2, 0x8003));
        assert_eq!((h.value, h.other, h.shown), (0x00, 0xFF, None));
        assert!(parts_by(&rti, &[0x01F2]));
        // LDX #$F0, TXS, RTS: the low byte of the address is read first.
        let h = located_in(&[0xA2, 0xF0, 0x9A, 0x60]);
        assert_eq!(h.address, 0x01F1);
        // LDY #0, STY $20, LDA ($20),Y: only the pointer's high byte is unwritten.
        let h = located_in(&[0xA0, 0x00, 0x84, 0x20, 0xB1, 0x20]);
        assert_eq!((h.address, h.place.pc), (0x0021, 0x8004));
    }

    /// Two bytes that matter only together: the one named is the one that
    /// completes the pair, and either alone leaves the runs in step.
    #[test]
    fn a_pair_of_bytes_is_named_by_the_one_that_completes_it() {
        // LDA $10, AND $11, BNE to itself, JMP to itself.
        let code = [0xA5, 0x10, 0x25, 0x11, 0xD0, 0xFE, 0x4C, 0x06, 0x80];
        let h = located_in(&code);
        assert_eq!((h.address, h.place.pc), (0x0011, 0x8002));
        assert!(!parts_by(&code, &[0x10]) && !parts_by(&code, &[0x11]));
        assert!(parts_by(&code, &[0x10, 0x11]));
    }

    /// One byte is enough to part the runs sooner than all of them do: the
    /// report is of the run that showed it, and not of a later one.
    #[test]
    fn bytes_that_undo_each_other_are_still_shown_apart() {
        // LDA $10, EOR $11, BNE to itself, LDA $12, BNE to itself, JMP to itself.
        let code = [
            0xA5, 0x10, 0x45, 0x11, 0xD0, 0xFE, 0xA5, 0x12, 0xD0, 0xFE, 0x4C, 0x0A, 0x80,
        ];
        let h = located_in(&code);
        let named = h.address;
        let shown = h.shown.unwrap().pc;
        match named {
            0x0010 => assert_eq!(shown, 0x8004),
            0x0012 => assert_eq!(shown, 0x8008),
            other => panic!("${other:04X} does not part the runs"),
        }
        let before: Vec<u16> = (0x0010..named).collect();
        assert!(!parts_by(&code, &before), "without it they stay in step");
        assert!(parts_by(&code, &(0x0010..=named).collect::<Vec<_>>()));
    }

    /// The last thing is named only if all of them part the runs and none of
    /// them does not. Both ends are run, with one candidate too.
    #[test]
    fn nothing_is_named_that_was_not_shown() {
        for count in [0, 1, 2, 9] {
            assert_eq!(locate(count, |_| Ok(None::<()>)), Ok(None));
            assert_eq!(locate(count, |_| Ok(Some(()))), Ok(None));
            for first in 1..=count {
                let mut ran = Vec::new();
                let found = locate(count, |n| {
                    ran.push(n);
                    Ok((n >= first).then_some(n))
                });
                assert_eq!(found, Ok(Some((first - 1, first))));
                assert!(ran.contains(&first) && ran.contains(&(first - 1)));
            }
        }
        let place = Place {
            pc: 0x8123,
            frame: 2,
            cycle: 60_000,
        };
        let hazard = pair_hazard(Kind::Ram, "RAM filled with $FF".into(), None, place);
        let report = Report {
            frames: 5,
            configurations: [(Kind::Ram, 4), (Kind::Alignment, 7), (Kind::OpenBus, 3)],
            hazards: vec![hazard],
            harmless: None,
            jammed: None,
        };
        let text = render("x", &report);
        assert!(text.contains("not located\n    the runs part at PC $8123"));
        assert!(!text.contains("$0000"), "{text}");
        let doc: serde_json::Value = serde_json::from_str(&to_json("x", &report)).unwrap();
        let h = &doc["hazards"][0];
        assert_eq!(h["named"], "nothing");
        assert!(h["address"].is_null() && h["read"].is_null() && h["value"].is_null());
        assert_eq!(h["shown"]["pc"], "$8123");
    }

    /// The read named is of the byte as it was at power-on. Once the program
    /// has written it, what it holds came from somewhere else.
    #[test]
    fn a_read_after_a_write_is_not_the_one_named() {
        // LDA $10, STA $10, LDA $10, BNE to itself, JMP to itself.
        let code = [
            0xA5, 0x10, 0x85, 0x10, 0xA5, 0x10, 0xD0, 0xFE, 0x4C, 0x08, 0x80,
        ];
        let h = located_in(&code);
        assert_eq!((h.address, h.place.pc), (0x0010, 0x8000));
    }

    /// A sprite page filled from an unwritten byte is not at fault: that byte
    /// is, though it is the DMA that shows it.
    #[test]
    fn a_dma_of_written_bytes_names_where_they_came_from() {
        // LDA $10, STA $0200, LDA #$02, STA $4014, JMP to itself. The rest of
        // the page is cleared first: LDX #0, TXA, STA $0200,X, INX, BNE.
        let code = [
            0xA2, 0x00, 0x8A, 0x9D, 0x00, 0x02, 0xE8, 0xD0, 0xFA, 0xA5, 0x10, 0x8D, 0x00, 0x02,
            0xA9, 0x02, 0x8D, 0x14, 0x40, 0x4C, 0x13, 0x80,
        ];
        let h = located_in(&code);
        assert_eq!((h.address, h.place.pc, h.dma), (0x0010, 0x8009, false));
        assert_eq!(h.shown.unwrap().pc, 0x8010);
    }

    /// The bytes of sprites that cannot be seen are not looked into when
    /// another sprite of the page can.
    #[test]
    fn hidden_sprites_are_no_candidates() {
        // Y of every sprite $FE, then sprite 1's $20, and an OAM DMA. The other
        // three bytes of each are left as they were.
        let code = [
            0xA9, 0xFE, 0xA2, 0x00, 0x9D, 0x00, 0x02, 0xE8, 0xE8, 0xE8, 0xE8, 0xD0, 0xF7, 0xA9,
            0x20, 0x8D, 0x04, 0x02, 0xA9, 0x02, 0x8D, 0x14, 0x40, 0x4C, 0x17, 0x80,
        ];
        let filled: Vec<_> = (0..0x0800).map(|a| (a, 0xFF)).collect();
        let pair = run_pair(&program(&code), &short(), Change::Ram(&filled), u64::MAX).unwrap();
        let candidates: Vec<u16> = pair.touched.iter().map(|t| t.addr).collect();
        assert_eq!(candidates, [0x0205, 0x0206, 0x0207]);
        let h = located_in(&code);
        assert_eq!((h.address, h.dma), (0x0205, true));
    }

    /// A program that keeps its sprite buffer in cartridge RAM: the DMA copies
    /// what reached it, and the byte at fault is still the one it came from.
    /// Where the board has no RAM the DMA copies what floats, which no byte of
    /// work RAM decides.
    #[test]
    fn a_sprite_buffer_in_cartridge_ram_is_followed() {
        // LDA from the source, STA $6004, LDA #$60, STA $4014, JMP to itself.
        let copy = |from: u16| {
            let [low, high] = from.to_le_bytes();
            [
                0xAD, low, high, 0x8D, 0x04, 0x60, 0xA9, 0x60, 0x8D, 0x14, 0x40, 0x4C, 0x0B, 0x80,
            ]
        };
        let h = located_in(&copy(0x0010));
        assert_eq!((h.address, h.place.pc, h.dma), (0x0010, 0x8000, false));
        assert_eq!(h.shown.unwrap().pc, 0x8008, "at the DMA");
        // `$0004` is not a mirror of `$6004`.
        let h = located_in(&copy(0x0004));
        assert_eq!((h.address, h.place.pc, h.dma), (0x0004, 0x8000, false));
        let found = find_open_bus(&program(&copy(0x5000)), &short()).unwrap();
        let h = found.expect("an open-bus byte goes the same way");
        assert_eq!((h.address, h.place.pc), (0x5000, 0x8000));
        assert_eq!(h.shown.unwrap().pc, 0x8008);

        // LDA $10, then the DMA alone.
        let code = [0xA5, 0x10, 0xA9, 0x60, 0x8D, 0x14, 0x40, 0x4C, 0x07, 0x80];
        let mut bare = program(&code);
        bare[6] = (bare[6] & 0x0F) | 0x70; // mapper 7, which has no RAM
        let nes = console(&bare, PowerOnRam::Zeroed).unwrap();
        assert_eq!(nes.undriven_read_bits(0x6004), 0xFF);
        let found = find_ram(&bare, &short()).unwrap();
        assert_eq!(found.hazard, None);
        assert_eq!(found.harmless.unwrap().address, 0x0010);
        // Nor is what floats reported as such: the documents say it is not
        // looked at.
        assert_eq!(find_open_bus(&bare, &short()).unwrap(), None);
    }

    /// An instruction's floating reads are flipped together, so its first is
    /// the one named.
    #[test]
    fn the_first_floating_read_of_an_instruction_is_named() {
        let found = find_open_bus(&program(&[0x6C, 0x00, 0x50]), &short()).unwrap();
        let h = found.expect("JMP ($5000)");
        assert_eq!(
            (h.named, h.address, h.place.pc),
            (Named::Read, 0x5000, 0x8000)
        );
    }

    /// A mirror of work RAM is named as it was read.
    #[test]
    fn a_hazard_in_a_mirror_is_located() {
        // LDA $0810, BNE to itself, JMP to itself.
        let h = located_in(&[0xAD, 0x10, 0x08, 0xD0, 0xFE, 0x4C, 0x05, 0x80]);
        assert_eq!((h.address, h.other), (0x0810, 0xFF));
    }

    /// One run's handler drops the main program and the other's does not: that
    /// is said as it is, not as a write of $00 to $0000.
    #[test]
    fn a_restart_in_only_one_alignment_is_named_as_one() {
        let image = rom("clean");
        let nes = || console(&image, PowerOnRam::Zeroed).unwrap();
        let mut cut = Effects::default();
        cut.record(&entry(0xF0));
        cut.record(&step(0xFF, &[(false, 0x8000, 0x9A)])); // TXS
        for by in [By::Reference, By::Other] {
            let (mut ours, mut theirs) = (Effects::default(), Effects::default());
            let side = if by == By::Reference {
                &mut ours
            } else {
                &mut theirs
            };
            side.writes[0].clone_from(&cut.writes[0]);
            let aligned = Aligned {
                name: "another".to_owned(),
                run: Run::new(nes(), &[]),
                effects: theirs,
                matched: [0; LEVELS],
                reads: Default::default(),
                closed: [false; LEVELS],
            };
            let base = Run::new(nes(), &[]);
            assert_eq!(aligned.overdue(&base, &ours, GRACE, 1), None);
            let h = aligned
                .overdue(&base, &ours, GRACE + 1, 1)
                .expect("overdue");
            let event = Event::Restart;
            assert_eq!(h.one_sided, Some(OneSided { event, by }));
            assert_eq!((h.named, h.address()), (Named::Instruction, None));
            let report = Report {
                frames: 1,
                configurations: [(Kind::Ram, 0), (Kind::Alignment, 1), (Kind::OpenBus, 0)],
                hazards: vec![h],
                harmless: None,
                jammed: None,
            };
            assert!(render("x", &report).contains("drops what it interrupted"));
            assert!(to_json("x", &report).contains("\"event\": \"restart\""));
        }
    }

    /// The text and the JSON say the same of every kind of finding, and neither
    /// gives an address or a byte that is not there.
    #[test]
    fn the_two_reports_agree_on_what_was_found() {
        let place = |pc, frame| Place {
            pc,
            frame,
            cycle: 9,
        };
        let hazard = |named, address, one: Option<(Event, By)>| Hazard {
            kind: Kind::Alignment,
            named,
            address,
            place: place(0x8123, 2),
            value: 0xA1,
            other: 0xB2,
            configuration: "another".to_owned(),
            dma: false,
            waited: None,
            one_sided: one.map(|(event, by)| OneSided { event, by }),
            shown: None,
        };
        let (jam, restart, write) = (Event::Jam, Event::Restart, Event::Write);
        let (ours, theirs) = (By::Reference, By::Other);
        // What is found; the address and the bytes both reports must give.
        let cases = [
            (hazard(Named::Read, 0x0010, None), true, (true, true)),
            // A read of the very instruction that jams is a read.
            (
                hazard(Named::Read, 0x8123, Some((jam, ours))),
                true,
                (true, true),
            ),
            (hazard(Named::Write, 0x0010, None), true, (true, true)),
            (
                hazard(Named::Write, 0x0010, Some((write, ours))),
                true,
                (true, false),
            ),
            (
                hazard(Named::Write, 0x0010, Some((write, theirs))),
                true,
                (false, true),
            ),
            (
                hazard(Named::Instruction, 0x8123, Some((jam, ours))),
                false,
                (false, false),
            ),
            (
                hazard(Named::Instruction, 0x8123, Some((restart, theirs))),
                false,
                (false, false),
            ),
            (hazard(Named::Nothing, 0, None), false, (false, false)),
        ];
        for (h, address, (value, other)) in cases {
            let report = Report {
                frames: 5,
                configurations: [(Kind::Ram, 4), (Kind::Alignment, 7), (Kind::OpenBus, 3)],
                hazards: vec![h.clone()],
                harmless: None,
                jammed: None,
            };
            let text = render("x", &report);
            let doc: serde_json::Value = serde_json::from_str(&to_json("x", &report)).unwrap();
            let json = &doc["hazards"][0];
            let hex = format!("${:04X}", h.address);
            let verb = if h.named == Named::Write {
                "written"
            } else {
                "read"
            };
            assert_eq!(text.contains(&format!("{hex} {verb}")), address, "{text}");
            assert_eq!(json["address"] == hex.as_str(), address, "{json}");
            assert_eq!(json["address"].is_null(), !address, "{json}");
            for (given, byte, key) in [(value, 0xA1, "value"), (other, 0xB2, "other_value")] {
                assert_eq!(text.contains(&format!("${byte:02X}")), given, "{text}");
                assert_eq!(json[key] == byte, given, "{json}");
                assert_eq!(json[key].is_null(), !given, "{json}");
            }
            // The place is in both, as the read's or as where it shows.
            let read = h.named == Named::Read;
            assert_eq!(json["read"].is_null(), !read);
            assert_eq!(json[if read { "read" } else { "shown" }]["pc"], "$8123");
            assert!(text.contains("at PC $8123, frame 2, cycle 9"), "{text}");
            assert_eq!(json["named"], h.named.id());
        }
    }

    /// Two runs jam at different instructions, the reference after the last
    /// frame asked for: the jam that is judged is the other's.
    #[test]
    fn of_two_jams_the_one_in_range_is_reported() {
        let image = rom("clean");
        let run = |frame| {
            let mut run = Run::new(console(&image, PowerOnRam::Zeroed).unwrap(), &[]);
            let pc = 0x8000 + u16::try_from(frame).unwrap();
            let cycle = frame * 100;
            run.jammed = Some(Place { pc, frame, cycle });
            run
        };
        let aligned = Aligned {
            name: "another".to_owned(),
            run: run(5),
            effects: Effects::default(),
            matched: [0; LEVELS],
            reads: Default::default(),
            closed: [false; LEVELS],
        };
        let found = |base| aligned.overdue(&run(base), &Effects::default(), 15, 6);
        let by = |h: &Hazard| h.one_sided.unwrap().by;
        for base in [6, 7] {
            let h = found(base).expect("the other's");
            assert_eq!((h.place.frame, by(&h)), (5, By::Other));
        }
        let h = found(4).expect("the earlier");
        assert_eq!((h.place.frame, by(&h)), (4, By::Both));
    }

    /// Both runs drop the main program, from different instructions: that is
    /// timing, and not a write of $00 to $0000. What they do next is compared.
    #[test]
    fn two_restarts_are_the_same_event() {
        let image = rom("clean");
        let nes = || console(&image, PowerOnRam::Zeroed).unwrap();
        let cut = |pc: u16, next: u8| {
            let mut effects = Effects::default();
            effects.record(&entry(0xF0));
            let mut txs = step(0xFF, &[(false, pc, 0x9A)]);
            txs.place.pc = pc;
            effects.record(&txs);
            let store = [(false, 0x8000, 0x8D), (true, 0x2000, next)];
            effects.record(&step(0xFF, &[(false, 0x8000, 0xA9)]));
            effects.record(&step(0xFF, &store));
            effects
        };
        let compared = |next: u8| {
            let mut aligned = Aligned {
                name: "another".to_owned(),
                run: Run::new(nes(), &[]),
                effects: cut(0x9000, next),
                matched: [0; LEVELS],
                reads: Default::default(),
                closed: [false; LEVELS],
            };
            aligned.check(&Run::new(nes(), &[]), &cut(0x8000, 1), 1, 1)
        };
        assert_eq!(compared(1), None);
        let h = compared(2).expect("what followed differs");
        assert_eq!((h.address, h.value, h.other), (0x2000, 1, 2));
    }

    /// Two runs that jam at different instructions both jammed.
    #[test]
    fn two_different_jams_are_both_reported() {
        // BPL +1, JAM, JAM.
        let image = after_the_race(&[0x10, 0x01, 0x02, 0x02]);
        let options = short();
        let h = find_alignment(&image, &options)
            .unwrap()
            .0
            .expect("a hazard");
        let by = By::Both;
        let event = Event::Jam;
        assert_eq!(h.one_sided, Some(OneSided { event, by }));
        assert_eq!((h.address, h.place.pc), (0x2002, 0x801E));
        let report = find(&image, &options).unwrap();
        let text = render("x", &report);
        assert!(
            text.contains("the CPU jammed in both runs, at different instructions"),
            "{text}"
        );
        assert!(to_json("x", &report).contains("\"run\": \"both\""));
    }

    /// What the frames after the last one asked for find, as `find_alignment`
    /// runs them, in two runs that did `ours` and `theirs`: a write per entry,
    /// as its level, frame and value.
    fn found_in_the_grace(
        limit: u64,
        ours: &[(usize, u64, u8)],
        theirs: &[(usize, u64, u8)],
    ) -> Option<Hazard> {
        let image = rom("clean");
        let run = || Run::new(console(&image, PowerOnRam::Zeroed).unwrap(), &[]);
        let effects = |writes: &[(usize, u64, u8)]| {
            let mut effects = Effects::default();
            for (i, &(level, frame, value)) in writes.iter().enumerate() {
                effects.writes[level].push_back(Effect {
                    place: Place {
                        pc: 0x8000,
                        frame,
                        cycle: frame * 100 + i as u64,
                    },
                    addr: 0x0010 + u16::try_from(level).unwrap(),
                    value,
                    reads: Vec::new(),
                    cut: false,
                });
            }
            effects
        };
        let (base, ours) = (run(), effects(ours));
        let mut aligned = Aligned {
            name: "another".to_owned(),
            run: run(),
            effects: effects(theirs),
            matched: [0; LEVELS],
            reads: Default::default(),
            closed: [false; LEVELS],
        };
        (limit + 1..=limit + GRACE + 1).find_map(|now| aligned.check(&base, &ours, now, limit))
    }

    /// A mismatch that is too late to judge must not keep the other streams
    /// from being looked at: nor one level another, nor a write that differs
    /// one that only one run made.
    #[test]
    fn a_late_mismatch_hides_nothing() {
        let late = |value: u8| (0..20).map(move |i| (0, 10 + u64::from(i), value + i));
        let with = |value: u8, more: &[(usize, u64, u8)]| {
            let mut all: Vec<_> = late(value).collect();
            all.extend(more);
            all
        };
        assert_eq!(found_in_the_grace(10, &with(1, &[]), &with(2, &[])), None);
        let address = |level: usize| 0x0010 + u16::try_from(level).unwrap();
        for level in 1..LEVELS {
            // An interrupt's write that differs, the last frame asked for.
            let (a, b) = (with(1, &[(level, 9, 5)]), with(2, &[(level, 9, 6)]));
            let h = found_in_the_grace(10, &a, &b).expect("a write differs");
            assert_eq!((h.address, h.place.frame), (address(level), 9));
            assert_eq!((h.value, h.other, h.one_sided), (5, 6, None));
            // One that only one of the runs made.
            let only = with(1, &[(level, 9, 5)]);
            let none = with(2, &[]);
            for (a, b, by) in [(&only, &none, By::Reference), (&none, &only, By::Other)] {
                let h = found_in_the_grace(10, a, b).expect("only one run made it");
                assert_eq!((h.address, h.place.frame), (address(level), 9));
                assert_eq!(h.one_sided.unwrap().by, by);
            }
        }
        // Of two in range, the earlier, whichever level or kind it is of.
        let (a, b) = ([(0, 9, 1), (1, 8, 5)], [(0, 9, 2), (1, 8, 6)]);
        let h = found_in_the_grace(10, &a, &b).unwrap();
        assert_eq!((h.address, h.place.frame), (0x0011, 8));
        let h = found_in_the_grace(10, &[(0, 9, 1), (1, 1, 5)], &[(0, 9, 2)]).unwrap();
        assert_eq!((h.address, h.place.frame), (0x0011, 1));
        // What only one run did is judged by the same limit.
        assert_eq!(found_in_the_grace(10, &[(1, 10, 5)], &[]), None);
        // A write in range is judged, also if the other run made its own later.
        assert!(found_in_the_grace(10, &[(0, 10, 1)], &[(0, 9, 2)]).is_some());
    }

    /// The frames run after the last one asked for are there to match what was
    /// done before it, not to be judged.
    #[test]
    fn what_happens_after_the_last_frame_is_not_reported() {
        let image = rom("alignment");
        let last = find(&image, &short()).unwrap().hazards[0]
            .shown
            .unwrap()
            .frame;
        let up_to = |frames| {
            let options = Options { frames, ..short() };
            find_alignment(&image, &options).unwrap().0.is_some()
        };
        assert!(up_to(last + 1));
        assert!(!up_to(last), "frame {last} was not asked for");
        // `Options` is public, so the frames after the last may not exist.
        assert!(up_to(u64::MAX));
    }

    /// A movie plays on the console it was recorded on, in every comparison.
    #[test]
    fn a_movies_hardware_options_are_applied() {
        let image = rom("clean");
        let mut recorded = console(&image, PowerOnRam::Zeroed).unwrap();
        recorded.set_extra_scanlines(10);
        recorded.set_four_score(true);
        let mut editor = crate::tastudio::TasEditor::new_from_power_on(&mut recorded, 1 << 20, 60);
        editor.set_input(4, FrameInput::default());
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("m.rnm");
        std::fs::write(&path, editor.to_movie(&recorded).serialize()).unwrap();
        let (inputs, hardware) = movie_input(&path, &image).unwrap();
        let opts = Options {
            inputs,
            hardware: Some(hardware.clone()),
            ..short()
        };
        let mut nes = opts.console(&image, PowerOnRam::Filled(0xFF)).unwrap();
        assert_eq!(nes.cpu_bus_peek(0x10), 0xFF, "the RAM is still the test's");
        for aligned in [false, true] {
            if aligned {
                nes.power_cycle_aligned(1, 1);
            }
            let now = HardwareOptions::capture(&nes);
            assert_eq!(hardware.differences(&now), ["power-on RAM"]);
        }
        assert_eq!(find(&image, &opts).unwrap().hazards, []);
    }

    /// The mirrors of work RAM are one byte, not two candidates.
    #[test]
    fn a_mirror_is_the_same_byte() {
        // LDA $0810, LDA $0010, JMP to itself.
        let code = [0xAD, 0x10, 0x08, 0xA5, 0x10, 0x4C, 0x05, 0x80];
        let pair = run_pair(
            &program(&code),
            &short(),
            Change::Ram(&[(0x0010, 0xFF)]),
            u64::MAX,
        );
        assert_eq!(pair.unwrap().touched.len(), 1);
    }

    /// A JAM is reported even when it is the last thing the run does.
    #[test]
    fn a_jam_on_the_last_step_is_reported() {
        let opts = Options {
            frames: 1,
            ..Options::default()
        };
        let jammed = find(&program(&[0x02]), &opts).unwrap().jammed;
        assert_eq!(jammed.map(|p| p.pc), Some(0x8000));
    }

    /// A `Run`'s frames are `run_frame`'s from the first, which at power-on
    /// executes nothing: otherwise a movie's input is one frame early.
    #[test]
    fn a_runs_frames_are_run_frames_frames() {
        let image = rom("clean");
        let mut whole = console(&image, PowerOnRam::Zeroed).unwrap();
        let mut stepped = Run::new(console(&image, PowerOnRam::Zeroed).unwrap(), &[]);
        whole.run_frame();
        assert!(stepped.advance());
        let first = stepped.step.place;
        assert_eq!((first.frame, first.cycle), (1, whole.cycle()));
        for frame in 2..5 {
            whole.run_frame();
            while stepped.frame < frame {
                assert!(stepped.advance());
            }
            assert_eq!(stepped.nes.cycle(), whole.cycle(), "frame {frame}");
        }
    }

    /// A step of the effect tests: an instruction at `$8000`, or an interrupt
    /// entry, leaving the stack pointer at `stack`.
    fn step(stack: u8, accesses: &[(bool, u16, u8)]) -> Step {
        Step {
            place: Place {
                pc: 0x8000,
                frame: 0,
                cycle: 0,
            },
            next: 0x8002,
            stack,
            kept: true,
            accesses: accesses
                .iter()
                .map(|&(write, addr, value)| AccessRec { write, addr, value })
                .collect(),
        }
    }

    fn entry(stack: u8) -> Step {
        let (pc, push) = ((false, 0x8000, 0xEA), (true, 0x0100, 0));
        step(stack, &[pc, pc, push, push, push])
    }

    /// An interrupt taken with the stack pointer near zero wraps it. The
    /// handler is still a handler, and returning from it abandons nothing.
    #[test]
    fn an_interrupt_may_wrap_the_stack_pointer() {
        let mut effects = Effects::default();
        effects.record(&entry(0xFE)); // taken at $01
        assert_eq!(effects.slot(), 1);
        effects.record(&step(0xFE, &[(false, 0x8000, 0xEA)]));
        assert_eq!(effects.slot(), 1);
        effects.record(&step(0x01, &[(false, 0x8000, 0x40)])); // RTI
        assert_eq!(effects.slot(), 0);
        effects.record(&entry(0xFE));
        effects.record(&step(0xFF, &[(false, 0x8000, 0x9A)])); // TXS
        assert_eq!(effects.writes[0].iter().filter(|e| e.cut).count(), 0);
        effects.record(&step(0x40, &[(false, 0x8000, 0x9A)]));
        assert_eq!(effects.slot(), 0, "a reset further down ends it");
    }

    /// How deep an interrupt found the stack is the interrupted program's, as
    /// its registers are.
    #[test]
    fn a_handler_that_saves_the_stack_pointer_is_not_a_hazard() {
        let mut effects = Effects::default();
        effects.record(&entry(0xF0));
        effects.record(&step(0xF0, &[(false, 0x8000, 0xBA)])); // TSX
        effects.record(&step(
            0xF0,
            &[
                (false, 0x8000, 0x86),
                (false, 0x8001, 0x15),
                (true, 0x15, 0xF0),
            ],
        )); // STX $15
        assert!(effects.writes.iter().all(VecDeque::is_empty));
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
                json_out: None,
                epoch: None,
            })
        };
        assert_eq!(run_on("clean.nes", &rom("clean")), EXIT_CLEAN);
        assert_eq!(run_on("ram.nes", &rom("uninit_ram")), EXIT_FOUND);
        assert_eq!(run_on("bad.nes", b"not a ROM"), EXIT_ERROR);
    }

    /// One analysis gives both reports, and a report that cannot be written is
    /// an error even when the ROM is clean.
    #[test]
    fn the_json_file_is_written_or_the_command_fails() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("report.json");
        let args = HazardArgs {
            rom: PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../../tests/roms/hazards/clean.nes"),
            frames: Some(5),
            seeds: 1,
            movie: None,
            json: false,
            json_out: Some(file.clone()),
            epoch: Some(rustynes_core::EMULATION_EPOCH),
        };
        assert_eq!(run(&args), EXIT_CLEAN);
        let doc: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        assert_eq!(doc["hazards"], serde_json::json!([]));
        assert_eq!(run(&args), EXIT_ERROR, "it exists now");
        let nowhere = HazardArgs {
            json_out: Some(dir.path().join("missing/report.json")),
            ..args.clone()
        };
        assert_eq!(run(&nowhere), EXIT_ERROR);
        let another = HazardArgs {
            json_out: None,
            epoch: Some(rustynes_core::EMULATION_EPOCH + 1),
            ..args
        };
        assert_eq!(run(&another), crate::rom_test::EXIT_EPOCH);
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
