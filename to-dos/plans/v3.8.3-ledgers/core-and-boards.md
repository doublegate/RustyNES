# v3.8.3 ledger: the emulation core and the boards

Two read-only audits of v3.8.2 (`d26bd97e`), each checked by the other's author, and what
became of every finding. The verdict in a row was reached by reading the code, not taken
from either report. IDs: `CX-CO` and `CX-BO` are Codex's core and boards reports, `AG-CO`
and `AG-BO` Antigravity's; `CX+` and `AG+` are the numbered items each checker added to the
other's report ("Missed by the report"), with `core` or `boards` for the report they were
added to. Antigravity's own numbers for the core ones, `MIS-01` to `MIS-06`, are given too.
`AG-UN` is Antigravity's report on unfinished work; its other items are in the desktop, platform and
tooling ledgers.

"Moves output" means a frame, a sample or a bus cycle can differ from v3.8.2. Those are on
the epoch branch, which lands with emulation epoch 16; the others are on the main branch.

## The core

| Finding | Severity | Verdict | What became of it | Moves output |
| --- | --- | --- | --- | --- |
| `CX-CO-01`, `AG-CO-02`: a cabinet's state whose consoles stand far apart hangs the frame loop | high | real | It loads, and each call of `run_frame` lets the console behind catch up by 150,000 cycles (about five frames) and the instruction that crosses them. (First it was refused unless a console had jammed, which also refused the state of a cabinet reset after a jam; review on #859.) | no |
| `CX-CO-02`, `AG-CO-01`: Reset keeps the interrupt latches `step` goes by | high | real | Dropped; the NMI pin's last level is kept, so a line that was asserted before is no new edge | yes |
| `CX-CO-03`, `AG-CO-06`: a second sample rate in the state is not checked, and the next power cycle uses it | high | real | It has to be the resampler's, and no more than the region's clock | no |
| `CX-CO-04`, `AG+core MIS-03`: two headers that build different machines share an identity (EPSM, NES 2.0, PRG-NVRAM) | medium | real | The board description carries the header's format, and names the difference. A movie of before reads and says nothing about it | movie and netplay identity |
| `CX-CO-05`: a palette file changes what a light gun sees | medium | real | The gun sees the chip's own colours | with a palette file and a gun |
| `CX-CO-06`: a Dendy's sound is made at the NTSC clock | medium | real | Its own clock, also for older states | yes, Dendy |
| `CX-CO-07`, `CX+core 1`: the extra-scanline overclock gives one line fewer | medium | real | As many as asked for | with the option |
| `CX-CO-08`: a step back shows the picture after the state it lands on | low | known | By design, and said in `Nes::rewind_step_back`: a ring entry holds no picture, and the one shown is the frame that starts there. What an HD pack reads beside it now belongs to that picture | no |
| `CX-CO-09`: a short movie file asks for a very large table | medium | real | A limit on what a movie decodes to, its events included, checked before anything is reserved | no |
| `CX-CO-10`, `AG+core MIS-05`: a load that fails loses the sound not yet played and the disk's refusal | medium | real | Both are kept through every rollback, that after a movie included | no |
| `CX-CO-11`, `CX+core 2`: an overclocked cabinet's frame is cut off, and a part of one is kept to go back to | low | real | The limit follows the overclock; only whole frames are kept | with the option |
| `CX-CO-12`: a console built with a power-on fill starts with it on the bus, one power cycled with it does not | low | real (an audit of v2.9.9 had dismissed it) | Neither does | a reset vector where nothing answers |
| `CX-CO-13`, `AG-CO-11`: the HD records and the debugger name the wrong tile or row | medium | real | The row is the fetched one; the second tile of the shifters is named where fine X has crossed into it | no |
| `CX-CO-14`: the state trace's records carry the cycle before | low | real, as a wrong description | The text was put right and not the stamp: the co-simulation joins on the number as it is | no |
| `CX-CO-15`: the tape runs faster under a CPU overclock | low | real | It runs in the console's time | with both options |
| `CX-CO-16`: the NSF ripper copies the call chain at every instruction | low | real | Only for a write that needs one | no |
| `AG-CO-03`: a frame counter position past its sequence | high | real | Refused, by the region's sequence | no |
| `AG-CO-04`, `AG+core MIS-02`: a tape in a state, or a cycle count, makes the next `$4016` write fill hours of tape | high | real | The clocks of a state are held to each other, and the fill is done by bytes with one bound | no |
| `AG-CO-05`: the TAS history loses states when one is stored out of order | high | real | Storing one out of order loses no other. The history still drops states when it is over its size | no |
| `AG-CO-07`: Reset after a load forgets the mode of the last `$4017` | medium | real | Taken from the mode the state holds | yes |
| `AG-CO-08`: a Famicom's Reset is 27 PPU dots | none | refuted | Pinned by a test since v3.8.0: 8 cycles of reset and the divider's restart, on a PPU that runs on | no |
| `AG-CO-09`, `AG+core MIS-04`: Reset leaves a DMC DMA in progress | medium | real | Cleared, with the APU's own request | yes |
| `AG-CO-10`: Reset leaves latches of the PPU's fetches | low | partly: the stale pattern address is real, what it was said to do to sprites is not | The latches are cleared, as at power-on (`BestEffort`: no page says) | yes |
| `AG-CO-12`: tuning values and a log for the whole process | low | partly | The log ran in every build after 73 seconds and is off now. The tuning values stay: tests set them, and the core only reads them | no |
| `AG-CO-13`: the co-simulation's C interface panics on a port above 3 | low | real | Ignored | no |
| `AG-CO-14`: what the state fuzz target does not reach | low | real | It strobes `$4016`, attaches a tape, resets and power cycles; a second target loads cabinets | no |
| `CX+core 3`: the debugger's record names tiles of the moment before a load | medium | real | The background's are found again from the scroll; the sprites' are unknown | no |
| `CX+core 4`: a breakpoint is stepped over after a jump in time | low | real | Forgotten at a reset, a power cycle and a load | no |
| `CX+core 5`: a counter of the TAS history overflows | low | real | Saturates | no |
| `CX+core 6`: the bus takes any overclock factor | low | real | Limited where it is set | no |
| `AG+core MIS-01`: a power cycle leaves the Disk System and the NSF player as they were | high | real | With `CX-BO-02` below | yes |
| `AG+core MIS-06`: the palette indices of the picture before a load stay | low | real | Found from the loaded picture's colours | no |

## The boards, the loaders and the packs

| Finding | Severity | Verdict | What became of it | Moves output |
| --- | --- | --- | --- | --- |
| `CX-BO-01`, `AG+boards 1`: a debugger's read changes the game (mappers 19, 234 and 303, and the NSF player) | medium | real | `Mapper::cpu_peek`; a test asks some 7,000 images | no |
| `CX-BO-02`, `AG+boards 2`: the Disk System and the NSF player across a power cycle | medium | real | `Mapper::power_cycle` puts them back; the disk stays as it is, unsaved writes too | yes |
| `CX-BO-03`, `AG-BO-06`: PNG files of packs whose decoded size is not what was reckoned | medium | real | Every colour type and depth is made RGBA, and the size checked | no |
| `CX-BO-04`: an MMC1 board with two RAM chips keeps the one without a battery too | low | real | The second chip has the battery (kevtris, from a cartridge; the wiki's *MMC1*, board notes). Bank 1 is the save, bank 0 is volatile; files with both load. SZROM's second bank, which could not be reached, is built with it (`T-MMC1-SOROM-NVRAM-BANK`, `docs/mappers.md`) | such boards |
| `CX-BO-05`: a refused cheat takes the saved ones with it on Android | high | real | They stay (came with #856, which mends the same fault) | no |
| `CX-BO-06`, `AG-BO-08`, `AG+boards 5`: NES 2.0 sizes misread by the game database and the cheat lookup | medium | real | One reading of the size fields for all | no |
| `CX-BO-07`: bus-conflict submappers of mappers 2, 3 and 7 | medium | real | Followed | NES 2.0 images that state one |
| `CX-BO-08`: a VRC4 without RAM gets it with the W bit | low | real | None | NES 2.0 images that state none |
| `CX-BO-09`, `AG-BO-04`: UPS patches that change the last byte are refused | medium | real | Taken; the records end where the footer starts | no |
| `CX-BO-10`, `AG-BO-01`, `AG+boards 4`: banks with no number in images between two powers of two (MMC3, UxROM, CNROM, 185) | medium | real | The mirroring rule the other boards had | such images |
| `CX-BO-11`: the pack builder writes what the loader refuses | medium | real | A recording with more tiles than one sheet may have is written as several sheets of up to 32,768 tiles | no |
| `CX-BO-12`: parallax and conditions read at another moment than the picture's | medium | real | Taken with the picture, under run-ahead and in the rewind too | no |
| `CX-BO-13`: the Namco 163's write protection | low | real | Built from the page. It starts writable, by assumption | yes, mapper 19 |
| `CX-BO-14`: every addition is looked at for every pixel | low | real | Once a tile and picture | no |
| `AG-BO-02`: QD disk images lose every block after the first | medium | partly: some CRC bytes read as further blocks | The CRCs are taken out; a side without them is taken as before | such images |
| `AG-BO-03`: 248 of 256 KiB of CHR-RAM cannot be reached (176, 268) | medium | real | Banked, as much as the header states | such images |
| `AG-BO-05`: most of the VRC6's `$B003` | medium | real | All of it. The licensed games use one mode and the RAM bit. One homebrew demo writes a style (`$04`) whose nametables the page has the other way round, and shows the seam it would show on the board. The page as of 2026-12-28 confirms it: with bit 5 clear CIRAM A10 is the register's own lowest bit, and column "2, 3, or 4" gives R6, R7, R6, R7 | mappers 24 and 26 |
| `AG-BO-07`: UNIF: one screen taken for four, RAM on multicarts without, sizes that wrap | medium | real | All three; the header cannot say one screen, so that is horizontal | such files |
| `AG-BO-09`: a mapper number above 255 cut to eight bits | medium | real | The header becomes NES 2.0 | no |
| `AG-BO-10`: chips of an NSF with several answer each other's ports | medium | real | Each has the lowest addresses alone, the VRC7 too | such tunes |
| `AG-BO-11`: a pack's archive reserves what it says, and is cut without a word | medium | real | Read within a limit, and refused past it | no |
| `AG-BO-12`: RAM sizes the header cannot say, and editor fields that wrap | low | real | Limited to what can be written | no |
| `AG-BO-13`: a zipped NSFe does not open on the desktop | low | real | It does | no |
| `AG+boards 3`: an MMC1 that states no RAM gets 8 KiB | low | real | None, unless there is a battery | NES 2.0 images that state none |
| `AG+boards 6`: netplay reads one of a pack's seven sound registers | low | real | All seven | no |
| `CX+boards 1`: disabled MMC3 RAM reads 0 | medium | real | Open bus | yes |
| `CX+boards 2`, `CX+boards 3`: UNIF's TKSROM and NINA-001 are other boards | medium | real | Mapper 118, and mapper 34 submapper 1 | such files |
| `CX+boards 4`: a low NSF program cannot be written to | medium | real | It is in the RAM there | such tunes |
| `CX+boards 5`: trainers are skipped | medium | real | At `$7000` where the board has RAM there | images with one |
| `CX+boards 6`: the header editor cuts numbers | low | real | Its ranges follow the format | no |

## Tickets taken with them

| Ticket | Verdict | What became of it | Moves output |
| --- | --- | --- | --- |
| `T-MMC5-SPLIT-PREFETCH-ROW` | matches | `Talk:MMC5`, pins 29 and 30: the split's line counter goes up at PPU cycle 336, after the two tiles in question. An editor's analysis, not a recording. A test holds the two columns | no |
| `T-DATACH-SHARED-MAIN-UNIT`, `AG-UN-16` | built | One file for the main unit's memory; the last game that changes it wins. Each byte has one home: a game's own save keeps the 256 bytes it had before v3.8.3, unchanged, so opening a game replaces nothing. (Two earlier designs of this branch kept the memory in both files and joined them; each review of #859 found another way to lose one of them.) A file that cannot be read or has a wrong length is not written over, and the player is told; of a libretro `.srm` the frontend takes care, and the core copies one before the shared memory first replaces its bytes, unless those are all zeros or all `$FF`, which nobody has used | no |
| `T-HDPACK-CONTENT-AT-FETCH`, `AG-UN-08`, and item 4 that Codex's check added to Antigravity's report on unfinished work (the HD-Pack Builder) | built | A tile's bytes are those of its fetch, for the Builder too | no |
| `T-HDPACK-RESTORE-PREFETCH` | built | The waiting tiles are named again after a load, where the pattern in the shifters is still that of the tile there now | no |
| `T-DUALSYSTEM-REFUSED-LOAD-HISTORY`, `AG-UN-10` | built | A refused load keeps both consoles' histories | no |
| `T-EPOCH15-FOLLOWUPS` | built; one limit stays | An ADC on a kept place can still come out a page off: the byte does not say which way. The likelier reading is taken, and the call's return puts a wrong one right (`stack_follow.rs`) | no |
| `T-FDS-WRITE-CORNERS`, `AG-UN-09` | done | Brad Taylor's *FDS technical reference* says what the drive records, which decides the first three (`docs/accuracy-ledger.md`, "The corners of a disk write"). The mark that the disk has changed is set early on purpose, so that a host tries again when a game is closed inside a write; `$4023.D1` stays as it is, on a hardware test | programs that write so |
| NSF2's timer interrupt and non-returning INIT | built | Also the suppressed PLAY and the program's length | such tunes |
| `$4083` bit 7 of the Disk System | changed, `BestEffort` | The documents contradict each other; the later one was measured with the chip's test registers and an oscilloscope, and is followed: both envelopes run four times as fast (`docs/accuracy-ledger.md`). A recording from the machine would still be welcome | Disk System games that rest that way |

## The wiki copy of 2026-12-28

Statements of the refreshed pages that the boards did not follow, each read on its page.

| Page | What became of it | Moves output |
| --- | --- | --- |
| *MMC5*, "CHR select": the bank registers are ten bits, put together at the write | Built (save state v10) | a program that changes `$5101` and not its banks |
| *INES Mapper 019*: `$5800` bit 7 reads pin 22, 0 | Built; a test had held the opposite (`docs/accuracy-ledger.md`) | a program that uses the bit |
| *Color Dreams*: submapper 1 has no bus conflicts | Built; submapper 0 keeps them | NES 2.0 images that state it |
| *Taito X1-005*: the registers at `$7E7x`, none at `$7EF7` | Built | a program that writes there |
| *INES Mapper 117*: any `$E000` write acknowledges | Built | neither of its two dumps, in two minutes of play |
| *NSFe*: `RATE`, `BANK`, mandatory chunks, `INFO` first and nine bytes | Built | such files |
| *INES Mapper 019*: reads of `$5000-$5FFF` do not acknowledge the interrupt | Built (`T-N163-IRQ-READ-ACK`) | none of the four staged images |
| *INES Mapper 019*, CHR-RAM alone; *Taito X1-005*, one RAM register | Not built: `T-N163-CHR-RAM-CIRAM`, `T-X1005-RAM-ENABLE` | would |
