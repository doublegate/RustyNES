# v3.8.4 ledger: browser, phones, RetroArch, services (track B)

One row for each distinct finding of the audit in this area. `C` is the Codex report and `A`
the Antigravity one; `P` platforms, `CH` changes, `U` unfinished; "x" is a point that a
cross-check added. The verdicts are this ledger's own, from the code. No phone and no Mac was
used: iOS was read and checked by text only, and neither app ran on a device.

## Saves

| Finding | Verdict | What became of it |
| --- | --- | --- |
| C-P 01, C-CH 01: play held in the page's memory replaces a record it never saw | real, high | Fixed: kept beside the record (`web_store.rs`, `is_apart_from`); browser test |
| C-P 07, x: localStorage that cannot be read counts as empty | real | Fixed: asked again before a write, what is found is kept; browser test |
| C-CH 08, x: the older copy could not be removed and came first later | real | Fixed: IndexedDB notes that it is over, by count and without a clock; battery and state tests |
| found here: a fallback write replaced a copy the session had not taken | real | Fixed: moved to another name first; browser test |
| C-P 02: RetroArch files the waiting write of another session's state | real, high | Fixed; ABI test |
| C-U 05, A-U 08 (`T-LIBRETRO-FILED-HASHES`) | real | Fixed: 4,096 digests, the first for good |
| A cut `.fds.sav` is a smaller disk (core brief) | real | Fixed for RetroArch (`rustynes_gamedb::disk_save`); the phones follow with their change, and the desktop is still to use it |
| C-P 03: hardcore's kept automatic state is written over | real, high | With the phones' change, which follows |
| C-P 08, A-CH 03: a cloud choice settled, or a Datach game opened, without the save on file | real | With the phones' change, which follows |
| found here: `AtomicFile` only logs that the new file did not take the old one's place | real | With the phones' change, which follows |
| C-U 04: old adapter memory after an update from v3.8.2 | real | With the phones' change, which follows |
| C-P 05, C-U 03, A-U 07: iCloud upload of two moments; unlocked reads | real | With the phones' change, which follows |
| C-P 06: a slot's details could not be written | real | With the phones' change, which follows |
| C-CH 06: a deleted slot comes back | real | With the phones' change, which follows |
| A-CH 04: two openings at once, or over a failed save | real | With the phones' change, which follows |
| A-CH 06: a refused copy of a longer save outlives its game | real, no app meets it | With the phones' change, which follows |

## Online play

| Finding | Verdict | What became of it |
| --- | --- | --- |
| C-P 04, A-P 09, C-U 01: the browser begins without knowing the others' machine | real, high | Fixed: `IdentityGate`; browser test. The claim that nothing ever found it is wrong: checksums did, later |
| C-P 09, A-P 05, C-U 08: negotiation that fails waits for ever | real | Fixed, with limits and messages; browser test |
| A-P 05: early candidates are lost | in part: a description that is already being set is waited for by the browser | Fixed for those that come before it |
| A-P 04: handlers that are gone are called | not reproduced; the clean-up was missing | Fixed: handlers are taken off |
| A-P 05, x: a callback of an old room reaches a new one | refuted: each connection has its own state | None needed; the handlers no longer leak |
| x: a closed channel counts as open | real | Fixed |
| x: a match stands still without a word | real | Fixed: said after two seconds. It is not ended: the other tab may only be hidden |
| C-U 09, 10: ticks counted as frames; the lobby shows what was asked for | real | Fixed |
| x: Connect refused in the console only | real | Fixed |
| x (C-CH M-01): the browser goes into a match with the last one's adapter | refuted: Connect is off until Leave, which loads the game again | None |
| C-CH 05, A-CH 01: the four-player adapter stays after a match on phones | real | With the phones' change, which follows |
| x: disks with different saves are let in | real, every host | Fixed: the disk is part of the identity |
| A-P 06, C-U 02: Android hosts two players only | real | With the phones' change, which follows |
| C-U 18, A-U 13 (`T-NETPLAY-PING`) | real | With the phones' change, which follows |
| x: an iOS host cannot see the address or room code | real | With the phones' change, which follows |
| C-U 19, A-U 14 (`T-NETPLAY-EDGE-CONTROLS`) | open | Desktop part belongs to the desktop track; watching in the browser and on phones is several days |

## Achievements, the rest of the apps, services

| Finding | Verdict | What became of it |
| --- | --- | --- |
| A-P 02: a game in an archive is not recognised on phones | real | With the phones' change, which follows |
| C-P 14: identification completes for another game | real | With the phones' change, which follows |
| x: switching achievements off leaves the session running | real | With the phones' change, which follows |
| A-P 03: the browser bridge is not used by the program | real | The document said otherwise and is corrected; `T-BROWSER-RA-WIRING` |
| C-P 11, 12: iOS filter lost, renderer not tried again | real | With the phones' change, which follows |
| C-P 13: the external display shows an old picture with an HD pack | real | With the phones' change, which follows |
| A-P 07, 08: Android paused loop; no Power Cycle | real | With the phones' change, which follows |
| A-CH 05: Android closing order | real, low | With the phones' change, which follows |
| C-U 17, x: success said without a game | real | With the phones' change, which follows |
| A-P 12: files read on the main thread | real; its cost was not measured | With the phones' change, which follows |
| x: a pad gone in the background; a pad on P3 of two; autofire while a match waits | real | With the phones' change, which follows |
| x: a movie's last frame has the player's options | real | With the phones' change, which follows |
| C-P 17: the save is copied twice a second | real; its cost was not measured | Fixed |
| A-P 10, x: the canvas build's pace, keys, sound, picker | real | Fixed |
| C-U 16, A-U 01: a browser script's commands are dropped | real | Fixed |
| C-P 15: an older page becomes the offline one | real | Fixed; browser test |
| C-P 16: an answer that breaks off | real, low: the proxy is off | Fixed; not deployed |
| A-P 01: the relay's ranges and default secret | real | Fixed and tried with coturn 4.19.2; test. `deploy/.env.example` could not be read here |
| C-P 10: the browser gives a relay no credentials | real | Fixed |
| C-P 18: the page says that the signalling server is up | real | Fixed: text, and a check that asks |
| A-P 11, A-CH 07: RetroArch deinit without unload | real, low | Fixed |
| C-U 13 (`T-SAVES-HOSTS-FOLLOWUPS`), A-U 09.2: the four-screen setting; a log line before its copy | real | With the phones' change, which follows |
| A-U 16, 19: forensics and debugger screens on phones | open | Later, with tickets |
| C-U 21: the wait for the signalling server | already done in v3.8.3 | The ticket can be closed in part |
