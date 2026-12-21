<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
# The power-on hazard finder

> **Status:** implemented in v3.8.0 (`T-HOMEBREW-HAZARDS`, D33). This document
> is the spec of `rustynes hazards`; it changes in the same commit as
> `crates/rustynes-frontend/src/hazards.rs`. The check through the MiSTer RTL is
> designed here and deferred.

```text
rustynes hazards <ROM> [--frames N] [--seeds K] [--movie M.rnm] [--json]
                 [--json-out FILE] [--epoch N]
```

`--frames` defaults to 300 (five seconds) or, with `--movie`, the movie's
length; `--seeds` to 4.

An emulator starts every program from the same state. A console does not: its
RAM holds whatever it holds, and its clocks can lie in several positions against
each other. A program that leans on the emulator's state works there and fails
on some consoles, some of the time. This command runs a ROM from several
power-on states and reports, for each cause, whether the program depends on it
and, where it can, a read at fault: its address, its program counter, its frame
and its cycle. That read is not always the first one; what each cause's report
promises is in [What a report guarantees](#what-a-report-guarantees).

```text
game.nes: 300 frames
  uninitialised RAM: HAZARD
    $0345 read at PC $806F, frame 3, cycle 87777
    $00 in the reference run and $FF with RAM filled with $FF
    first showed at PC $8077, frame 3, cycle 87787
  CPU/PPU/APU clock alignment: no dependence found (7 compared)
  open bus: no dependence found (3 compared)
```

Exit codes: **0** no hazard, **4** at least one, **6** this build is another
emulation epoch than `--epoch` asks for, **1** an error (a file, the ROM, the
movie, a report that could not be written); 2 stays clap's usage error.
`--json-out` writes the JSON report beside the text one, to a file that must not
exist yet ([homebrew-ci.md](homebrew-ci.md#where-output-goes)).

**A clean report is not a certificate.** It says that these runs, for these
frames and this input, did not depend on these causes. Use `--movie` to reach
more of the program, and a console to be sure.

![Concept drawing of the hazard finder: one ROM and its input go to three causes checked at once on three threads (uninitialised RAM against a zeroed reference, open bus flipped to $FF, $55 and $AA, and the other PPU offsets and APU phases); reads that come to nothing are not reported; the report gives, per cause, a read at fault with its address, program counter, frame and cycle, or no dependence found.](images/hazards/hazard-finder-concept.svg)

How one report is formed:

```mermaid
%%{init: {"theme": "base", "themeVariables": {"background": "#F8F9FB", "primaryColor": "#EFEFF1", "primaryBorderColor": "#58575E", "primaryTextColor": "#24242B", "secondaryColor": "#F1EFF9", "secondaryBorderColor": "#5C547E", "tertiaryColor": "#FDF4DF", "tertiaryBorderColor": "#7E5D0F", "lineColor": "#8E8D98", "textColor": "#24242B", "edgeLabelBackground": "#F8F9FB", "clusterBkg": "#F8F9FB", "clusterBorder": "#58575E", "titleColor": "#24242B", "noteBkgColor": "#FDF4DF", "noteBorderColor": "#7E5D0F", "noteTextColor": "#24242B", "actorBkg": "#E6E4F0", "actorBorder": "#4F3C93", "actorTextColor": "#24242B", "actorLineColor": "#8E8D98", "signalColor": "#8E8D98", "signalTextColor": "#24242B", "labelBoxBkgColor": "#F1EFF9", "labelBoxBorderColor": "#5C547E", "labelTextColor": "#24242B", "loopTextColor": "#24242B", "activationBkgColor": "#F1EFF9", "activationBorderColor": "#5C547E", "labelBackgroundColor": "#F8F9FB", "stateLabelColor": "#24242B", "compositeBackground": "#F8F9FB", "compositeTitleBackground": "#EFEFF1", "altBackground": "#EFEFF1", "stateBkg": "#EFEFF1", "transitionColor": "#8E8D98", "transitionLabelColor": "#24242B"}, "flowchart": {"nodeSpacing": 40, "rankSpacing": 48, "padding": 12, "wrappingWidth": 400, "curve": "basis"}}}%%
flowchart TB
  ROM["ROM and Its Input<br/>(frames, or a movie)"]
  subgraph RAM["Uninitialised RAM (One Thread)"]
    direction TB
    R1["Reference Run:<br/>RAM Zeroed"] --- R2["Same run with RAM filled:<br/>$FF, then seeded noise<br/>(--seeds patterns in all,<br/>default 4)"]
    R2 --> R3["Runs part: narrow down<br/>to the bytes that matter"]
  end
  subgraph OB["Open Bus (One Thread)"]
    direction TB
    O1["Reference Run"] --- O2["Open-Bus Value Flipped:<br/>$FF, $55, $AA"]
    O2 --> O3["Runs part: flip only near<br/>the end to find the read"]
  end
  subgraph AL["Clock Alignment (Calling Thread)"]
    direction TB
    A1["Reference: PPU offset 0,<br/>APU phase 0"] --- A2["Every Other PPU Offset<br/>and APU Phase (7 on NTSC)"]
    A2 --> A3["Write Streams Compared<br/>Frame by Frame"]
  end
  ROM --> RAM & OB & AL
  RAM & OB & AL --> REP["Report per cause:<br/>HAZARD, with a read at fault:<br/>address, PC, frame, cycle;<br/>or no dependence found"]
  REP --> OUT["Text, JSON or both;<br/>exit code 0, 4, 6 or 1"]
  %% style: subject classes (docs/images/STYLE.md)
  classDef cpu fill:#E98592,stroke:#D7263D,stroke-width:1.5px,color:#471922
  classDef ppu fill:#89A5DE,stroke:#2D5FC4,stroke-width:1.5px,color:#1A2845
  classDef apu fill:#7DBC9A,stroke:#17874A,stroke-width:1.5px,color:#153226
  classDef cartridge fill:#F6C960,stroke:#55545E,stroke-width:1.5px,color:#24242B
  classDef bus fill:#BAB1E2,stroke:#5C547E,stroke-width:1.5px,color:#37344A
  classDef frontend fill:#A092D3,stroke:#4F3C93,stroke-width:1.5px,color:#231E39
  classDef service fill:#EFD495,stroke:#55545E,stroke-width:1.5px,color:#24242B
  classDef mister fill:#A3334A,stroke:#58131D,stroke-width:1.5px,color:#FFFFFF
  classDef refused fill:#FDEAE2,stroke:#8C3E1A,stroke-width:1.5px,color:#24242B,stroke-dasharray:6 3
  classDef neutral fill:#EFEFF1,stroke:#58575E,stroke-width:1.5px,color:#24242B
  classDef release fill:#F9BD82,stroke:#55545E,stroke-width:1.5px,color:#24242B
  style RAM fill:#F8F9FB,stroke:#58575E
  style OB fill:#F8F9FB,stroke:#58575E
  style AL fill:#F8F9FB,stroke:#58575E
```

The three causes run on three threads at once, each against its own reference run; a cause whose runs never part reports no dependence. The figure follows `crates/rustynes-frontend/src/hazards.rs` (`find`, `ram_patterns`, `OPEN_BUS_FLIPS`, `find_alignment`); "7 on NTSC" is four PPU clock offsets times two APU phases, less the reference.

## What a report guarantees

- **RAM and open bus: shown.** With the named read changed, and those tried with it, the runs part; without it they do not. Both were run.
- **Not that it is the first, or enough alone.** Two bytes may matter only together. Of one instruction's floating reads the first is named.
- **Otherwise it says *not located*,** with the place where the runs part, and names no address.
- **Alignment: the dependence is shown, the read is not.** It is the likeliest one.
- **Nothing about other frames, input or causes,** in a clean report or beside a hazard.

## What counts as a fault

Each cause is varied alone, against a reference run that is the emulator's
normal one.

### Uninitialised RAM

Work RAM (`$0000-$07FF`) is zero in the reference run. The others, `--seeds` of
them (4 by default), start with it filled with `$FF` and then with seeded noise.

Reading a byte nobody wrote is not a fault in itself. The 6502 makes dummy
reads: `STA $0200,X`, the instruction every clear loop is made of, reads each
byte before writing it. An interrupt handler may save such a byte and put it
back. **The fault is the byte that reaches something**: a branch, an address, or
a write to anything but RAM. A write to `$6000-$7FFF` is to RAM if the byte reads
back there; a board's register, or nothing at all, is not RAM.

Which byte it was is found by replaying with only the first so many of the
candidate bytes changed, in the order they were first read. The candidates are
every byte read before anything wrote it, all those of one instruction included
(an `RTI` reads three). The one reported is a byte with which the runs part, no
later than with all of them changed, and without which they do not. Both are run,
also when there is only one candidate. The read named is the last one of that
byte before the program wrote it. When bytes undo each other's effect there can be
more than one such byte, and this is not always the first.

With no fault, a read of unwritten RAM that came to nothing is mentioned in a
note (`harmless` in the JSON). It does not change the exit code.

An OAM DMA from a page with such bytes is a fault when one belongs to a sprite
that could be seen. The bytes of a sprite whose `Y` is `$EF` or more in both
runs, the usual way to switch a sprite off, are not. If the program wrote the
page itself, from a byte nobody had written, that byte is the one named. The page
may be in cartridge RAM at `$6000-$7FFF`. Where the cartridge drives nothing there
the copy is not looked at.

### Open bus

Where nothing drives a data line, the CPU reads what was left on it. Each of
three runs flips the undriven bits of every CPU read (by `$FF`, `$55` and `$AA`):

| Address | Undriven bits |
| --- | --- |
| `$2000`, `$2001`, `$2003`, `$2005`, `$2006` | all |
| `$2002` | 0-4 (none on a 2C05 PPU) |
| `$2007`, reading the palette | 6-7 (none on the Vs. System's RGB PPUs, which cannot read it) |
| `$4000-$4014`, `$4018-$401F` | all, unless the board drives them |
| `$4015` | 5 |
| `$4016`, `$4017` | 5-7 (none on a Vs. System) |
| cartridge space | what the mapper says it leaves undriven |

Again only a read whose bits reach something is a fault: part of every
controller read is undriven, and a correct program masks it. Which read it was
is found by starting the flip later and later. Starting at the instruction
reported, the runs part; starting just after it they do not. Both are run. What
is flipped is an instruction's reads together: if it makes two from open bus, the
first that counts is named.

### Clock alignment

The PPU divides the master clock by 4 (5 on PAL) and the CPU by 12 (16), so the
CPU's clock can start in 4 (5) positions against the PPU's (nesdev wiki, "PPU
frame timing"). Independently, the APU's get and put cycles can fall either way
round, which makes an OAM DMA take 513 or 514 cycles ("DMA"). Every combination
is compared with the emulator's: 7 others on NTSC.

Two alignments disagree about timing from the first frame, so these runs cannot
be compared instruction by instruction. What is compared is **what the program
writes, in order**, with the main program and each level of interrupt handler
followed apart. Waiting one loop longer for vblank, or being interrupted an
instruction later, changes neither. Writes that depend on timing in every
correct program are left out: pushes, a register saved by a handler before it
has loaded it, and a RAM byte stored again with the same value.

An interrupt level lasts while what its entry pushed is on the stack. Some
programs never return from a handler: they reset the stack pointer and go on as
the main program. What was interrupted is then abandoned, at a point that is a
matter of timing, so the writes one run got to and the other did not are
skipped. If the half-done work matters, it shows when it is read.

The read reported is the last one that returned something else before the two
programs' writes differed; or, when a program measures how long it waited, the
read it waited on, with how many times each run made it. When an interrupt fell
elsewhere in a loop, so that the latest reads are out of step, reads made equally
often are compared instead. This is **the likeliest
read, not a proven one**: what a register was computed from is not followed. If
no read explains the difference, the write is reported instead and marked so.

### Checked by hand

The rules were tried on 24 local cartridge dumps, and reports of each kind were
followed in an instruction trace of both runs (2026-12-19).

- **Uninitialised RAM (3 traced).** Changing only the named byte at power-on
  parts the runs at the same instruction; changing every other byte and not that
  one does not. One program sends a sprite buffer it has not filled yet to the
  PPU. The others branch on a byte they never wrote, one of them in the stack
  page.
- **Open bus (2 traced).** Flipping the bits of the named read alone parts the
  runs at the same instruction; flipping them in every later read does not. One
  program compares a whole controller byte with `$40`. The other tests two bits
  of `$5000`, where nothing answers.
- **Clock alignment (5 traced).** All five programs do depend on the alignment.
  Four mix a number in a loop that the NMI interrupts, so how often it ran, or
  where in a pass it was interrupted, decides the number. In the fifth,
  the NMI handler does not restore A, and it lands between an `AND` and the `STA`
  that stores the result.

The alignment traces found two faults in the rules, since fixed and tested: a
program that never returns from its handlers was reported for a write whose
order is only timing, and in one case the address named was not the read at
fault. The four random-number reports also show the limit of the tool: it finds
that a program depends on the alignment, not whether its author meant it to.

Doing nothing is compared too. Something one run did, a write, a CPU jam or a
handler that dropped what it interrupted, that the other still has not done
**8 frames** later is reported as done by one run only. The runs go on for that
long after the frames asked for, so that the last of those get the same chance.
A difference that both runs made in that time is not judged, and ends only its
own stream: the others are still followed. Of several found, the earliest is
reported. Two runs that never differ in a write, and neither
of which jams, are the same to this tool even if they end in different loops.

## JSON

`--json` prints one object. Addresses and program counters are strings
(`"$0345"`). `schema` rises when a field changes meaning; new fields may be
added without that. The version counts from the first release that has the
format, v3.8.0.

| Field | |
| --- | --- |
| `schema` | 1 |
| `rom`, `frames`, `emulation_epoch` | the path as given, frames per run, and the epoch the result was made under |
| `configurations_compared` | power-on states tried, by cause: `ram`, `alignment`, `open-bus` |
| `hazards` | the first of each cause, earliest first |
| `harmless` | a read of unwritten RAM that nothing came of, or null |
| `jammed` | where the CPU jammed, so nothing later was checked, or null |

Each hazard has `kind`, `named` (below), `address`, `read` (`pc`, `frame`,
`cycle`), `value` and `other_value` (the byte in the reference run and in the
other), `other_configuration`, `oam_dma`, `waited` (the two read counts, or null), `one_sided` (null, or the
`event`, `write`, `jam` or `restart`, that only one `run`, `reference` or `other`, did; `both` if they jammed at different instructions) and `shown`
(where the dependence first had an effect, or null if at the read itself).
Frames count from 0 and are the frames completed before the instruction.

`named` says what the report points at. What does not apply is null, and the text
report leaves it out too.

| `named` | | `address` | `read` | bytes | `shown` |
| --- | --- | --- | --- | --- | --- |
| `read` | the read at fault | read | yes | both | the effect, or null |
| `write` | no read explains it: the write that differed | written | null | both, or the one run's that made it | the write |
| `instruction` | no read explains it: a jam or a restart | null | null | null | the instruction |
| `nothing` | not located | null | null | null | where the runs part |

## Limits

- Cartridges only: no FDS disks and no NSF files.
- A movie is played under the hardware options it was recorded with, except the
  power-on RAM, which is what is varied.
- Not varied: cartridge RAM, CHR-RAM, OAM, the palette and the registers at
  power-on, and whether the PPU ignores writes while it warms up.
- A value that depends on the power-on state and only changes what is *drawn*
  later, such as a raster split a few dots off, is not a read and is not found.
- A DMA is judged as if sprites were on.
- A byte stored at `$6000-$7FFF` where the board has no RAM, or has it switched
  off, counts as having reached something, because a register there looks the
  same from outside.
- Interrupts nested more than three deep share one stream.
- An OAM DMA from where nothing answers copies what floats there; that is not
  reported as an open-bus hazard.
- `--frames` is at most 36,000 and `--seeds` at most 64.
- Time: about 22 consoles run for the length given, and two more for each step of
  locating a fault, of which there are usually under 20. Three hundred frames
  take seconds; a long movie with a fault near its end takes many minutes. The
  three causes are compared side by side on three threads; each comparison is
  deterministic alone, so this changes only how long it takes.

The finder steps its own consoles through hooks the running game never uses:
`Nes::power_cycle_aligned`, `set_open_bus_flip`, `undriven_read_bits`,
`drain_accesses` and `take_frame_complete`, all behind `debug-hooks`. None is
configuration: no movie, save-state or netplay session records them.

## The test ROMs

`tests/roms/hazards/` (CC0-1.0, rebuilt by `build.py`) holds two clean programs
and five that each plant one fault. `expected.txt`, written by the build from the
linker's labels, says which read of each is at fault. The clean ones are not
trivial. One never returns from its first NMI handlers. The other makes dummy
reads of unwritten RAM, saves an unwritten byte in its NMI handler, leaves bytes
of a hidden sprite unwritten, reads the controllers, and waits in a loop that
calls a subroutine and stores a byte.

## Through the MiSTer RTL: designed, deferred

The ticket also asks for a check that runs the ROM through the co-simulated
MiSTer core and reports divergence. It is not implemented
(`T-HOMEBREW-HAZARDS-RTL`): it needs the RTL and its Verilator testbench, which
are in the sibling repository, which is private. This repository has only the oracle's
half.

What exists: `nes_golden_export` (`crates/rustynes-cosim`) runs any ROM and
writes the emulator's bus trace, rolling checkpoints, frames and manifest. The
sibling's testbench runs the same ROM on the RTL and writes the same formats,
and `checkpoint_diff` finds the first cycle at which two of them part. No new
RTL is needed for a ROM whose mapper the core implements.

The design, for when the sibling can be used:

1. `nes_golden_export --rom game.nes --out gold --frames N --irq-trace CAP`, here.
   `CAP` is the number of CPU cycles traced and must cover the run; without it no
   checkpoints are written.
2. The sibling's testbench on the same image for the same `N`, writing to `dut`.
3. `checkpoint_diff` on the two; on a difference, the bus trace around the first
   differing checkpoint gives the program counter, the address and both bytes,
   in the report format above with a fourth kind, `rtl`.
4. A mapper the core does not implement is reported as *not checked*, never as
   clean.

Whatever it reports, it compares two models written from the same documents. It
can show that they disagree about a program. It cannot certify hardware, and no
hardware has run any MiSTer bitstream (ADR 0043).
