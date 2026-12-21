# Fact sheet: the RustyNES MiSTer core blueprint (the only text for this drawing)

Every label must come from this sheet, word for word or shortened without changing meaning.
Nothing else may be stated. No logos of any kind, no game art, no pictures of boards.

## Title block

- PROJECT: RustyNES_MiSTer (the MiSTer FPGA core of RustyNES)
- DRAWING: The MiSTer core: two builds and the co-simulation loop
- VERSION: v3.8.0 "Slipstream"
- DATE: 2026-12-20
- DRAWING NO: RNE-MISTER-001
- STATUS: Release candidate. No hardware has run any bitstream (ADR 0043).

## What it is

- A new NES implementation in SystemVerilog, written from public hardware documentation
- RustyNES (Rust) is its verification oracle; Rust does not become a bitstream
- Quartus 17.0.2 compiles it into a Cyclone V bitstream (.rbf)
- Boards: Terasic DE10-Nano (Cyclone V SE 5CSEBA6); Retro Remake SuperStation One (Cyclone V SoC, 128 MB SDRAM integrated)

## Panel A: the two builds (one RTL tree)

- RustyNES (headline, off-die): cartridge memory in the SDRAM add-on (USE_SDRAM = 1); SDRAM add-on required on a DE10-Nano
  - all 37 mapper numbers, the Famicom Disk System, the Vs. System's board (mapper 99)
  - expansion sound: Sunsoft 5B, MMC5, VRC6, VRC7 (FM), Namco 163, Disk System
  - seed 8, setup +0.240 ns, hold +0.101 ns, 29,245 ALMs, 197 M10K, 52 DSP
- RustyNES_Lite (on-die): cartridge memory in M10K on the die (USE_SDRAM = 0); no SDRAM needed
  - 28 mapper numbers; 256 KiB PRG / 128 KiB CHR
  - expansion sound: Sunsoft 5B
  - seed 3, setup +0.400 ns, hold +0.108 ns, 24,730 ALMs, 476 M10K, 37 DSP
- Device: 41,910 ALMs, 553 M10K blocks
- Build date 261220; each build compiled twice, byte-identical
- Both builds: NSF player, Vs. System cabinet (mappers 1, 2, 206), band-limited sound option (off by default)

## Panel B: the co-simulation loop

- This repository (RustyNES): nes_golden_export (crates/rustynes-cosim)
- Sibling: tb/ORACLE_COMMIT (the pinned oracle commit) and tb/golden-recipes.tsv
- fetch-goldens.sh clones the pinned commit and exports each recipe row
- goldens/: .ckpt .obs .fetch .apu .ext_audio .index_fb .ram
- rtl/ (SystemVerilog) -> Verilator testbench (tb/) -> the DUT's traces
- the ladder (tb/regress.sh) compares the DUT's traces with the goldens, stem by stem: pass, fail or expected failure
- VERIFY=1: re-export and compare byte for byte: 339 of 339 stems identical
- mutation tables (tb/mutate*.sh): one RTL edit at a time; the ladder must fail each mutant
- a disagreement goes to a ledger: the DUT, the oracle or the documentation?

## Panel C: the verification ladder (rungs, bottom to top)

- 0 harness: null-DUT self-diff = 0 (closed)
- 1 6502 functional: nestest, blargg instr_test-v5 (closed; independent oracle)
- 2 6502 cycle-exact: bus equality + interrupt injection (closed)
- 3 2C02: pre-palette index framebuffer (closed)
- 4 2A03: integer channel levels (closed; independent oracle: blargg APU suites)
- 5 NROM + AccuracyCoin: status vector entry for entry (closed)
- 6 MiSTer integration: boots on hardware (OPEN: no board has run it)
- 7 mappers + SDRAM: banking green; SDRAM unverified on hardware
- Rungs 0-5 are pure simulation
