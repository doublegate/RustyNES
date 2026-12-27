// SPDX-FileCopyrightText: 2026 DoubleGate
// SPDX-License-Identifier: GPL-3.0-or-later
//
// The arithmetic of run.mjs, apart so that a test can reach it
// (scripts/perf/test_web_perf_tools.py).

export const median = (a) => {
  const s = [...a].sort((x, y) => x - y);
  const h = s.length >> 1;
  return s.length % 2 ? s[h] : (s[h - 1] + s[h]) / 2;
};

// How much longer `b` took than `a`: the median of the rounds' own ratios. An
// instance runs on through the ROM, so round 3 draws other scenes than round 1,
// but in one round every module draws the same ones. The ratio of the two
// medians could set one module's cheap scene against another's dear one.
export const pairedRatio = (a, b) => median(b.map((t, r) => t / a[r]));

// A 64-bit hash as 16 digits.
export const hex = (h) => BigInt.asUintN(64, h).toString(16).padStart(16, '0');
