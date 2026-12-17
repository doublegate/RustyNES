#!/usr/bin/env python3
"""Record FM test vectors for the YMF288 model from a black-box emulator.

Each case is a list of register writes on a fixed timeline, written by us. It
is turned into a VGM file, played by an installed MAME binary (``vgmplay``,
YM2608), and the chip's output samples are stored next to the script that
produced them. ``crates/rustynes-apu`` replays the writes on its own model and
compares. Nothing here reads or contains emulator source, and no Yamaha ROM
data is used: the ROM files MAME insists on are filled with zeros.

What the vectors show is what that emulator does, which is not proof of what a
real chip does (docs/epsm.md, "Accuracy level").

The chip is clocked so that one chip sample spans twelve samples of the 48 kHz
recording, so each value is read from the middle of a flat step and no
resampling error survives. Time is counted in blocks of 40 chip samples, which
is exactly 441 VGM ticks.

Usage: fm_vectors.py WORKDIR OUTPUT_STEM   (needs ``mame`` on PATH)
writes OUTPUT_STEM.vec (the cases, text) and OUTPUT_STEM.bin (s16le samples).
"""

import array
import struct
import subprocess
import sys
import wave
from pathlib import Path

BLOCK = 40  # chip samples
TICKS = 441  # VGM ticks in one block at 4000 chip samples per second
CLOCK = 144 * 4000
SPAN = 12  # recording samples per chip sample
KEY = 10  # the block at which the cases key on
ROMS = {"ym2608_adpcm_rom.bin": 8192, "ym2413_instruments.bin": 144, "dl-1425.bin": 24576}
RHYTHM_ROM = "ym2608_adpcm_rom.bin"
SLOT = (0x0, 0x8, 0x4, 0xC)  # register offsets of S1, S2, S3, S4 [YM2608 manual]


def voice(ch=0, alg=7, fb=0, tl=(127, 127, 127, 0), mul=1, dt=0, ks=0, ar=31, dr=0, d2=0, sl=0, rr=15, ssg=0, am=0, pan=0xC0, ams=0, pms=0, f=0x269, b=4):
    """Register writes for one channel; a scalar applies to all four slots."""
    port, c = divmod(ch, 3)
    out = []
    for i, o in enumerate(SLOT):
        g = lambda v: v[i] if isinstance(v, (tuple, list)) else v  # noqa: E731
        out += [
            (port, 0x30 + o + c, g(dt) << 4 | g(mul)),
            (port, 0x40 + o + c, g(tl)),
            (port, 0x50 + o + c, g(ks) << 6 | g(ar)),
            (port, 0x60 + o + c, g(am) << 7 | g(dr)),
            (port, 0x70 + o + c, g(d2)),
            (port, 0x80 + o + c, g(sl) << 4 | g(rr)),
            (port, 0x90 + o + c, g(ssg)),
        ]
    out += [(port, 0xB0 + c, fb << 3 | alg), (port, 0xB4 + c, pan | ams << 4 | pms)]
    return out + pitch(ch, f, b)


def pitch(ch, f, b):
    port, c = divmod(ch, 3)
    return [(port, 0xA4 + c, b << 3 | f >> 8), (port, 0xA0 + c, f & 0xFF)]


def key(on, ch=0, slots=0xF):
    return [(0, 0x28, (slots << 4 if on else 0) | ch % 3 | (4 if ch > 2 else 0))]


def note(length=30, off=None, lfo=None, side="L", **kw):
    ev = {0: voice(**kw), KEY: key(1, kw.get("ch", 0))}
    if lfo is not None:
        ev[KEY] = [(0, 0x22, 8 | lfo)] + ev[KEY]
    if off is not None:
        ev[KEY + off] = key(0, kw.get("ch", 0))
    return ev, length, side


def merge(*parts):
    ev = {}
    for p in parts:
        for t, w in p.items():
            ev.setdefault(t, []).extend(w)
    return ev


def cases():
    c = {}
    for name, kw in {
        "sine": {},
        "sine-mul0": dict(mul=0),
        "sine-mul15": dict(mul=15, b=2),
        "sine-high": dict(f=0x7FF, b=7),
        "sine-low": dict(f=0x001, b=0, mul=15),
        "tl-9": dict(tl=(127, 127, 127, 9)),
        "tl-63": dict(tl=(127, 127, 127, 63)),
    }.items():
        c[name] = note(**kw)
    for dt in range(1, 8):
        for kc, (f, b) in {"lo": (0x200, 1), "mid": (0x480, 4), "hi": (0x3C0, 7)}.items():
            c[f"detune-{dt}-{kc}"] = note(dt=dt, f=f, b=b)
    for alg in range(8):
        tl = (24, 22, 26, 8) if alg < 4 else (20, 14, 18, 12)
        c[f"alg-{alg}"] = note(alg=alg, fb=3, tl=tl, mul=(2, 3, 1, 1))
    for fb in range(1, 8):
        c[f"feedback-{fb}"] = note(fb=fb, tl=(12, 127, 127, 127))
    for ar in (12, 16, 19, 22, 25, 28, 30, 31):
        c[f"attack-{ar}"] = note(ar=ar, length=40)
    for dr, d2, sl, rr in ((20, 0, 15, 9), (26, 20, 4, 15), (27, 0, 9, 7), (30, 18, 15, 5), (13, 9, 1, 0), (31, 25, 2, 12)):
        c[f"envelope-{dr}-{d2}-{sl}-{rr}"] = note(dr=dr, d2=d2, sl=sl, rr=rr, length=70, off=40)
    # Every decay rate from 48 to 63: 2R plus 0 to 3 from the block's key code.
    for dr in range(24, 31):
        for b in {24: (0, 3, 7), 30: (0, 5, 7)}.get(dr, (0, 7)):
            c[f"envelope-rate-{2 * dr + {0: 0, 3: 1, 5: 2, 7: 3}[b]}"] = note(dr=dr, sl=15, f=0x480, b=b, mul=1 if b else 15, length=30)
    # A detune that takes the phase step below zero.
    c["detune-below-zero"] = note(dt=7, f=0x003, b=7)
    c["detune-below-zero-low"] = note(dt=6, f=0x000, b=0, mul=3, length=60)
    for ks in range(4):
        c[f"key-scale-{ks}"] = note(ks=ks, ar=21, dr=17, sl=3, d2=11, rr=6, f=0x480, b=5, length=60, off=40)
    base = dict(rr=8, ar=24, dr=20, sl=3)
    c["re-key-release"] = (merge({0: voice(**base)}, {10: key(1), 30: key(0), 34: key(1), 60: key(0)}), 70, "L")
    c["key-on-held"] = (merge({0: voice(dr=24, sl=6, d2=12)}, {10: key(1), 25: key(1), 50: key(0)}), 60, "L")
    c["slot-keys"] = (merge({0: voice(alg=7, tl=(20, 20, 20, 20), mul=(1, 2, 3, 4))}, {10: key(1, 0, 1), 14: key(1, 0, 3), 18: key(1, 0, 6), 22: key(1, 0, 8), 26: key(0)}), 24, "L")
    for g in range(8, 16):
        c[f"ssg-{g:04b}"] = note(ssg=g, dr=20, d2=20, sl=15, rr=9, length=60, off=48)
        c[f"ssg-{g:04b}-slow"] = note(ssg=g, ar=22, dr=24, d2=16, sl=5, rr=6, length=60, off=48)
    # Steps that jump over the turnover level instead of landing on it.
    for g in range(8, 16):
        for dr in (25, 27, 30):
            c[f"ssg-{g:04b}-fast-{dr}"] = note(ssg=g, dr=dr, d2=dr, sl=15, rr=9, length=24, off=16)
    # Whether a step lands on the turnover or jumps it depends on the start time.
    # This pitch adds 2, so the rates are 50, 54 and 58, whose steps alternate.
    for g in (0xA, 0xB, 0xD, 0xE, 0xF):
        for dr in (24, 26, 28):
            for at in (11, 12, 13):
                ev = {0: voice(ssg=g, dr=dr, d2=dr, sl=15, rr=9), at: key(1), at + 14: key(0)}
                c[f"ssg-{g:04b}-jump-{dr}-{at}"] = (ev, 18, "L")
    for ams in (1, 2, 3):
        c[f"am-{ams}"] = note(am=1, ams=ams, lfo=6, length=60)
    for pms in range(1, 8):
        c[f"pm-{pms}"] = note(pms=pms, lfo=7, f=(0x7F0, 0x3FA, 0x555)[pms % 3], b=6, length=40)
    # The LFO switched off and on again under a sounding note.
    off_on = {10: [(0, 0x22, 0x0F)] + key(1), 21: [(0, 0x22, 0x07)], 26: [(0, 0x22, 0x0F)]}
    c["am-lfo-off-on"] = (merge({0: voice(am=1, ams=3)}, off_on), 24, "L")
    c["pm-lfo-off-on"] = (merge({0: voice(pms=7, f=0x555, b=6)}, off_on), 24, "L")
    ch3 = voice(ch=2, alg=7, tl=(20, 24, 28, 22)) + [(0, 0xAD, 0x22), (0, 0xA9, 0x69), (0, 0xAE, 0x2B), (0, 0xAA, 0x01), (0, 0xAC, 0x21), (0, 0xA8, 0x55), (0, 0xA6, 0x1B), (0, 0xA2, 0xA0)]
    c["ch3-mode"] = ({0: [(0, 0x27, 0x40)] + ch3, KEY: key(1, 2)}, 30, "L")
    c["ch3-normal"] = ({0: [(0, 0x27, 0x00)] + ch3, KEY: key(1, 2)}, 30, "L")
    for ch in range(1, 6):
        c[f"channel-{ch + 1}"] = note(ch=ch, alg=4, fb=2, tl=(22, 6, 30, 10), mul=(1, 2, 3, 1), f=0x200 + 0x55 * ch, length=20)
    loud = dict(alg=7, tl=(0, 0, 0, 0))
    c["mix-six"] = (merge(*({0: voice(ch=n, f=0x240 + 37 * n, **loud), KEY: key(1, n)} for n in range(6))), 30, "L")
    c["pan-right-only-l"] = note(pan=0x40)
    c["pan-right-only-r"] = note(pan=0x40, side="R")
    c["sch-off"] = ({0: [(0, 0x29, 0x00)] + voice(ch=4), KEY: key(1, 4)}, 10, "L")
    # Combinations nobody has modelled before recording them.
    c["blind-detune-vibrato"] = note(dt=(3, 1, 6, 7), pms=6, lfo=7, alg=4, fb=4, tl=(18, 4, 24, 8), mul=(1, 2, 3, 1), f=0x6B3, b=5, length=50)
    c["blind-tremolo-envelope"] = note(am=(1, 0, 0, 1), ams=2, lfo=6, dr=22, sl=6, d2=15, rr=7, alg=0, tl=(26, 30, 24, 4), mul=(1, 3, 2, 1), length=80, off=50)
    c["blind-ssg-tremolo"] = note(am=1, ams=3, lfo=7, ssg=14, dr=19, d2=21, sl=7, rr=8, length=60, off=44)
    c["blind-writes-mid-note"] = (
        merge(
            {0: voice(alg=2, fb=5, tl=(25, 20, 22, 2), mul=(2, 1, 4, 1), dr=14, sl=2, d2=8, rr=9)},
            {10: key(1), 16: [(0, 0x4C, 14)], 20: pitch(0, 0x3C1, 5), 24: [(0, 0x40, 8), (0, 0x3C, 0x32)], 28: [(0, 0xB0, 0x1C)], 32: [(0, 0x6C, 27)], 36: key(0), 38: [(0, 0x8C, 0x24)]},
        ),
        40,
        "L",
    )
    c["blind-ch3-everything"] = (
        merge({0: [(0, 0x27, 0x40)] + ch3 + [(0, 0xB2, 0x2B), (0, 0xB6, 0xD5), (0, 0x3E, 0x51), (0, 0x52, 0xD4), (0, 0x6E, 0x92), (0, 0x8E, 0x35)], 10: [(0, 0x22, 0x0F)] + key(1, 2), 40: key(0, 2)}),
        50,
        "L",
    )
    return c


def vgm(events, blocks):
    head = bytearray(0x100)
    head[0:4] = b"Vgm "
    struct.pack_into("<I", head, 8, 0x151)
    struct.pack_into("<I", head, 0x34, 0x100 - 0x34)
    struct.pack_into("<I", head, 0x48, CLOCK)
    body = bytearray()
    # 6-channel mode, SSG and rhythm quiet.
    for r, v in ((0x29, 0x80), (0x07, 0x3F), (0x11, 0x00)):
        body += bytes((0x56, r, v))
    # Half a sample, so that no write falls on a sample boundary, where rounding
    # in the player would decide which sample sees it first.
    body += b"\x61" + struct.pack("<H", 5)
    for t in range(blocks):
        for port, r, v in events.get(t, ()):
            body += bytes((0x56 + port, r, v))
        body += b"\x61" + struct.pack("<H", TICKS)
    data = bytearray(bytes(head) + bytes(body) + b"\x66")
    struct.pack_into("<I", data, 4, len(data) - 4)
    return bytes(data)


def record(work, events, blocks, rhythm=bytes(8192)):
    """Play ``events`` and return the two channels of the 48 kHz recording.

    ``rhythm`` is the 8 KiB of drum data to give the chip; zeros by default.
    """
    if len(rhythm) != ROMS[RHYTHM_ROM]:
        raise SystemExit("the drum data must be 8 KiB")
    for device in ("ym2608", "ym2413", "qsound", "vgmplay"):
        (work / "roms" / device).mkdir(parents=True, exist_ok=True)
        for name, size in ROMS.items():
            (work / "roms" / device / name).write_bytes(rhythm if name == RHYTHM_ROM else bytes(size))
    (work / "case.vgm").write_bytes(vgm(events, blocks))
    seconds = int(blocks * TICKS / 44100) + 3
    command = ["mame", "vgmplay", "-noreadconfig", "-rompath", str(work / "roms"), "-quik", str(work / "case.vgm")]
    command += ["-video", "none", "-sound", "none", "-samplerate", "48000", "-wavwrite", str(work / "case.wav")]
    command += ["-seconds_to_run", str(seconds), "-nothrottle", "-skip_gameinfo", "-homepath", str(work / "home")]
    for d in ("cfg", "nvram", "diff", "state", "snapshot"):
        command += [f"-{d}_directory", str(work / d)]
    run = subprocess.run(command, capture_output=True, timeout=180, cwd=work, check=False)
    if run.returncode != 0:
        raise SystemExit(f"mame failed ({run.returncode}): {run.stderr.decode(errors='replace')[-500:]}")
    with wave.open(str(work / "case.wav")) as f:
        if (f.getframerate(), f.getnchannels(), f.getsampwidth()) != (48000, 2, 2):
            raise SystemExit("unexpected recording format")
        a = array.array("h", f.readframes(f.getnframes()))
    if sys.byteorder == "big":
        a.byteswap()
    return a[0::2], a[1::2]


def save(stem, text, samples):
    """Write the pair of fixture files."""
    # Both files are written in full before either replaces the old pair.
    for suffix, data in ((".vec", ("\n".join(text) + "\n").encode()), (".bin", samples.tobytes())):
        stem.with_name(stem.name + suffix + ".new").write_bytes(data)
    for suffix in (".vec", ".bin"):
        stem.with_name(stem.name + suffix + ".new").replace(stem.with_name(stem.name + suffix))


def main():
    if len(sys.argv) != 3:
        raise SystemExit("usage: fm_vectors.py WORKDIR OUTPUT_STEM")
    work, stem = Path(sys.argv[1]).resolve(), Path(sys.argv[2]).resolve()
    work.mkdir(parents=True, exist_ok=True)
    # The key-on sample's position in the recording: an instant attack's first
    # audible sample is the one after it.
    left, _ = record(work, note()[0], 40)
    first = next(i for i, x in enumerate(left) if abs(x) > 3)
    # The recording rises over about four samples, so the flat part is centred
    # seven samples after the first movement.
    start = first + 7 - SPAN
    text, samples = [], array.array("h")
    for name, (events, length, side) in cases().items():
        chans = record(work, events, KEY + length + 2)
        wav = chans[0 if side == "L" else 1]
        picked = [wav[start + SPAN * i] for i in range(length * BLOCK)]
        flat = all(wav[start + SPAN * i + d] == picked[i] for i in range(0, len(picked), 7) for d in (-2, 2))
        if not flat:
            bad = next((i, d) for i in range(0, len(picked), 7) for d in (-2, 2) if wav[start + SPAN * i + d] != picked[i])
            at = start + SPAN * bad[0]
            raise SystemExit(f"{name}: sample {bad[0]} is not a flat step: {list(wav[at - 8 : at + 9])}")
        text.append(f"case {name} {length * BLOCK} {side}")
        for t in sorted(events):
            text.extend(f"w {t * BLOCK} {'AB'[p]} {r:02X} {v:02X}" for p, r, v in events[t])
        samples.extend(picked)
        print(f"{name}: peak {max(map(abs, picked))}", flush=True)
    if sys.byteorder == "big":
        samples.byteswap()
    save(stem, text, samples)


if __name__ == "__main__":
    main()
