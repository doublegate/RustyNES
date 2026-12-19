#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 DoubleGate
# SPDX-License-Identifier: CC0-1.0
"""Rebuild the v3.8.0 hazard-finder test ROMs (T-HOMEBREW-HAZARDS).

    python3 tests/roms/hazards/build.py [--out DIR]
    python3 tests/roms/hazards/build.py --check   # committed outputs == a fresh build

Writes, into ``--out`` (default: this directory):

* ``clean.nes``: a well-behaved program. It clears RAM, waits for two vblanks,
  copies a sprite page by OAM DMA, reads the controllers the usual way, saves
  its registers in its NMI handler, resets the ``$2002`` latch, and counts
  frames. It also does two things that read bytes nobody wrote without harm:
  its NMI handler saves one and puts it back, and the sprite page it copies has
  some in a hidden sprite. Its wait loop calls a subroutine and stores a byte. Nothing it does depends on the power-on state;
* ``restart.nes``: another correct program, whose first NMI handlers abandon the
  program they interrupted instead of returning to it;
* ``uninit_ram.nes``: ``clean`` plus a branch on a byte its clear loop misses;
* ``uninit_oam.nes``: ``clean`` but for the ``Y`` of the last sprite, never
  written before the OAM DMA copies it;
* ``open_bus.nes``: ``clean`` plus a comparison with the byte that floats on the
  bus when ``$5000`` is read, among many reads of floating bits that are masked
  off or never used;
* ``alignment.nes``: one ``$2002`` read placed, by a counted delay, on the dot
  at which the vblank flag is set, so whether it sees the flag depends on how
  the CPU's clock lies against the PPU's;
* ``dma_phase.nes``: the same read after an OAM DMA, whose length (513 or 514
  cycles) depends on the APU's get/put phase;
* ``expected.txt``: for each ROM with a hazard, its kind, the program counter of
  the instruction at fault (the address of the source's ``hazard`` label, from
  the linker) and the address it reads. The tests read it, so the addresses
  live in exactly one place.

All are NROM-256 with 8 KiB CHR-RAM. ``ca65``/``ld65`` come from
``$CC65_HOME/bin`` or ``PATH``; a missing tool is an error, never a skip. The
build runs in a temporary directory and two builds give identical files.

Written from the nesdev wiki ("Init code", "Open bus behavior", "PPU frame
timing", "Controller reading code", "The frame and NMIs") with no library.
"""

import argparse
import filecmp
import os
import re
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
}
SEGMENTS {
    ZEROPAGE: load = ZP,     type = zp;
    HEADER:   load = HEADER, type = ro;
    CODE:     load = PRG,    type = ro, start = $8000;
    VECTORS:  load = PRG,    type = ro, start = $FFFA;
}
"""

HEADER = """\
.segment "HEADER"
    .byte "NES", $1A, 2, 0, 0, 0
    .res 8, 0
.segment "VECTORS"
    .addr nmi, reset, irq
"""

# The program every ROM but the two alignment ones shares. `@SPRITES@` and
# `@EXTRA@` are where they differ.
MAIN = (
    HEADER
    + """\
.segment "ZEROPAGE"
ready:    .res 1        ; set by main, cleared by the NMI handler
frames:   .res 1
pad:      .res 1
saved_a:  .res 1
pointer:  .res 2

.segment "CODE"
reset:
    sei
    cld
    ldx #$40
    stx $4017
    ldx #$FF
    txs
    inx
    stx $2000
    stx $2001
    stx $4010
    bit $2002
:   bit $2002
    bpl :-
    ; Clear RAM. Every store here makes a dummy read of the byte it is about to
    ; write, which must not be mistaken for a use of it.
    lda #0
:   sta $00,x
    sta $0100,x
    sta $0346,x         ; $0300-$0345 are left as they were at power-on
    sta $0400,x
    sta $0500,x
    sta $0600,x
    sta $0700,x
    inx
    bne :-
    sta $0302
    sta $0303
    ; The sprite page, hidden, through a zero-page pointer.
    sta pointer
    lda #$02
    sta pointer+1
    ldy #0
    lda #$FF
@SPRITES@
:   bit $2002
    bpl :-
    lda #$02
    sta $4014
    lda #$80
    sta $2000
main:
    inc ready
:   jsr idle            ; wait for the NMI handler
    jsr idle
    bne :-
    jsr read_pad
    lda pad
    beq :+
    inc $0302
:
@EXTRA@
    jmp main

; The wait loop goes round as often as it has time for. It stores the same byte
; each time, and its two calls push different return addresses.
idle:
    lda #$AA
    sta $0304
    lda ready
    rts

; Eight reads of $4016. Bits 5-7 float; only bit 0 is kept, through the carry.
read_pad:
    lda #1
    sta $4016
    sta pad
    lsr a
    sta $4016
:   lda $4016
    lsr a
    rol pad
    bcc :-
    rts

nmi:
    ; The interrupted program's registers depend on where it was, which is not
    ; a hazard: they are only put back.
    sta saved_a
    txa
    pha
    tya
    pha
    lda $0344           ; a byte nobody wrote, saved and put back
    pha
    bit $2002           ; reset the address latch; the value is not used
    lda #$3F
    sta $2006
    lda #$00
    sta $2006
    lda frames
    and #$3F
    sta $2007           ; the frame count, as the backdrop colour
    lda #0
    sta $2006           ; off the palette, or that entry is what is shown
    sta $2006
    sta $2005
    sta $2005
    lda #$02
    sta $4014
    inc frames
    lda #0
    sta ready
    pla
    sta $0344
    pla
    tay
    pla
    tax
    lda saved_a
irq:
    rti
"""
)

# The last sprite is hidden by its Y like the rest, so its other three bytes,
# which this leaves alone, are never seen.
SPRITES_HIDDEN = """\
:   sta (pointer),y
    iny
    cpy #$FD
    bne :-"""

# The last sprite's Y is left alone too, so it can be anywhere.
SPRITES_SHORT = SPRITES_HIDDEN.replace("$FD", "$FC")

READ_RAM = """\
hazard:
    lda $0345
    ldx $0343           ; unwritten too, but nothing uses X
    cmp #0
    bne :+
    inc $0303
:"""

READ_OPEN_BUS = """\
hazard:
    lda $5000           ; nothing drives $5000: the high address byte floats
    ldx $5001           ; these float too, but nothing uses X
    ldx $5002
    ldx $5003
    ldx $5004
    cmp #$50
    bne :+
    inc $0303
:"""

# A correct program some of whose NMI handlers never return: the first twelve
# reset the stack pointer and go on as the main program, which then counts for
# many frames while ordinary handlers interrupt it at any point.
RESTART = (
    HEADER
    + """\
.segment "CODE"
reset:
    sei
    cld
    ldx #$FF
    txs
    inx
    stx $2000
    stx $2001
    stx $10
    stx $12
    stx $13
    bit $2002
:   bit $2002
    bpl :-
:   bit $2002
    bpl :-
    lda #$80
    sta $2000
forever:
    lda #0
    sta $14
spin:
    inc $14             ; cut off at a different count on each console
    jmp spin
work:
    inc $12
    bne work
    inc $13
    jmp work
nmi:
    lda #$80            ; 513 or 514 cycles, so each console drifts its own way
    sta $4014
    inc $10
    lda $10
    cmp #13
    bcs return
    ldx #$FF            ; abandon what was interrupted
    txs
    cmp #12
    beq work
    jmp forever
return:
    lda #0
    sta $2005
    sta $2005
irq:
    rti
"""
)

# The delay is counted in CPU cycles: an inner loop of 1279 + 5 - 1 cycles per
# pass, then NOPs. The constants were found by running the ROM, and the
# test fails if a change to either moves the read off the dot.
ALIGNMENT = (
    HEADER
    + """\
.segment "CODE"
reset:
    sei
    cld
    ldx #$FF
    txs
    inx
    stx $2000
    stx $2001
    bit $2002
@DMA@
    ldy #@OUTER@
:   dex
    bne :-
    dey
    bne :-
    ldx #@INNER@
:   dex
    bne :-
@NOPS@hazard:
    lda $2002
    sta $00
    lda #0
    sta $01
:   jmp :-
nmi:
irq:
    rti
"""
)


def main_rom(sprites=SPRITES_HIDDEN, extra=""):
    return MAIN.replace("@SPRITES@", sprites).replace("@EXTRA@", extra)


def alignment_rom(outer, inner, nops, dma=""):
    return (
        ALIGNMENT.replace("@OUTER@", str(outer))
        .replace("@INNER@", str(inner))
        .replace("@NOPS@", "    nop\n" * nops)
        .replace("@DMA@", dma)
    )


# From ROM, so the bytes copied are the same in every run.
DMA = """\
    lda #$80
    sta $4014"""

# name: (source, hazard kind or None, the address the hazard reads)
ROMS = {
    "clean": (main_rom(), None, None),
    "restart": (RESTART, None, None),
    "uninit_ram": (main_rom(extra=READ_RAM), "ram", 0x0345),
    "uninit_oam": (
        main_rom(sprites=SPRITES_SHORT).replace("    sta $4014\n", "hazard:\n    sta $4014\n", 1),
        "ram",
        0x02FC,
    ),
    "open_bus": (main_rom(extra=READ_OPEN_BUS), "open-bus", 0x5000),
    "alignment": (alignment_rom(21, 78, 2), "alignment", 0x2002),
    "dma_phase": (alignment_rom(20, 230, 4, DMA), "alignment", 0x2002),
}


def tool(name):
    # An explicit CC65_HOME must hold the tool, as tests/roms/epsm/build.py.
    home = os.environ.get("CC65_HOME")
    found = shutil.which(name, path=str(Path(home) / "bin") if home else None)
    if not found:
        raise SystemExit(f"{name} not found (in {home}/bin)" if home else f"{name} not found")
    return found


def assemble(name, source, out, tmp):
    """Assemble one ROM into `out`; returns its labels."""
    (tmp / "nrom.cfg").write_text(CFG, encoding="utf-8", newline="\n")
    (tmp / f"{name}.s").write_text(source, encoding="utf-8", newline="\n")
    obj, labels = tmp / f"{name}.o", tmp / f"{name}.lbl"
    subprocess.run([tool("ca65"), "-g", "-o", str(obj), str(tmp / f"{name}.s")], check=True)
    cfg = str(tmp / "nrom.cfg")
    subprocess.run(
        [tool("ld65"), "-C", cfg, "-Ln", str(labels), "-o", str(out), str(obj)], check=True
    )
    found = re.findall(r"^al ([0-9A-F]{6}) \.(\w+)$", labels.read_text(encoding="utf-8"), re.M)
    return {label: int(value, 16) for value, label in found}


def build(out_dir):
    out_dir.mkdir(parents=True, exist_ok=True)
    expected = []
    with tempfile.TemporaryDirectory() as tmp:
        for name, (source, kind, address) in ROMS.items():
            labels = assemble(name, source, out_dir / f"{name}.nes", Path(tmp))
            if kind:
                expected.append(f"{name} {kind} {labels['hazard']:04X} {address:04X}\n")
    (out_dir / "expected.txt").write_text("".join(expected), encoding="utf-8", newline="\n")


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
        names = [*(f"{name}.nes" for name in ROMS), "expected.txt"]
        _, changed, missing = filecmp.cmpfiles(tmp, HERE, names, shallow=False)
    for name in changed + missing:
        print(f"{name}: differs from a fresh build", file=sys.stderr)
    return 1 if changed or missing else 0


if __name__ == "__main__":
    sys.exit(main())
