# SPDX-License-Identifier: GPL-3.0-or-later
"""What became of a save, for both hosts of old_files.py. The Rust driver has the same rules."""


def pattern(length: int) -> bytes:
    """Bytes that no fill makes, another at each place."""
    return bytes((((at * 0x9E3779B1) & 0xFFFFFFFF) >> 24) ^ 0x5A for at in range(length))


def same(old: bytes, now: bytes) -> str:
    """`same`, or which part of the old bytes is there, or `DIFFERENT`."""
    bank = 0x2000
    if old == now:
        return "same"
    if len(old) == bank and len(now) == 0x400:
        return {old[0x1000:0x1400]: "its KiB at $7000", old[:0x400]: "its KiB at $6000"}.get(
            now, "DIFFERENT KiB"
        )
    if len(old) == 2 * len(now) and now in (old[len(now) :], old[: len(now)]):
        return "second half" if old.endswith(now) else "first half"
    if len(now) == 2 * bank and not any(now[:bank]):
        # Two RAM chips, of which the frontend is shown zeros and the one that is saved.
        kept = now[bank:]
        if kept == old[bank:] or kept == old:
            return "second half" if len(old) > bank else "same, as the second half"
        if kept == old[:bank]:
            return "first half"
    if old and len(now) > len(old) and now.startswith(old):
        if now == old * (len(now) // len(old)):
            return f"same, in each of {len(now) // len(old)} banks"
        return f"same, and {len(now) - len(old)} more"
    if not old:
        return f"none then, {len(now)} now"
    return f"DIFFERENT, {len(old)} bytes and {len(now)}"
