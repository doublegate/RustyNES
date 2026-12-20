# 54. The GeraNES-derived mappers are credited, and RustyNES is GPL version 3 only

Date: 2026-12-19

## Status

Accepted (maintainer, 2026-12-19). **Amends
[ADR 0036](0036-relicense-gplv3-derivative-work.md)**, which licensed the project
GPL-3.0-or-later and called GeraNES an oracle only.

## Context

The v3.8.0 citation scan (`T-PROV-SCAN-EXTEND`) read every document and comment in
the tree, and put two of our own statements side by side:

- `docs/mappers.md`, `tier.rs` and `CHANGELOG-FULL.md` say that four batches of
  mappers were **ported from** GeraNES, alone or beside other emulators;
- `docs/originality-and-provenance.md` section 3, `NOTICE` and ADR 0036 said that
  **no** GeraNES code is incorporated.

GeraNES is GPL-3.0-**only**. If the first statement is right, the project was not
entitled to offer the whole under "or later".

What our record holds:

| Batch | Boards | What we wrote |
| --- | --- | --- |
| v1.2.0 (2026-06-15) | 15, 36, 39, 61, 62, 72, 77, 92, 96, 97, 132, 133, 145-150, 180, 185, 200-203, 212-214 | "ported from the GeraNES / Mesen2 references" (`docs/mappers.md`); the files said "cross-checked against the `GeraNES` reference" |
| v1.3.0 (2026-06-16) | 29, 31, 58, 60, 94, 101, 107, 111, 143, 177, 179, 218, 231, 234 | "ported from the GeraNES reference" (`docs/mappers.md`, the commit message and the file itself) |
| v1.4.0 (2026-06-16) | 28, 30, 63, 76, 174, 225-227, 229, 233, 242, 246 | "ported from the concretely-documented nesdev decode tables (and the `Mesen2` / `GeraNES` reference implementations)" |
| v1.5.0 (2026-06-17) | 40, 81, 95, 112, 137, 156, 162, 178, 244, 250 | the same, with puNES as a third name |

The assessment in section 3 rested on a comparison of two boards, mappers 89 and
93, which are in none of these batches. The v2.2.3 split of the batch files into
one file per board replaced the v1.3.0 file's "ported from the `GeraNES` reference"
with "verified against", and v2.3.0 added "cross-referenced, not copied" to others.
Nothing was recorded at the time to support the change of wording.

## Decision

1. **Our own words are taken at face value.** The 63 boards are recorded as derived
   from GeraNES, and from Mesen2 and puNES where the batch names them. Nothing
   records which board came from which, so all the named sources are credited.
2. **The 25 files that hold them are GPL-3.0-only, each as a whole**, including the
   ones that mix these boards with others. No file is split now. Each says so in its
   SPDX line, its `// Provenance:` header and `REUSE.toml`, with a row in section 1
   and an entry in `NOTICE`.
3. **RustyNES as a whole is distributed under GPL version 3 only** (`GPL-3.0-only`).
   The crates that contain or link the 25 files say so in `Cargo.toml`; the seven
   that do not (`rustynes-cpu`, `-ppu`, `-apu`, `-hdpack`, `-gfx-shaders`,
   `-cheevos`, `-ra`) stay `GPL-3.0-or-later`, as does every other file that was.
4. **No emulator source was opened**, and nobody is asked to find out which boards
   "really" are derived. This is an attribution on our own record: not a finding of
   copying, and not a certification that anything else is free of it.
5. The old section 3 note stays in place, marked superseded.

Two smaller corrections were decided with it: the JV001 chip in `sachen_discrete.rs`
is credited to puNES (GPL-2.0-or-later) where the code is, and `blip_kernel.rs`
names blip_buf's licence as LGPL-2.1-or-later instead of "BSD/MIT".

## Consequences

- **Users** may use, change and share RustyNES as before. Someone who redistributes
  it, or builds on the whole of it, has version 3 of the GPL and no later version.
  A future GPL version 4 could not be applied to the whole.
- **Reusers of single files** keep GPL-3.0-or-later for the files that say so.
- **Contributors'** own files stay GPL-3.0-or-later. A change to one of the 25 files
  is under that file's licence (`CONTRIBUTING.md`).
- **Compatibility.** GPL-3.0-only combines with every other licence in the tree:
  GPL-2.0-or-later and GPL-3.0-or-later code is used under version 3, and the
  permissive and LGPL parts are GPLv3-compatible, as under ADR 0036.
- **Releases v2.2.9 to v3.7.6** offered the whole under GPL-3.0-or-later. What that
  offer was worth for these files is a legal question this ADR does not decide.
- **RetroArch** reads its own copy of the core's metadata from `libretro-super`. Its
  licence token must change from `GPLv3+` to `GPLv3` when v3.8.0 is synced.
- **The way back** to "or later" is to rewrite a file's boards from public
  documentation, without any emulator's source, and the maintainer's word that the
  file is done. Mapper 28 (v2.9.3) and 111 (v2.9.6) were rewritten that way, but
  their file holds four others. Parts of 132 and 185 were (v3.7.4).
- **Checks.** `provenance_record_audit.rs` fails if a file whose header credits
  GeraNES is not GPL-3.0-only in both places, or if a crate over the mappers claims
  "or later". `citation_scan.py --check` fails if a header and section 1 disagree
  about whom a file credits.

## Addendum (2026-12-20): GeraNES is not the only reason

This ADR treats the GeraNES files as what keeps the whole from being "or later", and
rewriting them as the way back. A review of #792 pointed out a second reason. As we read
the licences, two things hold the whole at version 3: the files credited to GeraNES (47
since [ADR 0055](0055-what-our-text-names-is-credited.md)), and the two Game Genie tables
from libretro-database, in the tree since v2.1.3. Those are under CC BY-SA 4.0, and the only
version of the GPL that Creative Commons has declared compatible with it is
[version 3](https://creativecommons.org/share-your-work/licensing-considerations/compatible-licenses/).

So the way back needs both: the GeraNES files rewritten, and the tables replaced, or kept
apart as data that is not part of the program. The decision above does not change. This is
our reading, not a legal finding.
