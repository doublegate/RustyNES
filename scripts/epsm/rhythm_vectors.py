#!/usr/bin/env python3
"""Record rhythm-unit test vectors for the YMF288 model.

The method, and what it does and does not prove, is the same as in
``fm_vectors.py``. The drum data is generated here (``drum_data``), so neither
this script nor the vectors contain anything from Yamaha's rhythm ROM. The Rust
test generates the same bytes.

Usage: rhythm_vectors.py WORKDIR OUTPUT_STEM   (needs ``mame`` on PATH)
"""

import array
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from fm_vectors import BLOCK, KEY, SPAN, note, record, save  # noqa: E402

VOICES = 6


def drum_data():
    """8 KiB from a small linear congruential generator."""
    x, out = 2608, bytearray()
    for _ in range(8192):
        x = (x * 1103515245 + 12345) & 0x7FFFFFFF
        out.append(x >> 16 & 0xFF)
    return bytes(out)


def levels(tl=63, il=31, pan=0xC0):
    return [(0, 0x11, tl)] + [(0, 0x18 + v, pan | il) for v in range(VOICES)]


def strike(*voices):
    return [(0, 0x10, sum(1 << v for v in voices))]


def dump(*voices):
    return [(0, 0x10, 0x80 | sum(1 << v for v in voices))]


def cases():
    """name: (events, blocks recorded, side, samples skipped after key-on)."""
    c = {}
    base = levels()
    # Whole drums, with the silence after them.
    for v, blocks in ((0, 70), (1, 99), (3, 60), (5, 41)):
        c[f"whole-{v}"] = ({0: base, KEY: strike(v)}, blocks, "L", 0)
    c["whole-2-start"] = ({0: base, KEY: strike(2)}, 20, "L", 0)
    c["whole-2-end"] = ({0: base, KEY: strike(2)}, 6, "L", 880 * BLOCK + 400)
    c["whole-4-start"] = ({0: base, KEY: strike(4)}, 20, "L", 0)
    c["whole-4-end"] = ({0: base, KEY: strike(4)}, 6, "L", 180 * BLOCK + 360)
    # The fixed grid: key-ons at sample phases 0, 4 and 2 of six (and 0, 1 and 2
    # of three). Blocks are an even number of samples, so odd phases are not here.
    for at in (12, 13, 14):
        for v in (0, 4):
            c[f"grid-{v}-{at}"] = ({0: base, at: strike(v)}, 15, "L", 0)
    for a in (1, 7, 8, 20, 37, 62):
        il = 31 - min(a, 31)
        tl = 63 - (a - (31 - il))
        c[f"level-{a}"] = ({0: levels(tl, il), KEY: strike(1)}, 8, "L", 0)
    c["level-change"] = ({0: base, KEY: strike(0), 13: [(0, 0x18, 0xC5)], 16: [(0, 0x11, 50)]}, 10, "L", 0)
    c["stop"] = ({0: base, KEY: strike(0, 4), 20: dump(0), 22: dump(4)}, 18, "L", 0)
    c["stop-other"] = ({0: base, KEY: strike(0), 14: dump(1, 2, 3, 4, 5), 16: [(0, 0x10, 0)], 18: [(0, 0x10, 0x80)]}, 14, "L", 0)
    c["retrigger"] = ({0: base, KEY: strike(0, 5), 19: strike(0), 22: strike(5)}, 20, "L", 0)
    c["pan-left"] = ({0: levels(pan=0x80), KEY: strike(0)}, 8, "R", 0)
    c["pan-right"] = ({0: levels(pan=0x40), KEY: strike(0)}, 8, "R", 0)
    c["all-six"] = ({0: levels(tl=52), KEY: strike(*range(VOICES))}, 40, "L", 0)
    return c


def main():
    if len(sys.argv) != 3:
        raise SystemExit("usage: rhythm_vectors.py WORKDIR OUTPUT_STEM")
    work, stem = Path(sys.argv[1]).resolve(), Path(sys.argv[2]).resolve()
    work.mkdir(parents=True, exist_ok=True)
    data = drum_data()
    left, _ = record(work, note()[0], 40, data)
    first = next((i for i, x in enumerate(left) if abs(x) > 3), None)
    if first is None:
        raise SystemExit("the calibration note is silent")
    start = first + 7 - SPAN  # see fm_vectors.main
    text, samples = [], array.array("h")
    for name, (events, blocks, side, skip) in cases().items():
        count = blocks * BLOCK
        chans = record(work, events, KEY + (skip + count) // BLOCK + 3, data)
        wav = chans[0 if side == "L" else 1]
        at = [start + SPAN * (i + skip) for i in range(count)]
        if any(wav[i + d] != wav[i] for i in at[::7] for d in (-2, 2)):
            raise SystemExit(f"{name}: samples are not flat steps")
        text.append(f"case {name} {count} {side} {skip}")
        for t in sorted(events):
            text.extend(f"w {t * BLOCK} {'AB'[p]} {r:02X} {v:02X}" for p, r, v in events[t])
        samples.extend(wav[i] for i in at)
        print(f"{name}: peak {max(abs(wav[i]) for i in at)}", flush=True)
    if sys.byteorder == "big":
        samples.byteswap()
    save(stem, text, samples)


if __name__ == "__main__":
    main()
