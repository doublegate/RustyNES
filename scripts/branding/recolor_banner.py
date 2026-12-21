#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""Make the banner's near-black background transparent (or a solid grey), leaving the logo alone.

Background = near-black pixels connected to the image border, plus enclosed near-black
regions inside the lettering (counters of R, e, S, a, ...). Enclosed near-black regions inside
the cartridge icon are part of the logo and are left exactly as they are. Glow edges next to
the background are blended by how close each pixel is to the background colour, so no dark
ring is left around them; a glow pixel is blended only when it is nearer the filled background
than any kept cartridge interior, so nothing inside the cartridge's outline is touched.

usage: recolor_banner.py <in.png> <out.png> <mask.png> <#rrggbb | card:#rrggbb | transparent>

card:#rrggbb: the solid-colour version with rounded corners (radius CARD_RADIUS px, the
corners transparent), for a light page where a transparent banner's glow reads as haze.

transparent: the background gets alpha 0. Each glow-edge pixel gets the colour-to-alpha value
(the smallest alpha that does not clip), floored at the glow ramp so alpha reaches 1 smoothly
at the glow's outer edge; its colour is solved so that, composited over the original
background, it gives the original pixel back. The banner then sits on any dark page without
a box.

The input is the ORIGINAL near-black banner, not this script's output (the background colour is
read from the image's edge). The committed banner was made with
  git show 83992c09:assets/RustyNES_Icon_Pack/branding/rustynes-banner-1500x500.png > in.png
  python3 scripts/branding/recolor_banner.py in.png out.png mask.png transparent
and its light-mode twin (rustynes-banner-1500x500-light.png) with
  python3 scripts/branding/recolor_banner.py in.png out.png mask.png 'card:#212830'
(Pillow 13.0.0, NumPy 2.5.5, SciPy 1.18.1; PNG bytes depend on the Pillow/zlib build, the
pixels do not). Verified on 2026-12-21: the 587,135 background pixels get alpha 0; 10,033
glow-edge pixels are partly transparent and recomposite over the original background to
within 0.54 of a level (rounding); 152,832 pixels stay opaque, and none of them changed
colour, the cartridge's enclosed dark areas included.
"""

import re
import sys

import numpy as np
from PIL import Image
from scipy import ndimage

if len(sys.argv) != 5:
    sys.exit(__doc__)
src, out, mask_out, hexcol = sys.argv[1:5]
transparent = hexcol == "transparent"
card = hexcol.startswith("card:")
if card:
    hexcol = hexcol[len("card:") :]
    if not re.fullmatch(r"#[0-9A-Fa-f]{6}", hexcol):
        sys.exit(f"card colour must be #rrggbb, got {hexcol!r}")
CARD_RADIUS = 36
if not transparent and not re.fullmatch(r"#[0-9A-Fa-f]{6}", hexcol):
    sys.exit(f"colour must be #rrggbb or transparent, got {hexcol!r}")
target = (
    np.zeros(3)
    if transparent
    else np.array([int(hexcol[i : i + 2], 16) for i in (1, 3, 5)], dtype=np.float64)
)

with Image.open(src) as im_src:
    if im_src.mode in ("RGBA", "LA", "PA") and im_src.getextrema()[-1][0] < 255:
        sys.exit(
            "input has transparency: pass the ORIGINAL opaque banner, not this script's output"
        )
    img = np.asarray(im_src.convert("RGB")).astype(np.float64)
h, w, _ = img.shape

# The background's own colour: the median of the outer 10-pixel frame.
frame = np.concatenate(
    [
        img[:10].reshape(-1, 3),
        img[-10:].reshape(-1, 3),
        img[:, :10].reshape(-1, 3),
        img[:, -10:].reshape(-1, 3),
    ]
)
bg = np.median(frame, axis=0)

dist = np.abs(img - bg).max(axis=2)  # Chebyshev distance from the background colour
CORE = 14  # "is background" tolerance
EDGE = 70  # beyond this a pixel is logo, never touched

dark = dist <= CORE
labels, n = ndimage.label(dark, structure=np.ones((3, 3)))
border_ids = set(
    np.unique(np.concatenate([labels[0], labels[-1], labels[:, 0], labels[:, -1]]))
) - {0}

# The cartridge icon's box. The x range is a TYPED window (120-420 px, this banner's icon and its
# circuit traces): logo columns inside it bound the box, and since traces reach both window
# edges the box is the window itself here. The y range is found from the image: the rows with
# logo pixels inside that x range. Another banner layout needs a new window.
col_has_logo = (~dark).sum(axis=0) > 3
xs = np.where(col_has_logo[: w // 2])[0]
cart_x0, cart_x1 = 120, 420  # icon search window
icon_cols = [x for x in xs if cart_x0 <= x <= cart_x1]
icon_x0, icon_x1 = min(icon_cols), max(icon_cols)
rows = np.where((~dark)[:, icon_x0 : icon_x1 + 1].sum(axis=1) > 3)[0]
icon_y0, icon_y1 = rows.min(), rows.max()

objects = ndimage.find_objects(labels)
fill = np.zeros((h, w), dtype=bool)
kept = np.zeros((h, w), dtype=bool)  # the cartridge's enclosed dark regions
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
        kept_enclosed += 1  # part of the cartridge: never touched
        kept[sl] |= comp
        continue
    fill[sl] |= comp  # a counter inside the lettering

# Distance rule: blend a glow pixel only when it is nearer the filled background than any kept
# icon interior (a pixel inside the cartridge is nearer its interior; the glow outside the
# outline is nearer the background), and at most 8 px from the background.
d_fill = ndimage.distance_transform_edt(~fill)
d_kept = ndimage.distance_transform_edt(~kept) if kept.any() else np.full((h, w), np.inf)
soft = (dist < EDGE) & ~fill & ~kept & (d_fill <= 8) & (d_fill < d_kept)
weight = np.zeros((h, w))
weight[fill] = 1.0
weight[soft] = np.clip((EDGE - dist[soft]) / (EDGE - CORE), 0.0, 1.0)

if transparent:
    # Colour-to-alpha on the glow: each edge pixel gets the SMALLEST alpha that reproduces it
    # over the original background, original = a*colour + (1-a)*bg with colour in 0..255, so
    # nothing clips and compositing over bg gives the original pixel back. Background a = 0.
    room = np.where(img >= bg, 255.0 - bg, bg)  # how far each channel can move from bg
    need = np.abs(img - bg) / np.where(room > 0, room, 1.0)
    # Never below the glow ramp (1 - weight), which reaches 1 at EDGE: without this floor a glow
    # pixel just inside EDGE had a low alpha next to an opaque neighbour just outside, a visible
    # step on any page lighter than the original. A larger alpha still solves exactly (no clip).
    alpha = np.clip(np.maximum(need.max(axis=2), 1.0 - weight), 0.0, 1.0)
    alpha[weight == 0] = 1.0  # the logo itself: opaque and unchanged
    alpha[fill] = 0.0
    safe = np.where(alpha > 0, alpha, 1.0)[..., None]
    rgb = bg + (img - bg) / safe
    rgb[alpha == 0] = 0.0
    rgba = np.dstack([np.clip(np.rint(rgb), 0, 255), np.rint(alpha * 255)]).astype(np.uint8)
    Image.fromarray(rgba, "RGBA").save(out, optimize=True)
else:
    # Lift: add (target - bg) scaled by the weight, so a glow keeps its own colour on top.
    outimg = img + weight[..., None] * (target - bg)
    outimg[fill] = target  # the background itself: exactly the target colour
    outimg = np.clip(np.rint(outimg), 0, 255).astype(np.uint8)
    if card:
        from PIL import ImageDraw

        # Drawn at 4x and downsampled, so the corner edge is anti-aliased, not a staircase.
        ss = 4
        big = Image.new("L", (w * ss, h * ss), 0)
        ImageDraw.Draw(big).rounded_rectangle(
            [0, 0, w * ss - 1, h * ss - 1], radius=CARD_RADIUS * ss, fill=255
        )
        corner = big.resize((w, h), Image.Resampling.BOX)  # exact area coverage, no ringing
        rgba = Image.fromarray(outimg).convert("RGBA")
        rgba.putalpha(corner)
        rgba.save(out, optimize=True)
    else:
        Image.fromarray(outimg).save(out, optimize=True)
# The mask: how much each pixel was changed toward the new background (transparent mode:
# 1 - alpha, so it shows exactly what became see-through).
changed = (1.0 - alpha) if transparent else weight
Image.fromarray(np.clip(np.rint(changed * 255), 0, 255).astype(np.uint8)).save(mask_out)

print(f"bg={'#%02x%02x%02x' % tuple(int(v) for v in bg)} target={hexcol}")
print(
    f"icon box x {icon_x0}-{icon_x1}, y {icon_y0}-{icon_y1}; enclosed regions kept in icon: {kept_enclosed}"
)
print(f"filled {int(fill.sum())} px ({fill.mean():.1%}), edge-blended {int(soft.sum())} px")
