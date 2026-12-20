# 55. What our own text names as a source is credited

Date: 2026-12-19

## Status

Accepted (maintainer, 2026-12-19). **Extends
[ADR 0054](0054-the-geranes-ports-and-gpl-version-3-only.md)**, which took our
documents' word that four batches of mappers were ported from GeraNES.

## Context

The v3.8.0 citation scan (`scripts/provenance/citation_scan.py`) left 36 open
questions: places where a comment, a plan or an ADR of ours names another emulator's
source for something, and neither the file's header nor the record credits it.

Looking for the names behind the vaguer comments turned up a second thing. Commit
`be4fbef0` (v2.3.0, 2026-08-05) had reworded GeraNES citations in 32 files. File and
function names were replaced by "the `GeraNES` reference emulator", and "not copied",
"independent" and "observed as a black-box oracle" were added. The commit message does
not mention it. The provenance document, changed in the same commit, calls it a
correction.

A third look found eleven more files whose own text names another emulator's class or window
without a credit ("mirroring `GeraNES`'s `DesyncMonitor`"), which the scan had missed.

19 values of the Vs. System database had no source but MAME's `vsnes.cpp`.

## Decision

1. **What our own text or plans name as a source is credited**, "on uncertainty" where
   they do not say that code was ported. The credit stands in the file's header,
   section 1 of `docs/originality-and-provenance.md`, `NOTICE` and `REUSE.toml`.
2. **A feature that only a plan connects to a source file** is recorded as consulted in
   planning and not credited (section 9 lists them). `legacy_movie.rs` is credited,
   because its own text also says how BizHawk reads a field. **The Disk System's wire
   image is the other exception:** only a release note, not the code, calls it "the standard
   Mesen/FCEUX model", and its framing is documented, so `fds.rs` records that it is not
   known whether either source was read.
3. **The wording v2.3.0 removed is restored**, dated, beside the present one. Where the
   v2.3.0 text claims independence, the file now says that this is not established.
4. **Every file credited to GeraNES is GPL-3.0-only**, as in ADR 0054: 22 more, 9
   mapper files, 12 of the frontend and 1 of netplay, which makes 47. The licence of the whole does not
   change; it was GPL-3.0-only already.
5. **Eight boards are recorded as derived from Mesen2, not on uncertainty**: mapper 136
   and the seven in `bmc_simple.rs`. Their batch file said "Ported from" and named the
   Mesen2 file, until the v2.2.3 split dropped the lines.
6. **No Vs. database value rests on MAME alone.** A value is replaced from public
   documentation, with the source named, or dropped, so that the game gets what a game
   outside the table gets.
7. **The Game Genie tables carry libretro-database's licence**, CC BY-SA 4.0.

## Consequences

- **MAME** is credited as GPL-2.0-or-later, the licence its README gives MAME as a
  whole. What the file `vsnes.cpp` itself says was not read.
- **CC BY-SA 4.0** is a ShareAlike licence, not a permissive one: it asks for attribution,
  and for adapted material to stay under it or a compatible licence. GPL version 3 is
  compatible, in one direction only and as the only GPL version
  ([Creative Commons' list](https://creativecommons.org/share-your-work/licensing-considerations/compatible-licenses/),
  [its policy page](https://wiki.creativecommons.org/wiki/ShareAlike_compatibility:_GPLv3),
  read 2026-12-20), which is how the whole carries the two tables. Anyone who takes the
  tables alone has them under CC BY-SA 4.0.
- **So, as we read the licences, two things hold the whole at version 3:** the files
  credited to GeraNES, and the Game Genie tables from libretro-database. "Or later" needs
  both gone: the files rewritten, and the tables replaced or kept apart as data.
- **Seven rows of the Vs. database change their DIP default** to every switch OFF: Duck
  Hunt, Pinball, Wrecking Crew (two dumps), The Goonies (two) and Clu Clu Land. A player
  can set the switches by hand. Movies, save states and netplay carry the DIP switches
  themselves, so nothing recorded plays back differently and `EMULATION_EPOCH` does not
  rise for it.
- **Not established**, and written so where it matters: whether the code of any file
  credited "on uncertainty" follows the source named; whether the Vs. PPU lists on the
  wiki and on John's Arcade are independent of MAME; who first wrote each Game Genie
  entry; under what licence `nes20db.xml` is published, whose CRC32s key one table.
- **No emulator's source was opened.** Holders and licences come from the projects'
  LICENSE, COPYING and README files.
- **Checks.** `provenance_record_audit.rs` holds the 47 files, the rule of ADR 0054, the
  vendored tables' own licences, and the list of what holds the whole at version 3 (GeraNES
  and libretro-database), which `REUSE.toml` and the documents must match.
  `citation_scan.py --check` fails on a new citation nobody attributed, and on a listed
  one that disappears, so a rewording like v2.3.0's fails in CI for a citation on the
  list. One in a credited file is not on it: there, the header's credit is what the checks
  hold.
- This is an attribution on our own record. It is not a finding of copying, and not a
  certification that anything else is free of it.
