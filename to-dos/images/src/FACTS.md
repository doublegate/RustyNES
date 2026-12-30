# Fact sheet: RustyNES release lines (for one blueprint drawing)

Title: RustyNES release lines
Subtitle: v1.0.0 to v3.8.3 "Straightedge", and the plan to v4.x

## Shipped lines (counts are versions with a CHANGELOG heading)

### v1.x line

- 31 versions, v1.0.0 (2026-06-13) to v1.10.0 "Arcade" (2026-07-01)
- v1.0.0: the cycle-accurate core
- v1.1.0 to v1.10.0: additive, off-by-default feature and platform releases on the v1.0.0 core
- v1.8.x "Atlas": the Android app train
- v1.9.x "Workshop": the iOS TestFlight train
- v1.10.0 "Arcade": the libretro core

### v2.x line

- 105 versions, v2.0.0 "Timebase" (2026-07-03) to v2.9.9 "Ballast" (2026-10-04)
- v2.0.0 "Timebase": one master clock, every-cycle bus access
- v2.1.x "Fathom": the accuracy line
- v2.5.0 "Fabric": the MiSTer co-simulation programme starts (RustyNES is the oracle)
- v2.6.x to v2.9.x: the MiSTer core rungs, the audits, the release-candidate path

### v3.x line

- 24 versions, v3.0.0 "Cornerstone" (2026-10-06) to v3.8.3 "Straightedge" (2026-12-30)
- v3.0.0 "Cornerstone": the API major, a release-candidate FPGA core
- v3.1.0 to v3.8.3: oracle themes beside MiSTer phases F1 to F4
- v3.7.5 "Sideband": the EPSM (YMF288) sound board
- v3.8.3 "Straightedge" (CURRENT): accuracy tests that can fail; progress no longer lost; boards that follow their pages

## v3.8.3 at a glance

- AccuracyCoin 147/147
- 265 mapper families
- emulation epoch 16
- movie format 10, netplay protocol 10
- licence: GPL-3.0-only

## MiSTer core (separate repository, verified against RustyNES)

- rungs 0 to 5 closed
- rung 6 (hardware) open: no hardware has run any bitstream
- rung 7: banking green, SDRAM not run on a board
- MiSTer v3.8.3: built, released after the RustyNES v3.8.3 release

## Planned (no dates)

1. v3.8.4, then v3.9.0: a new audit, the rest of the Vs. System; then the MiSTer RTL freeze, parity re-measure, release-candidate pair
2. v3.9.x: distribution, signed leaderboards, v4.0.0 preparation
3. The hardware release (the last v3.9.x): the board session and the device runs
4. v4.0.0: the remaining public enums non_exhaustive, MiSTer feature parity
5. v4.1 to v4.5: the power-user line (D33)
6. v4.6 to v4.9: the agents-and-scale line (D34)
