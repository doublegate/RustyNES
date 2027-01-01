# v3.8.4 ledger: the rest of the Vs. System

Sprint S5 of the v3.8.4 plan: the light gun and the protection chips, in RustyNES first. The
MiSTer core copies the behaviour (`T-MISTER-VS-GUN`, `T-MISTER-VS-PROTECTION`), so the second
half of this page is its specification.

Sources, and nothing else: the nesdev wiki's pages "Vs. System", "Zapper", "NES 2.0" and
"INES Mapper 099", and Nocash's hardware notes "Everynes"
(`https://problemkaputt.de/everynes.htm`, read 2026-12-31), which the maintainer approved as a
document on 2026-12-29. No emulator source and no HDL was opened.

## What became of each point

| ID | Point | State | Moves output |
| --- | --- | --- | --- |
| `VS-01` | The light gun, NES 2.0 device `$07`: parsed, and nothing else | Done: core, save states, movies, exporter (`--vs-gun`) | no: nothing without the gun |
| `VS-02` | Who connects it | Done: the desktop by itself, RetroArch through "NES Zapper", where the pads of ports 1 and 2 both press the cabinet's buttons then | no |
| `VS-03` | Browser, Android, iOS have no light gun of any kind | A message says that the game is played with one. Aiming by touch is a feature of its own: ticket proposed. On the phones the message is English in every language: `T-MOBILE-VS-NOTICE-I18N` proposed, which needs a code in the bridge, as `HostWarning` has, and texts in both apps | no |
| `VS-04` | A game whose protection is missing runs without a word | Done: `Nes::vs_protection_notice`, shown by every host | no |
| `VS-05` | iNES 1.0 dumps of such games | Not done, on purpose: neither vendored table has a hardware type or a gun, and no row was added. The header editor sets both | no |

## The light gun: specification for the RTL

One serial device in the place of the right stick, `$4016` bit 0. `$4017`, the DIP switches,
the coins and the service button are as without it.

- **Parallel load** while the strobe (`$4016` bit 0) is 1, the last time in the cycle it
  falls: `{trigger, light, 0, 1, 0, 0, 0, 0}`, bit 0 first out. That is the pad's register
  with Right = trigger, Left = light and Up = 1. All other pad inputs are 0.
- **Shift**: as the pad's, one place at the end of a read of `$4016`, or of an unbroken run
  of read cycles of it; a 1 comes in. With the strobe high a read gives bit 0, which is 0.
- **light** = 1 while the NES Zapper's model sees light, the inverse of its bit 3. The model
  is the one `rtl/zapper.sv` has: 3 x 3 pixels around the aim, at least two of them with a
  luminance of `$80` or more, from finished lines only, for 22 lines from the line of the aim.
  The luminance is that of the cabinet's PPU colours, not of the 2C02's.
- **trigger** = 1 while pulled.
- **Reset** does nothing to it. **Power-on**: the register is 0, and is loaded by the first
  strobe.
- **State**: the register (8 bits), the strobe, and the shift that is owed, as for a pad.

| Known from | What |
| --- | --- |
| Both documents | The order of the bits, the polarity of light and trigger, `$4016` |
| Everynes | What bit 5 is for: an alarm when the cable is cut |
| Not known, chosen as with a pad | What follows the eighth read; that the load is the pad's register and not one beside it |
| Not known | How long the trigger's contact stays closed on this gun |

## Test ROMs

Built by `python3 tests/roms/vs/build.py`; what each byte means is in that file.

| ROM | Exporter options | Shows |
| --- | --- | --- |
| `tests/roms/vs/gun.nes` | `--vs-gun 80:70:0`, `80:70:1` (in the box), `80:be:0` (in the dark), and none (the pad) | The report, the lines that see light, the light of the strobe |

## Evidence

- `crates/rustynes-core/tests/vs_light_gun.rs`, 12 tests at first, and one in `input_device.rs`; 9
  mutants, each caught: light inverted, no cable bit, trigger inverted, the end of the strobe
  not sampled, the light of the whole frame, the gun on `$4017`, an owed shift lost in a save
  state, a movie that plays the NES Zapper, and a home console that asks for the gun.
- From the first review of the pull request (#871), 9 more mutants in the hosts, each caught:
  a waiting message replaced, the buttons of one port only (two ways), a press and a movement
  of the pointer not taken, the settings' device named before the gun, the green of a success
  kept, and the exporter's gun with a disk or a music file.
- From the second: a state's gun stayed on `$4016` and took player 1's pad away, on every host,
  and a movie of pads alone was played with the live gun. Both red first. 10 mutants of
  the hosts and 4 of the gun's report and state, each caught; a fifth, the signals not taken as
  the strobe rises, changes nothing a game can read, since they are taken again as it falls.
- From the third to the fifth: each host took a leftover gun away by itself and missed a way, and
  then the rule for guns left every other device where it was. It is one rule for both ports now,
  `hold_devices`, with two whole tables: 57,122 cells in the core (every pair of devices left,
  against every pair held, on two kinds of console) and 30,420 through the desktop's own input
  (every pair left, every setting, four consoles, after a state, a movie, a reset and a change).
  Of the latter 17,700 were wrong before. 52 mutants in all three, each caught.
- From the sixth: a gun connected while the strobe was high lost its first report; the pad of
  player 1 presses the cabinet's buttons beside the gun on the desktop too; a state taken while
  shooting comes back byte for byte in RetroArch. 8 mutants, each caught.
- From the seventh: the two pads beside the gun, joined, could hold opposite directions, on the
  desktop and in RetroArch; the input display drew the gun over the pad of port 2; a sentence
  added to a warning took its colour. 11 mutants, each caught.
- The tests are `vs_light_gun.rs` and `held_devices.rs` in `crates/rustynes-core/tests`, `app/vs_tests.rs` of the desktop,
  and those of the libretro core, the phones' bridge and the exporter whose names have `gun`,
  `vs_notice` or `vs_games`.
- **Not tried:** a commercial game with this gun. None was at hand but one converted for the
  home console, which reads the NES Zapper.
