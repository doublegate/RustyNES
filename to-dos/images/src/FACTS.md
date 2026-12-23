# Fact sheet: RustyNES release lines (for one blueprint drawing)

Title: RustyNES release lines
Subtitle: v1.0.0 to v3.8.1 "Whetstone", and the plan to v4.x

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

- 22 versions, v3.0.0 "Cornerstone" (2026-10-06) to v3.8.1 "Whetstone" (2026-12-23)
- v3.0.0 "Cornerstone": the API major, a release-candidate FPGA core
- v3.1.0 to v3.8.1: oracle themes beside MiSTer phases F1 to F4
- v3.7.5 "Sideband": the EPSM (YMF288) sound board
- v3.8.1 "Whetstone" (CURRENT): remediation, no output moved; the web demo draws in Chrome, the MiSTer core's v3.8.0 defects fixed

## v3.8.1 at a glance

- AccuracyCoin 147/147
- 265 mapper families
- emulation epoch 14
- movie format 10, netplay protocol 10
- licence: GPL-3.0-only

## MiSTer core (separate repository, verified against RustyNES)

- rungs 0 to 5 closed
- rung 6 (hardware) open: no hardware has run any bitstream
- rung 7: banking green, SDRAM not run on a board
- MiSTer v3.8.1: bitstreams built; its release is planned to follow the RustyNES v3.8.1 release

## Planned (no dates)

1. v3.9.0: the MiSTer RTL feature freeze, the parity re-measure, the release-candidate pair
2. v3.9.x: distribution, signed leaderboards, v4.0.0 preparation
3. The hardware release (the last v3.9.x): the board session and the device runs
4. v4.0.0: the remaining public enums non_exhaustive, MiSTer feature parity
5. v4.1 to v4.5: the power-user line (D33)
6. v4.6 to v4.9: the agents-and-scale line (D34)
