#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 DoubleGate
# SPDX-License-Identifier: CC0-1.0
"""Rebuild the v3.7.5 EPSM register-path test ROMs (plan deliverable D10, gate G2).

    python3 tests/roms/epsm/build.py [--out DIR]
    python3 tests/roms/epsm/build.py --check   # committed outputs == a fresh build

Writes, into ``--out`` (default: this directory):

* ``epsm_direct.nes``: writes ``WRITES`` through the fully decoded addresses
  ``$401C-$401F`` (docs/epsm.md, "Fully decoded addresses");
* ``epsm_universal.nes``: writes the same ``WRITES`` through the universal
  ``$4016`` OUT1 protocol, every ``$4016`` store made a *long write*: the
  instruction right after it has an opcode whose bits 7-2 equal the stored
  value's, so the EPSM latches the right bits whether OUT1 changes on the
  store's own cycle or on the opcode fetch that follows it (nesdev wiki,
  Expansion Port Sound Module, oldid 24689, "Long writes");
* ``epsm_parity.nes`` / ``epsm_parity_dmc.nes``: short (not long) ``$4016``
  stores at a known CPU/APU parity, after the wiki's OAM DMA sync and DMC DMA
  sync respectively, with their expected writes in ``epsm_parity_writes.txt``;
* ``epsm_sync_probe.nes``: no EPSM writes; measures which CPU/APU parity
  each sync leaves with the wiki's controller-strobe method (results at
  ``$0300-$0303``; see ``sync_probe_lines``);
* ``epsm_notes.nes`` and ``epsm_notes.json``: gate G3's note sequence (FM,
  SSG and rhythm notes, one at a time, each started on a counted frame) and its
  manifest: each note's start frame, length, unit, whether it is tonal, and a
  tonal note's fundamental from the documented formulas (see ``notes_program``);
* ``epsm_writes.txt``: the expected chip writes, one ``bank register value``
  line each (``A`` or ``B``, then two hex bytes), which the G2 tests
  (``crates/rustynes-core/tests/epsm_register_path.rs``) read, so the table
  lives in exactly one place.

All five ROMs are NROM-256 with 8 KiB CHR-RAM, an NES 2.0 header naming the
EPSM (byte 7 = ``$0B``: NES 2.0 and console type 3, extended; byte 13 =
``$04``: extended console type EPSM), and they end in an idle loop with
rendering off. They show nothing; after a few frames the tests read the chip's
registers, or for the sync probe its results in CPU RAM.

Tool discovery: ``ca65``/``ld65`` from ``$CC65_HOME/bin`` or ``PATH``. A
missing tool is an error, never a skip. The build runs in a temporary
directory, so nothing but the outputs reaches the tree, and two builds give
byte-identical ROMs.

Written from docs/epsm.md and the nesdev wiki's EPSM page; no other EPSM
program or library was consulted, so the long-write opcode choice below is
our own (a table of opcodes safe in this program), not Fiskbit's library.
"""

import argparse
import json
import os
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent

# (bank, register, value). Never $20 bit 0 (standby is a hardware hazard on
# 2026 and earlier boards; docs/epsm.md "The board"). Bank A first sets NEW so
# the chip is in YMF288 mode for the rest. The F-number pairs write the high
# byte first, as the manual requires.
WRITES = [
    ("A", 0x20, 0x02),  # NEW: YMF288 mode
    ("A", 0x00, 0x5A),  # SSG A tone fine
    ("A", 0x01, 0x03),  # SSG A tone coarse
    ("A", 0x06, 0x11),  # SSG noise period
    ("A", 0x07, 0x38),  # SSG mixer: tones on, noise off
    ("A", 0x08, 0x0F),  # SSG A level
    ("A", 0x0B, 0x40),  # SSG envelope fine
    ("A", 0x0C, 0x02),  # SSG envelope coarse
    ("A", 0x11, 0x3C),  # rhythm total level (the unit is silent in v3.7.5)
    ("A", 0x18, 0xDF),  # bass drum: L, R, level
    ("A", 0x22, 0x0B),  # LFO on, FREQ 3
    ("A", 0x26, 0xC8),  # timer B reload
    ("A", 0x29, 0x80),  # SCH: six FM channels
    ("A", 0x30, 0x71),  # FM1 slot 1 DT/MULTI
    ("A", 0x40, 0x23),  # FM1 slot 1 TL
    ("A", 0x50, 0x9F),  # FM1 slot 1 KS/AR
    ("A", 0x8C, 0xF6),  # FM1 slot 4 SL/RR
    ("A", 0x92, 0x0D),  # FM3 slot 1 SSG-EG
    ("A", 0xA4, 0x22),  # FM1 block 4, F-number high
    ("A", 0xA0, 0x69),  # FM1 F-number low
    ("A", 0xAD, 0x1A),  # CH3-mode slot 1 high
    ("A", 0xA9, 0x44),  # CH3-mode slot 1 low
    ("A", 0xB0, 0x32),  # FM1 feedback 6, algorithm 2
    ("A", 0xB4, 0xB5),  # FM1 L, AMS 3, PMS 5
    ("B", 0x10, 0x03),  # flag control: mask both timers
    ("B", 0x31, 0x11),  # FM5 slot 1 DT/MULTI
    ("B", 0x4E, 0x7F),  # FM6 slot 4 TL
    ("B", 0xA5, 0x1C),  # FM5 block 3, F-number high
    ("B", 0xA1, 0x9E),  # FM5 F-number low
    ("B", 0xB6, 0x47),  # FM6 R, AMS 0, PMS 7
]

# Opcodes that are safe as the instruction after a long-write store in these
# ROMs, keyed by opcode, with the operand bytes to append. The program keeps
# nothing in zero page but the pointer at $80-$81 and nothing at $0300-$03FF
# (the reach of $0300 indexed by X or Y); it reloads A before every store, never
# relies on X, Y or flags across a store, and runs with IRQs inhibited at the
# source ($4017 = $40, no mapper IRQ), so the choices below only need to not
# jump, not touch the stack, not write outside that scratch space and not be
# an unstable or jamming opcode. Branches take a zero offset, so taken or not
# they land on the next instruction. Only documented opcodes are used (the
# ROMs also run in other emulators for G3), and no indexed store whose index
# is not cleared first: STX zp,Y could reach the (zp,X) pointer at $80.
ZP = [0x90]  # a scratch zero-page operand, clear of the pointer at $80
ZPPTR = [0x80]  # the (zp,X) pointer, set to $0300 at reset
ABS = [0x00, 0x03]  # $0300, a scratch RAM operand
IMM = [0x00]
REL0 = [0x00]
SAFE = {
    # implied, one byte
    0x18: [],
    0x38: [],
    0x78: [],
    0xB8: [],
    0xD8: [],
    0xF8: [],
    0x88: [],
    0xC8: [],
    0xCA: [],
    0xE8: [],
    0x8A: [],
    0x98: [],
    0xA8: [],
    0xAA: [],
    0x0A: [],
    0x2A: [],
    0x4A: [],
    0x6A: [],
    0xEA: [],
    0xBA: [],
    # immediate
    0x09: IMM,
    0x29: IMM,
    0x49: IMM,
    0x69: IMM,
    0xA0: IMM,
    0xA2: IMM,
    0xA9: IMM,
    0xC0: IMM,
    0xC9: IMM,
    0xE0: IMM,
    0xE9: IMM,
    # branches with a zero offset
    0x10: REL0,
    0x30: REL0,
    0x50: REL0,
    0x70: REL0,
    0x90: REL0,
    0xB0: REL0,
    0xD0: REL0,
    0xF0: REL0,
    # zero page, read or write the scratch byte
    0x05: ZP,
    0x06: ZP,
    0x24: ZP,
    0x25: ZP,
    0x26: ZP,
    0x45: ZP,
    0x46: ZP,
    0x65: ZP,
    0x66: ZP,
    0x84: ZP,
    0x85: ZP,
    0x86: ZP,
    0xA4: ZP,
    0xA5: ZP,
    0xA6: ZP,
    0xC4: ZP,
    0xC5: ZP,
    0xC6: ZP,
    0xE4: ZP,
    0xE5: ZP,
    0xE6: ZP,
    # zero page,X: X is cleared before every store, so these touch only $90;
    # zero page,Y appears only as LDX (a read), never as STX zp,Y, which
    # could reach the pointer at $80-$81
    0x15: ZP,
    0x16: ZP,
    0x35: ZP,
    0x36: ZP,
    0x55: ZP,
    0x56: ZP,
    0x75: ZP,
    0x76: ZP,
    0x94: ZP,
    0x95: ZP,
    0xB4: ZP,
    0xB5: ZP,
    0xB6: ZP,
    0xD5: ZP,
    0xD6: ZP,
    0xF5: ZP,
    0xF6: ZP,
    # absolute, the scratch RAM byte
    0x0D: ABS,
    0x0E: ABS,
    0x2C: ABS,
    0x2D: ABS,
    0x2E: ABS,
    0x4D: ABS,
    0x4E: ABS,
    0x6D: ABS,
    0x6E: ABS,
    0x8C: ABS,
    0x8D: ABS,
    0x8E: ABS,
    0xAC: ABS,
    0xAD: ABS,
    0xAE: ABS,
    0xCC: ABS,
    0xCD: ABS,
    0xCE: ABS,
    0xEC: ABS,
    0xED: ABS,
    0xEE: ABS,
    # absolute,X / ,Y: $0300 + at most 255 stays in RAM
    0x1D: ABS,
    0x1E: ABS,
    0x3D: ABS,
    0x3E: ABS,
    0x5D: ABS,
    0x5E: ABS,
    0x7D: ABS,
    0x7E: ABS,
    0x99: ABS,
    0x9D: ABS,
    0xB9: ABS,
    0xBC: ABS,
    0xBD: ABS,
    0xBE: ABS,
    0xD9: ABS,
    0xDD: ABS,
    0xDE: ABS,
    0xF9: ABS,
    0xFD: ABS,
    0xFE: ABS,
    0x19: ABS,
    0x39: ABS,
    0x59: ABS,
    0x79: ABS,
    # (zp,X) reads and one store: X is cleared before every store, so the
    # pointer is the two zero-page bytes at $80-$81, which the program sets
    # to $0300.
    # STA ($80,X): X is 0, so it stores through the pointer to $0300; no
    # whitelisted instruction writes $80-$81, so the pointer stays $0300.
    0x81: ZPPTR,
    0x01: ZPPTR,
    0x21: ZPPTR,
    0x41: ZPPTR,
    0x61: ZPPTR,
    0xA1: ZPPTR,
    0xC1: ZPPTR,
    0xE1: ZPPTR,
}


def long_write_follower(value, mask):
    """The safe instruction bytes whose opcode matches ``value`` under ``mask``."""
    # Only the two masks the stream uses: 0xFC (rising: bits 7-2 matter) and
    # 0xF0 (falling: bits 7-4). Any other would be searched wrongly below.
    if mask not in (0xFC, 0xF0):
        raise SystemExit(f"long_write_follower: unsupported mask ${mask:02X}")
    for low in range(4 if mask == 0xFC else 16):
        opcode = (value & mask) | low
        if opcode in SAFE:
            return [opcode] + SAFE[opcode]
    raise SystemExit(f"no safe opcode for ${value:02X} under mask ${mask:02X}")


def universal_bytes(bank, a0, data):
    """The two $4016 values for one chip write: OUT1 rising, then falling.

    Rising: D7-D4 = data high nibble, D3 = A0, D2 = A1, D1 = OUT1 = 1.
    Falling: D7-D4 = data low nibble, D1 = 0. D0 (OUT0, the controller
    strobe) stays 0 (docs/epsm.md, "Universal access").
    """
    a1 = 1 if bank == "B" else 0
    rising = (data & 0xF0) | (a0 << 3) | (a1 << 2) | 0x02
    falling = (data & 0x0F) << 4
    return rising, falling


def check_universal_stream():
    """Decode the universal stores back into chip writes, both ways the EPSM
    can latch them: the stored value (OUT1 changes on the store's cycle) and
    the follower's opcode (OUT1 changes one cycle later). Both must give
    ``WRITES``; a generator bug would otherwise build a ROM that tests
    something else."""
    # Each (bank, register) once: the G2 tests compare final register state
    # against this table, which a repeated register would make ambiguous.
    seen = [(bank, register) for bank, register, _ in WRITES]
    if len(seen) != len(set(seen)):
        raise SystemExit("WRITES repeats a (bank, register) pair")
    for delayed in (False, True):
        decoded, high, address = [], None, {}
        for bank, register, value in WRITES:
            for a0, data in ((0, register), (1, value)):
                rising, falling = universal_bytes(bank, a0, data)
                # The stored values drive the pins: OUT1 high and OUT0 (the
                # controller strobe) low on the rising store, both low on the
                # falling one. A follower's low two bits never matter: OUT1
                # comes from the store, the follower only supplies D7-D2.
                if rising & 0x03 != 0x02 or falling & 0x03 != 0x00:
                    raise SystemExit(
                        f"bad OUT bits for {bank} ${register:02X}: "
                        f"rising ${rising:02X}, falling ${falling:02X}"
                    )
                if delayed:
                    rising = long_write_follower(rising, 0xFC)[0]
                    falling = long_write_follower(falling, 0xF0)[0]
                high = rising
                byte = (high & 0xF0) | (falling >> 4)
                chip_a0, chip_a1 = (high >> 3) & 1, (high >> 2) & 1
                chip_bank = "B" if chip_a1 else "A"
                if chip_a0 == 0:
                    address[chip_bank] = byte
                else:
                    decoded.append((chip_bank, address.get(chip_bank), byte))
        if decoded != WRITES:
            raise SystemExit(f"universal stream decodes wrongly (delayed={delayed})")


def lines_direct():
    out = []
    for bank, register, value in WRITES:
        latch, port = ("$401C", "$401D") if bank == "A" else ("$401E", "$401F")
        out += [
            f"    lda #${register:02X}",
            f"    sta {latch}",
            "    jsr wait",
            f"    lda #${value:02X}",
            f"    sta {port}",
            "    jsr wait",
        ]
    return out


def lines_universal():
    out = []
    for bank, register, value in WRITES:
        for a0, data in ((0, register), (1, value)):
            rising, falling = universal_bytes(bank, a0, data)
            # Bits 7-2 of the rising value are latched; bits 7-4 of the falling.
            for stored, mask in ((rising, 0xFC), (falling, 0xF0)):
                follower = long_write_follower(stored, mask)
                out += [
                    "    ldx #0",
                    f"    lda #${stored:02X}",
                    "    sta $4016",
                    "    .byte " + ", ".join(f"${b:02X}" for b in follower),
                ]
            out.append("    jsr wait")
    return out


# --- epsm_parity.nes: the OUT1 timing at a known CPU/APU parity (G2) --------
#
# Each ROM starts from one of the nesdev wiki's two syncs (SYNC_OAM and
# SYNC_DMC below) plus a 3-cycle pad, which puts the first cycle of the next
# instruction on a PUT cycle. From there
# the code is straight-line with every cycle counted (no branches, no page
# crossings), so each $4016 store's write cycle has a known parity. A store
# written on a GET cycle is latched as written; one written on a PUT cycle is
# latched one cycle later, from the next instruction's opcode fetch. These
# stores are deliberately NOT long writes, so the two cases latch different
# bits and the result shows which one the emulator implemented.

# Two-cycle followers for the PUT experiment, (opcode, operand bytes). Their
# latched bits (7-4, plus 3 = A0 and 2 = A1 on a rising edge) spell a
# different write than the stored values do.
PARITY_GET_WRITE = ("A", 0x41, 0x3C)  # stored on GET cycles: must arrive
PARITY_PUT_STORED = ("A", 0x40, 0x5A)  # stored on PUT cycles: must NOT arrive
PARITY_PUT_FOLLOWERS = [
    (0xA0, [0x00]),  # LDY #: rising, address phase: high nibble A, A0=0, A1=0
    (0x88, []),  # DEY: falling: address low nibble 8 -> address $A8
    (0x69, [0x00]),  # ADC #: rising, data phase: high nibble 6, A0=1, A1=0
    (0xEA, []),  # NOP: falling: data low nibble E -> data $6E
]


# The read-modify-write experiments. OUT1 is high and the high nibble of an
# address latched; then an RMW instruction reads $40 from $4016 (no buttons
# pressed: D0 = 0; D7-D5 are open bus, the $40 left by the address's high
# byte; D4-D1 are not driven), writes it back unchanged on a PUT cycle (the
# dummy write: bit 1 low) and writes its result on the next, GET, cycle. The
# OUT pins are updated once per APU clock, on the GET cycle, so the pin only
# ever sees the second write:
#
# * DEC writes $3F, bit 1 high again: the pin never moves. Nothing is latched
#   or written, and the next store completes the address from the first rise.
#   An emulator that treats the two writes as two edges writes $43 instead,
#   latches a second rise and then writes bank B.
# * ASL writes $80, bit 1 still low: one falling edge, latching the SECOND
#   write's high nibble, so the address's low nibble is 8, not 4.
RMW_READ = 0x40
RMW_HIGH = 0x40  # the address high nibble both experiments latch, bank A
DEC_WRITE = ("A", 0x45, 0x55)
ASL_WRITE = ("A", 0x48, 0x66)


def parity_program():
    """The parity experiments as source lines, plus the expected writes.

    Returns (lines, expected), expected being the writes the chip must
    receive, computed by simulating the pin rule over every $4016 write: the
    OUT1 pin takes the register's value on GET cycles, so a GET-cycle write
    that changes it latches the written value, a PUT-cycle write latches the
    next cycle's data bus, and a PUT-cycle write followed by another write on
    that next cycle never reaches the pin.
    """
    lines, t = [], 0  # t: cycles since the PUT cycle the sync leaves
    writes = []  # (cycle, $4016 value, write on PUT, next cycle's data bus)

    def emit(text, cycles):
        nonlocal t
        lines.append(text)
        t += cycles

    def store(value, want_put, follower=None):
        # lda #imm is 2 cycles, sta abs 4; the write is the store's last cycle.
        if ((t + 5) % 2 == 0) != want_put:
            emit("    sta $90", 3)  # three cycles flip the parity
        emit(f"    lda #${value:02X}", 2)
        write_is_put = (t + 3) % 2 == 0
        assert write_is_put == want_put
        emit("    sta $4016", 4)
        opcode, operand = follower or (0xEA, [])  # NOP
        emit("    .byte " + ", ".join(f"${b:02X}" for b in [opcode] + operand), 2)
        writes.append((t - 3, value, write_is_put, opcode))

    def settle():
        for _ in range(22):  # 44 cycles: past the longest busy window
            emit("    nop", 2)

    def chip_write(bank, register, value, want_put, followers=None):
        followers = followers or [None] * 4
        k = 0
        for a0, data in ((0, register), (1, value)):
            rising, falling = universal_bytes(bank, a0, data)
            store(rising, want_put, followers[k])
            store(falling, want_put, followers[k + 1])
            k += 2
        settle()

    def rmw(mnemonic, result):
        # Absolute RMW: 6 cycles, the dummy write on cycle 5 and the second
        # write on cycle 6, placed so the dummy write lands on a PUT cycle.
        if (t + 4) % 2 != 0:
            emit("    sta $90", 3)
        writes.append((t + 4, RMW_READ, True, result))
        writes.append((t + 5, result, False, None))
        emit(f"    {mnemonic} $4016", 6)

    # Strobe the controllers with OUT1 low, so the RMW reads below return
    # buttons (0) and not a spent report's 1s. 12 cycles; no OUT1 edge.
    for value in (0x01, 0x00):
        emit(f"    lda #${value:02X}", 2)
        emit("    sta $4016", 4)
        writes.append((t - 1, value, (t - 1) % 2 == 0, None))

    chip_write(*PARITY_GET_WRITE, want_put=False)
    chip_write(*PARITY_PUT_STORED, want_put=True, followers=PARITY_PUT_FOLLOWERS)

    rising, _ = universal_bytes("A", 0, RMW_HIGH)
    store(rising, want_put=False)  # OUT1 high, the address high nibble latched
    rmw("dec", (RMW_READ - 1) & 0xFF)
    _, falling = universal_bytes("A", 0, DEC_WRITE[1])
    store(falling, want_put=False)  # the address's low nibble
    settle()
    for value in universal_bytes("A", 1, DEC_WRITE[2]):
        store(value, want_put=False)
    settle()

    store(rising, want_put=False)
    rmw("asl", (RMW_READ << 1) & 0xFF)  # its second write completes the address
    settle()
    for value in universal_bytes("A", 1, ASL_WRITE[2]):
        store(value, want_put=False)
    settle()

    expected, out1, rise, latched = [], False, 0, {}
    for k, (cycle, value, is_put, next_bus) in enumerate(writes):
        if is_put and k + 1 < len(writes) and writes[k + 1][0] == cycle + 1:
            continue  # replaced before the GET cycle: never on the pin
        level = bool(value & 0x02)
        if level == out1:
            continue
        out1 = level
        bus = next_bus if is_put else value
        if level:
            rise = bus & 0xFC
        else:
            data = (rise & 0xF0) | (bus >> 4)
            chip_bank = "B" if (rise >> 2) & 1 else "A"
            if (rise >> 3) & 1 == 0:
                latched[chip_bank] = data
            else:
                # A bank's address latch is $00 until written (power-on).
                expected.append((chip_bank, latched.get(chip_bank, 0x00), data))
    if PARITY_GET_WRITE not in expected or PARITY_PUT_STORED in expected:
        raise SystemExit(f"parity experiment does not discriminate: {expected}")
    if expected[2:] != [DEC_WRITE, ASL_WRITE]:
        raise SystemExit(f"RMW experiments deliver something else: {expected}")
    if any(reg == 0x20 for _, reg, _ in expected):
        raise SystemExit("parity experiment would write $20")
    return lines, expected


# OAM DMA sync (the same wiki page, "OAM DMA sync"): OAM DMA always ends on
# a PUT cycle, so the next instruction begins on a GET cycle; one 3-cycle
# instruction then puts the experiments' first cycle on a PUT, as the
# accounting in parity_program() assumes.
#
# The DMC sync is used too, with a caveat (T-EPSM-DMC-SYNC-PARITY). The wiki
# says the instruction after its sequence starts on a PUT cycle, but in both
# MesenCE 2.2.1 (run as a black box) and RustyNES it starts on a GET cycle:
# epsm_sync_probe.nes below measures it with the wiki's controller-strobe
# method and both emulators give the same four results. So the DMC variant
# adds the same 3-cycle pad, which makes it match the reference; whether
# hardware follows the wiki's wording instead needs a hardware run.
SYNC_OAM = """\
    lda #$02
    sta $4014           ; OAM DMA from $0200: ends on a PUT cycle
"""

SYNC_DMC = """\
    lda #$0F
    sta $4010           ; DMC: no IRQ, no loop, fastest rate
    lda #$00
    sta $4012           ; sample at $C000
    sta $4013           ; length 1 byte
    lda #$10
    sta $4015           ; STx $4015: start the silent sample
    sta $00             ; STx zp: DMA lands 4 cycles later
    sta $00             ; STx zp: overrides the second DMA
"""

# Both syncs leave the next instruction on a GET cycle (the sync probe measures
# it); the parity ROMs add this so their first cycle is a PUT.
SYNC_PAD = "    sta $90             ; 3 cycles from a GET: the next instruction is on a PUT"


PROLOGUE = """\
.segment "HEADER"
    .byte "NES", $1A
    .byte 2, 0          ; 32 KiB PRG, CHR-RAM
    .byte $00           ; mapper 0, horizontal
    .byte $0B           ; NES 2.0, console type 3 (extended)
    .byte 0, 0, 0       ; mapper/submapper high, ROM size high, PRG-RAM none
    .byte $07           ; 8 KiB CHR-RAM
    .byte 0             ; NTSC
    .byte $04           ; extended console type 4: EPSM
    .byte 0, 0

.segment "CODE"
reset:
    sei
    cld
    ldx #$FF
    txs
    lda #$40
    sta $4017           ; inhibit the APU frame IRQ
    lda #0
    sta $2000
    sta $2001
    ; OUT1 low before the first universal write. These ROMs assume a power-on
    ; start, where OUT1 is already low and this store is a no-op for the
    ; EPSM. After a warm reset that left OUT1 high, the interrupted program's
    ; half-write is already latched, and this falling edge (like any first
    ; store that drives OUT1 low) completes it; no follower choice avoids
    ; that, so the expected-writes table describes a power-on run only.
    sta $4016
    lda #$00
    sta $80
    lda #$03
    sta $81             ; ($80) -> $0300 for the (zp,X) followers
"""

EPILOGUE = """\
idle:
    jmp idle

; Longer than the longest busy window (192 master cycles, 24 us, about 43
; CPU cycles on NTSC): 12 for jsr/rts, 2 for ldy, then 9 * 5 for the taken
; branches and 4 for the last dey and its untaken bne, at least 63 CPU cycles
; (72 if the taken bne crosses a page, which only lengthens the wait).
wait:
    ldy #10
:   dey
    bne :-
    rts

nmi:
irq:
    rti

.segment "VECTORS"
    .word nmi, reset, irq
"""

CFG = """\
MEMORY {
    HDR: start = $0000, size = $0010, type = ro, file = %O, fill = yes;
    PRG: start = $8000, size = $8000, type = ro, file = %O, fill = yes, fillval = $FF;
}
SEGMENTS {
    HEADER:  load = HDR, type = ro;
    CODE:    load = PRG, type = ro, start = $8000;
    VECTORS: load = PRG, type = ro, start = $FFFA;
}
"""


# --- epsm_sync_probe.nes: which parity each sync leaves, without the EPSM --
#
# The wiki's "Controller strobe detection": with a standard controller whose
# report is already read out (further reads return 1), INC $4016 raises the
# strobe (OUT0) for one cycle, and whether the controller sees it depends on
# the CPU/APU parity, by the same OUT-pin rule the EPSM's OUT1 follows. The
# D-pad bits then read 0 if it was seen and 1 if not. Four cases, after each
# sync with a 0- or 3-cycle pad, store their D-pad nibble at $0300-$0303, and
# $A5 at $0304 marks the end. MesenCE 2.2.1 and RustyNES both give
# 00 0F 00 0F: seen with no pad, so both raw syncs leave a GET cycle.


def sync_probe_lines():
    lines = []
    cases = (("oam", 0), ("oam", 3), ("dmc", 0), ("dmc", 3))
    for k, (sync, pad) in enumerate(cases):
        # The raw syncs, without the pad the parity ROMs add.
        raw = SYNC_OAM if sync == "oam" else SYNC_DMC
        lines += [
            f"    ; case {k}: {sync} sync, pad {pad}",
            "    lda #1",
            "    sta $4016",
            "    lda #0",
            "    sta $4016",
            "    ldx #16",
            ":   lda $4016           ; read the report out: further reads give 1",
            "    dex",
            "    bne :-",
            raw.rstrip("\n"),
        ]
        if pad:
            lines.append("    sta $90             ; 3-cycle pad")
        lines += [
            "    inc $4016           ; a one-cycle strobe, seen or not by parity",
            "    lda $4016",
            "    lda $4016",
            "    lda $4016",
            "    lda $4016           ; A, B, Select, Start",
            "    lda #0",
            "    sta $91",
            "    ldx #4",
            ":   lda $4016",
            "    lsr a",
            "    rol $91",
            "    dex",
            "    bne :-",
            "    lda $91",
            f"    sta ${0x0300 + k:04X}",
        ]
    lines += ["    lda #$A5", "    sta $0304"]
    return lines


# Gate G3 (plan v3.7.5): the board's clock, the NES frame and the note timing.
EPSM_CLOCK_HZ = 8_000_000
NOTE_ON_FRAMES = 30
NOTE_OFF_FRAMES = 15
# Long enough to start after MesenCE's own start-up, which moved its audio by
# three or four frames about six seconds in on every measured run.
LEAD_IN_FRAMES = 600
# A short FM blip before every note. A recording made in real time (MesenCE's)
# can gain or lose a few frames anywhere; each note's onset is measured from
# its own marker, so such a glitch elsewhere cannot move it.
MARKER_ON_FRAMES = 3
MARKER_GAP_FRAMES = 7


def fm_fnum(freq, block):
    """The F-number for ``freq`` in ``block`` (docs/epsm.md, "Pitch")."""
    return round(144 * freq * 2**20 / EPSM_CLOCK_HZ / 2 ** (block - 1))


def fm_freq(fnum, block):
    """The frequency an F-number gives, the inverse of ``fm_fnum``."""
    return fnum * EPSM_CLOCK_HZ * 2 ** (block - 1) / (144 * 2**20)


def ssg_period(freq):
    """The SSG tone period for ``freq`` (docs/epsm.md, "SSG unit")."""
    return round(EPSM_CLOCK_HZ / (64 * freq))


def notes_program():
    """Gate G3's notes: program lines and the manifest.

    Every note is played alone, ``NOTE_ON_FRAMES`` long with
    ``NOTE_OFF_FRAMES`` of silence after it, after ``LEAD_IN_FRAMES`` of
    silence at the start; frames are counted by the NMI. Tonal notes are FM
    algorithm 7 with one sounding operator, integer multiplier and no feedback,
    and SSG tones; non-tonal ones are FM with feedback 7, SSG noise and the
    six drums (which sound only where the user's rhythm ROM is present).
    """
    out, notes = [], []
    frame = LEAD_IN_FRAMES

    def write(bank, register, value):
        latch, port = ("$401C", "$401D") if bank == "A" else ("$401E", "$401F")
        out.extend(
            [
                f"    lda #${register:02X}",
                f"    sta {latch}",
                "    jsr wait",
                f"    lda #${value:02X}",
                f"    sta {port}",
                "    jsr wait",
            ]
        )

    def frames(count):
        # X is eight bits: a longer wait is made of shorter ones.
        while count > 0:
            step = min(count, 255)
            out.extend([f"    ldx #{step}", "    jsr frames"])
            count -= step

    def note(name, unit, tonal, f0, on, off):
        nonlocal frame
        marker_on()
        frames(MARKER_ON_FRAMES)
        marker_off()
        frames(MARKER_GAP_FRAMES)
        marker_frame = frame
        frame += MARKER_ON_FRAMES + MARKER_GAP_FRAMES
        on()
        frames(NOTE_ON_FRAMES)
        off()
        frames(NOTE_OFF_FRAMES)
        entry = {"name": name, "unit": unit, "tonal": tonal, "marker_frame": marker_frame,
                 "start_frame": frame, "frames": NOTE_ON_FRAMES}
        if f0 is not None:
            entry["f0_hz"] = round(f0, 3)
        notes.append(entry)
        frame += NOTE_ON_FRAMES + NOTE_OFF_FRAMES

    # YMF288 mode, six FM channels, every SSG channel off and silent.
    for register, value in ((0x20, 0x02), (0x29, 0x80), (0x07, 0x3F), (0x08, 0), (0x09, 0),
                            (0x0A, 0), (0x11, 0x3F)):
        write("A", register, value)
    frames(LEAD_IN_FRAMES)

    def fm_voice(channel, freq, block, multiple, feedback):
        """Key-on and key-off for one FM channel: algorithm 7, S1 alone."""
        bank, within = ("A", channel) if channel < 3 else ("B", channel - 3)
        code = channel if channel < 3 else channel + 1
        fnum = fm_fnum(freq, block)

        def on():
            # S1 sounds (slot offset 0); S3, S2 and S4 are silent.
            for slot in (0, 4, 8, 12):
                level = 0 if slot == 0 else 0x7F
                for register, value in ((0x30, multiple if slot == 0 else 1), (0x40, level),
                                        (0x50, 0x1F), (0x60, 0), (0x70, 0), (0x80, 0x0F),
                                        (0x90, 0)):
                    write(bank, register + slot + within, value)
            write(bank, 0xB0 + within, feedback << 3 | 7)
            write(bank, 0xB4 + within, 0xC0)
            write(bank, 0xA4 + within, block << 3 | fnum >> 8)
            write(bank, 0xA0 + within, fnum & 0xFF)
            write("A", 0x28, 0xF0 | code)

        def off():
            write("A", 0x28, code)

        return on, off

    def fm(name, channel, freq, block, multiple, feedback):
        on, off = fm_voice(channel, freq, block, multiple, feedback)
        tonal = feedback == 0
        f0 = fm_freq(fm_fnum(freq, block), block) * multiple if tonal else None
        note(name, "fm", tonal, f0, on, off)

    marker_on, marker_off = fm_voice(0, 1760.0, 6, 1, 0)
    fm("FM1 A4", 0, 440.0, 4, 1, 0)
    fm("FM2 E5", 1, 659.255, 5, 1, 0)
    fm("FM3 C5", 2, 523.251, 5, 1, 0)
    fm("FM4 C4", 3, 261.626, 4, 1, 0)
    fm("FM5 A3 x2", 4, 220.0, 3, 2, 0)
    fm("FM6 G4", 5, 391.995, 4, 1, 0)
    fm("FM1 A4 feedback 7", 0, 440.0, 4, 1, 7)
    fm("FM6 C3 feedback 7", 5, 130.813, 3, 1, 7)

    def ssg(name, channel, freq, noise_period):
        def on():
            if noise_period is None:
                write("A", 2 * channel, ssg_period(freq) & 0xFF)
                write("A", 2 * channel + 1, ssg_period(freq) >> 8)
                write("A", 0x07, 0x3F & ~(1 << channel))
            else:
                write("A", 0x06, noise_period)
                write("A", 0x07, 0x3F & ~(8 << channel))
            write("A", 0x08 + channel, 0x0F)

        def off():
            write("A", 0x08 + channel, 0)
            write("A", 0x07, 0x3F)

        f0 = None if noise_period is not None else EPSM_CLOCK_HZ / (64 * ssg_period(freq))
        note(name, "ssg", noise_period is None, f0, on, off)

    ssg("SSG A A4", 0, 440.0, None)
    ssg("SSG B E5", 1, 659.255, None)
    ssg("SSG C A3", 2, 220.0, None)
    ssg("SSG A noise 8", 0, None, 8)
    ssg("SSG C noise 24", 2, None, 24)

    for number, drum in enumerate(("bass drum", "snare drum", "top cymbal", "hi-hat", "tom",
                                   "rim shot")):
        def on(number=number):
            write("A", 0x18 + number, 0xDF)
            write("A", 0x10, 1 << number)

        def off(number=number):
            write("A", 0x10, 0x80 | 1 << number)

        note(drum.capitalize(), "rhythm", False, None, on, off)

    manifest = {
        "comment": "Gate G3 notes (tests/roms/epsm/build.py, notes_program). Frames are NES "
        "frames counted from the first NMI; notes are played one at a time, each after a "
        "1760 Hz FM1 marker of MARKER_ON_FRAMES frames that starts at marker_frame.",
        "epsm_clock_hz": EPSM_CLOCK_HZ,
        "marker_frames": MARKER_ON_FRAMES,
        "notes": notes,
    }
    return out, manifest


NOTES_EPILOGUE = """\
idle:
    jmp idle

; As in the other ROMs: longer than the longest busy window.
wait:
    ldy #10
:   dey
    bne :-
    rts

; Wait X frames, counted by the NMI.
frames:
    lda $10
:   cmp $10
    beq :-
    dex
    bne frames
    rts

nmi:
    inc $10
irq:
    rti

.segment "VECTORS"
    .word nmi, reset, irq
"""


def tool(name):
    # An explicit CC65_HOME must hold the tool: falling back to PATH there
    # could build with a different cc65 than the one the ROMs record.
    # shutil.which also finds ``ca65.exe`` on Windows.
    home = os.environ.get("CC65_HOME")
    if home:
        found = shutil.which(name, path=str(Path(home) / "bin"))
        if not found:
            raise SystemExit(f"{name} not found in CC65_HOME/bin ({home}/bin)")
        return found
    found = shutil.which(name)
    if not found:
        raise SystemExit(f"{name} not found (set CC65_HOME or PATH)")
    return found


def build(out_dir):
    check_universal_stream()
    out_dir.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory() as tmp:
        tmp = Path(tmp)
        (tmp / "nrom.cfg").write_text(CFG, encoding="utf-8", newline="\n")
        parity_lines, parity_expected = parity_program()
        programs = (
            ("epsm_direct", lines_direct()),
            ("epsm_universal", lines_universal()),
            ("epsm_parity", [SYNC_OAM.rstrip("\n"), SYNC_PAD] + parity_lines),
            ("epsm_parity_dmc", [SYNC_DMC.rstrip("\n"), SYNC_PAD] + parity_lines),
            ("epsm_sync_probe", sync_probe_lines()),
        )
        notes_lines, manifest = notes_program()
        # The notes count frames by the NMI. The PPU ignores $2000 until it has
        # warmed up (about one frame after power-on), so two vblanks pass first.
        notes_body = [
            "    bit $2002",
            ":   bit $2002",
            "    bpl :-",
            ":   bit $2002",
            "    bpl :-",
            "    lda #0",
            "    sta $10",
            "    lda #$80",
            "    sta $2000",
        ]
        programs += (("epsm_notes", notes_body + notes_lines),)
        for name, body in programs:
            src = tmp / f"{name}.s"
            epilogue = NOTES_EPILOGUE if name == "epsm_notes" else EPILOGUE
            src.write_text(
                PROLOGUE + "\n".join(body) + "\n" + epilogue, encoding="utf-8", newline="\n"
            )
            subprocess.run([tool("ca65"), "-o", str(tmp / f"{name}.o"), str(src)], check=True)
            subprocess.run(
                [
                    tool("ld65"),
                    "-C",
                    str(tmp / "nrom.cfg"),
                    "-o",
                    str(out_dir / f"{name}.nes"),
                    str(tmp / f"{name}.o"),
                ],
                check=True,
            )
    # LF and UTF-8 on every platform, so --check compares byte for byte.
    for name, writes in (("epsm_writes.txt", WRITES), ("epsm_parity_writes.txt", parity_expected)):
        table = "".join(f"{bank} {register:02X} {value:02X}\n" for bank, register, value in writes)
        (out_dir / name).write_text(table, encoding="utf-8", newline="\n")
    (out_dir / "epsm_notes.json").write_text(
        json.dumps(manifest, indent=1) + "\n", encoding="utf-8", newline="\n"
    )


def main():
    parser = argparse.ArgumentParser(description="Rebuild the EPSM register-path test ROMs.")
    parser.add_argument("--out", type=Path, default=None, help="output directory (default: here)")
    parser.add_argument(
        "--check",
        action="store_true",
        help="rebuild into a temporary directory and fail if any committed output differs",
    )
    args = parser.parse_args()
    if args.check and args.out is not None:
        parser.error("--check compares against the committed outputs; it does not take --out")
    if not args.check:
        build(args.out if args.out is not None else HERE)
        return 0
    with tempfile.TemporaryDirectory() as tmp:
        tmp = Path(tmp)
        build(tmp)
        # A committed output that is missing is as stale as one that differs.
        stale = [
            p.name
            for p in sorted(tmp.iterdir())
            if not (HERE / p.name).is_file() or (HERE / p.name).read_bytes() != p.read_bytes()
        ]
    if stale:
        print("out of date with build.py: " + ", ".join(stale), file=sys.stderr)
        return 1
    print("all outputs match build.py")
    return 0


if __name__ == "__main__":
    sys.exit(main())
