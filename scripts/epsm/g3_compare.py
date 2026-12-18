#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 DoubleGate
# SPDX-License-Identifier: GPL-3.0-or-later
"""Gate G3 of the v3.7.5 plan: RustyNES's EPSM notes against MesenCE's.

    python3 scripts/epsm/g3_compare.py RUSTYNES.f32 MESENCE.raw [MESENCE.raw ...] \\
        [--manifest tests/roms/epsm/epsm_notes.json] [--json OUT.json]

Both recordings are of ``tests/roms/epsm/epsm_notes.nes``:

* ``RUSTYNES.f32``: mono 32-bit float samples at 48 kHz, as ``Nes::drain_audio``
  gives them;
* ``MESENCE.raw``: MesenCE's SDL disk-audio output, stereo signed 16-bit at
  48 kHz, reduced to mono by the mean of the two sides, as RustyNES mixes the
  board (plan D6).

MesenCE is a black box here: only its output is read (MD-4). The two use
different synthesis, so nothing is compared sample for sample. Each note of the
manifest is found in each recording, aligned at its own measured onset, and
measured:

* **onset**: the note's onset relative to its own marker (a short FM blip a
  few frames before it), in each recording; the difference in milliseconds. A
  real-time recording can gain or lose frames anywhere, so nothing is measured
  across a whole recording;
* **envelope**: RMS over 5 ms windows. Where both envelopes vary, their
  correlation; where both are flat (coefficient of variation below 0.05), the
  ratio of their mean levels; where one is flat, the RMS error of the two
  envelopes each normalised to its mean, so decay on one side only shows;
* **level**: the ratio of the notes' RMS, in dB (the two emulators set the
  board's level differently; reported, not gated);
* **pitch** (tonal notes): the median over the note of the strongest spectral
  peak, refined by parabolic interpolation, in cents between the two and
  against the manifest's documented fundamental;
* **centroid** (non-tonal notes): the ratio of the spectral centroids.

**Several MesenCE recordings.** MesenCE is recorded in real time, and its
recording gains or loses a few frames at random, more often the longer it runs;
a note it hits is lost for that recording. So it is recorded several times.
Per note, the recordings are compared with each other, never with RustyNES: two
hold the same note when its onset agrees within 0.2 ms and its envelope all
through. The figures are medians over the largest group in which every pair
matches, whose size is printed with each note; of several groups of that size
the worst judged counts. ``--gate`` needs a group of at least two.

It prints the distribution of every metric and the harness's own sensitivity
(MesenCE's recording against copies of itself delayed by known times and
resampled by known pitch shifts). With ``--gate`` it also judges every note
against ``LIMITS``, which the maintainer set from the first measurement
(plan, G3), and exits 1 if any note fails.
"""

import argparse
import json
import sys
from pathlib import Path

import numpy as np
from scipy.signal import lfilter

FS = 48_000
NTSC_FRAME_HZ = 60.0988
FRAME = FS / NTSC_FRAME_HZ
WINDOW = FS // 200  # 5 ms
HERE = Path(__file__).resolve().parent


def load_rustynes(path):
    return np.fromfile(path, "<f4").astype(np.float64)


def load_mesence(path):
    raw = np.fromfile(path, "<i2").astype(np.float64) / 32768.0
    # A recording cut mid-frame ends on one channel's sample.
    raw = raw[: len(raw) // 2 * 2]
    return raw.reshape(-1, 2).mean(axis=1)


def highpass(x):
    """A 10 Hz DC blocker, as RustyNES uses on the board's output (D6): it
    removes a held level without touching a bass drum."""
    r = np.exp(-2 * np.pi * 10 / FS)
    return lfilter([1.0, -1.0], [1.0, -r], x)


def envelope(x):
    n = len(x) // WINDOW
    return np.sqrt(np.mean(x[: n * WINDOW].reshape(n, WINDOW) ** 2, axis=1))


SUSTAIN_MS = 20


def first_sound(x, start, stop, floor):
    """The first sample in ``[start, stop)`` where the 1 ms RMS passes ``floor``
    and stays above it, in every millisecond, for ``SUSTAIN_MS``. A shorter
    burst is not a note: MesenCE emits a few just before an SSG tone starts."""
    seg = x[start:stop] ** 2
    ms = FS // 1000
    if len(seg) < (SUSTAIN_MS + 5) * ms:
        return None
    rms = np.sqrt(np.convolve(seg, np.ones(ms) / ms, mode="valid"))
    # Held is judged on a 5 ms RMS: a 1 ms one dips between the cycles of a
    # low note (a bass drum's last 10-16 ms), so a real note could fail it.
    # Both windows start at their sample, so neither moves the onset.
    wide = np.convolve(seg, np.ones(5 * ms) / (5 * ms), mode="valid")
    loud = np.sqrt(wide) > floor
    steps = [loud[k * ms : len(loud) - (SUSTAIN_MS - k) * ms] for k in range(SUSTAIN_MS + 1)]
    held = np.logical_and.reduce(steps) if len(steps[-1]) else np.array([], bool)
    # The onset is still the first 1 ms window above the floor that starts a
    # held stretch.
    held &= rms[: len(held)] > floor
    first = np.nonzero(held)[0]
    return None if len(first) == 0 else start + int(first[0])


def find_marker(x, start, stop, floor, manifest):
    """The first burst in ``[start, stop)`` as long as a marker: sound that
    lasts between 2.5 and 3.6 frames for a 3-frame marker. Found by its shape,
    not its place, because a real-time recording can move by several frames."""
    marker_frames = manifest.get("marker_frames", 3)
    seg = x[start:stop] ** 2
    ms = FS // 1000
    if len(seg) < ms:
        return None
    above = np.sqrt(np.convolve(seg, np.ones(ms) / ms, mode="valid")) > floor
    edges = np.diff(above.astype(np.int8), prepend=0, append=0)
    rises, falls = np.nonzero(edges == 1)[0], np.nonzero(edges == -1)[0]
    shortest, longest = (marker_frames - 0.5) * FRAME, (marker_frames + 0.6) * FRAME
    for rise, fall in zip(rises, falls):
        if shortest <= fall - rise <= longest:
            return start + int(rise)
    return None


def find_notes(x, manifest):
    """Each note's ``(marker onset, note onset)`` in samples, ``None`` where
    one is not found.

    The search for each marker starts where the previous marker was found plus
    the frames the manifest puts between them, so a recording that gained or
    lost time (MesenCE's, made in real time) is followed rather than lost.
    """
    notes = manifest["notes"]
    loud = np.sqrt(np.mean(x[int(5 * FRAME) :] ** 2)) if len(x) > int(5 * FRAME) else 0.0
    floor = max(loud * 0.05, 1e-4)
    anchor = first_sound(x, int(5 * FRAME), len(x), floor)
    if anchor is None:
        # An empty or broken recording holds no note; the others still count.
        return [(None, None)] * len(notes)
    anchor_frame = notes[0]["marker_frame"]
    found = []
    for note in notes:
        expected = anchor + (note["marker_frame"] - anchor_frame) * FRAME
        lo, hi = int(expected - 12 * FRAME), int(expected + 12 * FRAME)
        marker = find_marker(x, max(lo, 0), hi, floor, manifest)
        if marker is not None:
            anchor, anchor_frame = marker, note["marker_frame"]
        start = anchor + (note["start_frame"] - anchor_frame) * FRAME
        lo, hi = int(start - 2 * FRAME), int(start + note["frames"] * FRAME / 2)
        seg = x[max(lo, 0) : hi]
        peak = np.max(envelope(seg)) if len(seg) > WINDOW else 0.0
        onset = first_sound(x, max(lo, 0), hi, max(peak * 0.1, floor * 0.2))
        found.append((marker, onset))
    return found


def fundamental(x):
    """Median over the note of the strongest peak, in Hz."""
    size, hop = 8192, 2048
    freqs = []
    window = np.hanning(size)
    for start in range(0, len(x) - size, hop):
        spectrum = np.abs(np.fft.rfft(x[start : start + size] * window))
        spectrum[:4] = 0
        k = int(np.argmax(spectrum))
        if 1 <= k < len(spectrum) - 1:
            a, b, c = np.log(spectrum[k - 1 : k + 2] + 1e-12)
            if a - 2 * b + c != 0:
                k = k + 0.5 * (a - c) / (a - 2 * b + c)
        freqs.append(k * FS / size)
    return float(np.median(freqs)) if freqs else float("nan")


def centroid(x):
    spectrum = np.abs(np.fft.rfft(x * np.hanning(len(x))))
    freqs = np.fft.rfftfreq(len(x), 1 / FS)
    return float(np.sum(freqs * spectrum) / max(np.sum(spectrum), 1e-12))


def cents(a, b):
    # A fundamental of 0 is a note without one; NaN fails the gate.
    return 1200 * np.log2(a / b) if a > 0 and b > 0 else float("nan")


def compare_envelopes(a, b):
    n = min(len(a), len(b))
    a, b = a[:n], b[:n]
    cv = lambda e: np.std(e) / max(np.mean(e), 1e-12)  # noqa: E731
    flat_a, flat_b = cv(a) < 0.05, cv(b) < 0.05
    if flat_a and flat_b:
        return "flat", float(20 * np.log10(max(np.mean(a), 1e-12) / max(np.mean(b), 1e-12)))
    if flat_a or flat_b:
        na, nb = a / max(np.mean(a), 1e-12), b / max(np.mean(b), 1e-12)
        return "nrmse", float(np.sqrt(np.mean((na - nb) ** 2)))
    return "corr", float(np.corrcoef(a, b)[0, 1])


def measure(ours, theirs, manifest):
    notes = manifest["notes"]
    found_a, found_b = find_notes(ours, manifest), find_notes(theirs, manifest)
    rows = []
    for note, (ma, oa), (mb, ob) in zip(notes, found_a, found_b):
        row = {"name": note["name"], "unit": note["unit"], "tonal": note["tonal"]}
        if None in (ma, oa, mb, ob):
            row["missing"] = [
                f"{side} {what}"
                for side, what, o in (("rustynes", "marker", ma), ("rustynes", "note", oa),
                                      ("mesence", "marker", mb), ("mesence", "note", ob))
                if o is None
            ]
            rows.append(row)
            continue
        length = int(note["frames"] * FRAME)
        a, b = ours[oa : oa + length], theirs[ob : ob + length]
        if min(len(a), len(b)) < length:
            row["missing"] = ["the recording ends inside the note"]
            rows.append(row)
            continue
        # Each note from its own marker, in each recording.
        row["onset_ms"] = 1000 * ((oa - ma) - (ob - mb)) / FS
        row["envelope"] = compare_envelopes(envelope(a), envelope(b))
        row["theirs"] = envelope(b)
        row["level_db"] = float(
            20 * np.log10(max(np.sqrt(np.mean(a**2)), 1e-12) / max(np.sqrt(np.mean(b**2)), 1e-12))
        )
        if note["tonal"]:
            fa, fb = fundamental(a), fundamental(b)
            row["f0_hz"] = [fa, fb]
            row["cents"] = float(cents(fa, fb))
            if "f0_hz" in note:
                row["cents_vs_doc"] = [float(cents(fa, note["f0_hz"])), float(cents(fb, note["f0_hz"]))]
        else:
            row["centroid_ratio"] = centroid(a) / max(centroid(b), 1e-12)
        rows.append(row)
    return rows


def sensitivity(theirs, manifest):
    """MesenCE against copies of itself with every note delayed against its
    marker, and resampled, by known amounts: what the harness reports for a
    difference that is known."""
    out = {}
    found = find_notes(theirs, manifest)
    for delay_ms in (0.5, 1.0, 2.0):
        shift = int(FS * delay_ms / 1000)
        moved = theirs.copy()
        for note, (_, onset) in zip(manifest["notes"], found):
            if onset is None:
                continue
            lo = max(int(onset - FRAME), 0)
            hi = min(int(onset + note["frames"] * FRAME), len(theirs) - shift)
            moved[lo + shift : hi + shift] = theirs[lo:hi]
            moved[lo : lo + shift] = 0
        rows = measure(moved, theirs, manifest)
        out[f"delay {delay_ms} ms"] = [r.get("onset_ms") for r in rows]
    for shift_cents in (2.0, 5.0, 20.0):
        ratio = 2 ** (shift_cents / 1200)
        idx = np.arange(0, len(theirs) - 1, ratio)
        moved = np.interp(idx, np.arange(len(theirs)), theirs)
        # Resampling shortens time too; only the first note's pitch is read.
        first = {**manifest, "notes": manifest["notes"][:1]}
        out[f"pitch +{shift_cents} cents"] = measure(moved, theirs, first)[0].get("cents")
    return out


def same_note(a, b):
    """Whether two MesenCE recordings hold the same note: the same onset after
    the marker, and the same envelope all through. MesenCE plays a ROM the same
    way every time, so two recordings differ only where one dropped or repeated
    a frame. RustyNES's sound has no part in this."""
    if abs(a["onset_ms"] - b["onset_ms"]) >= 0.2:
        return False
    x, y = a["theirs"], b["theirs"]
    return bool(np.max(np.abs(x - y)) <= 0.05 * max(np.max(x), np.max(y), 1e-12))


def largest_groups(rows):
    """Every largest set of recordings in which each pair holds the same note.
    Matching is not transitive, so one recording's matches need not match each
    other."""
    matches = [{j for j, b in enumerate(rows) if j != i and same_note(a, b)} for i, a in enumerate(rows)]
    groups = []

    def grow(group, candidates, excluded):
        if not candidates and not excluded:
            groups.append(group)
        # Only one of a pivot and its non-matches can be missing from a group.
        pivot = max(candidates | excluded, key=lambda i: len(candidates & matches[i]), default=None)
        for i in sorted(candidates - (matches[pivot] if pivot is not None else set())):
            grow(group | {i}, candidates & matches[i], excluded & matches[i])
            candidates = candidates - {i}
            excluded = excluded | {i}

    grow(frozenset(), set(range(len(rows))), set())
    most = max(len(group) for group in groups)
    return [[rows[i] for i in sorted(group)] for group in groups if len(group) == most]


def common_kinds(group):
    """The envelope measures most recordings of a group were compared by: more
    than one on a tie, and then each is judged."""
    kinds = [r["envelope"][0] for r in group]
    most = max(map(kinds.count, kinds))
    return [kind for kind in sorted(set(kinds)) if kinds.count(kind) == most]


def medians(first, clean, kind, recordings):
    """One note's figures over one group of recordings, with the envelope
    measured as ``kind``."""
    med = lambda f: float(np.median([f(r) for r in clean]))  # noqa: E731
    row = {"name": first["name"], "unit": first["unit"], "tonal": first["tonal"]}
    row["recordings"] = [len(clean), recordings]
    row["onset_ms"] = med(lambda r: r["onset_ms"])
    row["envelope"] = (kind, float(np.median([r["envelope"][1] for r in clean if r["envelope"][0] == kind])))
    row["level_db"] = med(lambda r: r["level_db"])
    if "cents" in clean[0]:
        row["cents"] = med(lambda r: r["cents"])
        row["f0_hz"] = [med(lambda r: r["f0_hz"][0]), med(lambda r: r["f0_hz"][1])]
    if "cents_vs_doc" in clean[0]:
        row["cents_vs_doc"] = [med(lambda r: r["cents_vs_doc"][0]), med(lambda r: r["cents_vs_doc"][1])]
    if "centroid_ratio" in clean[0]:
        row["centroid_ratio"] = med(lambda r: r["centroid_ratio"])
    return row


def consensus(per_run):
    """Per note, its figures over the largest group of recordings that match
    each other. Of several groups of that size, the worst judged counts, so
    neither a tie nor the order of the files can pass a note.

    ``per_run`` holds one ``measure`` result per MesenCE recording.
    """
    out = []
    for i, first in enumerate(per_run[0]):
        rows = [run[i] for run in per_run if "onset_ms" in run[i]]
        if not rows:
            out.append({k: first[k] for k in ("name", "unit", "tonal")} | {"missing": sorted({why for run in per_run for why in run[i].get("missing", [])})})
            continue
        judged = [
            medians(first, group, kind, len(per_run))
            for group in largest_groups(rows)
            for kind in common_kinds(group)
        ]
        out.append(max(judged, key=lambda row: (len(failures(row)), abs(row["onset_ms"]), str(row))))
    return out


# Set by the maintainer from the first measurement (2026-12-18; plan, G3). A
# threshold may be tightened later, never loosened to admit a result.
LIMITS = {
    "onset_ms": 1.5,
    "cents": 1.0,
    "corr": 0.99,
    "flat_db": 0.5,
    "nrmse": 0.1,
    "centroid": (0.75, 1.33),
}


def failures(row):
    """What keeps one note from passing the gate; empty when it passes."""
    if "missing" in row:
        return ["no recording has it: " + ", ".join(row["missing"])]
    out = []
    # One recording alone cannot show whether it dropped a frame in the note.
    if row["recordings"][0] < 2:
        out.append("no two recordings agree")
    # A NaN passes every comparison below, so a metric that could not be
    # measured (a note too short for the pitch window, say) fails by itself.
    measured = {"onset": row["onset_ms"], "envelope": row["envelope"][1]}
    for name, key in (("pitch", "cents"), ("centroid", "centroid_ratio")):
        if key in row:
            measured[name] = row[key]
    out += [f"{name} not measurable" for name, value in measured.items() if not np.isfinite(value)]
    if row["tonal"] != ("cents" in row):
        out.append("pitch not measured" if row["tonal"] else "pitch measured on a noise")
    if abs(row["onset_ms"]) > LIMITS["onset_ms"]:
        out.append(f"onset {row['onset_ms']:.2f} ms")
    kind, value = row["envelope"]
    if kind == "corr" and value < LIMITS["corr"]:
        out.append(f"envelope correlation {value:.3f}")
    # The SSG's level is the documented choice (0.25 of an FM operator), not
    # MesenCE's, so its flat-envelope level is reported and not gated.
    if kind == "flat" and row["unit"] != "ssg" and abs(value) > LIMITS["flat_db"]:
        out.append(f"level {value:.2f} dB")
    if kind == "nrmse" and value > LIMITS["nrmse"]:
        out.append(f"envelope error {value:.3f}")
    if "cents" in row and abs(row["cents"]) > LIMITS["cents"]:
        out.append(f"pitch {row['cents']:.2f} cents")
    low, high = LIMITS["centroid"]
    if "centroid_ratio" in row and not low <= row["centroid_ratio"] <= high:
        out.append(f"centroid {row['centroid_ratio']:.3f}")
    return out


def summarise(rows):
    def stats(values):
        values = [v for v in values if v is not None and np.isfinite(v)]
        if not values:
            return "none"
        return f"n={len(values)} min={min(values):.3f} median={np.median(values):.3f} max={max(values):.3f}"

    print("per metric:")
    print("  onset ms          ", stats([abs(r["onset_ms"]) for r in rows if "onset_ms" in r]))
    print("  envelope corr     ", stats([r["envelope"][1] for r in rows if r.get("envelope", ("",))[0] == "corr"]))
    print("  envelope flat dB  ", stats([r["envelope"][1] for r in rows if r.get("envelope", ("",))[0] == "flat"]))
    print("  envelope nrmse    ", stats([r["envelope"][1] for r in rows if r.get("envelope", ("",))[0] == "nrmse"]))
    print("  tonal |cents|     ", stats([abs(r["cents"]) for r in rows if "cents" in r]))
    print("  centroid ratio    ", stats([r["centroid_ratio"] for r in rows if "centroid_ratio" in r]))
    print("  level dB          ", stats([r["level_db"] for r in rows if "level_db" in r]))


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    parser.add_argument("rustynes", type=Path)
    parser.add_argument("mesence", type=Path, nargs="+")
    parser.add_argument(
        "--manifest", type=Path, default=HERE.parent.parent / "tests/roms/epsm/epsm_notes.json"
    )
    parser.add_argument("--json", type=Path, help="write every number here too")
    parser.add_argument(
        "--gate", action="store_true", help="judge every note against LIMITS; exit 1 if any fails"
    )
    args = parser.parse_args()
    manifest = json.loads(args.manifest.read_text(encoding="utf-8"))
    ours = highpass(load_rustynes(args.rustynes))
    recordings = [highpass(load_mesence(path)) for path in args.mesence]
    per_run = [measure(ours, theirs, manifest) for theirs in recordings]
    rows = consensus(per_run)
    # The harness tests itself on the recording in which it found most notes.
    found = [sum("onset_ms" in row for row in run) for run in per_run]
    theirs = recordings[int(np.argmax(found))]
    print(f"{'note':22} {'agree':>5} {'onset ms':>9} {'envelope':>16} {'level dB':>9} {'cents':>8} {'vs doc (ours, theirs)':>22} {'centroid':>9}")
    for r in rows:
        if "missing" in r:
            print(f"{r['name']:22} missing {r['missing']}")
            continue
        kind, value = r["envelope"]
        doc = r.get("cents_vs_doc")
        print(
            f"{r['name']:22} {r['recordings'][0]:>2}/{r['recordings'][1]:<2} {r['onset_ms']:9.2f} {kind + ' ' + format(value, '.3f'):>16} {r['level_db']:9.2f} "
            f"{r.get('cents', float('nan')):8.2f} "
            f"{(format(doc[0], '.2f') + ', ' + format(doc[1], '.2f')) if doc else '':>22} "
            f"{r.get('centroid_ratio', float('nan')):9.3f}"
        )
    summarise(rows)
    sens = sensitivity(theirs, manifest) if max(found) else {}
    if args.json:
        args.json.write_text(json.dumps({"notes": rows, "sensitivity": sens}, indent=1) + "\n", encoding="utf-8")
    if args.gate:
        failed = [(r["name"], failures(r)) for r in rows if failures(r)]
        for name, why in failed:
            print(f"FAIL {name}: {'; '.join(why)}")
        print(f"G3: {len(rows) - len(failed)} of {len(rows)} notes pass")
        if failed:
            return 1
    print("harness sensitivity (MesenCE against shifted copies of itself):")
    for key, value in sens.items():
        if isinstance(value, list):
            shown = [round(v, 3) for v in value if v is not None]
            median = f"{np.median(shown):.3f}" if shown else "none"
            print(f"  {key}: onset ms median {median} (n={len(shown)})")
        else:
            print(f"  {key}: reads " + ("none" if value is None else f"{value:.2f} cents"))
    return 0


if __name__ == "__main__":
    sys.exit(main())
