# v3.8.3 ledger: the desktop application

Two read-only audits of v3.8.2 (`d26bd97e`), each checked by the other's author, and what
became of every finding. The verdict in a row was reached by reading the code, not taken
from either report. IDs: `CX-DE` is Codex's desktop report, `AG-DE` Antigravity's;
`AG+desktop M-01` to `M-06` are the items Antigravity's check added to Codex's report and
`CX+desktop 1` to `6` those Codex's check added to Antigravity's, in the order they are
listed there. `CX-UN` and `AG-UN` are the desktop's share of the two reports on unfinished
work.

"Test" names what failed before the fix. No frame, sample or bus cycle of the emulated
console moves in any row.

## Work that was lost

| Finding | Severity | Verdict | What became of it | Test |
| --- | --- | --- | --- | --- |
| `CX-DE-03`, `CX+desktop 2`: opening the disk that is running loads its save from before the last write | high | real | The outgoing game's last write is made, and the game held still, before the new one's files are read | `app/leave_tests.rs` |
| `CX-DE-04`, `CX+desktop 3`: a last battery or disk write that fails is dropped with the game | high | real | Quit, Close ROM and opening another game stop and ask: try again, or leave without it | `app/leave_tests.rs` |
| `CX-DE-05`, `AG-DE-02`: quitting throws away a movie and an A/V recording | high | real | The same question has a row for the movie, the TAStudio project and the HD pack being built; the A/V recording is finished | `app/leave_tests.rs` |
| `AG+desktop M-01`: the clean-up on quitting may never run | high | real | One `shut_down`, called from every way out, once | `app/leave_tests.rs` |
| `AG+desktop M-03`: an A/V recording goes on into the next game | medium | real | It ends with its game | `app/leave_tests.rs` |
| `AG+desktop M-06`: quitting drops the tiles an HD pack has collected | medium | real | A row in the question | `app/leave_tests.rs` |
| `CX+desktop 1`: F7 throws away a movie being recorded | high | real | F7 and F8 are refused while a movie records, in a race or in netplay, and say so | `a_movie_key_does_not_end_a_recording` |
| `CX+desktop 6`: a movie that cannot be saved is gone | medium | real | It is kept and can be saved elsewhere; at the end it goes to the data folder's `recovered/` | `app/leave_tests.rs` |
| `CX-DE-06`: "That's not me" deletes a newer map of another window | high | real | Only the map that was answered about is removed | `race/store.rs` |
| `CX-DE-07`: a run that was saved is deleted when the last step of saving it reports an error | high | real | The recording is looked at first; only an empty claim is removed | `race/store.rs` |
| `CX-DE-12`, `AG-DE-05`: two recorders write the same temporary files; known names are opened | high | real | A name for each recording, files made new or not at all | `av_record.rs` |
| `CX-DE-13`: an A/V write error destroys the recording | high | real | It ends there, the player is told, and what was captured is encoded, or kept if that fails | `av_record.rs` |
| `CX-DE-14`, `AG-DE-05`: a sound-only recording writes the picture too | medium | real | Only what is asked for is written | `av_record.rs` |
| `CX-UN-16`: "That's not me" races with another window's answer | medium | real, the same as `CX-DE-06` | As there | `race/store.rs` |

## Achievements, timers and frames

| Finding | Severity | Verdict | What became of it | Test |
| --- | --- | --- | --- | --- |
| `CX-DE-01`, `AG-DE-01`: the first frame after a saved login runs with cheats | high | real, for the frames before the first publish | What holds is published when the emulation thread starts and as a game is installed. The maintainer's rule of v3.8.2 is as it was: hardcore counts when logged in, or while a saved login is tried | `the_first_threaded_frame_of_a_saved_login_is_in_hardcore` |
| `CX-DE-08`, `CX+desktop 4`: a rewind step is a frame played, to achievements | high | real | Each finished forward frame is evaluated, and nothing else is | `a_frame_is_over_once` |
| `CX-DE-09`, `CX+desktop 5`: frames caught up in one turn are evaluated once, on later memory | high | real | Each leaves a copy of the memory achievements read; all are evaluated in order. Other addresses are kept with the frame once an evaluation has read them | `each_frame_of_the_thread_is_evaluated` |
| `CX-DE-10`, `AG-DE-07`: a speedrun timer sees a frame a breakpoint stopped inside | medium | real | It waits for the end of the frame | `a_frame_is_over_once` |
| `AG+desktop M-04`, `AG-DE-07`: RAM cheats and lag frames count on such a frame | medium | real. Edits made in the debugger go in when the game goes on, which is what they are for | As above | `a_frame_is_over_once` |
| `CX-DE-17`: mouse motion is used again or lost | medium | real | A sum, from which one frame takes | `mouse_motion_is_taken_once` |

## Netplay

| Finding | Severity | Verdict | What became of it | Test |
| --- | --- | --- | --- | --- |
| `CX-DE-02`: the microphone key parts the peers | high | real | Nothing of one side's own is put into the console while netplay runs it | `netplay_has_the_console_to_itself` |
| `AG+desktop M-02`: so does a mouse, light gun, mat or keyboard | high | real, and Four Score, DIP, console model, PPU and OAM settings too | The devices rest, and the settings wait until the session is left | `netplay_has_the_console_to_itself` |
| `CX-DE-15`: a session asked for from a paused game has no sound | medium | real | The pause ends with the request, and is back if nothing comes of it | `a_pause_gives_way_to_netplay` |
| `CX-DE-18`: direct Spectate waits for ever for a stream no RustyNES host sends | medium | real | The window says who it is for; the game is left alone until there is a match; after 15 s without one it says so. A host that sends to direct spectators is not in it: the relay is that way | `a_match_that_never_comes_costs_the_player_nothing` |
| Item 3 that Codex's check added to Antigravity's report on unfinished work: a spectator can miss that the match ended | low | real | The relay's close is kept until the frames before it are shown | `a_relay_that_closed_is_told_after_the_last_frame` |
| `AG-DE-08`: refusals are on stderr, or nowhere | medium | real | On the status line, or below the field | `a_refusal_is_shown`, `a_field_that_does_not_do_is_named` |
| `AG-DE-10`: Netplay and Turbo settings are not kept, and the address to watch comes back | medium | real | Saved when changed; filled in once | `changes_are_saved_and_the_address_stays_empty` |

## The window

| Finding | Severity | Verdict | What became of it | Test |
| --- | --- | --- | --- | --- |
| `AG-DE-03`: a Vs. DualSystem cabinet is "no ROM loaded" | high | real | The shell asks whether a game is loaded and not whether one console is. Reset reaches both, a screenshot shows both | `app/cabinet_tests.rs`, `a_dual_cabinet_is_a_loaded_game` |
| `CX-DE-11`: a game of another region keeps the display's rhythm of the last | medium | real | Resolved again when the rate differs | `a_game_of_another_region_is_paced_anew` |
| `CX-DE-16`, `AG+desktop M-05`: a key or button stays held behind a window, or when the focus is lost | medium | real | A release always counts, and all are let go with the focus | `nothing_stays_held_behind_another_window` |
| `AG-DE-04`: the Save States window reads eight files in the interface pass, also under the lock | medium | real | Read before the pass, without the lock, up to 64 MiB each | `no_panel_does_its_own_file_work` |
| `AG-DE-06`: `emu:setScreenBuffer` is never seen | medium | real | Shown in the redraw it was called in. The composite filters draw from palette indices and still show the game; `docs/scripting.md` says so | `what_a_script_paints_is_shown` |
| `AG-DE-09`: failures of a project save, a disk save and the movie keys are on stderr only | medium | real | On the status line; a disk save's first failure of a run | `app/leave_tests.rs`, `emu.rs` |
| `AG-DE-11`: the shortcuts window shows old keys for the mat and the keyboard, and lacks some | low | real | The keys as bound, the speed keys and the microphone | `the_shortcuts_window_shows_the_bound_device_keys` |
| `AG-DE-12`: "Fast Forward (hold Tab)" can be clicked and does nothing | low | by design | The row names the key, which has to be held; a click has no end to hold until. Left as it is | none |

## Unfinished work, and tickets

| Finding | Verdict | What became of it |
| --- | --- | --- |
| `CX-UN-05`: the NSF ripper verifies a recording that stops early | real | It has to run to the end, make about the calls that are due (`docs/audio-stems.md` has the allowance), and write in at least one |
| `CX-UN-08`: HD pack conditions read the banks of the frame's end | real | Done with the core and the boards (#859, `core-and-boards.md`) |
| `CX-UN-09`: one setting of the wrong kind puts all back to their defaults | real | It costs that setting; the file is copied first |
| `CX-UN-12`: the ripper goes through the whole run once for each frame | real | Once |
| `CX-UN-13`, `AG-UN-11`: the ripper drops an init that only writes `$4015`, and takes one in RAM (`T-DEBUG-REVIEW-774`) | real | Both fixed |
| `AG-UN-11`, the rest of `T-DEBUG-REVIEW-774` and `T-EPOCH15-FOLLOWUPS` | real, open in part | The stack follower's items were done with the core. Open: a `PLA` at the top of a fresh stack before a `JSR`, a setup routine called in more frames than the driver, and the three cases of the Lua debugger |
| `AG-UN-12`: the TAStudio cell callbacks are never asked (`T-LUA-TAS-CELLS`) | real | They are, between two passes |
| `T-NETPLAY-PING` | done for the desktop | Measured by the sealed UDP transports, without a new protocol number. Open: Android and iOS, where the bridge still returns no `ping_ms` during a match (`Transport::round_trip` has it) |
| `T-RACE-BENCH-FOLLOWUPS`, `T-GFX-SHADER-COUNT` | done | |
| `T-FRONTEND-REVIEW-834` | done, but for two | Open, for v3.8.4: the frame dumps of the test harness still go to a fixed folder under `/tmp`, and the arithmetic on an HD pack's coordinates on a 32-bit target was not looked at again |
| `T-FINDER-FOLLOWUPS` | in part | Open: a camera shift over the seam (needs a recording that shows it), a witness with nothing in common, `Follower::step`'s allocation (needs a measurement) |
| `T-MARK-FOLLOWUPS` | in part | Open: what changes which answer is found (the order in `Solver::held`, the reasons of `first_to_race`), which needs the recordings measured again, and the tidying from #840 |
