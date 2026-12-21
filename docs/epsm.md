# EPSM (Expansion Port Sound Module): the YMF288 specification

**Status: implemented in v3.7.5 "Sideband".** First written before any code
(2026-12-15) and kept in step with it since. This is the spec the EPSM is
built and tested against
([`to-dos/archive/plans/v3.7.x/v3.7.5-plan.md`](../to-dos/archive/plans/v3.7.x/v3.7.5-plan.md), ticket
`T-EPSM-YM2608-RUST`). Every behaviour below is taken from public documentation
and cited. Where the documentation is silent, the entry says **NOT STATED**,
and either the gap is listed under [Open questions](#open-questions) or the
entry names the documented source RustyNES follows instead (for the SSG,
the wiki's Sunsoft 5B page); nothing is filled in from memory of how another
emulator does it.

## Sources

| Key | Source | Notes |
| --- | --- | --- |
| [EPSM] | nesdev wiki, *Expansion Port Sound Module*, `oldid=24689` (2026-11-18) | the board, both access methods, the standby warning |
| [EPSM-A] | nesdev wiki, *EPSM audio*, `oldid=24697` (2026-11-20) | register reference; the page marks itself work-in-progress |
| [288] | Yamaha, YMF288 (OPN3-L) data sheet, Japanese, printed pages 2-111 to 2-134 | authoritative for the chip on the board |
| [AM] | Yamaha, YM2608 (OPNA) application manual, Japanese | authoritative where [288] calls a unit "YM2608B compatible" and lists no change |
| [DS] | Yamaha, YM2608 data sheet, Japanese | |
| [EN] | English translation of [AM] (2008 OCR plus machine translation) | reading aid only; the Japanese wins any disagreement |
| [5B] | nesdev wiki, *Sunsoft 5B audio* | SSG internal operation, as [EPSM-A] directs |
| [YM2610-AM] | Yamaha YM2610 application manual, English transcription with commentary, ajworld.net `neogeodev/ym2610am_en.html` and `ym2610am2.html` (read 2026-12-15) | ADPCM-A register model, its 18.5 kHz rate, and a second statement of the timer formulas; applies to the YMF288 only by inference from the matching registers |

The Yamaha documents are copyrighted and kept on disk only; where to get them,
and their SHA-256s, are in
[`ref-docs/2026-12-15-ym2608-ymf288-documentation-sources.md`](../ref-docs/2026-12-15-ym2608-ymf288-documentation-sources.md).
Citations below name the printed page where one survives. **What is not used:**
no emulator source of any kind (the provenance boundary is in the plan's
"Documentation boundary" section).

Two more sources joined on 2026-12-17:

- **[DIALOGIC]** Dialogic Corporation, "Dialogic ADPCM Algorithm", application
  note 00-1366-001, 1988.
- **[BLACKBOX]** Output of the released MAME 0.289 binary, recorded by this
  project from register scripts and sample data it wrote itself. It documents
  that emulator, not the chip.

## The board

- The EPSM plugs into the NES-001's expansion port. It carries a Yamaha
  **YMF288** (OPN3-L), a low-power CMOS variant of the YM2608 (OPNA), and mixes
  the chip's audio with the 2A03 audio the expansion port provides [EPSM].
- The YMF288 keeps the YM2608B's FM, rhythm and SSG units and removes the
  ADPCM (ADPCM-B) unit, the I/O ports, the SSG's analog DAC, the prescaler and
  CSM mode [288] p.2-111, 2-123 to 2-125.
- The master clock is **8 MHz** on the EPSM [EPSM-A]. Yamaha's figures are
  stated at a nominal **7.9872 MHz** [288] p.2-113, p.2-120, and the YM2608
  manual's at 8 MHz [AM]. Every Yamaha number below names the clock it was
  printed at; RustyNES computes at 8 MHz from the formulas.
- The internal dividers are fixed: **SSG 1/8, FM 1/6, rhythm 1/12** of the
  master clock [288] p.2-125. These are the prescaler stages that replace the
  YM2608's programmable prescaler; how the SSG's 1/8 composes with its own
  internal counters is **NOT STATED**, and the printed tone formula (see
  [SSG unit](#ssg-unit)) is what RustyNES follows.
- **Standby hazard.** EPSM revisions from 2026 and earlier tie the YMF288's
  `/STBY` pin to 5 V; writing NEW=1 and STBY=1 to `$20` makes the pin draw
  current from the supply [EPSM]. RustyNES stores the bits and does not model
  standby yet; a debugger warning for a write that enables it is planned, not
  implemented.

## Header and attachment

- An EPSM ROM has an NES 2.0 header with **console type `3` (extended)** in
  byte 7 bits 0-1 and **extended console type `$4`** in byte 13's low nibble
  ([`cartridge-format.md`](cartridge-format.md)). The parser already decodes it
  as `ExtendedConsoleType::Epsm`; the chip is attached when, and only when,
  that pair is present.
- The EPSM is **console-side hardware**, not cartridge hardware. Every other
  expansion audio chip lives in its mapper and mixes through
  `Mapper::mix_audio` ([`expansion-audio.md`](expansion-audio.md)); the
  YMF288 instead lives in `rustynes-apu` as a `no_std` module, owned by the
  bus in `rustynes-core`, so it works with any mapper.
- NSF has no EPSM flag (`$07B` bit 7 is reserved), so NSF EPSM is out of
  scope.

## CPU access

The board offers two methods [EPSM]. Both reach the same four chip-bus
combinations of A1 and A0.

### Fully decoded addresses (mapper-specific access, as emulators expose it)

| Address | Chip bus | Meaning |
| --- | --- | --- |
| `$401C` | A1=0, A0=0 | bank A register select |
| `$401D` | A1=0, A0=1 | bank A data write |
| `$401E` | A1=1, A0=0 | bank B register select |
| `$401F` | A1=1, A0=1 | bank B data write |

Source: [EPSM] "Tool support", [EPSM-A] "Register Select" / "Data Write".
Banks A and B have independent address latches [EPSM-A]; the Yamaha documents do not say whether the chip holds one address register or two (open question 18), so RustyNES follows [EPSM-A]. On hardware these
reach the chip only through the cartridge's EXP pins (`/CE1`, `/CE2`, `+CE3`,
A0, A1); a real cartridge chooses its own addresses [EPSM]. These addresses
are **write-only** in RustyNES: see open question 6.

### Universal access through `$4016` OUT1

Two edges of OUT1 (bit 1 of a `$4016` write) carry ten bits [EPSM]:

| Edge | Bits latched | Effect |
| --- | --- | --- |
| OUT1 0 to 1 | D7-D4 as chip D7-D4; **D3 as A0, D2 as A1** (the address bits are reversed) | latched |
| OUT1 1 to 0 | D7-D4 as chip D3-D0 | latched, and the write to the chip is performed |

**The OUT-pin timing caveat** [EPSM]. The 2A03 updates OUT0-OUT2 only on APU
clocks, while the CPU drives the written value for a single cycle. The EPSM
sees the OUT1 change either on the `$4016` write cycle itself or on the next
cycle. A write on a PUT cycle is the delayed case: OUT1 changes on the
following cycle, and the EPSM latches whatever the data bus carries on that
cycle. After a plain store (`STA`, `STX`, `STY`) that is the next opcode
fetch. A write on a GET cycle is latched as written.

A read-modify-write instruction on `$4016` writes twice, on consecutive
cycles. If the first (dummy) write lands on a PUT cycle, the second replaces
it before the pins are updated, so the pin only ever sees the second value.
`DEC $4016` reading `$40` with OUT1 high writes `$40` then `$3F`: no edge at
all. `ASL $4016` writes `$40` then `$80`: one falling edge, latching `$80`.
The wiki states the once-per-APU-clock rule; that a replaced value never
reaches the pin follows from it, and the sync probe below shows the same for
OUT0 in both emulators (`INC $4016`'s one-cycle strobe is missed when its
first write is on a PUT cycle). RustyNES
latches **the data bus on the cycle OUT1 changes**, so the delayed case
reproduces the hardware's wrong latch. Software works around it with long
writes (an opcode equal to the written value follows the store) or with
writes synchronised to the APU parity [EPSM]; both must work in RustyNES
unchanged.

The emulator side hooks the existing OUT-pin commit in `bus.rs`. That region
carries a Mesen2 provenance header; the hook is written from [EPSM], and the
provenance comments stay as they are.

### Write timing (BUSY)

| Mode | After an address write | After a data write | Source |
| --- | --- | --- | --- |
| YMF288 mode | 15 cycles (1.9 us) | 15 cycles; bank A `$10` (rhythm key) 180 cycles (22 us); bank A `$28` (FM key) 192 cycles (24 us) | [288] p.2-123, p.2-125 |
| YM2608B-compatible mode | none | 192 cycles (24 us) | [288] p.2-123 |

The cycles are master-clock cycles at 7.9872 MHz. [EPSM-A] restates them for
software as "4 M2 cycles" per access, 41 after `$10` and 43 after `$28`. What
a write inside a busy window does on hardware (dropped or accepted) is **NOT
STATED** (open question 5); RustyNES accepts it, never lets it shorten the
window already running. A debugger warning for such a write is planned, not
implemented.

## Register map

The chip bus decodes as follows [288] p.2-116:

| `/RD` `/WR` A1 A0 | Operation |
| --- | --- |
| H L 0 0 / 0 1 | bank A address / data write: `$00-$0D` SSG, `$10-$1D` rhythm, `$20-$2C` control, `$30-$B6` FM1-FM3 |
| H L 1 0 / 1 1 | bank B address / data write: `$10` flag control, `$30-$B6` FM4-FM6 |
| L H 0 0 | read status 0 |
| L H 0 1 | read register data; address `$FF` reads status 2 (device ID) |
| L H 1 0 | read status 1 |
| L H 1 1 | inactive |

Removed on the YMF288: the ADPCM registers (bank B `$00-$0F`), the I/O port
registers `$0E`/`$0F`, the prescaler `$2D-$2F`, `$10` (bank B) bits D4-D2 and
`$29` bits D4-D2 [288] p.2-123 to 2-125.

### Control registers (bank A)

| Reg | Bits | Meaning | Source |
| --- | --- | --- | --- |
| `$20` | `.... ..NS` | N = NEW (1 = YMF288 mode, with `/COM` low), S = STBY | [288] p.2-118, p.2-122; [EPSM-A] |
| `$21` | | LSI test | [288] |
| `$22` | `.... EFFF` | LFO enable, LFO frequency | [AM]; [EPSM-A] |
| `$24`/`$25` | `PPPP PPPP` / `.... ..PP` | timer A reload, P9-P2 then P1-P0 | [AM] |
| `$26` | `PPPP PPPP` | timer B reload | [AM] |
| `$27` | `.MRR EELL` | D6 CH3 mode (D7 unused on the YMF288: no CSM); D5/D4 reset B/A; D3/D2 enable B/A; D1/D0 load B/A | [288] p.2-119, p.2-124; [AM] |
| `$28` | `4321 .CCC` | key on/off per slot; channel 0-2 = FM1-FM3, 4-6 = FM4-FM6 | [AM]; [EPSM-A] |
| `$29` | `S... ..BA` | SCH (0 = 3 channels, 1 = 6); IRQ enable for timers B and A | [AM]; [288] |
| `$2A-$2C` | | LSI test | [288] |

**Mode.** YMF288 mode needs the `/COM` pin low and NEW=1; otherwise the chip
is YM2608B-compatible [288] p.2-122. How the EPSM board wires `/COM` is **NOT
STATED** (open question 7). Until it is known, RustyNES assumes `/COM` is low,
so writing NEW=1 enters YMF288 mode (short busy windows, full readback,
device ID `$02`), as the board's standby warning implies the mode is reachable
[EPSM]. Reads differ by mode: in compatible mode only the
SSG registers read back (plus status 2 at `$FF`); in YMF288 mode every
register reads back except listed write-only bits [288] p.2-122. The data
read decode is A1=0, A0=1 only, so how a bank B register is selected for
reading is **NOT STATED** (open question 18). None of this is reachable from
the NES unless the board decodes reads (open question 6). Status 2 reads `$01` in compatible mode
and `$02` in YMF288 mode [288] p.2-123.

**SCH at reset.** `$29` D7 is 0 after initial clear [AM], so FM4-FM6 cannot be
keyed until software sets it.

### Status registers

| Register | Bits | Source |
| --- | --- | --- |
| status 0 (A1=0) | D7 BUSY, D1 timer B flag, D0 timer A flag | [AM]; [288] |
| status 1 (A1=1) | the same; D5-D2 read 0 on the YMF288 | [288] p.2-125 |
| status 2 (`$FF`) | device ID | [288] p.2-123 |

**Bank B `$10`, flag control.** On the YMF288 it keeps D7, IRQ reset, and
D1/D0, the timer B and timer A masks; D4-D2 (the ADPCM flags) are removed
[288] p.2-118, p.2-125. Writing D7 = 1 clears every status flag and leaves the
mask bits unchanged; a mask bit of 1 holds its flag at 0 [AM]. Its reset
value is **NOT STATED** for the YMF288 (the YM2608's is D4-D2 = 1, the rest
0 [AM]); RustyNES resets it to 0, so both timer flags are unmasked.

## FM unit

Six 4-operator channels from one operator cell time-shared over 24 slots
[288] p.2-115; [AM]. Bank A holds FM1-FM3, bank B FM4-FM6.

### Per-slot registers

| Reg | Bits | Field | Source |
| --- | --- | --- | --- |
| `$30-$3E` | `.DDD MMMM` | detune, multiplier | [AM] |
| `$40-$4E` | `.TTT TTTT` | total level | [AM] |
| `$50-$5E` | `KK.A AAAA` | key scale, attack rate | [AM] |
| `$60-$6E` | `A..D DDDD` | AM on, decay rate | [AM] |
| `$70-$7E` | `...S SSSS` | sustain rate | [AM] |
| `$80-$8E` | `SSSS RRRR` | sustain level, release rate | [AM] |
| `$90-$9E` | `.... EAaH` | SSG-type envelope | [AM] |

The low nibble selects the slot: slot 1 = `x0`, slot 2 = `x8`, slot 3 = `x4`,
slot 4 = `xC`, plus 0-2 for the channel within the bank [288] p.2-119;
[EPSM-A].

### Per-channel registers

| Reg | Bits | Field | Source |
| --- | --- | --- | --- |
| `$A0-$A2` | `FFFF FFFF` | F-number low 8 bits | [AM] |
| `$A4-$A6` | `..BB BFFF` | block, F-number high 3 bits | [AM] |
| `$A8-$AA`, `$AC-$AE` | as above | CH3-mode per-slot frequencies (bank A only) | [AM]; [EPSM-A] |
| `$B0-$B2` | `..FF FAAA` | slot-1 feedback, algorithm | [AM] |
| `$B4-$B6` | `LRAA .PPP` | L/R enable, AMS, PMS | [AM] |

**Frequency latches.** Write `$A4-$A6` first, then `$A0-$A2`; the high byte is
held until the low byte is written, and the manual says this order must
always be followed [AM]; [EPSM-A]. The same holds for the CH3-mode pairs,
`$AC-$AE` before `$A8-$AA`, in bank A only.

**CH3 mode** (`$27` D6 = 1) gives FM3's four slots separate frequencies:
slot 1 `$A9`/`$AD`, slot 2 `$AA`/`$AE`, slot 3 `$A8`/`$AC`, slot 4 uses FM3's
own `$A2`/`$A6` [AM]; [EPSM-A]. On the YMF288 the mode is the single bit
`$27` D6, with D7 shaded unused [288] p.2-119 and p.2-124. The YM2608 manual's
two-bit table (table 2-10) is not used: it prints "1 0" on two rows, a
misprint in the original page, and gives 01 as CSM, which the YMF288 removed
(settled question 8).

### Pitch

- **F-number = (144 x f_note x 2^20 / f_M) / 2^(B-1)** [AM]; [EPSM-A]. The
  manual's worked example, A4 = 440 Hz at 8 MHz and block 4, gives 1038.1,
  which fixes the exponent the OCR garbles. G1 pins the manual's octave-4
  table (C#4 = 654.0 up to C5 = 1234.5, at 8 MHz) [AM] table 2-4.
- **Multiplier** 0 = x1/2, 1-15 = x1 to x15 [AM].
- **Detune** codes 0-3 give FD 0 to 3 and codes 4-7 give FD 0 to -3 (D6 is the
  sign) [AM]. The manual tabulates detune in Hz by key code (block and note); the
  table's clock is **NOT STATED** (open question 9).
- **Key code** = block (3 bits) then N4, N3, where N4 = F11 and
  N3 = F11 & (F10 | F9 | F8) | !F11 & F10 & F9 & F8 [AM]. The manual numbers
  F-number bits from 1, so F11 is bit 10 of the 11-bit F-number and F8 is
  bit 7.

### Envelope

- Four rates and a sustain level: AR, DR (to SL), SR (after SL), RR (after
  key-off). **Attack is exponential; the other phases are linear** [AM].
- AR, DR and SR have 32 steps; RR has 16. An AR, DR or SR of 0 is infinite
  (AR=0 never starts) [AM]. RR has no such case: its R is 2 x RR + 1, so
  RR=0 still releases, at the slowest rate.
- **Effective rate = 2R + Rks**, 0 when R = 0, clamped at 63; for RR,
  R = 2 x RR + 1 [AM].
- **Key scale** adds Rks = key code >> (3 - KS) to the rate: KS=3 gives the
  key code 0-31, KS=2 gives 0-15 (two notes per step), KS=1 gives 0-7 (one per
  block) and KS=0 gives 0-3 (one per two blocks) [AM] table 2-8, read from the
  rendered page (settled question 10).
- **SL**: values 0-14 are 0 to 42 dB in 3 dB steps, and 15 (`$F`) jumps to
  93 dB [AM].
- **TL** has 128 steps of 0.75 dB; `$00` is 0 dB. The manual calls the range
  96 dB although 127 x 0.75 = 95.25 dB [AM]; RustyNES follows the step size.
- **SSG-type envelope** (`$9x` D3 = 1). The manual tells software to set AR
  to `$1F` when using it, and says the shape while keyed on is set by DR, SR
  and SL, with RR acting normally after key-off [AM] section 2-5-2; it does
  not say the hardware forces AR, and RustyNES does not. The eight shapes, read from the rendered figure (settled
  question 11), drawn from key-on:

  | Code | Shape |
  | --- | --- |
  | `1000` | falling ramp, repeated |
  | `1001` | one fall, then holds at the bottom |
  | `1010` | fall then rise, repeated (triangle) |
  | `1011` | one fall, then jumps to the top and holds |
  | `1100` | rising ramp, repeated |
  | `1101` | one rise, then holds at the top |
  | `1110` | rise then fall, repeated (triangle) |
  | `1111` | one rise, then drops to the bottom and holds |

  The figure gives shapes, not levels or timing; codes with D3 = 0 select the
  normal envelope.
- Rate-to-time tables, the envelope counter's step pattern and the attack
  curve are **NOT STATED** (open question 12).

### Feedback and algorithms

- Feedback applies to slot 1 only; FB 0-7 = off, pi/16, pi/8, pi/4, pi/2, pi,
  2pi, 4pi [AM]; [EPSM-A].
- Eight algorithms; slot 4 is always a carrier [AM]. From [AM] figure 2-3,
  read from the rendered page, which [EPSM-A]'s diagram matches (settled
  question 13); S1 alone has feedback:

  | Alg | Connection | Carriers |
  | --- | --- | --- |
  | 0 | S1 → S2 → S3 → S4 | S4 |
  | 1 | (S1 + S2) → S3 → S4 | S4 |
  | 2 | (S1 + (S2 → S3)) → S4 | S4 |
  | 3 | ((S1 → S2) + S3) → S4 | S4 |
  | 4 | S1 → S2, S3 → S4 | S2, S4 |
  | 5 | S1 → each of S2, S3, S4 | S2, S3, S4 |
  | 6 | S1 → S2; S3, S4 alone | S2, S3, S4 |
  | 7 | S1, S2, S3, S4 alone | all four |

- Key on/off through `$28`; FM4-FM6 need SCH = 1 [AM].
- Sine, log and exponent tables, the operator output width, the phase
  accumulator width, channel summing and whether key-on resets phase are
  **NOT STATED** (open question 12).

### LFO

| Field | Values | Source |
| --- | --- | --- |
| `$22` FREQ 0-7 | 3.98, 5.56, 6.02, 6.37, 6.88, 9.63, 48.1, 72.2 Hz | [AM]; [EPSM-A] |
| AMS 0-3 | 0, 1.4, 5.9, 11.8 dB | [AM]; [EN] (the Japanese OCR misreads 5.9) |
| PMS 0-7 | 0, 3.4, 6.7, 10, 14, 20, 40, 80 cents | [AM]; [EPSM-A] |

The waveform is a sine and AM is enabled per slot by `$6x` D7 [AM]. The clock
of the frequency table is not printed beside it; the manual's nominal clock is
8 MHz (open question 9).

### What was measured

Yamaha's documents stop at the registers, formulas and levels above. The rest
was measured on MAME 0.289's YM2608 [BLACKBOX] with register scripts written
for this project and the candidates written down before each run; no source was
read. `scripts/epsm/fm_vectors.py` records the vectors the tests replay (195
cases, 255,520 samples). These are facts about that emulator.

- **Operator.** Phase is 20 bits and its top ten index the sine. Two
  256-entry tables: `round(-256 log2 sin((2i + 1) pi / 1024))` and
  `round(1024 (2^(i/256) - 1))`. Output is 13 bits and a sign. Attenuation is
  ten bits of 0.09375 dB.
- **Modulation.** A modulator moves the phase by half its output, in the same
  sample. Feedback is the sum of S1's last two outputs `>> (10 - FB)`.
- **Mixing.** Each carrier is halved, rounding down, before the sum. The
  output saturates at 16 bits (which may be the emulator's own mixer).
- **Envelope clock.** One step every three samples. Below rate 48 a step
  falls every `2^(11 - rate/4)` clocks in an eight-step pattern chosen by
  `rate % 4`; from 48 the step is 1, 2 or 4 and doubles in a four-step
  pattern; from 60 it is 8. Rates 2-5 use the pattern of rate 4 and 7 that of
  6. Attack removes `(level + 1) x step / 16`, rounded up, each step; attack
  rates 62 and 63 are instant.
- **Keys.** A key event acts after the current sample. Key-on resets the phase
  and starts the attack from the present level; on a slot already on it does
  nothing.
- **SSG-type envelope.** Steps are four times larger and stop at half range.
  At half range each sample: alternate inverts the output, when neither alternate
  nor hold is set the phase restarts, and without hold the attack starts again. With hold the level then stays at
  silence or, inverted, at full, even if the last step jumped past half range.
- **LFO.** Tremolo is a triangle that starts at its deepest, also while the LFO
  is off. Vibrato has 32 steps and works on the F-number's top seven bits,
  adding whole, half and quarter shares that are rounded down separately.
- **Detune** in phase steps per sample reproduces Yamaha's Hz table.

**Where the emulator and Yamaha disagree, RustyNES follows Yamaha:**

- The LFO steps every 109, 78, 72, 68, 63, 45, 9 or 6 samples, as the printed
  frequencies require. The emulator's periods are each one sample shorter.
- FM4-FM6 cannot be keyed on while `$29` D7 (SCH) is clear [AM]. The emulator
  accepts the key and only mutes the channel, so the note is heard as soon as
  SCH is set. A note already on stays on, muted, and can be keyed off.

## Timers

- **Timer A** = 72 x (1024 - NA) / f_M, NA 10 bits; 9 us steps at 8 MHz
  [AM]; [YM2610-AM]; [EPSM-A].
- **Timer B** = 1152 x (256 - NB) / f_M, NB 8 bits; 144 us steps at 8 MHz
  [AM]; [YM2610-AM]; [EPSM-A].
- `$27`: LOAD 1 starts the counter and 0 stops it; ENABLE 1 sets the status
  flag on overflow; RESET 1 clears the flag and reads back 0 [AM].
- `$29` D1/D0 let the flags drive `/IRQ` (open drain) [AM]; [288].
- Whether a counter reloads on overflow, and what a write to `$24-$26` does to
  a running timer, are **NOT STATED** (open question 14). Until it is
  answered RustyNES reloads on overflow and keeps counting, applies a new
  `$24-$26` value at the next reload, and restarts a counter only on a LOAD
  0 to 1 edge (rewriting `$27` with LOAD still set does not restart it).
- **The periods themselves are questioned** (open question 17). The 72 and
  1152 match the 3-channel YM2203, whose FM sample period is f_M / 72; on the
  6-channel chips one FM sample is f_M / 144, and a reviewer argued the timers
  tick per sample, which would double both periods. Both Yamaha manuals print
  72 and 1152 with worked figures, so RustyNES follows them until a
  measurement says otherwise. On the EPSM the timers make no sound, so the
  choice moves no audio.
- **`/IRQ` reaches the NES.** The wiki does not say so, but a published EPSM
  homebrew game finds the board only if timer A interrupts the CPU, and MesenCE 2.2.1, run as a black
  box, delivers that interrupt. RustyNES joins the chip's level to the CPU's
  other interrupt sources (2026-12-17). No schematic was checked.

## SSG unit

Three square-wave tones, one noise generator and one envelope generator,
register-compatible with the YM2149 / AY-3-8910 family [DS]; [AM].

| Reg | Field | Source |
| --- | --- | --- |
| `$00-$05` | tone periods A-C, 12 bits (fine, coarse) | [AM]; [EPSM-A] |
| `$06` | noise period, 5 bits | [AM] |
| `$07` | `--CB Acba`: noise disable C-A, tone disable C-A (0 = on) | [AM]; [EPSM-A] |
| `$08-$0A` | `---E VVVV`: envelope select, level | [AM] |
| `$0B`/`$0C` | envelope period, 16 bits (fine, coarse) | [AM] |
| `$0D` | `---- CAaH`: continue, attack, alternate, hold | [AM] |

- **Tone** f = f_M / (64 x Tp) for 8 <= Tp <= 4095, where
  Tp = coarse x 256 + fine. This is read from the rendered figure on [288]
  p.2-124, the text extraction being illegible. At 8 MHz that is
  125 kHz / Tp, the same pitch [EPSM-A] describes as "effectively 4 MHz"
  against the 5B's M2.
- **Tp 0-7 is a YMF288 change:** the tone frequency is 0 Hz and a DC level
  equal to the channel's level is output. If tone and noise are both disabled
  in `$07` when the level is set, the output is twice what it is with them
  enabled [288] p.2-124.
- **Noise** f = f_M / (64 x NP) [AM]; the value of NP = 0 is **NOT STATED**, and RustyNES treats it as 1, as [5B] does. The noise generator's shift register is
  **NOT STATED**; RustyNES uses [5B]'s description, which [EPSM-A] names as
  the reference for internal operation.
- **Envelope** f = f_M / (1024 x EP), the frequency of one full ramp (its 32 steps advance 32 times as fast); EP = 0 is **NOT STATED** and RustyNES treats it as 1; eight shapes, as [5B] describes them
  [AM].
- **Levels** are 5-bit logarithmic: a fixed level selects 16 steps through
  the upper 4 bits, and the envelope steps through 31 levels (0 and 1 are the
  same) [AM]. The dB per step is **NOT STATED** by Yamaha; RustyNES uses
  [5B]'s level curve.

- **To the output rate.** How the SSG reaches the 55.5 kHz output is **NOT
  STATED**. RustyNES averages it over each sample's 144 master cycles, so that
  high tones do not fold back as false low ones.

## Rhythm unit

Six fixed ADPCM voices played from a built-in ROM: bass drum, snare drum, top
cymbal, hi-hat, tom and rim shot [288] p.2-111, p.2-115; [AM].

| Reg | Bits | Meaning | Source |
| --- | --- | --- | --- |
| `$10` | `D.RT HCSB` | D = dump (1 mutes the selected voices); key bits RIM, TOM, HH, TOP, SD, BD | [AM]; [288] p.2-120 |
| `$11` | `..TT TTTT` | rhythm total level: 64 steps of 0.75 dB, all ones = 0 dB | [AM] |
| `$12` | | LSI test | [AM] |
| `$18-$1D` | `LR.I IIII` | per-voice L and R enable, level: 32 steps of 0.75 dB, all ones = 0 dB, all zeros = -23.25 dB | [AM] |

Register to voice: `$18` bass drum, `$19` snare, `$1A` top cymbal, `$1B`
hi-hat, `$1C` tom, `$1D` rim shot [AM]. A key-on with D=0 starts the selected
voices, which decay on their own; D=1 stops them; either takes effect at the
new event [AM]. The total level's minimum is printed as -47.5 dB while
63 steps of 0.75 dB below the maximum give -47.25 dB [AM]; RustyNES follows the step size.

**The samples are user-supplied** (decision D-1): RustyNES never commits,
bundles or downloads them. The chip takes the 8 KiB ROM through
`Ymf288::set_rhythm_rom`; without it every register works and the drums are
silent. The user points RustyNES at their copy:

- **Desktop:** Settings, Audio, "EPSM rhythm ROM". The path is kept in
  `config.toml` (`audio.epsm_rhythm_rom`); changing it reaches a running game at
  once. An EPSM game started without a usable ROM says so on the status line.
- **Browser:** an uploaded or dropped 8 KiB file with the expected fingerprint is
  taken as the rhythm ROM. Any other 8 KiB file is still taken as the FDS BIOS,
  which has the same size.
- **libretro:** `ym2608_adpcm_rom.bin` (MAME's name) or `ymf288_adpcm_rom.bin`
  (MesenCE's) in the frontend's system directory, read when an EPSM game loads.
  Without one, or with an unexpected one, the frontend is asked to show a
  message for ten seconds. RetroArch's netplay compares whole save states, and a
  drum keyed without the ROM does not start, so both players need the same file
  (or neither); RustyNES's own netplay compares only the picture and the cycle
  count, and needs no agreement.

A file of the right size with another fingerprint is used, with a warning; one
of another size is refused. Recognition is `rustynes_core::rhythm_rom`, shared
by both. RustyNES's netplay needs no agreement on the ROM: its checksum covers
the picture and the cycle count, not the sound.

**What the documents do not give.** None of the four Yamaha documents states
the rhythm ROM's size or layout, each voice's start and end address, its
sample rate, or **the rhythm ADPCM decoding algorithm** (step table, index
table, nibble order, clamps, initial state). The manual's only ADPCM
algorithm belongs to the removed ADPCM-B unit, and nothing connects it to the
rhythm ROM. How the total and per-voice levels combine, and the rhythm
output's width and level against FM and SSG, are also **NOT STATED**. These
are open questions 2, 3 and 15.

**The decoder (decision D-3, reopened 2026-12-17).** D-3 first deferred the
rhythm unit, because every description of its decoder that could be found came
from emulator source. Two clean sources have since turned up, and the
maintainer put the drums back into v3.7.5, after the SSG unit:

- **The step table** is published: Dialogic Corporation's "Dialogic ADPCM
  Algorithm" (00-1366-001, 1988), table 2, 49 entries from 16 to 1552
  [DIALOGIC].
- **Everything else was measured** on a black-box emulator [BLACKBOX] playing a
  rhythm ROM of our own design, with the candidates written down before the
  run. Dialogic's other details were among them and were rejected. The level
  rule is the exception: it was read off the recordings and then checked at all
  64 settings from 0 to 63 steps.

| Detail | Value | Source |
| --- | --- | --- |
| Step table | 49 entries, 16 to 1552: `16 x 1.1^n`, rounded down | [DIALOGIC] |
| Change per nibble, magnitude `m` | `((2m + 1) * step) >> 3`, bit 3 is the sign | [BLACKBOX] |
| Index change for `m` = 0-7 | -1, -1, -1, -1, +2, +5, +7, +9, kept in 0-48 | [BLACKBOX] |
| Accumulator | 12 bits signed, **wraps**; 0, with index 0, at key-on | [BLACKBOX] |
| Nibble order | high first | [BLACKBOX] |

| Sound | Start | Bytes | Master cycles per nibble |
| --- | --- | --- | --- |
| Bass drum | `$0000` | 448 | 432 |
| Snare drum | `$01C0` | 640 | 432 |
| Top cymbal | `$0440` | 5952 | 432 |
| Hi-hat | `$1B80` | 384 | 432 |
| Tom-tom | `$1D00` | 640 | 864 |
| Rim shot | `$1F80` | 128 | 864 |

| Detail | Value | Source |
| --- | --- | --- |
| Level | with `a` steps of attenuation in all, the accumulator times `(15 - a % 8) / 2`, halved every eight steps, rounded down to a multiple of 4 | [BLACKBOX] |
| Grid | drums step every 3 (or 6) output samples on a grid that the key-on does not move | [BLACKBOX] |
| Key-on | silent at once, sounding from the next grid step; on a sounding drum it starts over | [BLACKBOX] |
| Stop, end | the last value holds until the next grid step, then silence | [BLACKBOX] |

**Where the emulator and Yamaha disagree, RustyNES follows Yamaha:** the
emulator is silent from 63 steps of attenuation down, but the manual prints
about -47.5 dB for the lowest total level, so the level keeps falling instead.
From there down results are rounded toward zero, our choice, so that a faint
drum leaves no offset.

**The expected rhythm ROM** is 8192 bytes with SHA-256
`53afd0fa9c62eda3e2be939e23f3adf48a2af8ad37bb1640261726c5d5adeba8` (SHA-1
`50b6c3e288eaa12ad275d4f323267bb72b0445df`); RustyNES recognises it by that
fingerprint and never contains or fetches it. With it, all six drums match the
emulator in every sample (checked locally on 2026-12-17). That is not evidence
from a real chip.

The layout is printed in the README of the YM2608-Rhythm-Data-Builder tool and
each address, length and rate was confirmed by measurement. 432 cycles is the
18.5 kHz the YM2610 manual gives its ADPCM-A unit at 8 MHz [YM2610-AM]. None
of this is evidence about a real chip, and whether the YMF288's samples equal
the YM2608's stays open (question 2), so the rhythm unit is BestEffort.

## Output and mixing

- The YMF288 outputs FM, SSG and rhythm as one digital stream: 16-bit two's
  complement, MSB first, fS = **55.5 kHz at 7.9872 MHz** (f_M / 144, so
  55.56 kHz at 8 MHz), bit clock 48 fS [288] p.2-111, p.2-120.
- **SSG mix level:** one SSG channel at level 15 equals 0.25 x one FM slot at
  TL = 0, at peak [288] p.2-123 to 2-124 (figure 4). SSG is **not panned**:
  FM and rhythm are sent to L and R by their enables, SSG to both [288]
  p.2-115.
- The FM channel sum's scaling, the accumulator width and clipping are
  **NOT STATED** (open question 12).
- **Into the NES mix.** The board mixes the chip's output with the 2A03's
  expansion-port audio; the analog level is **NOT STATED** (open question 4).
  RustyNES reduces the chip's L and R to the mono path as their mean, so a
  channel enabled on one side only enters at half the level of one enabled on
  both.
  - **After the console's filters.** The EPSM has its own output stage, so its
    sound does not pass through the NES's 90 Hz high-pass and 14 kHz low-pass
    filters. It is a second input to the APU's resampler that joins the
    finished samples, with the same clock, so the two cannot drift. Only a 10 Hz
    high-pass takes out the SSG's steady part; that cutoff is our choice.
  - **Level (BestEffort).** A full-scale chip sample is 1.0 in the mixer's units
    (`EPSM_MIX_LEVEL`), chosen by ear by the maintainer on a published EPSM game
    (2026-12-17). Settings, Audio, "Louder EPSM" raises it 1.5 times, close to
    MesenCE 2.2.1, where one FM operator at full level swings 2.5 times as far
    as a full 2A03 pulse. Both are
    pinned by a test.
  - MesenCE plays one SSG channel at 0.34 of an FM operator; RustyNES follows
    Yamaha's 0.25.
  - The expansion channel's mute and volume apply to the EPSM.
  - The output of all three units is summed first and clipped once, to 16 bits.

## Reset state

Documented: `$29` SCH = 0 and the IRQ enables = 1 after initial clear [AM];
`$12` = 0 [AM]. Every other register's reset value is **NOT STATED**
(open question 16). RustyNES clears them to 0 and keys every channel off,
with one exception: `$B4-$B6` reset to `$C0` (L and R enabled), because a
cleared value would silence every FM channel of a program that never writes
them. That choice is BestEffort and is checked against MesenCE by G3.

## Emulation notes

- **Where it lives, and what exists.** The chip is
  `rustynes_apu::ymf288::Ymf288` (no_std). Implemented so far: both register
  banks and address latches, the frequency latches, the busy windows by
  mode, timers A and B with their flags, masks and `/IRQ`, the device ID,
  and frequency observers for FM and SSG. The FM, SSG and rhythm
  units make samples, they are mixed into the console's sound (D6), and the whole
  state is saved. The G1 tests beside the module
  pin the numbers in this spec.
- **Bus wiring (D5).** `Cartridge::epsm` is set for a valid NES 2.0 header
  with console type 3 and extended console type `$4`, and the bus then owns
  a chip (`Nes::epsm()` exposes it). `$401C-$401F` writes reach it; reads
  stay open bus. A `$4016` store that changes OUT1 is an edge: on a GET
  cycle it latches the stored value, on a PUT cycle (the DMA engines'
  `put_cycle()` label) it latches the external data bus of the cycle after
  the store: the next opcode fetch after a plain store, or whatever a DMA
  puts on the bus if one takes the cycle. A `$4016` store on that next cycle replaces a
  waiting PUT-cycle value instead. Under the CPU overclock the delayed edge
  latches the next CPU access, which is what a long write holds valid, so
  both access methods work at 2x to 4x (tested). The work runs once per CPU cycle from the start
  of `cpu_clock`, so a ROM without the EPSM pays one predictable branch per
  cycle and nothing on its bus accesses. The chip is advanced by each CPU
  cycle's length in master clocks through an exact integer ratio (352/945
  chip cycles per master clock on NTSC, 640000/2128137 on PAL and Dendy), so
  it neither drifts nor speeds up when the CPU is overclocked. All EPSM
  state (the chip, the protocol latches, the clock accumulator) is one boxed
  `EpsmPort`, so the bus grows by one pointer; the measurements behind this
  design are in `docs/performance.md` ("v3.7.5 D5"). A power cycle returns the
  chip, its clock and the protocol state to power-on. The reset button does
  not reach the chip (the expansion port carries no /RESET): registers, the
  OUT1 level and a half-finished write survive, and only an edge still
  waiting for its GET cycle is dropped; whether the 2A03 clears its OUT
  register on reset is **NOT STATED**.
- **The two parity syncs, against a reference (`T-EPSM-DMC-SYNC-PARITY`).**
  The wiki's OAM DMA sync leaves the next instruction on a GET cycle, and
  RustyNES agrees. Its DMC DMA sync is said to leave a PUT cycle, but the
  probe ROM `tests/roms/epsm/epsm_sync_probe.nes` (the wiki's controller-
  strobe method, no EPSM involved) shows a GET cycle in both MesenCE 2.2.1,
  run as a black box, and RustyNES, which give identical results on all four
  cases (`00 0F 00 0F`: each raw sync, then each with a 3-cycle pad). So RustyNES's DMA timing matches the reference and the EPSM latch
  rule is not inverted; the G2 DMC-synced test adds three cycles to land on
  PUT. Whether real hardware follows the wiki's wording instead, in which
  case both emulators would mis-time a DMC-synced EPSM program, needs a
  hardware run.

- **Accuracy level.** The register interface, timers, pitch formulas and
  tables, and the SSG are specified by documentation and can be exact. The FM
  operator's internal arithmetic (tables, widths, envelope stepping) is not
  documented. It was measured on a black-box emulator (see "What was
  measured" under the FM unit), so FM output is **BestEffort** and is also
  compared with MesenCE by G3. The rhythm unit is BestEffort for the same
  reason.
- **Clock.** The board's 8 MHz clock is its own, so the chip runs at 8 MHz
  against whichever CPU clock the region uses (1.789773 MHz on NTSC, and the
  PAL and Dendy rates); the EPSM is not documented as NTSC-only. Samples are produced at f_M / 144 and resampled into the APU's
  output path; the scheme is recorded here with the implementation.
- **Save states.** An `EPSM` section (version 3) is written only while the board
  is attached, so other games' states are unchanged. It holds the whole chip
  (registers, address and frequency latches, busy time, timers, every FM, SSG
  and drum voice, and each voice's part of the latest sample) and the port (the `$4016` two-edge protocol and the 8 MHz
  clock's phase) and its part of the resampler, always at the same length. The user's rhythm ROM is not in it.
  Loading refuses impossible values. A state of an EPSM game from before v3.7.5
  has no section: it loads, with the chip as after power-on. Run-ahead and
  netplay load states constantly, so a chip outside the state would break both.
- **Muting voices (debugger).** Each of the fifteen voices (FM1-FM6, SSG A-C,
  the six drums) can be muted for listening, in the APU window's EPSM section
  (`Nes::set_epsm_muted`). A mute changes only what is heard: the chip plays on
  and saves the same state. The resampler's saved audio holds the sound that was
  played, so that part of a console state differs, as with the console's own
  channel mutes. Each voice's part of the latest sample is saved, not the total,
  so a muted voice stays silent across a load; run-ahead loads one every frame.
- **Determinism.** The chip has no free-running state outside the master
  clock, so the determinism contract holds unchanged.

## Open questions

Questions 1-6 are the plan's; 7 onward were found while writing this spec.

1. *Settled by software evidence* (2026-12-17, "Timers"): the YMF288's
   `/IRQ` is wired to the NES. A schematic would confirm it.
2. Are the YMF288 rhythm samples identical to the YM2608's? [288] says
   "YM2608B compatible" only.
3. The rhythm ROM: the layout, rates and decoding algorithm are *settled as
   measured on an emulator* (2026-12-17, "Rhythm unit"); still open are a
   real chip's behaviour and the SHA-256 of a known-good image.
4. The board's analog mix level against the 2A03, and its own output filter.
5. What a write inside a busy window does on hardware.
6. Does the board decode any CPU read of the chip (status, register data)?
7. How the board wires `/COM`, and therefore whether NEW=1 can enter YMF288
   mode.
8. *Settled:* `$27` on the YMF288 is the single mode bit D6 ([288] p.2-119).
9. *Settled:* both tables are printed at 7.9872 MHz. The detune steps give all
   96 values at that clock and 49 at 8 MHz; the LFO periods give all eight
   frequencies to the last digit at that clock and two at 8 MHz.
10. *Settled:* key scaling, Rks = key code >> (3 - KS) ([AM] table 2-8).
11. *Settled:* the eight SSG-type envelope shapes ([AM] section 2-5-2).
12. *Settled as measured on an emulator* (2026-12-17, "What was measured"):
    the FM operator's tables, widths, envelope steps, summing and key-on
    order. Open: whether a real YMF288 does the same.
13. *Settled:* the algorithm graphs ([AM] figure 2-3).
14. Timer auto-reload and writes to a running timer.
15. How rhythm total and per-voice levels combine, and the rhythm output's
    width and level.
16. Reset values of the remaining registers.
17. Timer periods: the manuals' `72 x (1024 - NA)` and `1152 x (256 - NB)`
    master clocks, or twice that (one tick per FM sample of f_M / 144)?
18. One address register for both banks, or one per bank, as [EPSM-A]
    states?
19. The frequency high-byte latch (`$A4-$A6`, `$AC-$AE`): one held byte per
    channel, as RustyNES models it, or one shared per bank, so that `$A4`
    then `$A1` would give channel 2 the byte written for channel 1? The
    manual states only the write order.

Questions 8, 10, 11 and 13 were settled on 2026-12-15 by reading the
rendered pages of the Yamaha PDFs, where the text extraction was illegible;
the numbers are kept so references stay stable. The others need a source
beyond these documents (a prose die study, allowed by decision D-2, or a
hardware capture).
