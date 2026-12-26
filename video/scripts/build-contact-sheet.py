#!/usr/bin/env python3
"""Assemble all PNGs in video/qa-frames/qa_*.png into a clean labeled contact-sheet.png."""
import glob
import os
import re
from PIL import Image, ImageDraw

ROOT = os.path.abspath(os.path.join(os.path.dirname(__file__), "..", "qa-frames"))
files = sorted(glob.glob(os.path.join(ROOT, "qa_*.png")))
assert files, f"No qa_*.png files found in {ROOT}"

cols = 4
rows = (len(files) + cols - 1) // cols
tw, th, pad = 480, 270, 10
sheet = Image.new("RGB", (cols * (tw + pad) + pad, rows * (th + pad) + pad), (16, 17, 22))
draw = ImageDraw.Draw(sheet)

for idx, path in enumerate(files):
    im = Image.open(path).convert("RGB").resize((tw, th), Image.Resampling.LANCZOS)
    r, c = divmod(idx, cols)
    x = pad + c * (tw + pad)
    y = pad + r * (th + pad)
    sheet.paste(im, (x, y))
    base = os.path.basename(path)
    m = re.match(r"qa_\d+_f(\d+)_(.*)\.png", base)
    label = f"f{m.group(1)} | {m.group(2)}" if m else base
    draw.rectangle([x + 6, y + 6, x + 280, y + 28], fill=(0, 0, 0))
    draw.text((x + 12, y + 11), label, fill=(255, 255, 255))

out = os.path.join(ROOT, "contact-sheet.png")
sheet.save(out, optimize=True)
print(f"Saved {out} ({sheet.size[0]}x{sheet.size[1]}, {len(files)} frames)")
