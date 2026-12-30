#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Provenance: the UNIF board-name -> iNES mapper table (`UNIF_BOARD_MAP`) is
# derived from Mesen2's UNIF board table (GPL-3.0-or-later; the comment below
# names no file, and crates/rustynes-mappers/src/unif.rs names `UnifLoader.cpp`
# for its own table) and puNES's `src/core/unif.c` (GPL-2.0-or-later), as its
# comment below says. unif.rs carries a separately attributed board table. Since
# v3.8.0 the two hold the same names: the ones missing here were copied from
# unif.rs, which derives them from Mesen2's `UnifLoader.cpp` (GPL-3.0-or-later),
# FCEUX's `unif.cpp` and puNES's `src/core/unif.c` (both GPL-2.0-or-later).
# Recorded v3.7.4 (T-PROV-OPEN-QUESTIONS, maintainer's approval 2026-12-12).
# See docs/originality-and-provenance.md (Section 1) and NOTICE.
"""RustyNES mapper/ROM/screenshot coverage tool — the one master CLI.

Stdlib-only. Consolidates every developer-local coverage helper that used to
live as separate throwaway scripts (``mapper_index.py``, ``scan_roots.py``,
``survey.py``, ``stage_rom.py`` from /tmp; ``scripts/rom-survey/{rom_discover,
rom_extract}.py``; ``scripts/screenshots/{categorize_screenshots.py,
organize_screenshots.sh,build_montage.sh}``) into one subcommand-driven tool.

Pipeline (see scripts/coverage/README.md)::

    index -> survey -> discover -> stage -> [Rust capture] -> categorize -> montage/report

Nothing here ever COMMITS ROMs: ``tests/roms/external/**`` is gitignored and the
``stage`` subcommand only writes there. Only the emulator's *output*
(screenshots / .snap hashes) is committed, by the Rust harness, never by this
tool.

The default ROM-library root is ``$RUSTYNES_ROM_LIBRARY`` (the developer's own
No-Intro/GoodNES NES set), else ``~/roms/nes``.

Override or extend it with ``--root PATH`` (repeatable). The 25k-header library
scan is cached to ``scripts/coverage/.library-index.json`` so ``survey`` /
``discover`` / ``stage`` re-use it instead of re-walking the tree.

Subcommands
-----------
``index``      Build/refresh the cached library mapper->[titles] index (JSON).
``survey``     Per-mapper avail(library) vs staged vs committed-screenshots
               report; flags mappers under ``--target`` (default 5).
``discover``   Candidate-title-per-mapper report (curated + by-mapper picks).
``stage``      Extract >=N distinct header-verified ROMs per mapper into the
               gitignored ``tests/roms/external/mapper-NNN-Board/`` tree
               (``--dry-run`` is the DEFAULT; pass ``--execute`` to write).
``categorize`` Tier-split the screenshot tree (Core/Curated -> external/,
               BestEffort -> besteffort/) per ADR 0011.
``montage``    Build the showcase montage from committed screenshots.
``report``     One-shot human summary (index stats + survey + tier coverage).

Examples
--------
::

    python3 scripts/coverage/coverage.py index --refresh
    python3 scripts/coverage/coverage.py survey --target 5
    python3 scripts/coverage/coverage.py discover --mapper 33
    python3 scripts/coverage/coverage.py stage --ines 5 --target 5            # dry-run
    python3 scripts/coverage/coverage.py stage --ines 5 --execute
    python3 scripts/coverage/coverage.py stage --unif --execute               # gap-fill UNIFs
    python3 scripts/coverage/coverage.py categorize --dry-run
    python3 scripts/coverage/coverage.py montage
    python3 scripts/coverage/coverage.py report
"""

from __future__ import annotations

import argparse
import json
import os
import re
import shutil
import struct
import subprocess
import sys
import tempfile
import zipfile
from collections import defaultdict

# --------------------------------------------------------------------------- #
# Paths
# --------------------------------------------------------------------------- #


def repo_root() -> str:
    """Derive the repo root from THIS file's location (scripts/coverage/)."""
    here = os.path.dirname(os.path.abspath(__file__))
    return os.path.abspath(os.path.join(here, "..", ".."))


REPO = repo_root()
DEFAULT_LIB = os.path.expanduser(os.environ.get("RUSTYNES_ROM_LIBRARY", "~/roms/nes"))
CACHE_PATH = os.path.join(REPO, "scripts", "coverage", ".library-index.json")
EXTERNAL = os.path.join(REPO, "tests", "roms", "external")
SCREENSHOTS = os.path.join(REPO, "screenshots")


# --------------------------------------------------------------------------- #
# iNES / NES 2.0 / UNIF header parsing  (absorbs mapper_index/scan_roots/stage_rom)
# --------------------------------------------------------------------------- #


def ines_mapper(hdr: bytes) -> int | None:
    """iNES / NES 2.0 mapper number from the 16-byte header, else None."""
    if len(hdr) < 16 or hdr[0:4] != b"NES\x1a":
        return None
    mapper = ((hdr[6] >> 4) & 0x0F) | (hdr[7] & 0xF0)
    # NES 2.0: byte 7 bits 2-3 == 0b10 -> byte 8 low nibble extends the mapper.
    if (hdr[7] & 0x0C) == 0x08:
        mapper |= (hdr[8] & 0x0F) << 8
    return mapper


def ines_submapper(hdr: bytes) -> int:
    """NES 2.0 submapper (byte 8 high nibble); 0 for plain iNES."""
    if len(hdr) < 16 or hdr[0:4] != b"NES\x1a":
        return 0
    if (hdr[7] & 0x0C) == 0x08:
        return (hdr[8] >> 4) & 0x0F
    return 0


# UNIF MAPR (board name) -> iNES mapper number.
#
# Sourced from the Mesen2 UNIF board table and puNES `src/core/unif.c`, then
# cross-checked against docs/mappers.md. UNIF is board-name keyed (no mapper
# byte), so a board->iNES map is required to slot a `.unf` into the
# mapper-NNN-Board tree. See scripts/coverage/UNIF_BOARD_MAP.md for the full
# table + provenance.  NB: the Sachen 8259 variants differ by board suffix
# (A=141, B=138, C=139, D=137) — verified against both references.
UNIF_BOARD_MAP: dict[str, int] = {
    # Nintendo discrete / first-party
    "NROM": 0,
    "NROM-128": 0,
    "NROM-256": 0,
    "RROM": 0,
    "RROM-128": 0,
    "SLROM": 1,
    "SKROM": 1,
    "SAROM": 1,
    "SBROM": 1,
    "SCROM": 1,
    "SEROM": 1,
    "SFROM": 1,
    "SGROM": 1,
    "SHROM": 1,
    "SJROM": 1,
    "SKROM-MMC1B2": 1,
    "SLROM-MMC1B2": 1,
    "SNROM": 1,
    "SOROM": 1,
    "SUROM": 1,
    "SXROM": 1,
    "UNROM": 2,
    "UOROM": 2,
    "UNROM-512-8": 30,
    "UNROM-512-16": 30,
    "UNROM-512-32": 30,
    "CNROM": 3,
    "CPROM": 13,
    "TLROM": 4,
    "TSROM": 4,
    "TKROM": 4,
    "TKSROM": 118,
    "TLSROM": 118,
    "TQROM": 119,
    "TBROM": 4,
    "TFROM": 4,
    "TGROM": 4,
    "TNROM": 4,
    "TR1ROM": 64,
    "TVROM": 4,
    "B4": 4,
    "HKROM": 4,
    "DRROM": 206,
    "EKROM": 5,
    "ELROM": 5,
    "ETROM": 5,
    "EWROM": 5,
    "AMROM": 7,
    "ANROM": 7,
    "AN1ROM": 7,
    "AOROM": 7,
    "PNROM": 9,
    "PEEOROM": 9,
    "FJROM": 10,
    "FKROM": 10,
    "GNROM": 66,
    "MHROM": 66,
    "BNROM": 34,
    "NINA-001": 34,
    "NINA-002": 34,
    "NINA-03": 79,
    "NINA-06": 79,
    "NINA-07": 11,
    # Konami VRC
    "KONAMI-VRC-1": 75,
    "KONAMI-VRC-2": 23,
    "KONAMI-VRC-3": 73,
    "KONAMI-VRC-4": 21,
    "KONAMI-VRC-6": 24,
    "KONAMI-VRC-7": 85,
    "VRC7": 85,
    # Nanjing / Waixing / pirate-ish
    "MMC3": 4,
    "Mapper245": 245,
    # Color Dreams / Wisdom Tree
    "COLORDREAMS": 11,
    "CDREAM": 11,
    # Bandai
    "BANDAI-74*161/161/32": 152,
    "BANDAI-FCG": 16,
    "BANDAI-LZ93D50": 16,
    "BANDAI-LZ93D50+24C01": 159,
    "BANDAI-LZ93D50+24C02": 16,
    # Sunsoft
    "SUNSOFT_UNROM": 93,
    "SUNSOFT-1": 184,
    "SUNSOFT-2": 89,
    "SUNSOFT-3": 67,
    "SUNSOFT-4": 68,
    "SUNSOFT-5B": 69,
    "SUNSOFT-FME-7": 69,
    "JF-16": 78,
    # Irem
    "IREM-G101": 32,
    "IREM-H3001": 65,
    "IREM-74*161/161/21/138": 77,
    "IREM-HOLYDIVER": 78,
    "HVC-UN1ROM": 94,
    # Jaleco
    "JALECO-JF-11": 140,
    "JALECO-JF-13": 86,
    "JALECO-JF-14": 140,
    "JALECO-JF-16": 78,
    "JALECO-JF-17": 72,
    "JALECO-JF-19": 92,
    "JALECO-SS88006": 18,
    # Namco
    "NAMCOT-3433": 88,
    "NAMCOT-3443": 88,
    "NAMCOT-3446": 76,
    "NAMCOT-3453": 88,
    "NAMCOT-163": 19,
    "NAMCOT-175": 210,
    "NAMCOT-340": 210,
    # Taito
    "TAITO-TC0190FMC": 33,
    "TAITO-TC0190FMR": 33,
    "TC0190FMC+PAL16R4": 48,
    "TAITO-X1-005": 80,
    "TAITO-X1-017": 82,
    # Camerica / Codemasters
    "CAMERICA-BF9093": 71,
    "CAMERICA-BF9096": 232,
    "CAMERICA-ALGN": 71,
    "CAMERICA-ALGQ": 232,
    "BF9097": 71,
    # AVE
    "AVE-NINA-01": 34,
    "AVE-NINA-02": 34,
    "AVE-NINA-03": 79,
    "AVE-NINA-06": 79,
    # Sachen — board-suffix-disambiguated 8259 family (verified vs puNES/Mesen2)
    "SACHEN-8259A": 141,
    "SACHEN-8259B": 138,
    "SACHEN-8259C": 139,
    "SACHEN-8259D": 137,
    "SACHEN-74LS374N": 150,
    "SA-016-1M": 79,
    "SA-72007": 145,
    "SA-72008": 133,
    "SA-NROM": 143,
    "SA-0036": 149,
    "SA-0037": 148,
    "TCA01": 143,
    "TCU01": 147,
    "TC-U01-1.5M": 147,
    # Misc multicarts / homebrew
    "GTROM": 111,
    "CHEAPOCABRA": 111,
    "ACTION52": 228,
    "CALTRON6IN1": 41,
    "MAGICFLOOR": 218,
    "RET-CUFROM": 29,
    # v3.8.0: the names unif.rs had and this table lacked, taken from unif.rs.
    # Its own table derives them from Mesen2's `UnifLoader.cpp`, FCEUX's `unif.cpp`
    # and puNES's `src/core/unif.c`, except SC-127 and 42IN1RESETSWITCH, whose numbers are the
    # wiki's. test_coverage.py keeps the two tables equal.
    "SL1ROM": 1,
    "TEROM": 4,
    "NTBROM": 68,
    "11160": 299,
    "N625092": 221,
    "22211": 132,
    "43272": 227,
    "WAIXING-FW01": 227,
    "603-5052": 238,
    "8157": 301,
    "GK-192": 58,
    "SC-127": 90,
    "TEK90": 90,
    "FS304": 162,
    "NTD-03": 290,
    "42IN1RESETSWITCH": 233,
    "NOVELDIAMOND9999999IN1": 201,
    "SA-002": 136,
    "SA-9602B": 513,
    "FK23C": 176,
    "FK23CA": 176,
    "SUPER24IN1SC03": 176,
    "COOLBOY": 268,
    "MINDKIDS": 268,
    "KS7032": 142,
    "KS7017": 303,
    "KS7031": 305,
    "KS7016": 306,
    "KS7013B": 312,
    "60311C": 289,
    "810544-C-A1": 261,
    "830425C-4391T": 320,
    "830118C": 348,
    "K-3046": 336,
    "G-146": 349,
    "BS-5": 286,
    # v3.8.0: read from the NESdev board pages and the wiki's "UNIF to NES 2.0
    # Mapping" page, not from an emulator's table (unif.rs, same batch).
    "D1038": 59,
    "GHOSTBUSTERS63IN1": 226,
    "SUPERHIK8IN1": 45,
    "8237": 215,
    "8237A": 215,
    "BB": 108,
    "MARIO1-MALEE2": 55,
    "LH32": 125,
    "70IN1": 236,
    "70IN1B": 236,
    "T-262": 265,
    "GS-2004": 283,
    "GS-2013": 283,
    "A65AS": 285,
    "190IN1": 300,
    "KS7057": 302,
    "SMB2J": 304,
    "64IN1NOREPEAT": 314,
    "EDU2000": 329,
    "WS": 332,
    "KS7012": 346,
    "DREAMTECH01": 521,
    "LH10": 522,
    "H2288": 123,
    "SHERO": 262,
    "KOF97": 263,
    "411120-C": 287,
    "K-3088": 287,
    "SL1632": 14,
    "TF1201": 298,
    "AX5705": 530,
    "CITYFIGHT": 266,
    "T-230": 529,
    "CC-21": 27,
    "YOKO": 264,
    "12-IN-1": 331,
}

# The vendor prefixes unif.rs's `board_to_mapper` strips.
UNIF_PREFIXES = ("NES-", "HVC-", "UNL-", "BMC-", "BTL-")
# A few keys are mixed case; matching is not.
_UNIF_UPPER = {name.upper(): mapper for name, mapper in UNIF_BOARD_MAP.items()}


def unif_mapper(board: str) -> int | None:
    """The mapper for a raw `MAPR` name, matched as `board_to_mapper` does.

    The table holds bare names; a dump says `BMC-Ghostbusters63in1`.
    The name is tried as it stands before its vendor prefix is dropped.
    """
    name = board.rstrip("\0").strip().upper()
    if name in _UNIF_UPPER:
        return _UNIF_UPPER[name]
    for prefix in UNIF_PREFIXES:
        bare = name.removeprefix(prefix)
        if bare != name and bare in _UNIF_UPPER:
            return _UNIF_UPPER[bare]
    return None


# --------------------------------------------------------------------------- #
# Mapper -> board / family name  (absorbs + extends rom_extract.FAMILY)
# --------------------------------------------------------------------------- #
#
# Cross-checked against docs/mappers.md (the authoritative board-name table).
# Used to name the mapper-NNN-Board/ stage + screenshot dirs. Names are
# sanitized (alnum + dash) so they survive as directory names.
FAMILY: dict[int, str] = {
    0: "NROM",
    1: "MMC1",
    2: "UxROM",
    3: "CNROM",
    4: "MMC3",
    5: "MMC5",
    7: "AxROM",
    9: "MMC2",
    10: "MMC4",
    11: "ColorDreams",
    12: "GouderSL5020B",
    13: "CPROM",
    15: "Multicart15",
    16: "BandaiFCG",
    18: "JalecoSS88006",
    19: "Namco163",
    21: "VRC4a-c",
    22: "VRC2a",
    23: "VRC4e-f-VRC2b",
    24: "VRC6a",
    25: "VRC4b-d-VRC2c",
    26: "VRC6b",
    28: "Action53",
    29: "RET-CUFROM",
    30: "UNROM512",
    31: "INL-NSF",
    32: "IremG101",
    33: "TaitoTC0190",
    34: "BNROM-NINA001",
    36: "TXC36",
    37: "SMB-Tetris-NWC",
    38: "BitCorp-PCI556",
    39: "Multicart39",
    40: "NTDEC2722",
    41: "Caltron6in1",
    45: "GA23C",
    47: "SpikeVBall-NWC",
    48: "TaitoTC0690",
    55: "Malee2",  # v3.8.0
    58: "Multicart58",
    59: "BMC-T3H53",  # v3.7.2
    60: "Multicart60",
    61: "Multicart61",
    62: "Multicart62",
    63: "NTDEC0324",
    64: "TengenRAMBO1",
    65: "IremH3001",
    66: "GxROM",
    67: "Sunsoft3",
    68: "Sunsoft4",
    69: "FME7-Sunsoft5B",
    70: "BandaiDiscrete",
    71: "Camerica-BF9093",
    72: "Jaleco72",
    73: "VRC3",
    74: "Waixing43-393",
    75: "VRC1",
    76: "Namcot3446",
    77: "Irem77",
    78: "HolyDiver",
    79: "AVE-NINA03-06",
    80: "TaitoX1-005",
    81: "NTDEC-SuperGun",
    82: "TaitoX1-017",
    83: "Cony-Yoko",
    85: "VRC7",
    86: "JalecoJF13",
    87: "JalecoKonami-CNROM",
    88: "Namcot118",
    89: "Sunsoft2",
    91: "JYCompany91",
    92: "JalecoJF19",
    93: "Sunsoft3R",
    94: "UN1ROM",
    95: "Namcot3425",
    96: "Multicart96",
    97: "Irem-TamSan",
    99: "VsSystem",
    101: "JalecoJF10",
    103: "FDS-Conversion-RAM16K",  # v3.8.0
    105: "NES-EVENT",
    107: "MagicDragon",
    108: "FDS-Conversion",  # v3.7.2
    111: "GTROM-Cheapocabra",
    112: "NTDEC-Asder",
    113: "NINA006-MB91",
    118: "TxSROM-TLSROM",
    119: "TQROM",
    121: "KashengA9711",
    125: "Whirlwind-LH32",  # v3.8.0
    132: "TXC132",
    133: "SachenSA72008",
    137: "Sachen8259D",
    140: "JalecoJF11-14",
    143: "SachenTCA01",
    144: "ColorDreams-D0",  # v3.8.0
    145: "SachenSA72007",
    146: "Sachen-NINA",
    147: "Sachen3018-JV001",
    148: "SachenSA0037",
    149: "SachenSA0036",
    150: "Sachen74LS374N",
    151: "Konami-VS-VRC1",
    152: "Bandai74161",
    153: "BandaiLZ93D50",
    156: "DIS23C01-DAOU",
    159: "BandaiLZ93D50-24C01",
    162: "WaixingFS304",
    163: "NanjingFC001",
    167: "Subor",  # v3.8.0
    174: "NTDEC-5in1",
    177: "Hengedianzi",
    178: "WaixingEdu",
    179: "Hengedianzi-Variant",
    180: "UNROM-Nichibutsu",
    183: "ShuiGuanPipe",  # v3.7.4
    184: "Sunsoft1",
    185: "CNROM-Lock",
    190: "74LS670",  # v3.8.0
    191: "Waixing191",
    192: "WaixingFS308",
    194: "Waixing194",
    195: "WaixingFS303",
    196: "MRCM-MMC3",  # v3.7.2
    199: "Waixing-FS309",  # v3.7.2
    200: "Multicart200",
    201: "Multicart201",
    202: "Multicart202",
    203: "Multicart203",
    206: "Namcot118-DxROM",
    210: "Namco175-340",
    212: "Multicart212",
    213: "Multicart213",
    214: "Multicart214",
    216: "Bonza",  # v3.7.2
    218: "MagicFloor",
    222: "CTC-31",  # v3.7.2
    224: "KT-008",  # v3.7.2
    225: "ColorDreams72in1",
    226: "BMC-76in1",
    227: "BMC-1200in1",
    228: "Action52",
    229: "BMC-31in1",
    231: "BMC-20in1",
    232: "Camerica-Quattro",
    233: "BMC-42in1",
    234: "Maxi15",
    236: "Realtec8031",  # v3.8.0
    240: "C-E-Multicart",
    241: "BxROM-Pirate",
    242: "Waixing43in1",
    244: "Decathlon",
    246: "FongShenBang",
    249: "WaixingT9552",
    250: "Nitra",
    265: "BMC-T-262",  # v3.8.0
    283: "BMC-GS-2004",  # v3.8.0
    285: "BMC-A65AS",  # v3.8.0
    300: "BMC-190in1",  # v3.8.0
    302: "Kaiser-KS7057",  # v3.8.0
    304: "FDS-Conversion-09-034A",  # v3.8.0
    314: "BMC-64in1NoRepeat",  # v3.8.0
    319: "HP-898F",  # v3.7.2
    329: "EDU2000",  # v3.8.0
    332: "BMC-WS",  # v3.8.0
    346: "Kaiser-KS7012",  # v3.8.0
    389: "Caltron389",  # v3.8.0
    487: "AVE-NINA-08",  # v3.7.4
    521: "DREAMTECH01",  # v3.8.0
    522: "Whirlwind-LH10",  # v3.8.0
    14: "SL-1632",  # v3.8.0
    27: "CC-27-VRC4f",  # v3.8.0
    106: "Discrete-IRQ16",  # v3.8.0
    117: "FutureMedia",  # v3.8.0
    123: "Kasheng-H2288",  # v3.8.0
    126: "TEC9719",  # v3.8.0
    155: "MMC1A",  # v3.8.0
    168: "RacerMate",  # v3.8.0
    171: "Kaiser-KS7058",  # v3.8.0
    187: "Kasheng-A98402",  # v3.8.0
    188: "KaraokeStudio",  # v3.8.0
    198: "TNROM-5000RAM",  # v3.8.0
    262: "UNL-SHERO",  # v3.8.0
    263: "UNL-KOF97",  # v3.8.0
    264: "UNL-YOKO",  # v3.8.0
    266: "UNL-CITYFIGHT",  # v3.8.0
    287: "BMC-411120-C",  # v3.8.0
    298: "UNL-TF1201",  # v3.8.0
    331: "BMC-12-IN-1",  # v3.8.0
    512: "Sachen512",  # v3.8.0
    516: "EduBank516",  # v3.8.0
    529: "T-230",  # v3.8.0
    530: "UNL-AX5705",  # v3.8.0
    552: "TaitoX1-017-552",  # v3.7.4
    558: "YC-03-09",  # v3.7.2
    595: "NES-4MROM-512",  # v3.7.4
    682: "Rainbow",  # v3.7.4
}


def family_name(mapper: int) -> str:
    return FAMILY.get(mapper, f"m{mapper}")


def mapper_dir_name(mapper: int) -> str:
    fam = re.sub(r"[^A-Za-z0-9]+", "-", family_name(mapper)).strip("-")
    return f"mapper-{mapper:03d}-{fam}"


# --------------------------------------------------------------------------- #
# Tier table — parsed live from crates/rustynes-mappers/src/tier.rs, with an
# embedded fallback (absorbs categorize_screenshots' static table).
# --------------------------------------------------------------------------- #

# Matches tier.rs at v3.8.0: 51 Core / 130 Curated / 84 BestEffort (v3.2.0
# promoted 47, 121, 154, 191 and 243 under D23; v3.7.2 added 59, 108, 196,
# 199, 216, 222, 224, 319 and 558 to BestEffort; v3.7.4 added 183, 487, 552,
# 595 and 682; v3.8.0 added 43 page-written boards). Used only if that file
# cannot be parsed.
_FALLBACK_CORE = {
    0, 1, 2, 3, 4, 5, 7, 9, 10, 11, 13, 16, 18, 19, 21, 22, 23, 24, 25, 26,
    32, 33, 34, 48, 64, 65, 66, 67, 68, 69, 70, 71, 73, 75, 78, 80, 82, 85,
    87, 88, 89, 93, 99, 118, 119, 151, 152, 159, 184, 206, 210,
}
_FALLBACK_CURATED = {
    12, 15, 28, 30, 31, 35, 36, 37, 38, 40, 41, 42, 44, 45, 46, 49, 51, 52,
    56, 57, 58, 60, 61, 62, 63, 72, 74, 76, 77, 79, 83, 86, 90, 91, 92, 94,
    95, 96, 97, 101, 105, 107, 111, 112, 113, 115, 120, 132, 133, 134, 136,
    137, 138, 139, 140, 141, 142, 143, 145, 146, 147, 148, 149, 150, 153,
    156, 162, 163, 164, 176, 177, 178, 180, 185, 189, 192, 193, 195, 200,
    201, 202, 203, 204, 205, 209, 211, 212, 213, 214, 218, 221, 225, 226,
    227, 228, 229, 231, 232, 233, 234, 240, 241, 242, 244, 245, 246, 249,
    250, 253, 47, 121, 154, 157, 191, 243, 114, 116, 165, 182, 197, 215,
    6, 8, 17, 158, 172, 173, 207, 235, 252,
}
_FALLBACK_BEST_EFFORT = {
    29, 39, 50, 81, 104, 174, 179, 194, 238, 261,
    268, 286, 289, 290, 299, 301, 303, 305, 306, 312, 320, 336, 348, 349,
    366, 513, 230,
    # v3.7.2
    59, 108, 196, 199, 216, 222, 224, 319, 558,
    # v3.7.4
    183, 487, 552, 595, 682,
    # v3.8.0
    55, 103, 125, 144, 167, 190, 236, 265, 283, 285, 300, 302, 304, 314, 329,
    332, 346, 389, 521, 522,
    14, 27, 106, 117, 123, 126, 155, 168, 171, 187, 188, 198, 262, 263, 264,
    266, 287, 298, 331, 512, 516, 529, 530,
}

SPECIAL_EXTERNAL = {"fds", "pc10", "vs-system"}


def _parse_tier_block(text: str, marker: str) -> set[int]:
    """Pull the integer ids out of one match-arm block in tier.rs.

    The block runs from `marker` up to the next `// ---` comment or the closing
    of the arm. We just scan the region after the marker for the next run of
    `N | N | ... =>` ids.
    """
    i = text.find(marker)
    if i < 0:
        return set()
    # The marker sits inside a `// ...` comment line whose prose may contain
    # numbers ("the original 51 families"). Skip to AFTER the end of the comment
    # block (the first non-comment line), then grab ids up to this arm's `=>`.
    region = text[i:]
    lines = region.splitlines(keepends=True)
    body_lines = []
    started = False
    for ln in lines[1:]:
        stripped = ln.lstrip()
        if not started:
            if stripped.startswith("//"):
                continue  # still in the marker's comment block
            started = True
        body_lines.append(ln)
    body = "".join(body_lines)
    arrow = body.find("=>")
    if arrow < 0:
        return set()
    ids = re.findall(r"\b(\d+)\b", body[:arrow])
    return {int(x) for x in ids}


def _parse_tier_arms(text: str) -> dict[str, set[int]]:
    """Every `ids => Some(MapperTier::X)` arm in tier.rs, grouped by tier.

    v2.9.8: `_parse_tier_block` read only the FIRST arm after each `// Tier:`
    marker, and v2.9.6 added a second Curated arm (GTROM and the new
    families), so `categorize` reported mapper 111 as unclassified. This reads
    them all. Line comments are stripped first, because their prose carries
    numbers (`268/286/...`) that are not arm ids.
    """
    code = re.sub(r"//[^\n]*", "", text)
    out: dict[str, set[int]] = {}
    arm = re.compile(r"((?:\d+\s*\|\s*)*\d+)\s*=>\s*\{?\s*Some\(MapperTier::(\w+)\)")
    for m in arm.finditer(code):
        out.setdefault(m.group(2), set()).update(int(x) for x in re.findall(r"\d+", m.group(1)))
    return out


_TIER_DRIFT_WARNED = False


def _warn_if_tiers_drift(core: set[int], curated: set[int], best: set[int]) -> None:
    """Warn once when the parsed tiers disagree with the fallback sets.

    The arm regex accepts `a | b | c => Some(MapperTier::X)` only. A guarded
    arm, a `_ =>` arm or a range pattern (`1..=3`) in tier.rs would be skipped
    without error and leave a tier short but non-empty, which `load_tiers`
    would accept -- the silent misclassification v2.9.8 fixed in another form
    (review on #581). The fallback sets are the last known-good tiers, so a
    difference means either a tier change that the fallback has not caught up
    with, or an arm this parser cannot read; both need a look.
    """
    global _TIER_DRIFT_WARNED
    fallback = (set(_FALLBACK_CORE), set(_FALLBACK_CURATED), set(_FALLBACK_BEST_EFFORT))
    if _TIER_DRIFT_WARNED or (core, curated, best) == fallback:
        return
    _TIER_DRIFT_WARNED = True
    print(
        "coverage: WARNING tier.rs parsed as "
        f"{len(core)}/{len(curated)}/{len(best)} (Core/Curated/BestEffort), the fallback "
        f"has {len(fallback[0])}/{len(fallback[1])}/{len(fallback[2])}: update the "
        "fallback sets, or check tier.rs for an arm this parser cannot read",
        file=sys.stderr,
    )


def load_tiers() -> tuple[set[int], set[int], set[int]]:
    tier_rs = os.path.join(
        REPO, "crates", "rustynes-mappers", "src", "tier.rs"
    )
    try:
        with open(tier_rs, encoding="utf-8") as f:
            text = f.read()
        arms = _parse_tier_arms(text)
        core, curated, best = arms.get("Core", set()), arms.get("Curated", set()), arms.get("BestEffort", set())
        if core and curated and best:
            _warn_if_tiers_drift(core, curated, best)
            return core, curated, best
    except OSError:
        pass
    return set(_FALLBACK_CORE), set(_FALLBACK_CURATED), set(_FALLBACK_BEST_EFFORT)


def implemented_mappers() -> list[int]:
    core, curated, best = load_tiers()
    return sorted(core | curated | best)


def tier_of(mapper: int) -> str | None:
    core, curated, best = load_tiers()
    if mapper in core:
        return "Core"
    if mapper in curated:
        return "Curated"
    if mapper in best:
        return "BestEffort"
    return None


def screenshot_category(mapper: int) -> str | None:
    t = tier_of(mapper)
    if t in ("Core", "Curated"):
        return "external"
    if t == "BestEffort":
        return "besteffort"
    return None


# --------------------------------------------------------------------------- #
# Library scanning + cache  (absorbs mapper_index.py / scan_roots.py / survey.py)
# --------------------------------------------------------------------------- #


def _unif_board(data: bytes) -> str | None:
    """Extract the MAPR (board name) chunk from UNIF data, else None."""
    if data[0:4] != b"UNIF":
        return None
    off = 32  # UNIF header is 32 bytes
    n = len(data)
    while off + 8 <= n:
        cid = data[off:off + 4]
        (clen,) = struct.unpack("<I", data[off + 4:off + 8])
        body = data[off + 8:off + 8 + clen]
        if cid == b"MAPR":
            return body.split(b"\x00", 1)[0].decode("ascii", "replace")
        off += 8 + clen
    return None


def _scan_path(path: str, on_ines, on_unif) -> None:
    """Scan one .nes/.zip/.7z/.unf path, dispatching headers to callbacks."""
    low = path.lower()
    try:
        if low.endswith(".nes"):
            with open(path, "rb") as f:
                on_ines(os.path.basename(path), f.read(16), path, None)
        elif low.endswith((".unf", ".unif")):
            with open(path, "rb") as f:
                data = f.read()
            board = _unif_board(data)
            if board is not None:
                on_unif(os.path.basename(path), board, path, None)
        elif low.endswith(".zip"):
            with zipfile.ZipFile(path) as z:
                for n in z.namelist():
                    nl = n.lower()
                    if nl.endswith(".nes"):
                        with z.open(n) as f:
                            on_ines(os.path.basename(path), f.read(16), path, n)
                    elif nl.endswith((".unf", ".unif")):
                        board = _unif_board(z.read(n))
                        if board is not None:
                            on_unif(os.path.basename(path), board, path, n)
        elif low.endswith(".7z"):
            # Needs the `7z` CLI; absorbed from scan_roots.py.
            try:
                listing = subprocess.run(
                    ["7z", "l", "-slt", path],
                    capture_output=True, text=True, timeout=30,
                ).stdout
            except (FileNotFoundError, subprocess.SubprocessError):
                return
            if ".nes" not in listing.lower():
                return
            with tempfile.TemporaryDirectory() as td:
                subprocess.run(
                    ["7z", "e", "-y", f"-o{td}", path, "*.nes", "-r"],
                    capture_output=True, timeout=120,
                )
                for e in os.listdir(td):
                    if e.lower().endswith(".nes"):
                        with open(os.path.join(td, e), "rb") as f:
                            on_ines(os.path.basename(path), f.read(16), path, e)
    except (zipfile.BadZipFile, OSError, struct.error, subprocess.SubprocessError):
        pass


def scan_library(roots: list[str], full_titles: bool = True) -> dict:
    """Walk every root; return the mapper-index structure.

    {
      "roots": [...],
      "scanned": int, "unif_seen": int,
      "ines": { "<mapper>": [ {"name","path","entry","sub"} ... ] },
      "unif": { "<board>": [ {"name","path","entry","mapper"} ... ] },
    }
    """
    ines: dict[int, list] = defaultdict(list)
    unif: dict[str, list] = defaultdict(list)
    stats = {"scanned": 0, "unif_seen": 0}

    def on_ines(name, hdr, path, entry):
        m = ines_mapper(hdr)
        stats["scanned"] += 1
        if m is None:
            return
        rec = {"name": name if entry is None else f"{name}:{entry}"}
        if full_titles:
            rec["sub"] = ines_submapper(hdr)
        ines[m].append(rec)

    def on_unif(name, board, path, entry):
        stats["unif_seen"] += 1
        rec = {
            "name": name if entry is None else f"{name}:{entry}",
            "mapper": unif_mapper(board),
        }
        unif[board].append(rec)

    for root in roots:
        if not os.path.isdir(root):
            sys.stderr.write(f"warning: root not found: {root}\n")
            continue
        for dp, _, files in os.walk(root):
            if "/target/" in dp or "/.git/" in dp:
                continue
            for fn in files:
                _scan_path(os.path.join(dp, fn), on_ines, on_unif)

    return {
        "roots": roots,
        "scanned": stats["scanned"],
        "unif_seen": stats["unif_seen"],
        "ines": {str(m): ines[m] for m in sorted(ines)},
        "unif": {b: unif[b] for b in sorted(unif)},
    }


def load_index(args, build_if_missing: bool = True) -> dict:
    """Load the cached library index, building it on demand."""
    roots = [args.root] if getattr(args, "root", None) else []
    roots = (getattr(args, "roots", None) or roots) or [DEFAULT_LIB]
    if not getattr(args, "refresh", False) and os.path.exists(CACHE_PATH):
        try:
            with open(CACHE_PATH, encoding="utf-8") as f:
                idx = json.load(f)
            # Honor added roots by merging a delta scan if they're new.
            extra = [r for r in roots if r not in idx.get("roots", [])]
            if not extra:
                return idx
            sys.stderr.write(f"indexing additional roots: {extra}\n")
            delta = scan_library(extra)
            return _merge_index(idx, delta)
        except (OSError, json.JSONDecodeError):
            pass
    if not build_if_missing:
        raise SystemExit(
            "no library index cached; run `coverage.py index` first"
        )
    sys.stderr.write(f"scanning library roots {roots} ...\n")
    idx = scan_library(roots)
    save_index(idx)
    return idx


def _merge_index(a: dict, b: dict) -> dict:
    out = {
        "roots": sorted(set(a.get("roots", [])) | set(b.get("roots", []))),
        "scanned": a.get("scanned", 0) + b.get("scanned", 0),
        "unif_seen": a.get("unif_seen", 0) + b.get("unif_seen", 0),
        "ines": defaultdict(list),
        "unif": defaultdict(list),
    }
    for src in (a, b):
        for m, recs in src.get("ines", {}).items():
            out["ines"][m].extend(recs)
        for board, recs in src.get("unif", {}).items():
            out["unif"][board].extend(recs)
    out["ines"] = dict(out["ines"])
    out["unif"] = dict(out["unif"])
    return out


def save_index(idx: dict) -> None:
    os.makedirs(os.path.dirname(CACHE_PATH), exist_ok=True)
    with open(CACHE_PATH, "w", encoding="utf-8") as f:
        json.dump(idx, f, indent=0)


def avail_counts(idx: dict) -> dict[int, int]:
    return {int(m): len(recs) for m, recs in idx.get("ines", {}).items()}


# --------------------------------------------------------------------------- #
# Repo-state scanning: staged ROMs + committed screenshots (from survey.py)
# --------------------------------------------------------------------------- #

_MAPPER_DIR_RE = re.compile(r"mapper-(\d+)")


def _dir_mapper(name: str) -> int | None:
    m = _MAPPER_DIR_RE.search(name)
    return int(m.group(1)) if m else None


def staged_counts() -> dict[int, int]:
    out: dict[int, int] = defaultdict(int)
    if not os.path.isdir(EXTERNAL):
        return out
    for d in os.listdir(EXTERNAL):
        mid = _dir_mapper(d)
        full = os.path.join(EXTERNAL, d)
        if mid is None or not os.path.isdir(full):
            continue
        out[mid] += len(
            [f for f in os.listdir(full)
             if f.lower().endswith((".nes", ".zip", ".fds", ".unf", ".unif"))]
        )
    return out


def screenshot_counts() -> dict[int, int]:
    out: dict[int, int] = defaultdict(int)
    for tree in ("external", "besteffort"):
        base = os.path.join(SCREENSHOTS, tree)
        if not os.path.isdir(base):
            continue
        for d in os.listdir(base):
            mid = _dir_mapper(d)
            full = os.path.join(base, d)
            if mid is None or not os.path.isdir(full):
                continue
            out[mid] += len(
                [f for f in os.listdir(full) if f.lower().endswith(".png")]
            )
    return out


# --------------------------------------------------------------------------- #
# Subcommand: index
# --------------------------------------------------------------------------- #


def cmd_index(args) -> int:
    args.refresh = True
    idx = load_index(args)
    distinct = len(idx["ines"])
    print(
        f"indexed {idx['scanned']} iNES headers across {len(idx['roots'])} "
        f"root(s); {distinct} distinct mappers; {idx['unif_seen']} UNIF files"
    )
    print(f"cache: {os.path.relpath(CACHE_PATH, REPO)}")
    if args.wanted:
        wanted = {int(x) for x in args.wanted}
        for m in sorted(wanted):
            recs = idx["ines"].get(str(m), [])
            ex = ", ".join(r["name"] for r in recs[:3])
            print(f"  mapper {m:>3}: {len(recs):>4}  {ex}")
    return 0


# --------------------------------------------------------------------------- #
# Subcommand: survey  (absorbs survey.py)
# --------------------------------------------------------------------------- #


def cmd_survey(args) -> int:
    idx = load_index(args)
    avail = avail_counts(idx)
    staged = staged_counts()
    shots = screenshot_counts()
    target = args.target

    print(f"{'map':>4} {'tier':>10} {'avail':>6} {'staged':>6} {'shots':>5}  status")
    deficient = []
    for m in implemented_mappers():
        a, s, sh = avail.get(m, 0), staged.get(m, 0), shots.get(m, 0)
        ok = sh >= target
        if not ok:
            deficient.append((m, a, s, sh))
        flag = "" if ok else (
            f"  <-- under {target} shots"
            + (f" (avail {a})" if a > 0 else " (NO library iNES)")
        )
        print(f"{m:>4} {str(tier_of(m)):>10} {a:>6} {s:>6} {sh:>5}{flag}")

    print(f"\nDEFICIENT (<{target} screenshots): {len(deficient)} mappers")
    print(
        "  fillable from library (avail>=%d):" % target,
        " ".join(str(m) for m, a, s, sh in deficient if a >= target),
    )
    print(
        "  partial (1<=avail<%d):" % target,
        " ".join(f"{m}:{a}" for m, a, s, sh in deficient if 1 <= a < target),
    )
    print(
        "  no library iNES (avail=0):",
        " ".join(str(m) for m, a, s, sh in deficient if a == 0),
    )
    return 0


# --------------------------------------------------------------------------- #
# Subcommand: discover  (absorbs rom_discover.py — generalized to all mappers)
# --------------------------------------------------------------------------- #


def cmd_discover(args) -> int:
    idx = load_index(args)
    impl = set(implemented_mappers())
    wanted = (
        {int(x) for x in args.mapper}
        if args.mapper
        else (impl if args.all else sorted(impl))
    )
    wanted = sorted(set(wanted))

    print(f"{'map':>4} {'tier':>10} {'avail':>6}  candidate titles (header-verified)")
    for m in wanted:
        recs = idx["ines"].get(str(m), [])
        # Prefer clean [!] dumps and distinct base names.
        ranked = _rank_candidates(recs, args.count)
        names = ", ".join(r["name"] for r in ranked)
        tag = "" if m in impl else "  [UNIMPLEMENTED]"
        print(f"{m:>4} {str(tier_of(m)):>10} {len(recs):>6}  {names}{tag}")
    return 0


def _base_title(name: str) -> str:
    """Strip archive entry + region/version parens to a comparable base name."""
    name = name.split(":")[-1]
    name = re.sub(r"\.(nes|zip|unf|unif)$", "", name, flags=re.I)
    name = re.sub(r"\s*\([^)]*\)", "", name)
    name = re.sub(r"\s*\[[^]]*\]", "", name)
    # v2.9.8: collapse punctuation the way the `external_coverage` snapshot id
    # does (every non-alphanumeric run -> one separator). Without it,
    # "Fatal Fury 2" and "Fatal Fury 2'" counted as distinct titles, were both
    # staged, and then shared one snapshot id, which the harness rightly
    # refuses as two different files claiming one baseline.
    return re.sub(r"[^a-z0-9]+", "_", name.strip().lower()).strip("_")


def _rank_candidates(recs: list, count: int) -> list:
    """Prefer clean ([!]) dumps and distinct base titles."""
    def score(r):
        n = r["name"]
        clean = "[!]" in n
        # Penalize obvious bad/overdump/pirate dump flags.
        bad = any(t in n for t in ("[b", "[o", "[p", "[h", "[a"))
        return (0 if clean else 1, 1 if bad else 0, len(n))

    seen: set[str] = set()
    out = []
    for r in sorted(recs, key=score):
        bt = _base_title(r["name"])
        if bt in seen:
            continue
        seen.add(bt)
        out.append(r)
        if len(out) >= count:
            break
    return out


# --------------------------------------------------------------------------- #
# Subcommand: stage  (absorbs stage_rom.py + rom_extract.py)
# --------------------------------------------------------------------------- #


def cmd_stage(args) -> int:
    idx = _STAGE_IDX  # already loaded in main() and shared with _stage_one
    impl = set(implemented_mappers())
    target = args.target
    want_n = args.ines if args.ines is not None else target

    selected = (
        {int(x) for x in args.mapper} if args.mapper else impl
    )
    selected = sorted(selected & impl)
    shots = screenshot_counts()
    staged = staged_counts()

    execute = args.execute  # dry-run is the default
    mode = "EXECUTE" if execute else "DRY-RUN (pass --execute to write)"
    print(f"== stage {mode}: >={want_n} distinct iNES per mapper into "
          f"{os.path.relpath(EXTERNAL, REPO)}/ ==\n")

    total_planned = 0
    for m in selected:
        # Skip well-covered mappers unless --force.
        have = max(staged.get(m, 0), shots.get(m, 0))
        if not args.force and have >= want_n:
            continue
        need = want_n - staged.get(m, 0)
        if need <= 0:
            continue
        recs = idx["ines"].get(str(m), [])
        picks = _rank_candidates(recs, need)
        if not picks:
            if args.unif:
                picks = _unif_picks_for(idx, m, need)
            if not picks:
                print(f"mapper {m:>3} ({family_name(m)}): no library ROM (need {need})")
                continue
        dest_dir = os.path.join(EXTERNAL, mapper_dir_name(m))
        for r in picks:
            ok = _stage_one(r, m, dest_dir, execute)
            if ok:
                total_planned += 1

    # Optional dedicated UNIF gap-filler pass.
    if args.unif and not args.mapper:
        _stage_unif_gaps(idx, impl, want_n, staged, shots, execute)

    print(f"\n{'staged' if execute else 'would stage'} {total_planned} ROM(s).")
    if not execute:
        print("re-run with --execute to write (tests/roms/external/** is gitignored).")
    return 0


def _open_ines_bytes(path: str, entry: str | None) -> bytes | None:
    try:
        if entry is None:
            with open(path, "rb") as f:
                return f.read()
        if path.lower().endswith(".7z"):
            # Stream the named entry to stdout (the index reads .7z too, so
            # staging must as well; zipfile.ZipFile would BadZipFile here).
            out = subprocess.run(
                ["7z", "e", "-so", path, entry],
                capture_output=True, timeout=120,
            )
            return out.stdout if out.returncode == 0 and out.stdout else None
        with zipfile.ZipFile(path) as z:
            return z.read(entry)
    except (OSError, KeyError, zipfile.BadZipFile, subprocess.SubprocessError):
        return None


# basename -> first matching absolute path, built once per process so that
# staging many ROMs doesn't re-walk the (~25k-file) library for every ROM.
_PATH_CACHE: dict[str, str] = {}


def _build_path_cache(roots: list[str]) -> None:
    for root in roots:
        for dp, _, files in os.walk(root):
            if "/target/" in dp or "/.git/" in dp:
                continue
            for fn in files:
                _PATH_CACHE.setdefault(fn, os.path.join(dp, fn))


def _record_src(idx: dict, rec: dict) -> tuple[str, str | None] | None:
    """Resolve a {name} record back to a (path, zip-entry) source.

    The cached index stores `name` = "<archive>:<entry>" or "<file.nes>". A
    module-level basename->path cache (built once on first use) keeps this
    O(1) instead of re-walking the library roots for every staged ROM.
    """
    name = rec["name"]
    if ":" in name:
        arc, entry = name.split(":", 1)
    else:
        arc, entry = name, None
    if not _PATH_CACHE:
        _build_path_cache(idx.get("roots", [DEFAULT_LIB]))
    path = _PATH_CACHE.get(arc)
    return (path, entry) if path else None


def _stage_one(rec: dict, target_mapper: int, dest_dir: str, execute: bool) -> bool:
    src = _record_src(_STAGE_IDX, rec)
    if src is None:
        print(f"  ?? could not locate source for {rec['name']}")
        return False
    path, entry = src
    data = _open_ines_bytes(path, entry)
    if data is None:
        print(f"  ?? unreadable: {rec['name']}")
        return False
    # A UNIF file names its board; only an iNES one has a mapper number to read.
    board = _unif_board(data)
    m = ines_mapper(data[:16]) if board is None else unif_mapper(board)
    if m != target_mapper:
        print(f"  !! mapper mismatch got={m} want={target_mapper}: {rec['name']}")
        return False
    base = re.sub(
        r"\.(nes|zip|unf|unif)$", "", os.path.basename(rec["name"].split(":")[-1]), flags=re.I
    )
    out = os.path.join(dest_dir, base + (".nes" if board is None else ".unf"))
    rel = os.path.relpath(out, REPO)
    if execute:
        os.makedirs(dest_dir, exist_ok=True)
        with open(out, "wb") as f:
            f.write(data)
        print(f"  + {rel}  ({len(data)//1024}K)")
    else:
        print(f"  ~ {rel}  ({len(data)//1024}K)")
    return True


def _unif_picks_for(idx: dict, mapper: int, need: int) -> list:
    out = []
    for board, recs in idx.get("unif", {}).items():
        if unif_mapper(board) == mapper:
            out.extend(recs)
    # One per title, as for iNES: `Game.unf` and `Game.unif` stage to one file.
    return _rank_candidates(out, need)


def _stage_unif_gaps(idx, impl, want_n, staged, shots, execute) -> None:
    print("\n== UNIF gap-filler ==")
    for board, recs in sorted(idx.get("unif", {}).items()):
        m = unif_mapper(board)
        if m is None:
            print(f"  unknown UNIF board (no iNES map): {board}  x{len(recs)}")
            continue
        if m not in impl:
            continue
        if max(staged.get(m, 0), shots.get(m, 0)) >= want_n:
            continue
        print(f"  board {board} -> mapper {m} ({family_name(m)}): {len(recs)} file(s)")


# module-global so _stage_one can resolve sources without threading idx through
_STAGE_IDX: dict = {}


# --------------------------------------------------------------------------- #
# Subcommand: categorize  (absorbs categorize_screenshots.py)
# --------------------------------------------------------------------------- #


def cmd_categorize(args) -> int:
    ext = os.path.join(SCREENSHOTS, "external")
    be = os.path.join(SCREENSHOTS, "besteffort")
    os.makedirs(ext, exist_ok=True)
    os.makedirs(be, exist_ok=True)

    moves: list = []
    normalizations: list = []
    flagged: list = []

    def move(src: str, dst: str) -> None:
        rel_s, rel_d = os.path.relpath(src, REPO), os.path.relpath(dst, REPO)
        if args.dry_run:
            print(f"  MOVE  {rel_s}  ->  {rel_d}")
            # A dry run predicts the real run's FLAGGED list and exit code too
            # (review on #581): the same duplicate test, without moving.
            if os.path.isdir(src) and os.path.isdir(dst):
                for item in os.listdir(src):
                    target = os.path.join(dst, item)
                    if os.path.exists(target):
                        flagged.append(
                            f"duplicate kept in both trees: {os.path.relpath(os.path.join(src, item), REPO)}"
                            f" vs {os.path.relpath(target, REPO)}"
                        )
            return
        os.makedirs(os.path.dirname(dst), exist_ok=True)
        if os.path.isdir(src) and os.path.isdir(dst):
            # v2.9.8: a file present in BOTH trees is a duplicate capture of one
            # game, and which copy is right is a judgement, not a move order.
            # This loop used to move the source over the destination; at v2.9.8
            # that replaced six August captures with June ones. Keep both and
            # flag the pair instead.
            kept = False
            for item in os.listdir(src):
                target = os.path.join(dst, item)
                if os.path.exists(target):
                    flagged.append(
                        f"duplicate kept in both trees: {os.path.relpath(os.path.join(src, item), REPO)}"
                        f" vs {os.path.relpath(target, REPO)}"
                    )
                    kept = True
                    continue
                shutil.move(os.path.join(src, item), target)
            if not kept:
                os.rmdir(src)
        else:
            shutil.move(src, dst)

    # 1. Normalize legacy FLAT besteffort PNGs into per-mapper sub-dirs.
    for entry in sorted(os.listdir(be)):
        full = os.path.join(be, entry)
        if not os.path.isfile(full) or not entry.endswith(".png"):
            continue
        stem = entry[:-4]
        dst = os.path.join(be, stem, stem + ".png")
        normalizations.append((full, dst))
        move(full, dst)

    # 2. Relocate dirs whose tier-category disagrees with their current tree.
    for tree, name in ((ext, "external"), (be, "besteffort")):
        for d in sorted(os.listdir(tree)):
            full = os.path.join(tree, d)
            if not os.path.isdir(full):
                continue
            if d in SPECIAL_EXTERNAL:
                if name != "external":
                    flagged.append(f"special dir {d} under {name}/ (want external/)")
                continue
            mid = _dir_mapper(d)
            if mid is None:
                flagged.append(f"unrecognized screenshot dir: {name}/{d}")
                continue
            cat = screenshot_category(mid)
            if cat is None:
                flagged.append(f"{name}/{d}: mapper {mid} unclassified by tier table")
                continue
            if cat != name:
                moves.append((full, os.path.join(SCREENSHOTS, cat, d)))
                move(full, os.path.join(SCREENSHOTS, cat, d))

    print("\n=== relocations (tier mismatch) ===")
    for s, _ in moves:
        cat = screenshot_category(_dir_mapper(os.path.basename(s)))
        print(f"  {os.path.relpath(s, REPO)}  ->  {cat}/")
    if not moves:
        print("  (none — every screenshot dir already sits in the right tree)")
    print(f"\n=== besteffort flat->subdir normalizations: {len(normalizations)} ===")
    if flagged:
        print("\n=== FLAGGED (manual review) ===")
        for f in flagged:
            print(f"  {f}")

    def summarize(tree: str, label: str) -> None:
        if not os.path.isdir(tree):
            return
        dirs = sorted(d for d in os.listdir(tree) if os.path.isdir(os.path.join(tree, d)))
        print(f"\n=== {label}/ ({len(dirs)} dirs) ===")
        for d in dirs:
            n = len([f for f in os.listdir(os.path.join(tree, d)) if f.endswith(".png")])
            print(f"  {d:40} {n} png")

    summarize(ext, "screenshots/external")
    summarize(be, "screenshots/besteffort")
    return 1 if flagged else 0


# --------------------------------------------------------------------------- #
# Subcommand: montage  (absorbs build_montage.sh, ImageMagick-driven)
# --------------------------------------------------------------------------- #

MONTAGE_ROSTER = [
    "mapper-000-NROM/Super Mario Bros.png",
    "mapper-000-NROM/Donkey Kong.png",
    "mapper-000-NROM/Excitebike.png",
    "mapper-001-MMC1/Legend of Zelda, The.png",
    "mapper-001-MMC1/Mega Man 2.png",
    "mapper-001-MMC1/Castlevania II - Simon's Quest.png",
    "mapper-001-MMC1/Ninja Gaiden.png",
    "mapper-001-MMC1/Faxanadu.png",
    "mapper-001-MMC1/Bionic Commando.png",
    "mapper-002-UxROM/Mega Man.png",
    "mapper-002-UxROM/Contra.png",
    "mapper-002-UxROM/Castlevania.png",
    "mapper-002-UxROM/Disney's DuckTales.png",
    "mapper-002-UxROM/Life Force.png",
    "mapper-003-CNROM/Gradius.png",
    "mapper-004-MMC3/Super Mario Bros. 3.png",
    "mapper-004-MMC3/Mega Man 3.png",
    "mapper-004-MMC3/Kirby's Adventure.png",
    "mapper-004-MMC3/Crystalis.png",
    "mapper-004-MMC3/Ninja Gaiden II - The Dark Sword of Chaos.png",
    "mapper-069-FME7-Sunsoft5B/Batman - Return of the Joker.png",
    "mapper-009-MMC2/Mike Tyson's Punch-Out!!.png",
    "fds/Zelda no Densetsu - The Hyrule Fantasy (Japan) (Rev 1).png",
    "fds/Metroid (Japan) (Rev 3).png",
    "mapper-005-MMC5/Castlevania III - Dracula's Curse.png",
    "vs-system/VS Castlevania.png",
    "vs-system/VS Excitebike.png",
    "mapper-085-VRC7/Lagrange Point (Japan) (En) (1.01).png",
]


def cmd_montage(args) -> int:
    ext = os.path.join(SCREENSHOTS, "external")
    out = os.path.join(SCREENSHOTS, "montage.png")
    if not shutil.which("montage"):
        print("error: ImageMagick `montage` not on PATH", file=sys.stderr)
        return 2
    tiles = []
    for entry in MONTAGE_ROSTER:
        src = os.path.join(ext, entry)
        if os.path.exists(src):
            tiles.append(src)
        else:
            print(f"MISSING: {entry}", file=sys.stderr)
    print(f"montage tiles: {len(tiles)}")
    if not tiles:
        return 1
    subprocess.run(
        ["montage", *tiles, "-tile", "7x4", "-geometry", "256x240+3+3",
         "-background", "#101014", out],
        check=True,
    )
    try:
        subprocess.run(
            ["identify", "-format", "montage: %wx%h  %B bytes\n", out], check=False
        )
    except FileNotFoundError:
        pass  # ImageMagick `identify` absent; the montage itself is still written
    return 0


# --------------------------------------------------------------------------- #
# Subcommand: report
# --------------------------------------------------------------------------- #


def cmd_report(args) -> int:
    idx = load_index(args)
    avail = avail_counts(idx)
    staged = staged_counts()
    shots = screenshot_counts()
    core, curated, best = load_tiers()
    impl = implemented_mappers()
    target = args.target

    print("=== RustyNES coverage report ===")
    print(f"library: {idx['scanned']} iNES headers, {len(idx['ines'])} distinct "
          f"mappers, {idx['unif_seen']} UNIF files")
    print(f"tiers: Core={len(core)} Curated={len(curated)} BestEffort={len(best)} "
          f"(implemented total={len(impl)})")
    by_tier = defaultdict(lambda: [0, 0])
    for m in impl:
        t = tier_of(m)
        by_tier[t][0] += 1
        if shots.get(m, 0) >= target:
            by_tier[t][1] += 1
    for t in ("Core", "Curated", "BestEffort"):
        tot, ok = by_tier[t]
        print(f"  {t:>10}: {ok}/{tot} mappers at >={target} screenshots")
    missing = [m for m in impl if shots.get(m, 0) < target]
    print(f"under-{target}-shots mappers: {len(missing)}")
    print("  with library ROMs to fill:",
          " ".join(str(m) for m in missing if avail.get(m, 0) >= target))
    print("  no library iNES:",
          " ".join(str(m) for m in missing if avail.get(m, 0) == 0))
    total_staged = sum(staged.values())
    total_shots = sum(shots.values())
    print(f"staged ROMs: {total_staged}; committed screenshots: {total_shots}")
    return 0


# --------------------------------------------------------------------------- #
# Argument parsing
# --------------------------------------------------------------------------- #


def add_root_arg(p) -> None:
    p.add_argument(
        "--root", action="append", dest="roots", metavar="PATH",
        help="library root to scan (repeatable; adds to/overrides the default)",
    )
    p.add_argument(
        "--refresh", action="store_true",
        help="force a fresh library scan instead of using the cache",
    )


def build_parser() -> argparse.ArgumentParser:
    ap = argparse.ArgumentParser(
        prog="coverage.py",
        description=__doc__,
        formatter_class=argparse.RawDescriptionHelpFormatter,
    )
    sub = ap.add_subparsers(dest="cmd", required=True)

    p = sub.add_parser("index", help="build/cache the library mapper index")
    add_root_arg(p)
    p.add_argument("wanted", nargs="*", type=int, help="mapper numbers to summarize")
    p.set_defaults(func=cmd_index)

    p = sub.add_parser("survey", help="avail/staged/shots coverage report")
    add_root_arg(p)
    p.add_argument("--target", type=int, default=5, help="screenshot target (default 5)")
    p.set_defaults(func=cmd_survey)

    p = sub.add_parser("discover", help="candidate titles per mapper")
    add_root_arg(p)
    p.add_argument("--mapper", action="append", type=int, help="restrict to mapper N (repeatable)")
    p.add_argument("--count", type=int, default=5, help="candidates per mapper (default 5)")
    p.add_argument("--all", action="store_true", help="include unimplemented mappers seen in library")
    p.set_defaults(func=cmd_discover)

    p = sub.add_parser("stage", help="extract header-verified ROMs into external/")
    add_root_arg(p)
    p.add_argument("--ines", type=int, default=None, help="distinct iNES per mapper (default = --target)")
    p.add_argument("--unif", action="store_true", help="also use/report UNIF gap-fillers")
    p.add_argument("--target", type=int, default=5, help="coverage target (default 5)")
    p.add_argument("--mapper", action="append", type=int, help="restrict to mapper N (repeatable)")
    p.add_argument("--force", action="store_true", help="stage even well-covered mappers")
    g = p.add_mutually_exclusive_group()
    g.add_argument("--dry-run", action="store_true", default=True, help="preview only (DEFAULT)")
    g.add_argument("--execute", action="store_true", help="actually write the ROMs")
    p.set_defaults(func=cmd_stage)

    p = sub.add_parser("categorize", help="tier-split the screenshot tree")
    p.add_argument("--dry-run", action="store_true", help="preview the moves")
    p.set_defaults(func=cmd_categorize)

    p = sub.add_parser("montage", help="build the showcase montage")
    p.set_defaults(func=cmd_montage)

    p = sub.add_parser("report", help="one-shot coverage summary")
    add_root_arg(p)
    p.add_argument("--target", type=int, default=5, help="screenshot target (default 5)")
    p.set_defaults(func=cmd_report)

    return ap


def main(argv: list[str] | None = None) -> int:
    args = build_parser().parse_args(argv)
    # stage resolves sources back through the index; expose it module-wide.
    if args.cmd == "stage":
        global _STAGE_IDX
        _STAGE_IDX = load_index(args)
    return args.func(args)


if __name__ == "__main__":
    sys.exit(main())
