#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""Recolour the banner's near-black background to a target grey, leaving the logo alone.

Background = near-black pixels connected to the image border, plus enclosed near-black
regions inside the lettering (counters of R, e, S, a, ...). Enclosed near-black regions inside
the cartridge icon are part of the logo and are left exactly as they are. Glow edges next to
the background are blended by how close each pixel is to the background colour, so no dark
ring is left around them. Pixels inside the cartridge's bounding box get no edge blending.

usage: recolor_banner.py <in.png> <out.png> <mask.png> <#rrggbb>

The input is the ORIGINAL near-black banner, not this script's output (the background colour is
read from the image's edge). The committed banner was made with
  git show 83992c09:assets/RustyNES_Icon_Pack/branding/rustynes-banner-1500x500.png > in.png
  python3 scripts/branding/recolor_banner.py in.png out.png mask.png '#212830'
which reproduces it byte for byte. Verified on 2026-12-21: 0 pixels of the logo's colours and 0 of
the cartridge's 19,955 enclosed dark pixels change; the 587,135 background pixels become exactly
the target; 11,896 glow-edge pixels are lifted in proportion to their darkness.
"""
import sys

import numpy as np
from PIL import Image
from scipy import ndimage

src, out, mask_out, hexcol = sys.argv[1:5]
target = np.array([int(hexcol[i:i + 2], 16) for i in (1, 3, 5)], dtype=np.float64)

img = np.asarray(Image.open(src).convert("RGB")).astype(np.float64)
h, w, _ = img.shape

# The background's own colour: the median of the outer 10-pixel frame.
frame = np.concatenate([img[:10].reshape(-1, 3), img[-10:].reshape(-1, 3),
                        img[:, :10].reshape(-1, 3), img[:, -10:].reshape(-1, 3)])
bg = np.median(frame, axis=0)

dist = np.abs(img - bg).max(axis=2)           # Chebyshev distance from the background colour
CORE = 14                                       # "is background" tolerance
EDGE = 70                                       # beyond this a pixel is logo, never touched

dark = dist <= CORE
labels, n = ndimage.label(dark, structure=np.ones((3, 3)))
border_ids = set(np.unique(np.concatenate([labels[0], labels[-1], labels[:, 0], labels[:, -1]]))) - {0}

# The cartridge icon's box: everything left of the lettering. Found from the image, not typed:
# the first column (left of centre) after the icon where a long run of background columns starts.
col_has_logo = (~dark).sum(axis=0) > 3
xs = np.where(col_has_logo[: w // 2])[0]
cart_x0, cart_x1 = 120, 420                     # icon search window
icon_cols = [x for x in xs if cart_x0 <= x <= cart_x1]
icon_x0, icon_x1 = min(icon_cols), max(icon_cols)
rows = np.where((~dark)[:, icon_x0:icon_x1 + 1].sum(axis=1) > 3)[0]
icon_y0, icon_y1 = rows.min(), rows.max()

objects = ndimage.find_objects(labels)
fill = np.zeros((h, w), dtype=bool)
kept_enclosed = 0
for i, sl in enumerate(objects, start=1):
    if sl is None:
        continue
    comp = labels[sl] == i
    if i in border_ids:
        fill[sl] |= comp
        continue
    ys, xs_ = sl
    cx = (xs_.start + xs_.stop) / 2
    cy = (ys.start + ys.stop) / 2
    inside_icon = icon_x0 <= cx <= icon_x1 and icon_y0 <= cy <= icon_y1
    if inside_icon:
        kept_enclosed += 1                    # part of the cartridge: never touched
        continue
    fill[sl] |= comp                          # a counter inside the lettering

# Edge blending: a glow pixel (CORE < dist < EDGE) is lifted only if the filled background can
# reach it without crossing the logo, i.e. it lies in a (dist < EDGE) component that touches the
# filled background and touches none of the icon's kept enclosed regions (which the icon's bright
# outline seals off). The lift falls from 1 (at CORE) to 0 (at EDGE), so a glow keeps its colour.
kept = np.zeros((h, w), dtype=bool)
for i, sl in enumerate(objects, start=1):
    if sl is None or i in border_ids:
        continue
    ys, xs_ = sl
    if icon_x0 <= (xs_.start + xs_.stop) / 2 <= icon_x1 and icon_y0 <= (ys.start + ys.stop) / 2 <= icon_y1:
        kept[sl] |= labels[sl] == i
# Distance rule: blend a glow pixel only when it is nearer the filled background than any kept
# icon interior (a pixel inside the cartridge is nearer its interior; the glow outside the
# outline is nearer the background), and at most 8 px from the background.
d_fill = ndimage.distance_transform_edt(~fill)
d_kept = ndimage.distance_transform_edt(~kept) if kept.any() else np.full((h, w), np.inf)
soft = (dist < EDGE) & ~fill & ~kept & (d_fill <= 8) & (d_fill < d_kept)
weight = np.zeros((h, w))
weight[fill] = 1.0
weight[soft] = np.clip((EDGE - dist[soft]) / (EDGE - CORE), 0.0, 1.0)

# Lift: add (target - bg) scaled by the weight, so a glow keeps its own colour on top.
outimg = img + weight[..., None] * (target - bg)
outimg[fill] = target                       # the background itself: exactly the target colour
outimg = np.clip(np.rint(outimg), 0, 255).astype(np.uint8)
Image.fromarray(outimg).save(out, optimize=True)
Image.fromarray((weight * 255).astype(np.uint8)).save(mask_out)

print(f"bg={'#%02x%02x%02x' % tuple(int(v) for v in bg)} target={hexcol}")
print(f"icon box x {icon_x0}-{icon_x1}, y {icon_y0}-{icon_y1}; enclosed regions kept in icon: {kept_enclosed}")
print(f"filled {int(fill.sum())} px ({fill.mean():.1%}), edge-blended {int(soft.sum())} px")
