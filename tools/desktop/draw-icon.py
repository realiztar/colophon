#!/usr/bin/env python3
"""Draws the Colophon icon (the shapes of assets/icon/colophon.svg) with
Pillow: the PNGs and the Windows .ico beside it, and a preview.

Usage: tools/desktop/draw-icon.py assets/icon PREVIEW.png
"""
import sys
from PIL import Image, ImageDraw

out = sys.argv[1]
S = 1024
k = S / 256
BLUE, PAGE, FOLD, RIBBON = (44, 74, 120), (244, 238, 223), (207, 195, 166), (229, 83, 58)

def p(*xy):
    return [v * k for v in xy]

im = Image.new("RGBA", (S, S), (0, 0, 0, 0))
d = ImageDraw.Draw(im)
d.rounded_rectangle(p(0, 0, 256, 256), radius=56 * k, fill=BLUE)
# The page, its top right corner cut where it turns.
d.rounded_rectangle(p(64, 44, 194, 212), radius=12 * k, fill=PAGE)
d.polygon(p(158, 44, 194, 44, 194, 80), fill=BLUE)
d.polygon(p(158, 44, 158, 80, 194, 80), fill=FOLD)
# The ribbon, out of the top of the book.
d.polygon(p(96, 32, 124, 32, 124, 156, 110, 142, 96, 156), fill=RIBBON)

sizes = [16, 24, 32, 48, 64, 128, 256]
imgs = {s: im.resize((s, s), Image.LANCZOS) for s in sizes + [512]}
imgs[512].save(f"{out}/colophon-512.png")
imgs[256].save(f"{out}/colophon-256.png")
imgs[256].save(f"{out}/colophon.ico", sizes=[(s, s) for s in sizes])

W = sum(sizes) + 512 + 10 * 9
prev = Image.new("RGBA", (W, 1080), (250, 250, 250, 255))
dark = Image.new("RGBA", (W, 540), (32, 32, 36, 255))
prev.paste(dark, (0, 540))
x = 10
for s in sizes + [512]:
    prev.alpha_composite(imgs[s], (x, 10))
    prev.alpha_composite(imgs[s], (x, 550))
    x += s + 10
prev.convert("RGB").save(sys.argv[2])
