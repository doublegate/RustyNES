# Input devices added in v3.7.4

This is the spec for the input devices v3.7.4 added and for the Family BASIC
keyboard scan it corrected. It complements the device overview in
[`compatibility.md`](compatibility.md) and the frontend wiring in
[`frontend.md`](frontend.md). Every behaviour below comes from the `NESdev`
wiki mirror in `nesdev_wiki/`; no emulator source was read
(`docs/agents/provenance-firewall.md`).

All of these devices are opt-in. With none attached, `$4016` and `$4017`
read exactly as before, and no golden, snapshot or fingerprint moved.

## Devices that share a port (D1 beside the pad)

The older overlay devices take a port over: the bus returns the device's byte
in place of the standard pad's. The Hori Track and the Network Controller are
Famicom expansion-port devices that answer on **D1** while the standard pad
keeps **D0**, so the bus reads the device, runs the normal pad (or Four Score)
read, and combines the two (`InputDevice::shares_port`).

Both send a 24-bit report, one bit per read, like a standard controller
stretched to 24 bits. While the strobe (`$4016` bit 0) is high the report
reloads and every read returns its first bit. The falling edge latches it.
After the 24th read, reads return 1.

### Hori Track (IN-2)

NES 2.0 expansion device `$50`. `BestEffort`, from the "Hori Track" page and
the "Input devices" expansion-port table (strobe on OUT0, report on
`$4017` D1). The report is three bytes:

| Byte | Bit order | Contents |
| --- | --- | --- |
| 1 | LSB first | the embedded standard controller (A, B, Select, Start, Up, Down, Left, Right) |
| 2 | MSB first | axis 1 (high nibble), axis 2 (low nibble), each signed 4-bit and XOR `$F` |
| 3 | MSB first | rotation switch (bit 7, 1 = L), speed switch (bit 6, 1 = Lo), ID bits (5-4), unknown (3-0, reported as 0) |

Choices the page leaves open, recorded here so they can be revisited:

- **ID bits:** the page says "1 or 2 depending on version". The model reports
  1 (`HORI_TRACK_ID`).
- **After the report:** reads return 1, as for the standard controller and the
  Network Controller. The Hori Track page does not say.
- **Speed switch:** the page says it scales the axes inside the device, so the
  host supplies the axes as the console should see them. The switch is only
  reported.

API: `Nes::set_hori_track(port, buttons, axis1, axis2, speed_lo, rotation_l)`,
on port 1. Axes are clamped to -8..=7. Test: the `input_device` unit tests,
plus `tests/expansion_d1_devices.rs`, where a 6502 program reads the report.

### Famicom Network Controller (IN-4)

NES 2.0 expansion device `$3B`. From the "Famicom Network Controller" page:
the report is on `$4016` D1. The first eight reads are the standard
controller. The next sixteen are `0`-`9`, `*`, `#`, `.`, `C`, an always-0 bit,
and End of Communication.

The host mask is in read order: bits 0-7 are the pad, bits 8-23 the keys.
Bit 22 is masked off (`NETWORK_CONTROLLER_MASK`).

API: `Nes::set_network_controller(port, buttons)`, on port 0. Tests: as for
the Hori Track.

## Famicom Data Recorder (IN-3)

The HVC-008 cassette deck on the Family BASIC keyboard's jacks, from the
"Family BASIC Data Recorder" and "Family BASIC Keyboard" pages:

| Access | Bit | Meaning |
| --- | --- | --- |
| `$4016` write | 0 | the level written to the tape |
| `$4016` write | 2 | 0 forces the readback to 0 |
| `$4016` read | 1 | the level read from the tape |

The readback is on **`$4016` D1**. Both article pages say so; one talk-page
comment says `$4017.1`. The Family BASIC round trip settles it: `LOAD` reads
back what `SAVE` wrote through `$4016` D1.

The wiki's advice for an emulator is "just play back the same bit stream as it
was emitted", so the tape is that bit stream, sampled at 44,100 Hz. The analog
path (the filters and the attenuation) is not modelled. The tape runs in the console's
time: an overclocked CPU does not wind it faster (v3.8.3). The transport has three
modes (Stopped, Playing, Recording) plus Rewind. Nothing runs per cycle: the
tape position is derived from the CPU cycle counter as an exact rational of the
region's CPU clock, and a `$4016` write while recording fills the samples
since the previous write. Re-deriving the position at any cycle gives the same
answer, so the model is deterministic.

The recorder is not an `InputDevice`, because it hangs off the keyboard,
which occupies the `$4017` side. The bus holds it beside the devices and adds
its bit to every `$4016` read, including a read that collides with a DMC DMA
fetch, as it does for the Famicom microphone. That collision path also clocks
the two D1 devices above.

**Files.** A tape loads from and saves to WAV: 8- or 16-bit PCM, mono or
stereo, at 4 kHz or more (so a tiny file cannot claim an hour of tape). On
load the first channel is thresholded at zero and
resampled by nearest sample. On save the tape is written as 8-bit mono at
44,100 Hz. A capture of a real cassette may need filtering first. TAP is not
supported: the wiki defines no Famicom TAP format. The tape is capped at one
hour.

**Save states.** A `TAPE` section (version 1) is written only while a recorder
is attached, so every other state is byte-identical to earlier releases. It
holds the transport, the clock and the tape. An older build skips the unknown
section. Restoring a state that has no `TAPE` section detaches the recorder.
The decoder refuses a clock that is not a plausible CPU clock (0.5 to 10 MHz,
with a bounded denominator) and nonzero padding after the last sample, so a
hostile state can neither overflow the position arithmetic nor make one write
fill the tape.

A power cycle keeps the tape's place but clears the recorder's copy of the
`$4016` output latch, which powers up at 0.

**Movies.** The transport (`ExtraInput::tape`, event `0x08`) and a rewind
(`ExtraInput::tape_rewind`, event `0x09`) are in the `.rnm` input stream. An
older build refuses a movie that has them, under its existing rule for unknown
event kinds. The tape's contents are a medium the host loads, like an FDS image,
and are not in the movie: a replay needs the same tape. A power-on movie
starts with the tape rewound and stopped (`power_on_for_movie`), on the
recording side and the replay side alike, so the tape's starting place
cannot differ between them. The replay attestation
adds the transport only on frames that have a recorder, so every movie recorded
without one attests exactly as before.

**API:** `Nes::set_data_recorder_attached`, `set_tape_mode`, `tape_rewind`,
`tape_load_wav`, `tape_to_wav`, `tape_mode`, and `data_recorder`.

**Tests:**

- unit tests in `data_recorder.rs`;
- `tests/data_recorder.rs`: snapshot round trips while recording and while
  playing, run by a 6502 program;
- the Family BASIC gate (`commercial-roms`, a local dump only). The test
  answers the opening conversation, picks BASIC, and types a two-line
  program. It then runs `SAVE`, `NEW`, rewind, Play and `LOAD`, and requires
  the program memory (`$6000-$77FF`) to equal what `SAVE` wrote. With
  `RUSTYNES_FAMILY_BASIC` pointing at *Family BASIC (Japan) (Rev 2)* it
  passes: the screen shows `WRITING`, `OK`, `LOADING`, `OK`, and `LIST`
  prints the program.

## Family BASIC keyboard scan (corrected)

v3.7.4 rewrote the keyboard's `$4016` protocol to the "Family BASIC Keyboard"
page's `xxxx xKCR` layout. Until then, bit 0 was taken as the column select and
bit 1 as a rising-edge row clock, with a low clock resetting the row. Family
BASIC's own scan (`$05`, then `$04` / `$06` per row) could not drive that
model, and the intro conversation never saw a key in the right place. The rules
now:

- **R** (bit 0) resets the row counter.
- **C** (bit 1) selects the column half. A high-to-low change of C advances
  the row.
- **K** (bit 2) enables the matrix.
- After the nine key rows the counter reaches a keyless tenth row, which reads
  all 1s, and advancing from it wraps to row 0.
- With the matrix disabled every switch reads 0. *Lode Runner* detects the
  keyboard on that and on the keyless row.

The Subor keyboard reuses the same state and follows the same rules. The mirror
has no Subor keyboard page to check them against.

No golden or snapshot moved, because the keyboard is opt-in. A movie recorded
with the keyboard replays differently, which `EMULATION_EPOCH` 11 (already
raised for v3.7.4) covers.

## Power Pad: `powerpadgesture` (IN-5)

Damian Yerrick's *Gesture test for Power Pad* (`powerpadgesture-0.01.zip`,
zlib licence, from the NESdev forum thread linked on the wiki's Power Pad page)
was run locally. It is not committed. The harness drove the README's own example
on port 2: 9 down, 10 down, 9 up, 6 down, 10 up, 7 down.

The ROM drew sensors 6 and 7 pressed, with the centroid disk between them. Its
history ticker listed the six events in that order, matching the README's
screenshot. The 12-sensor numbering (bit *i* = sensor *i + 1*) and the
press/release order are confirmed.
