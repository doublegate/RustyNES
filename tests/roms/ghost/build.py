#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 DoubleGate
# SPDX-License-Identifier: CC0-1.0
"""Build ghost_demo.nes, the ghost-racing example and test ROM (T-GHOST-RACE).

Written for RustyNES and dedicated to the public domain (CC0-1.0). It is the
smallest "game" that exercises everything a ghost map describes
(docs/ghost-racing.md):

- a player made of four sprites in OAM slots 4-7, steered with the d-pad
  (hold A to run);
- a 512-pixel-wide room with a camera that follows the player, so a ghost must
  be drawn relative to the live player's camera and not at its own screen
  position;
- a drifting hazard in OAM slots 0-1 that is NOT part of the player, so a test
  can tell the two apart;
- a finish line: the `won` byte becomes 1 when the player reaches world X 480;
- a dependence on the power-on seed: the hazard's start column is read from
  $0300, which the reset code deliberately never clears.

RAM (also in ghost_demo.toml):
  $10/$11 player world X    $12 player Y      $13/$14 camera X
  $15 won                   $16 room number   $17 hazard X      $0300 seed byte

Usage: python3 build.py   (needs ca65 and ld65, cc65 034f73a9e; no library is
linked, so the output is CC0-1.0 too)
"""

from __future__ import annotations

import subprocess
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent

CFG = """
MEMORY {
  HDR: start = $0000, size = $0010, file = %O, fill = yes;
  PRG: start = $C000, size = $4000, file = %O, fill = yes, fillval = $FF;
  CHR: start = $0000, size = $2000, file = %O, fill = yes;
}
SEGMENTS {
  HEADER:  load = HDR, type = ro;
  CODE:    load = PRG, type = ro;
  VECTORS: load = PRG, type = ro, start = $FFFA;
  TILES:   load = CHR, type = ro;
}
"""

ASM = r"""
.segment "HEADER"
  .byte "NES", $1A, 1, 1, $01, $00          ; NROM-128, vertical mirroring
  .byte 0, 0, 0, 0, 0, 0, 0, 0

px     = $10
py     = $12
cam    = $13
won    = $15
room   = $16
hazard = $17
pad    = $18
frame  = $19
speed  = $1A
sx     = $1B
oam    = $0200
seed   = $0300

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
wait1:
  bit $2002
  bpl wait1
  ; Clear pages 0, 1 and 2, and leave page 3 as power-on left it.
  lda #0
  tax
clear:
  sta $0000,x
  sta $0100,x
  sta $0200,x
  inx
  bne clear
wait2:
  bit $2002
  bpl wait2

  lda #$3F
  sta $2006
  lda #$00
  sta $2006
  ldx #0
pal:
  lda palette,x
  sta $2007
  inx
  cpx #32
  bne pal

  ; Two nametables of a checkered floor, with a finish post in the second.
  lda #$20
  sta $2006
  lda #$00
  sta $2006
  jsr fill
  jsr fill
  lda #$04                 ; step by 32: draw the post down column 28
  sta $2000
  lda #$24
  sta $2006
  lda #$1C
  sta $2006
  ldx #30
  lda #3
post:
  sta $2007
  dex
  bne post

  lda #24
  sta px
  lda #120
  sta py
  lda seed
  sta hazard
  jsr draw
  lda #$80
  sta $2000
  lda #$1E
  sta $2001

main:
  lda frame
same:
  cmp frame
  beq same
  jsr readpad
  jsr move
  jsr draw
  jmp main

nmi:
  pha
  lda #0
  sta $2003
  lda #>oam
  sta $4014
  lda cam+1
  and #1
  ora #$80
  sta $2000
  lda cam
  sta $2005
  lda #0
  sta $2005
  inc frame
  pla
irq:
  rti

; One nametable: 960 tiles alternating 0 and 2, then 64 zero attributes.
fill:
  ldy #30
row:
  ldx #32
col:
  txa
  and #3
  bne blank
  lda #2
  bne put
blank:
  lda #0
put:
  sta $2007
  dex
  bne col
  dey
  bne row
  lda #0
  ldx #64
attr:
  sta $2007
  dex
  bne attr
  rts

readpad:
  lda #1
  sta $4016
  sta pad
  lsr a
  sta $4016
bits:
  lda $4016
  lsr a
  rol pad
  bcc bits
  rts

; pad: A B Select Start Up Down Left Right, A in bit 7.
move:
  ldx #1
  lda pad
  bpl slow
  inx
slow:
  stx speed
  lda won
  bne moved                ; the run is over: hold still
  lda pad
  lsr a
  bcc noright
  lda px
  clc
  adc speed
  sta px
  bcc noright
  inc px+1
noright:
  lda pad
  and #$02
  beq noleft
  lda px
  sec
  sbc speed
  tax
  lda px+1
  sbc #0
  bmi noleft
  sta px+1
  stx px
noleft:
  lda pad
  and #$04
  beq nodown
  lda py
  cmp #200
  bcs nodown
  adc speed
  sta py
nodown:
  lda pad
  and #$08
  beq noup
  lda py
  cmp #24
  bcc noup
  sbc speed
  sta py
noup:
  ; won when px >= 480 ($01E0)
  lda px+1
  cmp #1
  bcc moved
  lda px
  cmp #$E0
  bcc moved
  lda #1
  sta won
moved:
  inc hazard
  ; camera = clamp(px - 120, 0, 255)
  lda px
  sec
  sbc #120
  sta cam
  lda px+1
  sbc #0
  sta cam+1
  bpl notneg
  lda #0
  sta cam
  sta cam+1
notneg:
  beq camok
  lda #255
  sta cam
  lda #0
  sta cam+1
camok:
  rts

draw:
  lda px
  sec
  sbc cam
  sta sx
  ; slots 4-7: the player, 16x16
  ldx #0
  ldy #0
part:
  lda py
  clc
  adc dy,x
  sta oam+16,y
  lda #1
  sta oam+17,y
  lda #0
  sta oam+18,y
  lda sx
  clc
  adc dx_,x
  sta oam+19,y
  iny
  iny
  iny
  iny
  inx
  cpx #4
  bne part
  ; slots 0-1: the hazard
  lda #60
  sta oam
  sta oam+4
  lda #4
  sta oam+1
  sta oam+5
  lda #1
  sta oam+2
  sta oam+6
  lda hazard
  sta oam+3
  clc
  adc #8
  sta oam+7
  ; every other slot is off-screen
  lda #$FF
  ldx #32
hide:
  sta oam,x
  inx
  bne hide
  sta oam+8
  sta oam+12
  rts

dy:  .byte 0, 0, 8, 8
dx_: .byte 0, 8, 0, 8

palette:
  .byte $0F,$00,$10,$30, $0F,$00,$10,$30, $0F,$00,$10,$30, $0F,$00,$10,$30
  .byte $0F,$16,$27,$30, $0F,$2A,$1A,$30, $0F,$16,$27,$30, $0F,$16,$27,$30

.segment "VECTORS"
  .word nmi, reset, irq

.segment "TILES"
  .res 16, 0                                             ; 0: blank
  .byte $FF,$FF,$FF,$FF,$FF,$FF,$FF,$FF, $00,$7E,$7E,$7E,$7E,$7E,$7E,$00 ; 1: player
  .byte $11,$00,$44,$00,$11,$00,$44,$00, 0,0,0,0,0,0,0,0 ; 2: floor
  .byte $FF,$FF,$FF,$FF,$FF,$FF,$FF,$FF, $FF,$FF,$FF,$FF,$FF,$FF,$FF,$FF ; 3: post
  .byte $18,$3C,$7E,$FF,$FF,$7E,$3C,$18, 0,0,0,0,0,0,0,0 ; 4: hazard
"""


def main() -> None:
    with tempfile.TemporaryDirectory() as tmp:
        t = Path(tmp)
        (t / "g.s").write_text(ASM)
        (t / "g.cfg").write_text(CFG)
        subprocess.run(["ca65", "-o", str(t / "g.o"), str(t / "g.s")], check=True)
        out = HERE / "ghost_demo.nes"
        subprocess.run(["ld65", "-C", str(t / "g.cfg"), "-o", str(out), str(t / "g.o")], check=True)
        assert out.stat().st_size == 16 + 0x4000 + 0x2000


if __name__ == "__main__":
    main()
