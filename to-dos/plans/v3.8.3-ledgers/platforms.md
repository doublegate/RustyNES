# v3.8.3 ledger: browser, phones, RetroArch, services

One row for each distinct defect, for the reports of the platform area and for the
browser, phone, netplay-on-phones, RetroArch and service items of the "unfinished" area.
`C` is the Codex report, `A` the Antigravity one, `P` the platform area, `U` the unfinished
one. `C-A-P missed 3` is the third item that Codex, refuting Antigravity's platform report,
found missing in it, and `A-C-P M-03` the same the other way round.
The verdict is this ledger's own, from the code. "Phone" means that only a device can show
the rest; no phone and no Mac was used, and the Swift side was read and audited by
`ios_source_audit.rs`, not run.

## Progress that can be lost

| Defect | Reports | Verdict | What became of it |
| --- | --- | --- | --- |
| Android's automatic state could hold a movie's or a session's memory and be put back over the player's save | C-P PL-01, A-P PL-01 | real, high | Fixed: a state is taken only while the game is the player's own (`auto_state` in `resume.rs`), at every place that keeps one |
| Android resumed an older automatic state over a newer save in the game | C-P PL-02, C-A-P missed 1 | real, high | Fixed: a state is resumed only if it holds the save that is on file (`resume_auto_state`); otherwise the game starts with the save and says so |
| A browser read that failed counted as "nothing there", so an old copy could replace a good save state | C-P PL-03, C-A-P missed 5 | real, high | Fixed: `web_store.rs`, one rule for both stores |
| iOS could go to the background before a queued disk write ended | C-P PL-04 | real, high | Fixed: the background task waits for the write in every case. Phone |
| The iCloud reconciliation could replace a state saved during its download | C-P PL-05 | real, narrow | Fixed: the import is given what it saw and does nothing if the slot has changed. Phone |
| A browser session that could not read a save replaced it once the store worked again | C-P PL-08, C-A-P missed 4 | real, high | Fixed: such a session writes beside the record and marks its copy; tested in a browser |
| A state load in the browser that ended after a movie, a session or another game had begun | C-P PL-09 | real | Fixed: the state waits for the next turn, where the same question is asked again |
| The canvas build kept a movie going over another game, and F4 loaded a state into a movie | C-P PL-11, A-C-P M-03 | real | Fixed |
| A save the browser kept refusing held up the saves of other games, and one could go without a word | C-P PL-12, C-U UN-03 | real | Fixed: a refused write goes to the back of the queue, and one that is let go is reported |
| Page hide tried one waiting save only | A-C-P M-04, A-C-U missed 4 | real, low | Fixed: all of them |
| A Vs. two-console game let the waiting saves of earlier games go | C-U UN-01 | real | Fixed |
| A retry could write an older save over a newer one | C-U UN-02 | real | Fixed: the queue holds one save a game, the newest |
| Android said that a recording was made or exported when there was none | C-P PL-13 | real | Fixed: `MovieExport`, from what the file really holds |
| RetroArch: a disk write from frames that were taken back stayed in the save file | C-P PL-10 | real | Fixed: ABI test `a_disk_write_that_was_taken_back_is_not_kept` |
| iOS lost RetroAchievements progress when it was ended in the background | A-P PL-08 | real for the achievements' own progress | Fixed. Phone |
| Android forgot saved cheat ticks when the list could not be read, in hardcore or for another reason | C-U UN-06, A-U UN-01, C-A-U missed 6 | real | Fixed: what could not be read is not saved |
| A browser file that is no game replaced the running game's image, so the reload after netplay failed | C-A-U missed 1 | real | Fixed: image and name change only with the console |

## Picture, sound and pace

| Defect | Reports | Verdict | What became of it |
| --- | --- | --- | --- |
| Red and blue swapped by the phones' graphics renderers | A-P PL-02 | real, high | Fixed: one texture type (`frame_texture.rs`), tested with a red and a blue pixel through every surface format, off screen, in CI |
| European and Dendy games ran 20 % too fast on iOS, and on Android when muted | A-P PL-06 | real, high (the "continuous overruns" are not measured) | Fixed: `FramePacer` and `frame_period_nanos`. Phone |
| iOS netplay drew with a palette of its own, and froze with the composite filter | A-P PL-14, A-C-P M-02, C-A-P missed 3 | real | Fixed: the core's picture on both phones, by the ordinary way to the screen. Phone |
| iOS kept the sound of a muted game and played it later | A-C-P M-01, C-A-P missed 2 | real | Fixed. Phone |
| A game that did not open on iOS left its sound output behind | C-A-P missed 6 | real | Fixed |
| Android showed nothing when the graphics renderer did not start | C-A-U missed 2 | real | Fixed: it goes back to the ordinary picture. Phone |
| Browser sound that the browser had stopped never came back | A-P PL-10 | real | Fixed: at the next click, touch or key; tested in a browser |

## RetroAchievements, netplay, services

| Defect | Reports | Verdict | What became of it |
| --- | --- | --- | --- |
| Android never used its saved login unless the sheet was opened, and skipped the resume for it | C-P PL-06, A-P PL-03 | real, high | Fixed: every new game's controller logs in with it (`startSavedLogin`) |
| iOS ran the paused game to wait for a login | C-P PL-07, A-P PL-07 | real (the sound was drained) | Fixed: `ra_poll` asks the session and runs no frame |
| iOS refused a state load by the setting and not by hardcore being in force | C-P PL-15, C-U UN-14, A-U UN-01 | real | Fixed |
| iOS kept a timer after a game was closed | A-P PL-08, A-C-P M-06 | real, low | Fixed |
| The browser's achievement memory read went round at the top | A-P PL-13, A-C-P M-05 | real, low; not by zeros, as the reports propose: the native client gives a short read | Fixed: `ra-glue.test.ts` |
| The self-hosted achievement proxy's casual-only rule and limits | A-P PL-04, A-U UN-02 | real for who hosts it; the hosted service has its own code and is switched off | Fixed: it now takes what the hosted one takes, and refuses the rest |
| The self-hosted signalling relay had no limits | C-P PL-16 | real | Fixed: `tests/signaling_limits.rs` |
| The spectator relay counted a match's time from the last input and not from the leaving | C-P PL-14 | real | Fixed in the code, and live since 2026-12-30 |
| Two copies of a game with other headers met on one online board | C-U UN-07, `T-RACE-ONLINE-MACHINE` | real | Fixed in client and service. The service was updated on 2026-12-30, after the release |
| Browser netplay began with the guest's number of players, did not notice a closed server, and ended a running match with it | A-P PL-05 | real | Fixed: the room's number; a match ends when its connections do. The last two tested in a browser |
| Phones: a mistyped code or a port in use ended the running match | C-U UN-10, A-U UN-05 | real | Fixed: read and opened first |
| Phones: three and four players | A-U UN-03, `T-NETPLAY-MESH-NATIVE` | real: nothing stood in the way | Built, over loopback in the bridge's tests. Phone |
| Phones: another game kept the last session's desync report | C-A-U missed 5 | real, low | Fixed |
| The browser's Save States window showed another game's slots, or an old look | A-P PL-09 | real, low (an inverted order of writes is not shown) | Fixed: a look belongs to a game and a turn |
| The browser store's handlers and connections were never freed | A-P PL-12 | real in part (`put_battery` did not) | Fixed |
| No game's name in the browser's status bar; a wrong note after netplay; a black picture without WebGL | A-U UN-07 | real | Fixed |
| Handbook and Android document said that shipped things are not built | A-U UN-14 | real | Corrected |

## Not done here

| Item | Reports | Verdict | Why |
| --- | --- | --- | --- |
| RetroArch's memory map without the four-screen RAM; a state without an options record | A-P PL-11 | refuted | Both are the documented contract (`docs/libretro/implementation_specifics.md`), and the second has an ABI test, `states_without_a_record_load_and_bad_records_refuse` |
| Seek and rewind for a spectator, and spectating on phones and in the browser | A-U UN-06 | real as a promise without a ticket | A feature. Ticket `T-NETPLAY-EDGE-CONTROLS`, for v3.8.4 |
| A desktop spectator can miss that the match ended | C-A-U missed 3 | not mine | Desktop |

Not mine, for the other tracks' ledgers: C-U UN-04, UN-05, UN-08, UN-09, UN-11, UN-12, UN-13, UN-15,
UN-16, UN-17; A-U UN-04, UN-08, UN-09, UN-10, UN-11, UN-12, UN-13, UN-15, UN-16, UN-17 (of
UN-17 the service worker's part stays open under `T-WEB-TOOLS-FOLLOWUPS`); A-C-U missed 1, 2 and 3
(the test harness); C-A-U missed 4 (the HD-pack builder).

## Found on the way

- A Dendy console's sound is made with the NTSC processor clock, so there is 0.9 % too little
  of it for its own frames. It is in the core and changes samples: ticket
  `T-DENDY-AUDIO-CLOCK`, done in v3.8.3 with emulation epoch 16 (#863).
