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
* ``epsm_writes.txt``: the expected chip writes, one ``bank register value``
  line each (``A`` or ``B``, then two hex bytes), for the G2 tests (they land
  with the D5 bus wiring) to read, so the table lives in exactly one place.

Both ROMs are NROM-256 with 8 KiB CHR-RAM, an NES 2.0 header naming the EPSM
(byte 7 = ``$0B``: NES 2.0 and console type 3, extended; byte 13 = ``$04``:
extended console type EPSM), and they end in an idle loop with rendering off.
They show nothing; the G2 tests (with D5) are to read the chip's registers
after a few frames.

Tool discovery: ``ca65``/``ld65`` from ``$CC65_HOME/bin`` or ``PATH``. A
missing tool is an error, never a skip. The build runs in a temporary
directory, so nothing but the outputs reaches the tree, and two builds give
byte-identical ROMs.

Written from docs/epsm.md and the nesdev wiki's EPSM page; no other EPSM
program or library was consulted, so the long-write opcode choice below is
our own (a table of opcodes safe in this program), not Fiskbit's library.
"""

import argparse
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
        for name, body in (("epsm_direct", lines_direct()), ("epsm_universal", lines_universal())):
            src = tmp / f"{name}.s"
            src.write_text(
                PROLOGUE + "\n".join(body) + "\n" + EPILOGUE, encoding="utf-8", newline="\n"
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
    table = "".join(f"{bank} {register:02X} {value:02X}\n" for bank, register, value in WRITES)
    # LF and UTF-8 on every platform, so --check compares byte for byte.
    (out_dir / "epsm_writes.txt").write_text(table, encoding="utf-8", newline="\n")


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
