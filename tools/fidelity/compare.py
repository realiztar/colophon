#!/usr/bin/env python3
"""Puts Blitz's and Chromium's renders of each section side by side.

    python3 tools/fidelity/compare.py OUT_DIR

Reads OUT_DIR/{blitz,chromium}.{png,json} (from the fidelity example and
chromium.cjs) and writes OUT_DIR/sections/<id>.png (Blitz left, Chromium
right), contact sheets OUT_DIR/sheet-N.png, and OUT_DIR/scores.txt: per
section, the height difference and the share of pixels that differ clearly,
to point at the sections worth looking at first.
"""

import json
import os
import sys

from PIL import Image, ImageChops, ImageDraw

SCALE = 2  # Device pixels per CSS pixel in both renders.
GAP = 16
LABEL = 28
SHEET_HEIGHT = 2600


def crop(image: Image.Image, top: float, height: float) -> Image.Image:
    return image.crop((0, round(top * SCALE), image.width, round((top + height) * SCALE)))


def difference(a: Image.Image, b: Image.Image) -> float:
    """Share of pixels whose gray levels differ by more than a third."""
    height = min(a.height, b.height)
    if height == 0:
        return 1.0
    diff = ImageChops.difference(a.crop((0, 0, a.width, height)).convert("L"),
                                 b.crop((0, 0, b.width, height)).convert("L"))
    histogram = diff.histogram()
    return sum(histogram[85:]) / (a.width * height)


def main() -> None:
    out = sys.argv[1] if len(sys.argv) > 1 else "out/fidelity"
    blitz = Image.open(os.path.join(out, "blitz.png")).convert("RGB")
    chromium = Image.open(os.path.join(out, "chromium.png")).convert("RGB")
    rects_b = {s["id"]: s for s in json.load(open(os.path.join(out, "blitz.json")))}
    rects_c = {s["id"]: s for s in json.load(open(os.path.join(out, "chromium.json")))}
    os.makedirs(os.path.join(out, "sections"), exist_ok=True)

    panels = []
    scores = []
    for sid, rb in rects_b.items():
        rc = rects_c.get(sid)
        if rc is None:
            continue
        a = crop(blitz, rb["top"], rb["height"])
        b = crop(chromium, rc["top"], rc["height"])
        width = a.width + GAP + b.width
        panel = Image.new("RGB", (width, LABEL + max(a.height, b.height)), "#777")
        panel.paste(a, (0, LABEL))
        panel.paste(b, (a.width + GAP, LABEL))
        draw = ImageDraw.Draw(panel)
        score = difference(a, b)
        delta = rb["height"] - rc["height"]
        draw.text((6, 6), f"{sid}  Blitz", fill="#fff")
        draw.text((a.width + GAP + 6, 6), f"Chromium   Δh {delta:+.1f}px  diff {score:.1%}", fill="#fff")
        panel.save(os.path.join(out, "sections", f"{sid}.png"))
        panels.append(panel)
        scores.append((sid, delta, score))

    sheets = []
    current: list[Image.Image] = []
    for panel in panels:
        if current and sum(p.height for p in current) + panel.height > SHEET_HEIGHT:
            sheets.append(current)
            current = []
        current.append(panel)
    if current:
        sheets.append(current)
    for n, group in enumerate(sheets, 1):
        sheet = Image.new("RGB", (max(p.width for p in group), sum(p.height for p in group)), "#777")
        y = 0
        for panel in group:
            sheet.paste(panel, (0, y))
            y += panel.height
        sheet.save(os.path.join(out, f"sheet-{n}.png"))

    with open(os.path.join(out, "scores.txt"), "w") as f:
        for sid, delta, score in sorted(scores, key=lambda s: -s[2]):
            f.write(f"{sid}\tΔh {delta:+6.1f}px\tdiff {score:6.1%}\n")
    print(f"{len(panels)} sections, {len(sheets)} sheets → {out}")


if __name__ == "__main__":
    main()
