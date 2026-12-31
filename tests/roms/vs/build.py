#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 DoubleGate
# SPDX-License-Identifier: CC0-1.0
"""Rebuild the v3.8.4 Vs. System test ROMs.

    python3 tests/roms/vs/build.py [--out DIR]
    python3 tests/roms/vs/build.py --check   # committed outputs == a fresh build

All are mapper 99 with an NES 2.0 header that names the Vs. System, and 8 KiB of
CHR-ROM. They leave what they found in the cabinet's RAM at ``$6000`` and show it as
a row of 16 squares near the top of the picture (white = 1), so that a program or a
picture can tell. ``ca65``/``ld65`` come from ``$CC65_HOME/bin`` or ``PATH``; a missing
tool is an error, never a skip. The build runs in a temporary directory, and two builds
give identical files. No library or runtime is linked.

* ``gun.nes``: the light gun (header byte 15 = ``$07``), with an RP2C04-0001. In that
  chip's colours ``$08`` is white and ``$30``, white elsewhere, is black, so light is
  sensed right only in the colours of the chip. A white box covers lines 96 to 127 and
  columns 96 to 159; the rest is black but for the squares. Every frame, in vertical
  blanking, the ROM reads ten bits after a strobe. In even frames it then strobes and
  reads the light bit about once a line, and counts; in odd frames it strobes once
  before the picture, reads near line 120, and then strobes and reads again.

  =========  =================================================================
  ``$6000``  frames finished (a byte, wraps)
  ``$6001``  the ten bits read in vertical blanking, one byte each
  ``$600B``  odd frames: the light bit of the strobe before the picture
  ``$600C``  odd frames: the light bit of a strobe near line 120
  ``$600D``  even frames: the poll that first saw light (``$FF`` = none)
  ``$600E``  even frames: how many polls saw light
  ``$600F``  bit 0 of ``$4017``, the first read after the strobe
  =========  =================================================================

  The squares are the ten bits, then ``$600B``, ``$600C``, "a poll saw light", and
  ``$600F``.

Written from the nesdev wiki ("Vs. System", "Zapper", "PPU palettes", "NES 2.0").
"""

import argparse
import filecmp
import os
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent

CFG = """\
MEMORY {
    ZP:     start = $10,   size = $F0,   type = rw;
    HEADER: start = 0,     size = $10,   type = ro, file = %O, fill = yes;
    PRG:    start = $8000, size = $8000, type = ro, file = %O, fill = yes;
    CHR:    start = 0,     size = $2000, type = ro, file = %O, fill = yes;
}
SEGMENTS {
    ZEROPAGE: load = ZP,     type = zp;
    HEADER:   load = HEADER, type = ro;
    CODE:     load = PRG,    type = ro, start = $8000;
    VECTORS:  load = PRG,    type = ro, start = $FFFA;
    CHR:      load = CHR,    type = ro;
}
"""


def header(vs, device):
    """An NES 2.0 header: mapper 99, a Vs. System whose byte 13 is ``vs``, and the
    default expansion device ``device``."""
    return f"""\
.segment "HEADER"
    .byte "NES", $1A, 2, 1, $38, $69, 0, 0, 0, 0, 0, ${vs:02X}, 0, ${device:02X}
"""


# What every ROM shares: power-on, a cleared picture with tile 0 dark and tile 1 lit,
# and `show`, which turns the 16 bytes at `squares` into squares. `frame` is the ROM's
# own work, called at the start of vertical blanking.
COMMON = """\
.segment "VECTORS"
    .addr nmi, reset, irq
.segment "CHR"
    .res 16, 0
    .res 8, $FF
    .res 8, 0
.segment "ZEROPAGE"
squares:  .res 16
ticks:    .res 1
start:    .res 1
first:    .res 1
.segment "CODE"
reset:
    sei
    cld
    ldx #$FF
    txs
    inx
    stx $2000
    stx $2001
    stx $4010
    lda #$02            ; OUT1 high: the RAM is this CPU's
    sta $4016
    lda #$40
    sta $4017
    bit $2002
:   bit $2002
    bpl :-
    lda #0
:   sta $00,x
    sta $6000,x
    inx
    bne :-
:   bit $2002
    bpl :-
    ; Four pages of tile 0 and attributes 0 at $2000, then the palette.
    lda #$20
    sta $2006
    lda #0
    sta $2006
    ldy #4
:   sta $2007
    inx
    bne :-
    dey
    bne :-
    lda #$3F
    sta $2006
    stx $2006
    lda #DARK
    sta $2007
    lda #LIT
    sta $2007
"""

# The end of power-on, and the services. `nmi` only counts, so the main program is
# never interrupted in the middle of a read of a serial port.
SERVICES = """\
    lda #0
    sta $2006
    sta $2006
    bit $2002
    lda #$80
    sta $2000
main:
    lda ticks
:   cmp ticks
    beq :-
    jsr frame
    jmp main
nmi:
    inc ticks
irq:
    rti

; Show the squares: row 3, columns 8 to 23. 16 stores, well inside the blanking.
show:
    bit $2002
    lda #$20
    sta $2006
    lda #$68
    sta $2006
    ldx #0
:   lda squares,x
    sta $2007
    inx
    cpx #16
    bne :-
    lda #0
    sta $2006
    sta $2006
    lda #$0A            ; the background, its left column too
    sta $2001
    rts
"""

GUN = (
    header(0x02, 0x07)
    + """\
DARK = $30              ; black on an RP2C04-0001, white on other chips
LIT = $08               ; white on an RP2C04-0001
"""
    + COMMON
    + """\
    ; The box: rows 12 to 15, columns 12 to 19.
    ldy #0
row:
    lda #$21
    sta $2006
    lda box,y
    sta $2006
    lda #1
    ldx #8
:   sta $2007
    dex
    bne :-
    iny
    cpy #4
    bne row
"""
    + SERVICES
    + """\
box:
    .byte $8C, $AC, $CC, $EC

; Strobe, with OUT1 left high.
strobe:
    lda #$03
    sta $4016
    lda #$02
    sta $4016
    rts

; A strobe and seven reads: the light bit in A (0 or 1).
light:
    jsr strobe
read_light:
    bit $4016
    bit $4016
    bit $4016
    bit $4016
    bit $4016
    bit $4016
    lda $4016
    and #1
    rts

frame:
    jsr show
    jsr strobe
    lda $4017
    and #1
    sta $600F
    sta squares+13
    ldx #0
:   lda $4016
    and #1
    sta $6001,x
    sta squares,x
    inx
    cpx #10
    bne :-
    lda $6000
    lsr
    bcs odd

    ; Even: a poll about once a line until the next blanking.
    lda #$FF
    sta first
    ldx #0              ; polls
    ldy #0              ; polls that saw light
    lda ticks
    sta start
poll:
    jsr light
    beq :+
    iny
    lda first
    cmp #$FF
    bne :+
    stx first
:   inx
    lda #5              ; about 116 cycles a poll: fewer than 256 polls a frame
:   sec
    sbc #1
    bne :-
    lda ticks
    cmp start
    beq poll
    sty $600E
    lda first
    sta $600D
    lda #0
    cpy #1
    rol
    sta squares+12
    inc $6000
    ; The blanking of the odd frame has begun: do its work at once.
    jmp frame

odd:
    ; One strobe before the picture, and a wait until near line 120.
    jsr strobe
    ldx #12
    ldy #0
:   dey
    bne :-
    dex
    bne :-
    jsr read_light
    sta $600B
    sta squares+10
    jsr light
    sta $600C
    sta squares+11
    inc $6000
    rts
"""
)

ROMS = {"gun": GUN}


def tool(name):
    home = os.environ.get("CC65_HOME")
    path = Path(home) / "bin" / name if home else shutil.which(name)
    if not path or not Path(path).exists():
        sys.exit(f"{name} not found: set CC65_HOME or put cc65's tools on PATH")
    return str(path)


def assemble(name, source, out, tmp):
    (tmp / f"{name}.s").write_text(source, encoding="utf-8")
    cfg = tmp / "vs.cfg"
    cfg.write_text(CFG, encoding="utf-8")
    obj = tmp / f"{name}.o"
    subprocess.run([tool("ca65"), "-o", str(obj), str(tmp / f"{name}.s")], check=True)
    subprocess.run([tool("ld65"), "-C", str(cfg), "-o", str(out), str(obj)], check=True)


def build(out_dir):
    out_dir.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory() as tmp:
        for name, source in ROMS.items():
            assemble(name, source, out_dir / f"{name}.nes", Path(tmp))


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--out", type=Path, default=HERE)
    parser.add_argument("--check", action="store_true", help="compare a fresh build, write nothing")
    args = parser.parse_args()
    if not args.check:
        build(args.out)
        return 0
    with tempfile.TemporaryDirectory() as tmp:
        build(Path(tmp))
        names = [f"{name}.nes" for name in ROMS]
        _, changed, missing = filecmp.cmpfiles(tmp, HERE, names, shallow=False)
    for name in changed + missing:
        print(f"{name}: differs from a fresh build", file=sys.stderr)
    return 1 if changed or missing else 0


if __name__ == "__main__":
    sys.exit(main())
