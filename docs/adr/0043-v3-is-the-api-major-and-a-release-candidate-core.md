# 43. v3.0.0 is the API major and a release-candidate core; hardware verification moves to v3.x

Date: 2026-09-29

## Status

Accepted. Decided by the maintainer on 2026-09-29, after v2.9.3 "Handset".
**Supersedes the Decision of [ADR 0041](0041-hardware-release-is-v3.0.0.md)**
insofar as it defines v3.0.0 as "the first hardware-verified FPGA core". ADR
0041 stays as written: its line structure (v2.7.x, v2.8.x and v2.9.x audit
lines) is history, and its MAJOR-trigger amendment to `VERSION-PLAN.md` ("a new
deliverable class") still stands for whichever release first ships a
hardware-verified core. [ADR 0042](0042-v3-removes-the-v2-7-5-deprecations-and-the-dead-nmi-edge-detector.md)
is unchanged and is now v3.0.0's main content.

## Context

ADR 0041 made v3.0.0 the release in which a `RustyNES_MiSTer` bitstream is
verified on a SuperStation One, with every bring-up strand (A-F) passing. On
2026-09-29 the maintainer moved the board session, the mobile device runs, and
the fixes each produces **after** v3.0.0. v2.9.3 shipped on that basis, and
ADR 0041's 2026-09-29 amendment recorded that the two could not both stand.

Three facts shaped the answer:

- **v3.0.0 is MAJOR anyway.** ADR 0042 schedules a real API break for it (19
  deprecated items removed, the NMI edge detector removed, `LockstepBus`
  renamed, `serialize_header` removed) and a `.rns` BUS-section format change.
  Under `VERSION-PLAN.md`'s first MAJOR trigger that alone requires the bump.
- **The bitstreams exist and are timing-clean,** but they are not
  hardware-verified. Seed 2 also turned out to be build-date-scoped: it closed
  on 260928 and missed on-die setup by 0.121 ns on 260929. So a v3.0.0 pair
  has to come from its own sweep.
- **Everything else on the path to v3.0.0 can be done on this machine.**
  Surveyed on 2026-09-29, about 230 open items across both repositories, most
  of them host-verifiable.

## Decision

1. **v3.0.0 is the API major plus a release-candidate core.** It carries ADR
   0042 in full and the BUS-section version bump. It ships both bitstreams, on-die
   and off-die, each swept at the release's own build date, and **labelled
   "release candidate, not hardware-verified"**.
2. **Hardware verification becomes a later v3.x release.** That covers the board
   session (Strands A-F), the mobile device run, and the fixes they produce.
   Whether that release is a MINOR (v3.1.0) or its own MAJOR is decided when
   it is planned. ADR 0041's "new deliverable class" trigger is available to it.
3. **The line from v2.9.4 to v3.0.0** follows
   [`to-dos/archive/plans/v2.x/v2.9.4-to-v3.0.0-line-plan.md`](../../to-dos/archive/plans/v2.x/v2.9.4-to-v3.0.0-line-plan.md):
   records and CI (v2.9.4), accuracy (v2.9.5), mappers (v2.9.6), targeted
   platform features (v2.9.7), performance and the SDRAM arbiter (v2.9.8), the
   release candidate (v2.9.9), then v3.0.0.
4. **External work before v3.0.0 is limited to the libretro `.info` upstream
   sync**, submitted at v3.0.0. App stores, F-Droid and the MiSTer-devel
   submission stay after the hardware work.

## Consequences

- **The "no hardware has run any bitstream" statements stay true through
  v3.0.0.** They are flipped in the hardware-verification release, not before.
  v3.0.0's release notes must say plainly that its bitstreams are unverified.
- **`to-dos/plans/v3.0.0-superstation-core-plan.md` is rewritten** for this
  scope. Its bring-up gate moves to the hardware-verification release's plan.
  `VERSION-PLAN.md`'s "Planned next" table carries the new rows.
- **`to-dos/mister/contribution-checklist.md`'s deadline moves** from v3.0.0
  to the hardware-verification release (v3.x), because the checklist is the
  submission's and the submission needs a board. The sentence and
  `contribution_checklist_audit.rs`, which pins it, change in the same commit.
- **Every release that rebuilds a bitstream sweeps seeds at its own build date,
  for both builds.** v3.0.0 does, and so does v2.9.9 for the release candidate.
- **Risk accepted:** a MAJOR release ships an FPGA artefact nobody has run on
  hardware. The label, the release notes and the unchanged hardware statements
  are what keep that honest.

## Amendment (2026-10-01, v2.9.8): the API break lands before v3.0.0

The maintainer moved ADR 0042's removals, and the other permanent breaks found
while v2.9.8 was being built, into v2.9.8 (see ADR 0042's amendment of the same
date). v3.0.0 therefore no longer carries the API break. Its other content, the
release-candidate core and both bitstreams labelled not hardware-verified, is
unchanged. The release that carries the break stays v2.9.8 (maintainer,
2026-10-01): it is preparation for v3.0.0, not a major of its own.

## Amendment (2026-10-05, v3.0.0): the plan split, and what v3.0.0 adds

The Consequence that "`to-dos/plans/v3.0.0-superstation-core-plan.md` is
rewritten" is carried out as a split. The old file, with its bring-up gate, is
renamed [`v3.x-hardware-verification-plan.md`](../../to-dos/plans/v3.x-hardware-verification-plan.md),
the starting point for the hardware-verification release. v3.0.0's own plan
is [`v3.0.0-cornerstone-plan.md`](../../to-dos/archive/plans/v3.0-v3.6/v3.0.0-cornerstone-plan.md).

The maintainer's decisions for v3.0.0 (2026-10-05):

- **The headline build is on-die.** The off-die file keeps the name it has
  carried since v2.8.4, `RustyNES_MiSTer-<tag>-offdie.rbf`, now final, as the
  labelled secondary.
- **v3.0.0 adds a core timing epoch** to the session and movie identity, with
  netplay protocol 6 and `.rnm` format 5. v2.9.9 and v3.0.0 emulate MMC3
  games with the background at `$1000` differently (T-MMC3-BG-A12), and
  without the epoch nothing would refuse a mixed-version peer or movie. See
  ADR 0045.
- **v3.0.0 takes the last struct-extensibility breaks before 4.0.**
  `Cartridge`, `BoardDescription`, `HardwareOptions` and `Movie` become
  `#[non_exhaustive]`, and `MapperError::Truncated` is renamed
  `MapperError::WrongLength`.

These two decisions supersede the 2026-10-01 amendment's conclusion that
"v3.0.0 therefore no longer carries the API break". The break ADR 0042 planned
did ship in v2.9.8, as that amendment records. v3.0.0 nonetheless carries
breaks of its own: the epoch in the movie and netplay formats, and the
extensibility changes above. It is an API major in its own right, and its
release notes restate every break since v2.x.

Decision 1 (an API major plus a release-candidate core, both bitstreams
labelled not hardware-verified) and Decision 4 (only the libretro sync goes
upstream) are unchanged.

## Amendment (2026-10-07, after v3.0.0): the hardware release's number, and v4.0.0

The maintainer settled the question Decision 2 left open, and defined the next
MAJOR, while the line after v3.0.0 was planned
([`v3.1-to-v4.0-line-plan.md`](../../to-dos/plans/v3.1-to-v4.0-line-plan.md),
decisions D1-D3).

- **D1: the hardware-verification release is numbered after the board session,
  and no later than v4.0.0.** It is planned as the slot "HW", after v3.1.0 and
  before any feature RTL. The number is chosen with the session's evidence in
  hand: the next free minor if the fixes are small, or as the maintainer then
  decides if the session finds an L-sized re-target (the FPGA device question,
  HW-A8). ADR 0041's "new deliverable class" trigger stays available to it.
- **D2: a format break alone no longer makes a MAJOR.** Save-state, movie,
  netplay-protocol and `EMULATION_EPOCH` breaks may land in any release with
  notes; MAJOR is a public Rust API break or a new deliverable class.
  `VERSION-PLAN.md` was rewritten to match. This states the practice of v2.9.5,
  v2.9.8, v2.9.9 and v3.0.1.
- **D3: v4.0.0 is the remaining public enums made `#[non_exhaustive]`, plus
  MiSTer feature parity.** The enum change is the half of v3.0.0's
  `T-API-EXTENSIBLE` that v3.0.0 did not take. Parity covers save states,
  cheats, PAL/Dendy, FDS with expansion audio, the Zapper, Four Score, and
  mapper families covering the incumbent core's licensed-library list.

Decisions 1, 3 and 4 above stand as history. This amendment changes no shipped
artefact.

## Amendment (2026-10-07, later the same day): the hardware release moves to the end of v3.9.x (D29)

### Context

The amendment above placed the hardware-verification release right after
v3.1.0 and before any feature RTL, so the board would verify the six-mapper core
of v3.0.x and every MiSTer feature after it would be built on a verified base.
On reading the drafted line, the maintainer asked for the opposite: the whole of
the hardware release, the board session and the mobile device run, toward the
end of v3.9.x, "so as much as possible has been implemented, integrated, fixed,
enhanced, improved and optimized" before it runs.

### Decision

**D29.** The hardware release is the last release of v3.9.x, after v3.9.0's
RTL feature freeze and release-candidate pair, and immediately before v4.0.0.
It still carries no feature RTL of its own, only board fixes, each a simulation
gate first where simulation reaches it. Its number is still chosen after the
session (D1); if its fixes are large it folds into v4.0.0. The mobile device run
moves with it (Decision 2), and the store listings (ADR 0035's 2026-10-07
amendment, D18) follow that run.

This supersedes only the ordering clause of the amendment above ("after v3.1.0
and before any feature RTL"). Its D1 numbering rule, D2 and D3 stand.

### Consequences

- The MiSTer features of v3.2.0 to v3.8.0 land verified in simulation only, and
  rung 6 stays open under them; the feature phases need a green ladder, not a
  board.
- The board verifies the near-parity core, so v4.0.0 ships a hardware-verified
  parity core, and the submission decision (D10) is taken just before v4.0.0
  with nearly the whole feature delta in hand.
- The FPGA device (HW-A8) and SDRAM part (HW-A9) are read last. A wrong part
  means an L-sized re-target of the parity core rather than the six-mapper core.
  An optional read-only reading of the chip markings before then is recorded as
  an open decision, not planned.
- The off-die build is the headline from v3.3.0 (D4) while its SDRAM
  constraints stay provisional until HW-O6, at the end.
- Board-against-oracle corrections (D13) cluster just before v4.0.0, each with
  an oracle change and usually an `EMULATION_EPOCH` rise.
- The full risk list is in the line plan's "Risks of D29".
