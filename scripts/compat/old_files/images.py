#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""Images for old_files.py, built from nothing: no game and no third-party ROM is in them.

Each has one small program in every 8 KiB bank, which counts in work RAM and through the cartridge's
RAM and writes the registers it is given. The bytes of a bank carry a hash of the image's name, so
that no two images have the same identity (the save file goes by the ROM without its header).
"""

from __future__ import annotations

import hashlib
from pathlib import Path

CHR_8K = bytes(range(256)) * 32


def bank(name: str, writes: list[tuple[int, int]]) -> bytes:
    """8 KiB for any bank: reset at $E100, and an RTI for the interrupts."""
    code = bytearray()
    for address, value in writes:
        code += bytes([0xA9, value, 0x8D, address & 0xFF, address >> 8])
    loop = 0xE100 + len(code)
    # INC $10 / BNE +2 / INC $11 / LDA $10 / STA $6001 / STA $0200,X / INX / JMP loop
    code += bytes.fromhex("E610D002E611A5108D01609D0002E84C") + loop.to_bytes(2, "little")
    out = bytearray(b"\xEA" * 0x2000)
    out[0x0100 : 0x0100 + len(code)] = code
    out[0x1000:0x1020] = hashlib.sha256(name.encode()).digest()
    out[0x1F00] = 0x40
    out[0x1FFA:] = bytes([0x00, 0xFF, 0x00, 0xE1, 0x00, 0xFF])
    return bytes(out)


def cartridge(name: str, mapper: int, prg: int = 8, chr_: int = 16, **how) -> bytes:
    """An image of `prg` x 16 KiB and `chr_` x 8 KiB, NES 2.0 unless `ines1`."""
    header = bytearray(b"NES\x1a" + bytes(12))
    header[4], header[5] = prg, chr_
    header[6] = (mapper & 15) << 4 | how.get("flags", 2)
    header[7] = mapper & 0xF0 | how.get("console", 0)
    if not how.get("ines1"):
        header[7] |= 8
        header[8] = mapper >> 8 | how.get("sub", 0) << 4
        header[10] = how.get("ram", 0x70)
        header[11] = 0 if chr_ else 7
        header[13] = how.get("tail", 0)
    return bytes(header) + bank(name, how.get("writes", [])) * (prg * 2) + CHR_8K * chr_


def unif(name: str, board: str, prg: int, chr_: int) -> bytes:
    """A UNIF image with a battery."""
    out = b"UNIF" + (7).to_bytes(4, "little") + bytes(24)
    chunks = {
        b"MAPR": board.encode() + b"\0",
        b"PRG0": bank(name, []) * (prg * 2),
        b"CHR0": CHR_8K * chr_,
        b"BATR": b"\1",
        b"MIRR": b"\0",
    }
    for tag, data in chunks.items():
        if data:
            out += tag + len(data).to_bytes(4, "little") + data
    return out


def tune(chips: int) -> bytes:
    """An NSF whose play routine counts at $6001."""
    head = bytearray(128)
    head[:14] = b"NESM\x1a" + bytes([1, 3, 1, 0, 0x80, 0, 0x80, 0x0C, 0x80])
    head[0x6E:0x70] = (16666).to_bytes(2, "little")
    head[0x78:0x7A] = (20000).to_bytes(2, "little")
    head[0x7B] = chips
    return bytes(head) + bytes.fromhex("A90F8D1540A9BF8D004060EAEE01606060")


def disk() -> bytes:
    """Two disk sides with the block that the loader asks for."""
    side = (b"\x01*NINTENDO-HVC*").ljust(65500, b"\0")
    return b"FDS\x1a\x02" + bytes(11) + side * 2


DISK_MARK = b"RUSTYNES-OLD-DISK-SAVE"


def bios() -> bytes:
    """A stand-in for the disk system's ROM that saves to the disk once, as a game does.

    The same program as `synthetic_bios` in the libretro core's `abi_tests.rs`, which explains it.
    """
    code = bytes.fromhex(
        "A9018D2340A9658D25402C304010FBA9618D2540A000B901E18D24402C304010FBC8C037D0F0"
        "8D2440A9718D25402C304010FB8D24402C304010FBA9268D25404C40E0"
    )
    out = bytearray(0x2000)
    out[: len(code)] = code
    out[0x80] = 0x40
    block = b"\x01*NINTENDO-HVC*" + DISK_MARK
    out[0x100 : 0x100 + len(block)] = block
    out[0x1FFA:] = bytes([0x80, 0xE0, 0x00, 0xE0, 0x80, 0xE0])
    return bytes(out)


MMC5 = [(0x5102, 2), (0x5103, 1), (0x5113, 3), (0x6100, 0x53), (0x5113, 0), (0x5203, 40)]
# Name: mapper, and what differs from 128 KiB of each, NES 2.0 with 8 KiB of battery RAM.
BOARDS: dict[str, tuple[int, dict]] = {
    "nrom": (0, {"prg": 2, "chr_": 1}),
    "mmc1_ines1": (1, {"chr_": 0, "ines1": True}),
    "mmc1_sorom": (1, {"chr_": 0, "ram": 0x77}),
    "mmc1_szrom": (1, {"chr_": 4, "ram": 0x77}),
    "mmc1_sxrom": (1, {"chr_": 0, "ram": 0x90}),
    "mmc3": (4, {}),
    "mmc6": (4, {"sub": 1, "ram": 0x40}),
    "mmc5_ines1": (5, {"prg": 4, "chr_": 2, "ines1": True, "writes": MMC5}),
    "mmc5_8k": (5, {"prg": 4, "chr_": 2, "writes": MMC5}),
    "mmc5_16k": (5, {"prg": 4, "chr_": 2, "ram": 0x77, "writes": MMC5}),
    "mmc5_64k": (5, {"prg": 4, "chr_": 2, "ram": 0xA0, "writes": MMC5}),
    "eeprom_16": (16, {"sub": 5, "ram": 0x20}),
    "eeprom_159": (159, {"ram": 0x10}),
    "datach": (157, {"chr_": 0, "ram": 0}),
    "datach_x24": (157, {"chr_": 0, "ram": 0x10}),
    "gtrom": (111, {"prg": 2, "chr_": 0}),
    "unrom512": (30, {"prg": 32, "chr_": 0, "sub": 1, "ram": 0}),
    "m35_small": (35, {"prg": 1, "chr_": 1}),
    "vs_99": (99, {"prg": 2, "chr_": 2, "console": 1, "ram": 0x50}),
    "vs_protection_2": (206, {"prg": 8, "chr_": 8, "flags": 0, "console": 1, "ram": 7, "tail": 0x20}),
    "vs_cabinet": (99, {"prg": 4, "chr_": 4, "console": 1, "ram": 0x50, "tail": 0x50}),
    "epsm": (0, {"prg": 2, "chr_": 1, "console": 3, "tail": 4}),
}
UNIF = {"HKROM": (8, 8), "TR1ROM": (8, 8), "TVROM": (8, 8), "TLROM": (8, 8), "EKROM": (8, 8)}
UNIF |= {"SOROM": (8, 0), "SXROM": (16, 0), "SEROM": (2, 8)}


def build(to: Path, every_mapper: bool) -> None:
    """Write the images, and the stand-in BIOS beside their folder."""
    to.mkdir(parents=True, exist_ok=True)
    for name, (mapper, how) in BOARDS.items():
        (to / f"{name}.nes").write_bytes(cartridge(name, mapper, **how))
    for board, (prg, chr_) in UNIF.items():
        (to / f"unif_{board.lower()}.unf").write_bytes(unif(board, f"NES-{board}", prg, chr_))
    for name, chips in {"nsf": 0, "nsf_chips": 0x3B, "nsf_fds": 4}.items():
        (to / f"{name}.nsf").write_bytes(tune(chips))
    (to / "disk.fds").write_bytes(disk())
    (to.parent / "disksys.rom").write_bytes(bios())
    for mapper in range(1024 if every_mapper else 0):
        for ines1 in (False, True) if mapper < 256 else (False,):
            name = f"every_{mapper:04}" + ("_ines1" if ines1 else "")
            (to / f"{name}.nes").write_bytes(cartridge(name, mapper, ines1=ines1))
