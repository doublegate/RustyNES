# Scheduler

**References:** `ref-docs/research-report.md` §Architecture options;
`ref-docs/nesdev-wiki-technical-report.md` §Emulator Architecture Guidance;
`docs/architecture.md` §Scheduling model; Nesdev
[DMA](https://www.nesdev.org/wiki/DMA),
[PPU frame timing](https://www.nesdev.org/wiki/PPU_frame_timing),
[Cycle reference chart](https://www.nesdev.org/wiki/Cycle_reference_chart) and
[APU Frame Counter](https://www.nesdev.org/wiki/APU_Frame_Counter). Decisions:
[ADR 0002](adr/0002-irq-timing-coordination.md) (interrupt timing),
[ADR 0029](adr/0029-one-clock-every-cycle-timebase.md) (one clock, every cycle a
bus access), [ADR 0042](adr/0042-v3-removes-the-v2-7-5-deprecations-and-the-dead-nmi-edge-detector.md)
(the removed bus-side NMI edge detector),
[ADR 0050](adr/0050-a-50-hz-console-runs-at-its-own-master-clock.md) (50 Hz
consoles) and [ADR 0033](adr/0033-cpu-2a03-revision-dma-frontier.md) (the DMA
die-revision frontier).

## Purpose

The scheduler advances the CPU, PPU, APU, the mappers' IRQ counters and the DMA
engine together, on one master clock, so that anything one chip does in the
middle of a CPU cycle is visible to the next access of another. It lives in
`crates/rustynes-core` (the bus and the `Nes` run loop) and in the CPU crate's
cycle halves (`Cpu::start_cycle` / `Cpu::end_cycle` in
`crates/rustynes-cpu/src/cpu.rs`).

This page describes the scheduler **as built**, from v2.0.0 "Timebase" to
v3.8.0. The dot-lockstep model it replaced is kept under [History](#history).

![Blueprint of the v3.8.0 scheduler: the clocks per region (NTSC 21.477272 MHz, CPU / 12 = 1.789773 MHz, PPU / 4 = 5.369318 MHz; PAL and Dendy 26.601712 MHz, CPU / 16 or / 15, PPU / 5), one NTSC CPU cycle of 12 master clocks with a PPU dot every 4, a read at 5 and a write at 7, the eight steps of a cycle from start_cycle to the interrupt sample, and a frame of 341 dots by 262 lines (NTSC) or 312 (PAL, Dendy) with the vblank, pre-render and odd-frame-skip rules](images/scheduler/scheduler-blueprint.png)

*Blueprint drawn as SVG by the agy CLI from a fact sheet written from the code
(`images/scheduler/src/`), every label checked against it.*

## Contents

- [The master clock](#the-master-clock)
- [One CPU cycle](#one-cpu-cycle)
- [The bus](#the-bus)
- [The DMA engine](#the-dma-engine)
- [A frame](#a-frame)
- [Power-on and reset](#power-on-and-reset)
- [Region cadence](#region-cadence)
- [CPU-multiplier overclock](#cpu-multiplier-overclock-v310-t-cpu-overclock)
- [Where mapper IRQs are clocked](#where-mapper-irqs-are-clocked)
- [Frame complete and audio drain](#frame-complete-and-audio-drain)
- [Determinism](#determinism)
- [Performance targets](#performance-targets)
- [Open questions](#open-questions)
- [History](#history)

## The master clock

There is one clock. `Cpu::master_clock` counts master-clock ticks; the bus keeps
the PPU's position on the same scale in `SystemBus::ppu_clock`. Each region has
two dividers, cached on the bus (`cpu_div_cached` and `ppu_div_cached`): master
clocks per CPU cycle and master clocks per PPU dot.

```mermaid
%%{init: {"theme": "base", "themeVariables": {"background": "#F8F9FB", "primaryColor": "#EFEFF1", "primaryBorderColor": "#58575E", "primaryTextColor": "#24242B", "secondaryColor": "#F1EFF9", "secondaryBorderColor": "#5C547E", "tertiaryColor": "#FDF4DF", "tertiaryBorderColor": "#7E5D0F", "lineColor": "#8E8D98", "textColor": "#24242B", "edgeLabelBackground": "#F8F9FB", "clusterBkg": "#F8F9FB", "clusterBorder": "#58575E", "titleColor": "#24242B", "noteBkgColor": "#FDF4DF", "noteBorderColor": "#7E5D0F", "noteTextColor": "#24242B", "actorBkg": "#E6E4F0", "actorBorder": "#4F3C93", "actorTextColor": "#24242B", "actorLineColor": "#8E8D98", "signalColor": "#8E8D98", "signalTextColor": "#24242B", "labelBoxBkgColor": "#F1EFF9", "labelBoxBorderColor": "#5C547E", "labelTextColor": "#24242B", "loopTextColor": "#24242B", "activationBkgColor": "#F1EFF9", "activationBorderColor": "#5C547E", "labelBackgroundColor": "#F8F9FB", "stateLabelColor": "#24242B", "compositeBackground": "#F8F9FB", "compositeTitleBackground": "#EFEFF1", "altBackground": "#EFEFF1", "stateBkg": "#EFEFF1", "transitionColor": "#8E8D98", "transitionLabelColor": "#24242B"}, "flowchart": {"nodeSpacing": 40, "rankSpacing": 48, "padding": 12, "wrappingWidth": 220, "curve": "basis"}}}%%
flowchart TB
  subgraph Dendy["Dendy: 26.601712 MHz"]
    direction LR
    MD["Master Clock"] -- "/ 15" --> CD["CPU 1.773447 MHz"]
    MD -- "/ 5" --> PD["PPU 5.320342 MHz<br/>3 dots per CPU cycle"]
  end
  subgraph PAL["PAL: 26.601712 MHz"]
    direction LR
    MP["Master Clock"] -- "/ 16" --> CP["CPU 1.662607 MHz"]
    MP -- "/ 5" --> PP["PPU 5.320342 MHz<br/>3.2 dots per CPU cycle"]
  end
  subgraph NTSC["NTSC: 21.477272 MHz"]
    direction LR
    MN["Master Clock"] -- "/ 12" --> CN["CPU 1.789773 MHz"]
    MN -- "/ 4" --> PN["PPU 5.369318 MHz<br/>3 dots per CPU cycle"]
  end
  NTSC ~~~ PAL ~~~ Dendy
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
  class MD,MP,MN bus
  class CD,CP,CN cpu
  class PD,PP,PN ppu
```

The CPU divider in use is `SystemBus::cpu_divider` (the stock divider, or the
overclocked cycle length, below). Because PAL's ratio is 3.2, no fixed
"dots per cycle" counter can model it; the master clock does, exactly.

## One CPU cycle

Every CPU cycle is a real bus access (a read or a write; there are no busless
filler cycles), and each is split in two around the access:

1. `Cpu::start_cycle` adds the **pre** part of the divider to `master_clock`,
   catches the PPU up to `master_clock - PPU_OFFSET` (`Bus::run_ppu_to`, with
   `PPU_OFFSET = 1`), and runs the bus's per-cycle work (`SystemBus::cpu_clock`:
   the controller strobe commit, the cycle counter, the PPU's and the mapper's
   per-cycle hooks, the APU). Then the access happens, against a PPU that is
   exactly where the console's would be.
2. `Cpu::end_cycle` adds the **post** part, catches the PPU up again (the
   *double catch-up*), ticks the DMC's byte timer, and samples the interrupt
   lines (the CPU reads `nmi_level()` and `irq_level()` and edge-detects /NMI
   itself).

The split differs for reads and writes (`read_split` and `write_split`):

| Region (divider) | Read: pre / post | Write: pre / post |
| --- | --- | --- |
| NTSC (12) | 5 / 7 | 7 / 5 |
| PAL (16) | 7 / 9 | 9 / 7 |
| Dendy (15) | 6 / 9 | 8 / 7 |

(`pre = div / 2 - 1` for a read and `div / 2 + 1` for a write, integer division.)
The code's comments compare this split and `PPU_OFFSET` with Mesen2's
(`_ppuOffset`); what of the CPU core derives from Mesen2 is recorded in
`docs/originality-and-provenance.md` §1. A write therefore commits two master
clocks later than a read. A 6502 commits a
write at phi2, the last third of the cycle; the model commits it at 1.5 dots
(NTSC). That is a known, measured divergence kept on purpose: the documented
compensations in the PPU depend on it, and moving it lost AccuracyCoin tests
(`write_split`'s comment in `cpu.rs` records the numbers).

```mermaid
%%{init: {"theme": "base", "themeVariables": {"background": "#F8F9FB", "primaryColor": "#EFEFF1", "primaryBorderColor": "#58575E", "primaryTextColor": "#24242B", "secondaryColor": "#F1EFF9", "secondaryBorderColor": "#5C547E", "tertiaryColor": "#FDF4DF", "tertiaryBorderColor": "#7E5D0F", "lineColor": "#8E8D98", "textColor": "#24242B", "edgeLabelBackground": "#F8F9FB", "clusterBkg": "#F8F9FB", "clusterBorder": "#58575E", "titleColor": "#24242B", "noteBkgColor": "#FDF4DF", "noteBorderColor": "#7E5D0F", "noteTextColor": "#24242B", "actorBkg": "#E6E4F0", "actorBorder": "#4F3C93", "actorTextColor": "#24242B", "actorLineColor": "#8E8D98", "signalColor": "#8E8D98", "signalTextColor": "#24242B", "labelBoxBkgColor": "#F1EFF9", "labelBoxBorderColor": "#5C547E", "labelTextColor": "#24242B", "loopTextColor": "#24242B", "activationBkgColor": "#F1EFF9", "activationBorderColor": "#5C547E", "labelBackgroundColor": "#F8F9FB", "stateLabelColor": "#24242B", "compositeBackground": "#F8F9FB", "compositeTitleBackground": "#EFEFF1", "altBackground": "#EFEFF1", "stateBkg": "#EFEFF1", "transitionColor": "#8E8D98", "transitionLabelColor": "#24242B"}}}%%
sequenceDiagram
  participant CPU as Cpu (master_clock)
  participant BUS as SystemBus
  participant PPU as Ppu
  %% style: PAPER behind the messages (docs/images/STYLE.md)
  rect rgb(248, 249, 251)
    Note over CPU: Read cycle (NTSC)<br/>master_clock += 5 (pre)
    CPU->>BUS: run_ppu_to(master_clock - 1)
    BUS->>PPU: tick whole dots up to the target
    CPU->>BUS: cpu_clock: cycle counter, hooks, APU
    CPU->>BUS: read the address
    Note over CPU: master_clock += 7 (post)
    CPU->>BUS: run_ppu_to(master_clock - 1)
    BUS->>PPU: tick whole dots up to the target
    Note over CPU: DMC byte timer,<br/>sample /NMI and IRQ
    Note over CPU: Write cycle (NTSC)<br/>master_clock += 7 (pre)
    CPU->>BUS: run_ppu_to(master_clock - 1), cpu_clock
    CPU->>BUS: write the address
    Note over CPU: master_clock += 5 (post)
    CPU->>BUS: run_ppu_to(master_clock - 1)
    Note over CPU: DMC byte timer,<br/>sample /NMI and IRQ
  %% style: PAPER behind the messages (docs/images/STYLE.md)
  end
```

<picture><source media="(prefers-color-scheme: dark)" srcset="images/scheduler/cycle-timing-dark.svg"><img src="images/scheduler/cycle-timing-light.svg" alt="Timing diagram, NTSC and PAL side by side: one read cycle and one write cycle each, the master-clock ticks, the CPU cycle and its access point (NTSC read at 5 and write at 7 of 12 master clocks; PAL read at 7 and write at 9 of 16), the PPU dots (every 4 master clocks on NTSC, every 5 on PAL) and the two catch-up targets one master clock before each half&#x27;s end"></picture>

**One counter.** `SystemBus::cycle` is the only CPU-cycle counter.
`Cpu::cycles` is assigned from it in `start_cycle` (`bus.cycle_count()`), and the
APU is handed it (or, overclocked, the stock-rate `apu_cycle`); nothing counts
cycles on its own.

## The bus

The bus (`SystemBus`) owns the PPU, the APU, the mapper (with the cartridge),
the 2 KiB work RAM, the controllers and the open-bus latch. The CPU borrows it
for each instruction (`Cpu::step(&mut bus)`, generic over `rustynes_cpu::Bus`).
The PPU gets its own bus trait for what it needs:

- `PpuBus`: `ppu_read` / `ppu_read_sprite` / `ppu_write` and the nametable
  accessors (delegated to the mapper, which owns CIRAM mapping; the bus adds
  the second 2 KiB for four-screen boards); the mapper notifications
  `notify_a12`, `notify_scanline_start` and `notify_vblank` (mapper IRQs).
- The APU has no bus trait. The bus drives the DMC sample fetch itself: it polls
  `Apu::dmc_dma_pending` / `dmc_dma_addr`, performs the read inside the CPU's
  unified DMA, and returns the byte with `Apu::complete_dmc_dma`. The APU's IRQ
  line is read through `bus.irq_level()`. (An `ApuBus` trait existed,
  unimplemented, until v2.9.8 removed it with ADR 0042; until v2.7.5 this section
  described it as live, core audit §4.3.)
- The /NMI line is a level too: the CPU reads `bus.nmi_level()` every cycle and
  edge-detects it itself. v2.9.8 removed the bus-side edge detector
  (`sample_nmi_edge`, run on every PPU dot in `run_ppu_to`) and the `poll_nmi` /
  `poll_irq` family it fed (ADR 0042); none had a caller after v2.0.0.

The mapper sees both buses through separate trait methods (`cpu_read/write`,
`ppu_read/write`).

## The DMA engine

DMA is one per-cycle engine, `SystemBus::unified_dma_cycle_impl` in
`crates/rustynes-core/src/bus.rs`, a direct port of TriCNES's `_6502` DMA
dispatch table (attributed in `docs/originality-and-provenance.md` §1). Every DMA
cycle is a first-class CPU cycle (`start_cycle` / `end_cycle`), so the PPU, APU
and mappers see it like any other. v2.0.0 collapsed the three earlier drivers
(standalone OAM, standalone DMC, and the DMC-during-OAM overlap) into it.

The rules (`ref-docs/research-report.md` §DMA, Nesdev *DMA*):

- DMA can halt the CPU only on a read cycle. A load DMA that a write refuses
  enters on the next read, whichever half it is (four cycles after one refusing
  write; `docs/apu-2a03.md`, v3.1.0).
- DMC DMA has precedence over OAM DMA, and steals cycles from it.
- OAM DMA: 1 halt + (0 or 1 alignment) + 256 get/put pairs = 513 or 514 cycles.
- DMC DMA: 1 halt + 1 dummy + (0 or 1 alignment) + 1 read = 3 or 4 cycles.
- The spans are **emergent** from one get/put parity label
  (`get = !apu.put_cycle()`), not from a counter of owed cycles.

Load and reload DMC DMA are not interchangeable. A load DMA is scheduled after a
`$4015` enable write and a reload DMA when the DMC sample buffer empties; they
start on different get/put phases before the halt delay is considered. The
engine keeps the distinction to the bus, because repeated halted reads of `$2007`,
`$4015`, `$4016` and `$4017` are observable.

An OAM DMA (`$4014`), with a DMC fetch landing in it:

```mermaid
%%{init: {"theme": "base", "themeVariables": {"background": "#F8F9FB", "primaryColor": "#EFEFF1", "primaryBorderColor": "#58575E", "primaryTextColor": "#24242B", "secondaryColor": "#F1EFF9", "secondaryBorderColor": "#5C547E", "tertiaryColor": "#FDF4DF", "tertiaryBorderColor": "#7E5D0F", "lineColor": "#8E8D98", "textColor": "#24242B", "edgeLabelBackground": "#F8F9FB", "clusterBkg": "#F8F9FB", "clusterBorder": "#58575E", "titleColor": "#24242B", "noteBkgColor": "#FDF4DF", "noteBorderColor": "#7E5D0F", "noteTextColor": "#24242B", "actorBkg": "#E6E4F0", "actorBorder": "#4F3C93", "actorTextColor": "#24242B", "actorLineColor": "#8E8D98", "signalColor": "#8E8D98", "signalTextColor": "#24242B", "labelBoxBkgColor": "#F1EFF9", "labelBoxBorderColor": "#5C547E", "labelTextColor": "#24242B", "loopTextColor": "#24242B", "activationBkgColor": "#F1EFF9", "activationBorderColor": "#5C547E", "labelBackgroundColor": "#F8F9FB", "stateLabelColor": "#24242B", "compositeBackground": "#F8F9FB", "compositeTitleBackground": "#EFEFF1", "altBackground": "#EFEFF1", "stateBkg": "#EFEFF1", "transitionColor": "#8E8D98", "transitionLabelColor": "#24242B"}}}%%
stateDiagram-v2
  [*] --> Halt: $4014, on a read cycle
  Halt --> Align: wrong get/put phase
  Halt --> Get: phase right
  Align --> Get
  Get --> Put
  Put --> Get: fewer than 256 bytes
  Put --> [*]: 256 bytes copied
  Get --> DmcSteal: a DMC fetch lands
  DmcSteal --> Get: OAM resumes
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
  class DmcSteal apu
```

A DMC fetch on its own, and the two reload cases after an implicit stop:

```mermaid
%%{init: {"theme": "base", "themeVariables": {"background": "#F8F9FB", "primaryColor": "#EFEFF1", "primaryBorderColor": "#58575E", "primaryTextColor": "#24242B", "secondaryColor": "#F1EFF9", "secondaryBorderColor": "#5C547E", "tertiaryColor": "#FDF4DF", "tertiaryBorderColor": "#7E5D0F", "lineColor": "#8E8D98", "textColor": "#24242B", "edgeLabelBackground": "#F8F9FB", "clusterBkg": "#F8F9FB", "clusterBorder": "#58575E", "titleColor": "#24242B", "noteBkgColor": "#FDF4DF", "noteBorderColor": "#7E5D0F", "noteTextColor": "#24242B", "actorBkg": "#E6E4F0", "actorBorder": "#4F3C93", "actorTextColor": "#24242B", "actorLineColor": "#8E8D98", "signalColor": "#8E8D98", "signalTextColor": "#24242B", "labelBoxBkgColor": "#F1EFF9", "labelBoxBorderColor": "#5C547E", "labelTextColor": "#24242B", "loopTextColor": "#24242B", "activationBkgColor": "#F1EFF9", "activationBorderColor": "#5C547E", "labelBackgroundColor": "#F8F9FB", "stateLabelColor": "#24242B", "compositeBackground": "#F8F9FB", "compositeTitleBackground": "#EFEFF1", "altBackground": "#EFEFF1", "stateBkg": "#EFEFF1", "transitionColor": "#8E8D98", "transitionLabelColor": "#24242B"}}}%%
stateDiagram-v2
  [*] --> Halt: DMC request, on a read cycle
  Halt --> Dummy
  Dummy --> Align: wrong phase
  Dummy --> Read: phase right
  Align --> Read
  Read --> [*]: byte to the DMC
  [*] --> Abort: stop 2-3 cycles before the reload's halt
  Abort --> [*]: one halted cycle
  [*] --> Reload: stop 1 cycle before, option on
  Reload --> Halt: a whole reload DMA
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
```

The committed oracle floor for this engine (the five `dmc_dma_during_read4`
ROMs, both `sprdma_and_dmc_dma` variants, and `dma_timing_pin`: AccuracyCoin's
`CheckDMATiming` reload span of 4 and the `$50-$5F` DMC-during-OAM landing sweep)
is green.

### Unexpected DMA (2A03 die revision, the documented frontier)

Nesdev [DMA](https://www.nesdev.org/wiki/DMA) notes that when a DMC-DMA halt
coincides with an OAM-DMA halt (the "double-halt" overlap) some 2A03 silicon
inserts an **extra** re-read of the parked 6502 address bus, and this differs by
mask revision (RP2A03G vs RP2A03H). RustyNES exposes this as the additive
`Cpu2A03Revision { Rp2A03G (default), Rp2A03H }` config
(`Nes::set_cpu_2a03_revision`), gating the halted-DMC parked-address re-read that
fires inside an OAM-owned read cycle during a DMC+OAM overlap. `Rp2A03G` performs
it (the byte-identical default); `Rp2A03H` omits it.

This is an **unclosed, honestly documented frontier** (ADR 0033): no public
reference emulator branches DMA behavior on 2A03 die stepping and no test ROM
captures it, and on this engine the gate, while at its mechanism-correct
location, is behaviorally inert, because the parked address during a DMC+OAM
overlap is always the post-`$4014` instruction fetch (OAM drains on the next
opcode read), never a `$2002`/`$2007`/`$4015`/`$4016`/`$4017` register. So
`Rp2A03H` is byte-identical to `Rp2A03G` on every oracle. The knob is a config
re-applied on load, **not** part of the save-state (determinism is preserved for
a fixed revision). See ADR 0033 and the `cpu_2a03_revision` test suite.

### Unexpected reload DMA (RP2A03H and late RP2A03G, v3.8.0, ACC-10)

A different bug, with a documented timeline (Nesdev *DMA*, "Bugs"). A
non-looping one-byte sample that starts with the sample buffer empty ends the
moment its only byte is fetched (an *implicit stop*). Whether a reload DMA
follows depends on when the DMC's output cycle ends and empties the buffer:

| Playback ends, relative to the reload's halt attempt | What happens |
| --- | --- |
| 2 or 3 CPU cycles before | The reload halts the CPU for one cycle and is aborted. Every 2A03; always modelled |
| 1 CPU cycle before | RP2A03H, and RP2A03G from some time in 1990: a whole reload DMA runs from the same address, and the byte plays twice. Earlier chips: nothing |

`Nes::set_dmc_unexpected_reload` adds the second row. It is off by default, and
then the core is byte-identical to one without it. It is separate from
`Cpu2A03Revision`, because "RP2A03G" names chips from both sides of the change.
`Apu::dmc_tick_end` arms the reload at the consume edge that falls in the load's
own get cycle, so it halts on the next put and takes the usual four cycles.

AccuracyCoin's *Implicit DMA Abort* test covers both chips: it accepts two sets
of answers and reports which it saw, code 2 for a "pre-1990 CPU" and code 1 for a
"post-1990 CPU". The default core gives the first, and the option the second; no
other result moves. Its third part adds something the wiki does not say: a
*looping* one-byte sample in that position also has its reload at once on the
later chips, where the earlier ones wait a whole output cycle. The option does
both. That a longer sample does the same is an inference (BestEffort).

The page leaves two things open, so the option acts on NTSC consoles only: it says
it is not known whether the 2A07 has either bug, and that UA6527P clones have both
one APU cycle earlier. It also does not say whether the second fetch raises a
second DMC IRQ; here it does not (BestEffort). The flag is already set by the
first fetch, one DMA earlier, so a program cannot tell.

The page's three example timelines, the explicit and implicit aborts included, are
tests over every alignment of an output cycle (`dmc_stop_bug_tests` in
`crates/rustynes-core/src/nes.rs`).

## A frame

A frame is 341 dots per line. NTSC has 262 lines (pre-render line 261, vblank set
on line 241); PAL and Dendy have 312 (pre-render line 311; vblank on line 241 on
PAL and 291 on Dendy) (`PpuRegion::prerender_line`).

```mermaid
%%{init: {"theme": "base", "themeVariables": {"background": "#F8F9FB", "primaryColor": "#EFEFF1", "primaryBorderColor": "#58575E", "primaryTextColor": "#24242B", "secondaryColor": "#F1EFF9", "secondaryBorderColor": "#5C547E", "tertiaryColor": "#FDF4DF", "tertiaryBorderColor": "#7E5D0F", "lineColor": "#8E8D98", "textColor": "#24242B", "edgeLabelBackground": "#F8F9FB", "clusterBkg": "#F8F9FB", "clusterBorder": "#58575E", "titleColor": "#24242B", "noteBkgColor": "#FDF4DF", "noteBorderColor": "#7E5D0F", "noteTextColor": "#24242B", "actorBkg": "#E6E4F0", "actorBorder": "#4F3C93", "actorTextColor": "#24242B", "actorLineColor": "#8E8D98", "signalColor": "#8E8D98", "signalTextColor": "#24242B", "labelBoxBkgColor": "#F1EFF9", "labelBoxBorderColor": "#5C547E", "labelTextColor": "#24242B", "loopTextColor": "#24242B", "activationBkgColor": "#F1EFF9", "activationBorderColor": "#5C547E", "labelBackgroundColor": "#F8F9FB", "stateLabelColor": "#24242B", "compositeBackground": "#F8F9FB", "compositeTitleBackground": "#EFEFF1", "altBackground": "#EFEFF1", "stateBkg": "#EFEFF1", "transitionColor": "#8E8D98", "transitionLabelColor": "#24242B"}, "flowchart": {"nodeSpacing": 40, "rankSpacing": 48, "padding": 12, "wrappingWidth": 420, "curve": "basis"}}}%%
flowchart TB
  PR["Pre-Render Line (261 NTSC, 311 PAL/Dendy)"] --> V["Visible Lines 0 to 239"]
  V --> PO["Post-Render Line 240"]
  PO --> VB["Vblank set: line 241 (291 on Dendy), dot 1;<br/>NMI if enabled"]
  VB --> PR
  PR -. "NTSC, 2C02, rendering on, odd frame:<br/>dot 339 jumps to the next frame" .-> V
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
```

- **The NTSC odd-frame skip.** On an NTSC 2C02 with rendering on, every odd frame
  leaves out the last dot of the pre-render line (dot 339 goes straight to the
  next frame). PAL and Dendy never skip, and neither do the RGB PPUs of the Vs.
  System and PlayChoice-10 (`PpuPalette::skips_odd_frame_dot`). The rendering
  check is delayed to phi2 (`skip_gate_mask`), which `10-even_odd_timing` needs.
- **The parity at power-on** (v3.8.0, `T-PPU-POWER-ON-PARITY`). The even/odd
  toggle (`Ppu::odd_frame`) flips at every frame end whether or not rendering is
  on, and is separate from the frame count. The first whole frame after power-on
  is an even one (frame number 1), so the frames shortened are the second,
  fourth and sixth, as on the console; until v3.8.0 they were the first, third
  and fifth.

<picture><source media="(prefers-color-scheme: dark)" srcset="images/scheduler/frame-length-dark.svg"><img src="images/scheduler/frame-length-light.svg" alt="Bar chart of a frame&#x27;s length in master clocks per region and parity: NTSC even 357,368 and odd (rendering on) 357,364; PAL 531,960; Dendy 531,960; with the CPU cycles per frame for each"></picture>

## Power-on and reset

- **Power-on** (`Nes::power_cycle`). `Cpu::master_clock` and
  `SystemBus::ppu_clock` both start from 0, so the CPU/PPU alignment is the same
  at every power-on; a power-on seed fills RAM only. The CPU's reset sequence
  first advances `master_clock` by one divider, then runs 8 clocked cycles (6
  internal, 2 vector reads; `Cpu::reset`), with the PPU, APU and mappers clocked
  through them like any other cycle. The other alignments a console can take are
  reachable only through `Nes::power_cycle_aligned`, which the hazard finder uses
  (`docs/hazards.md`); they are not configuration and no recording carries them.
- **The Reset button** (`Nes::reset`, per console since v3.8.0). The CPU runs its
  clocked 8-cycle reset; the APU's frame counter re-writes its last `$4017` mode
  two cycles into it (`docs/apu-2a03.md`, "Reset behavior"). On the front-loading
  NES (`ConsoleModel::Nes`) the PPU is reset with the CPU: its clock restarts
  from the CPU's (`SystemBus::restart_ppu_clock`), which puts the two back in the
  power-on alignment, the picture and the even/odd toggle start over, and the
  frame end the reset crossed is dropped so the next `run_frame` runs a whole
  frame. On the Famicom (`ConsoleModel::Famicom`) the PPU runs on and keeps its
  alignment (`docs/ppu-2c02.md`, "Power-up and reset state").

## Region cadence

NTSC and Dendy run 3 PPU dots per CPU cycle; PAL runs 3.2, which the master clock
expresses exactly (16 and 5). A 50 Hz console runs at its own master clock
(ADR 0050). APU frame-counter tables also differ by region; do not scale NTSC
cycle counts for PAL.

## CPU-multiplier overclock (v3.1.0, `T-CPU-OVERCLOCK`)

`Nes::set_cpu_overclock(k)`, `k` in `1..=4` (`MAX_CPU_OVERCLOCK`), divides the
region's master-clock CPU divider exactly: NTSC 12 becomes 6, 4 or 3 per cycle;
PAL 16 and Dendy 15 alternate cycle lengths so that every `k` cycles take exactly
one stock cycle (PAL `x3`: 5, 5, 6; Dendy `x4`: 3, 4, 4, 4; see below). The PPU's
divider is untouched, so the CPU gets exactly `k` times the cycles per frame on
every region. The shortest cycle, 3, still leaves both the read split `(0, 3)` and
the write split `(2, 1)` valid.

Everything that measures console time stays at the stock rate: the APU (and with
it the DMC), the mappers' `notify_cpu_cycle` IRQ counters, and the PPU's open-bus
decay and post-reset timers. Every `k` CPU cycles make exactly one stock cycle:
the bus counts `overclock_phase` through `0..k`, CPU cycle `i` of the group lasts
`((i+1)*div)/k - (i*div)/k` master clocks (the lengths sum to the stock divider
`div`), and a **stock step** (those devices advance once) runs on the last cycle
of each group. The cycle length changes only at a cycle's end, because the CPU
reads the divider once for each half of a cycle. Until the v3.1.0 review the
length was `div / k` rounded down, exact on NTSC and not elsewhere (PAL `x3` ran
3.2x, Dendy `x4` 5x). The APU is handed its own counter (`apu_cycle`) instead of
the CPU's, so its put/get phase advances once per stock step. DMA follows that
phase, so a DMA takes about `k` times as many CPU cycles and the same real time.

At `k = 1` the branch is never taken: every cycle is a stock step and the APU gets
the CPU counter, so the output is byte-identical (the epoch fingerprint gate's
whole panel runs at `k = 1`). The phase and `apu_cycle` are in the BUS save-state
section (version 3), because run-ahead restores mid-run; the multiplier is
configuration, carried by `HardwareOptions` in movies and the netplay
`config_digest`. `run_frame`'s cycle budget scales by `k`. Not hardware behaviour:
no console runs its CPU faster than its APU.
Tests: `crates/rustynes-test-harness/tests/cpu_overclock.rs`.

## Where mapper IRQs are clocked

Mapper IRQ logic lives in the mapper; the scheduler only delivers the clocks
(every hook is a default no-op on `Mapper`, `docs/mappers.md`):

| Hook | Called from | Used by (examples) |
| --- | --- | --- |
| `notify_cpu_cycle` | `SystemBus::cpu_clock`, once per stock CPU cycle (M2), only for mappers that ask (`mapper_caps.cpu_cycle_hook`) | VRC IRQ prescalers, FME-7, FDS, the cycle-counting boards |
| `notify_a12` | the PPU's pattern fetches, through `PpuBusAdapter`, at the dot of the fetch | MMC3 and its clones (the A12 edge counter) |
| `notify_scanline_start` | the PPU at dot 0 of every visible line and the pre-render line | the MMC5's scanline IRQ |
| `notify_vblank` | the PPU at the vblank-set dot of every frame, even when a `$2002` read suppresses the flag | the MMC5's fetch window |

The IRQ line itself is a level the CPU samples in `end_cycle`.

## Frame complete and audio drain

The PPU latches `frame_complete` when the pre-render line wraps to line 0 (or,
on a skipped odd frame, at dot 339 of that line), that is, at the end of a whole
frame, not at the start of vblank. `Nes::run_frame` runs CPU instructions until
it takes that latch (`SystemBus::take_frame_complete`), with a cap of 150,000 CPU
cycles (times the overclock) so a program that never lets a frame end still
returns; a CPU JAM also ends it early. The host consumes the framebuffer then.

The APU writes band-limited samples into its buffer as it runs. The host drains
them once per frame with `Nes::drain_audio` (or `drain_audio_into` for a
caller-owned buffer) and hands them to its audio output; on desktop that is a
lock-free ring buffer read by the audio callback on its own thread.

## Determinism

The scheduler is fully deterministic given:

- the CPU/PPU clock alignment (the same at every power-on, and restored by the
  Reset button on the NES model);
- the initial WRAM pattern (a seeded fill, zero by default);
- the sequence of controller inputs;
- the initial DMA get/put phase;
- the region timing profile, the hardware options (console model, chip
  revisions, the overclock) and the reset/power-up mode.

So save/load round-trips and a replayed input sequence give a bit-identical
framebuffer and audio. Movies, regression tests, netplay rollback, run-ahead,
ghost racing and the MiSTer goldens depend on it. Nothing in the scheduler reads
the wall clock, an OS random source or thread timing; netplay's rate control and
run-ahead live in the frontend.

## Performance targets

> These are the original **design-phase aspirations**, not gates. The frame-cost
> figure was not met and is knowingly accepted: the implemented cycle-accurate
> core measures **~3.95 ms** (nestest) on the shipped fast dot path, ~23% of the
> 16.639 ms NTSC budget, and **~2.65 ms** on flowing palette, a rendering-disabled
> control whose fast-path variant never enters that path (its guard bails) (the
> v2.7.0 core, 2026-09-23; v2.9.7's A12 change added about 1.9% on nestest). See
> `docs/performance.md` for the current figures, the exact-path pair, and why the
> main optimization levers were measured and rejected.

- Frame cost (single-thread, headless core, no frontend, no present): ≤ 2 ms on a
  2018-era laptop x86_64 (Skylake-era), **aspirational; ~3.95 ms measured and
  accepted** (`nes_run_frame_nestest_fast`, the shipped fast dot path, which
  renders; the render-light `flowing_palette` workload measures ~2.65 ms).
- Frame cost including wgpu present + cpal callback: ≤ 5 ms (well under the
  16.67 ms budget for 60 fps NTSC).
- Audio callback: lock-free SPSC ring buffer; never block the audio thread.

## Open questions

- **Inline vs trait dispatch.** The CPU and PPU per-cycle paths are the hot ones.
  The mapper is a trait object (`Box<dyn Mapper>`). If profiling shows
  mapper-dispatch overhead above 5%, a monomorphized enum for the common mappers
  is the alternative; `docs/performance.md` records what was measured.
- **SIMD for framebuffer scaling.** Scaling and post-processing are GPU-side
  (wgpu), so no CPU SIMD is planned.
- **Multithreading.** The core stays single-threaded: one frame fits in one
  thread, and a split would put the determinism contract at risk. The frontend
  runs the core on its own thread (`docs/architecture.md`).

## History

Kept as history. Before v2.0.0 "Timebase" the scheduler ticked the PPU one dot
at a time and the CPU on every third dot:

```rust
fn tick_one_dot(&mut self) {
    self.ppu.tick(&mut self.ppu_bus);
    self.dot_count += 1;
    if self.dot_count % 3 == self.cpu_phase {
        self.cpu_tick();
    }
}
```

`cpu_phase` was a per-power-on offset (0, 1 or 2) for the CPU/PPU alignment,
re-rolled from a seeded PRNG at a cold power cycle and kept by Reset. The
as-built model has no random alignment ([Power-on and reset](#power-on-and-reset)).

```rust
fn cpu_tick(&mut self) {
    if self.dma.cycles_remaining > 0 {
        self.dma.tick(&mut self.bus);   // owns the bus during DMA
        return;
    }
    if let Some(req) = self.dma.scheduled_request() {
        if self.cpu.next_cycle_is_read() {
            self.dma.start(req);
            return;
        }
    }
    self.cpu.tick(&mut self.bus);
    if self.cpu_cycle.is_apu_cycle() {
        self.apu.tick(&mut self.apu_bus);
    }
}
```

The DMA controller of that model was a small struct (`cycles_remaining`, a
`scheduled: Option<DmaRequest>`, and `OamDma { src_page }` / `DmcDma { addr,
kind: Load | Reload }`); the unified engine keeps its rules and replaced the
struct. The v2.0.0 rewrite promoted the one-clock model in beta.4 (ADR 0029).
Until v3.8.0 this page opened with the dot-lockstep code and a banner promising a
re-baseline "with the v2.0.0 rc" that cited ADR 0017 (which is the HD-pack
builder); the re-baseline is this page. It also said the frame completes at the
start of vblank, and that audio is drained with `apu.drain_samples`; neither was
true of the as-built core.
