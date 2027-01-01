# v3.8.4 ledger: the emulation core, the boards and the parsers of game files

Two read-only audits of v3.8.3 (`8e640e65`), each checked by the other's author, and what
became of every finding. The verdict in a row was reached by reading the code and, where the
row says so, by a test that failed first. IDs: `CX-CO` and `CX-BO` are Codex's core and boards
reports, `AG-CO` and `AG-BO` Antigravity's, `CX-CH`, `AG-CH`, `CX-UN` and `AG-UN` the reports on
changes and on unfinished work, of which only the rows of these crates are here. `CX+` and `AG+`
are the numbered items each checker added to the other's report, with `core` or `boards` for the
report they were added to.

"Moves output" means a frame, a sample or a bus cycle can differ from v3.8.3. Those are on the
epoch branch, which lands with emulation epoch 17; the others are on the main branch.

## The core

| Finding | Severity | Verdict | What became of it | Moves output |
| --- | --- | --- | --- | --- |
| `CX-CO-01`: an overclocked CPU's sprite DMA writes bytes twice | medium | real | The DMA engine steps with the stock cycle; the DMC's DMA too. All 256 bytes and the length are tested at x1 to x4 | yes, overclocked only |
| `CX-CO-02`, `CX-CH-02`, `AG-CH-02`, `AG-BO-02`: a trainer is wiped by the power-on of a movie, a netplay match or a race | high | real | It is put back wherever the save data is cleared, on every board and in the FFE ones' window | yes, with a trainer only |
| `CX-CO-03`, `CX-CH-07`: a palette file put on or taken off, or a restore, changes what a light gun sees | medium | real | The gun goes by the chip's colours from the first palette file of a session on. A state saved in mid-picture under one file and loaded under another is still read by its colours until those rows are drawn again: the state does not hold the indices | yes, with a palette file and a gun only |
| `CX-CO-04`, `CX-CO-05`: clocks a state may hold, and the next state may not | medium | real | One limit for loading, a higher one for a running console's own rollback, checked in the bus as well as in `Nes` | no |
| `CX-CO-06`: a sprite-evaluation state that its own next save cannot hold | low | real | Refused at load | no |
| `CX-CO-07`: a sample rate that makes a console unable to load its own state | low | real | Clamped where the APU is made, with the same bounds the state has | no |
| `CX-CO-08`: a cabinet with two overclocks runs one console frames ahead | medium | real | They are held together by the master clock | yes, with two different overclocks only |
| `CX-CO-09`: a jammed console fills the rewind history with one state | medium | real | A jammed console that stood still adds nothing | no |
| `CX-CO-10`: the co-simulation's instruction step leaves out stalled cycles | low | real | They are counted; the sibling sees it at its next re-pin | no |
| `CX-CO-11`: TAS history inserts decompress the same frames again | low | not measured | Left: a performance change needs a measurement first. Ticket proposed | no |
| `AG-CO-01`: a small movie file of another emulator allocates hundreds of MiB | high | real | More than 4,194,304 frames are refused in all five importers, before a frame is built | no |
| `AG-CO-02`: a damaged VRC7 state overflows the synthesizer | high | real | The level is bounded | no |
| `AG-CO-03`: a read halted by the DMC passes over the PPU's mirrors and the Four Score | medium | real | Mirrors repeat as the register, and the adapter moves with the pad. Devices that have a port to themselves are not clocked, as before: the halted read is one long read to them (`AG`'s proposal to clock every device was refuted by the cross-check) | yes |
| `AG-CO-04`: a rewind step leaves event breakpoints armed | low | real | Fixed | no |
| `AG-CO-05`: a cabinet's step back leaves out three things `Nes` does | low | a third is real | The picture's indices are worked out. The generation count and the breakpoint skip are as documented for a quiet rewind | no |
| `AG-CO-06`: the trace is not in order after a power cycle or a loud restore | low | half real | Cleared at a power cycle. After a loud restore the only consumer checks for it | no |
| `AG-CO-07`: the fetch trace leaves out the sprite pattern fetches | low | real, documents only | The documents claimed them. Adding them would move the sibling's goldens: the ticket stays | no |
| `AG-CO-08`: a PPU-read event on `$2002` is lost with sprite 0 hit set, and on mirrors | low | real | Fixed | no |
| `CX+ core 1`: Four Score's position restarts on a write that is no strobe | medium | real | Only a write with bit 0 set loads the adapter | yes |
| `CX+ core 2`: VRC7 prescaler | medium | real | With `CX-BO-08` | no |
| `CX+ core 3` to `5`: DMC DMA events, Four Score peeks, `$4015` as the debugger sees it | low | real | Fixed, each with a test | no |
| `CX+ core 6`: a refused VRC7 state is half loaded | low | real | Checked before the first write | no |
| `AG+ core 1`, `2`: palette indices after a cabinet's step back, and after a quiet restore without a picture | medium, low | real | Fixed; the second is part of `CX-CO-03` | the second, as there |
| `AG+ core 3`: a state's PPU or APU section of another region | low | real | Refused | no |
| `AG+ core 4`, `5`: taking the overclock off, and the EPSM's delayed edge under one | low | plausible, not settled | Left: ticket proposed | no |

## The boards and the parsers

| Finding | Severity | Verdict | What became of it | Moves output |
| --- | --- | --- | --- | --- |
| `AG-BO-01`: small NES 2.0 ROMs panic in 30 mappers | high | real | The 25 mapper numbers that panicked get such a chip repeated to the length they need (`least_rom`), and no other board does: filled up for all, chips of three banks came out in another order on more than 60 numbers (review of #869). Compared with v3.8.3 over the sweep's 8,532 images that ran, every byte read is the same. The sweep builds and runs every mapper number with odd sizes: 449 panics before, none now | no (they did not run) |
| `CX-BO-01`, `AG+ boards 2`: a disk save with a side missing replaces the disk | high | real | Refused as damaged and kept aside, on the desktop, in the libretro core and on the phones | no |
| `CX-BO-02`, `AG+ boards 1`: a VRC7 state can bring sound of another timeline | medium | real | The synthesizer is rebuilt from the registers where the state has no tail for it | no |
| `CX-BO-03`, `CX-BO-11`, `CX+ boards 4`: the game database editor writes back a wrong mapper, and cuts numbers off | medium | real | It starts from what is in force, and says that a number is out of range | no |
| `CX-BO-04`: 256 KiB of CHR-RAM is lost by a UNIF file or a database correction | medium | real | One rule for it, used by all three | yes, mappers 176 and 268 without CHR-ROM |
| `CX-BO-05`, `AG+ boards 3`, `CX+ boards 2`: RAM that is not at `$6000`, for a trainer and for the libretro memory map | medium | real | Five boards name their address; a sweep of all of them holds each to the bus. A trainer goes to `$7000` on the bus or nowhere | the trainer's place |
| `CX-BO-06`: a Datach erase after an established shared save is lost | medium | real | What was recorded last decides, not whether the memory is blank | no |
| `CX-BO-07`, `AG-BO-03`, `AG+ boards 4`: a correction makes a dirty iNES 1.0 header into another board or a cabinet | medium | real | One promotion, from the parsed header. The RAM it states is what iNES 1.0 implies; `AG`'s other proposal for it was not taken, a game would lose its save | yes, dirty headers with a correction only |
| `CX-BO-08`, `CX+ boards 1`: VRC6 and VRC7 prescalers | medium | real | 1 to 341, as in the VRC4. Three more counters of the kind (mappers 42, 50, 253) were found by the new sweep | no |
| `CX-BO-09`: an HD pack's sound registers answer on boards that have none there | low | real | Only a value something drives counts | no |
| `CX-BO-10`: Namco 163 mirrors beside other chips in an NSF | low | real | None, for reads as for writes | yes, such tunes only |
| `CX-BO-12`: collecting an HD pack's watched addresses is quadratic | low | real | A set | no |
| `CX-BO-13`, `AG-BO-10`: a BPS patch reads into its checksums | medium | real | The body ends before them | no |
| `CX-BO-14`, `CX-UN-06`, `AG-UN-04`, `AG+ boards 5`, `T-X1005-RAM-ENABLE`: the X1-005's RAM enable, and what it reads below `$8000` | medium | real | One register at its four addresses, on mappers 80 and 207; open bus elsewhere. States keep their layout | yes |
| `CX-BO-15`: a damaged OGG file loops a fragment | low | real | It is silent, and one cut short too (review of #869) | no |
| `AG-BO-04`: UNIF boards built as others | medium | real | TR1ROM, TVROM, HKROM, SEROM and its kin, BF9097, IREM-HOLYDIVER, JF-16 | yes, those files only |
| `AG-BO-05`: Quick Disk images cannot be picked | medium | real | They can on the desktop, in the browser, in archives, on the phones and in the libretro core's list | no |
| `AG-BO-06`: mapper 35 has no work RAM | medium | real | It has, and 90, 209 and 211 where an NES 2.0 header says so | yes |
| `AG-BO-07`: MMC1 submapper 5 banks its PRG-ROM | medium | real | It does not any more | yes |
| `AG-BO-08`: MMC5 pulses silent at a period under 8 | medium | real | They sound | yes |
| `AG-BO-09`: a power cycle forgets an unfinished disk write | medium | real | It is remembered | no picture or sound; the epoch branch has it because the disk differs |
| `AG-BO-11`: large offsets in an HD pack overflow | low | real | They saturate | no |
| `AG-BO-12`: VRC2 of 23.3 and 25.3 decode the VRC4s' lines | medium | real | Two lines | yes |
| `AG-BO-13`: VRC6 has RAM an NES 2.0 header denies | low | real | None; the state's layout is unchanged | yes |
| `CX+ boards 3`: MMC1 states leave out the filter of consecutive writes | medium | refuted | A state is taken between instructions, and every instruction begins with a read, so the write after a load is never the next cycle | no |
| `CX+ boards 5`: an HD pack with sound declarations only is reported as loaded | low | real | Left: ticket proposed | no |
| `CX+ boards 6`: four boards still wrap an odd number of banks | low | real | 7, 11, 34, 88 and its kin repeat the last ones | yes, such images only |

## Unfinished work

| Item | What became of it | Moves output |
| --- | --- | --- |
| `CX-UN-07`, `AG-UN-05`, `T-UNIF-SXROM-RAM` | 32 KiB in four banks. A `.sav` or state from before, 8 KiB that all four were, goes into each | yes |
| `CX-UN-11`, `AG-UN-06`, `T-NSF2-METADATA` | The metadata of an NSF2 is read as an NSFe's. A program longer than the file, or a mandatory chunk that is not known, is refused | no |
| `CX-UN-12`, a part of `T-DEBUG-REVIEW-774` | The ripper prefers a driver that comes again to the setup code | no |
| `T-N163-CHR-RAM-CIRAM` | Settled by the wiki's page: values `$E0` and up reach CIRAM beside CHR-RAM as beside CHR-ROM. No cartridge of the kind is known | yes, such images only |
| `#864`'s last review, two suggestions | Taken | no |

## The review of #869

| Point | Verdict | What became of it |
| --- | --- | --- |
| A VRC7 state cut in the synthesizer's part panics | refuted | The whole length is compared with the sum of the parts first. A test cuts a state at every byte; the leftover check that misled is gone |
| A user row with a number that cannot be read loses it at the next save | real | The row is kept as it is and corrects nothing |
| The `.fcm` importer builds most of a movie it then refuses | real | The stream's length is added up first: 704 MiB at the peak before, 78 bytes now, and the text formats count their lines |
| A small chip filled up for every board changes images that ran | real | Above, `AG-BO-01` |
| Sprite evaluation's byte index has to agree with the copy's place | refuted | A copy ends by the place, and with OAMADDR off a multiple of four every pair occurs. A test runs a line from each state that loads |
| 1 to 7 bytes behind mandatory NSF2 metadata | real | Refused |
| The size sweep never wrote below `$C000` but in `$4020-$7FFF`, and tried submappers 0 to 6 | real, a test's | It writes over all of `$4020-$FFFF` with all 16 submappers |
| An `.fcm` cut inside its last record is taken as a shorter movie | real, new in this branch | Refused, as before |
| After "Reset to Default" the database editor leaves out corrections the player's entry had replaced | real | Shown for an iNES 1.0 image. Where the player's entry itself made the header NES 2.0, they come back with the next load |
| A cabinet's console without the shared RAM reads it as driven, for HD audio | real | It floats |
| Checks of small ROMs in every board's constructor in place of the table in `parse` | not taken | A redesign over some 170 boards; the constructors are public, but nothing here builds a board past `parse` from a file. A ticket if it is wanted |

## After #869

| Point | What became of it |
| --- | --- |
| A chained Ogg file cut in its second stream plays, on the strength of the first one's end | Each stream needs its own end, and its own beginning, and nothing but zeros or a tag stands behind them |
| `small_rom_banks.rs` would not see a wrong offset inside a KiB | The chip's bytes depend on every address bit, and whole windows are compared |
| An `auth` chunk with fewer than three strings takes the header's other names away | They stay |
| "Longer than 19 hours" is NTSC's figure | The text has the frames, and the hours of 60 and of 50 frames a second |
| A mapper out of range was dropped and its submapper written | Both are dropped |
| The MiSTer core's 64 KiB save of an MMC5 with an iNES 1.0 header was refused | It loads, and what is saved from then on is 64 KiB too. A game that loaded 8 KiB, or nothing, goes on with 8 |
| A power cycle built such a board again for 8 KiB | It keeps the save and its length |
| A region or submapper correction makes the header NES 2.0, and the file was refused | It loads under every header |
| RetroArch hands over as much of a `.srm` as it is given room for | There is room for 64 KiB, always, where the header is iNES 1.0; such a `.srm` is 64 KiB from then on |
| Four bytes of an `.fcm` could claim the longest movie, 235 MB of it | A little over an hour, and four seconds more for each byte, is as far as input goes without buttons. Bytes behind the movie do not count, and the sum does not wrap where a `usize` has 32 bits |

## What was found on the way

- **A sweep of save states** for every board, each byte changed: 2.2 million states. It found the
  three counters named above.
- **Two fuzz targets** go further than before: every mapper number and ROM size, and states of nine
  boards, the VRC7 among them.
- Of the first version of the rewind fix the run-ahead test found that it left the power-on state
  out of the history. That is corrected on the branch.
