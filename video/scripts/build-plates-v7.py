#!/usr/bin/env python3
"""
Generate clean derived plates for Locus v7:
  1. public/plates/v7/P10-clean.png  — P10 with the amber quote highlights divided out
     cleanly (61-column median preserves tall ascenders like the "l" in "clinic").
  2. public/plates/v7/page1-base.png — P01 Page 1 (692, 140, 1280x1656) with bottom pill
     replaced by pure white paper so B2/B3/B4 share an identical crisp page base.
"""
from pathlib import Path
import numpy as np
from PIL import Image

ROOT = Path(__file__).resolve().parent.parent
PLATES = ROOT / "public" / "plates"
OUT = PLATES / "v7"
OUT.mkdir(parents=True, exist_ok=True)


def remove_highlight(arr: np.ndarray, x0: int, y0: int, x1: int, y1: int) -> None:
    r = arr[y0:y1, x0:x1].astype(float)
    column = np.percentile(r[8:-8], 90, axis=0)
    padded = np.pad(column, ((30, 30), (0, 0)), mode="edge")
    fill = np.stack([np.median(padded[i : i + 61], axis=0) for i in range(len(column))])
    gray = np.clip((r / np.maximum(fill, 1.0)).min(axis=2) * 255.0, 0.0, 255.0)
    arr[y0:y1, x0:x1] = gray[..., None].astype(np.uint8)


def main() -> None:
    # 1. P10-clean.png (remove amber highlight on lines 1 & 2)
    p10 = np.array(Image.open(PLATES / "P10-quote-p2.png").convert("RGB"))
    remove_highlight(p10, 868, 376, 1894, 419)
    remove_highlight(p10, 678, 434, 776, 470)
    Image.fromarray(p10).save(OUT / "P10-clean.png", optimize=True)
    print(f"Wrote {OUT / 'P10-clean.png'} {p10.shape}")

    # 2. page1-base.png (1280x1656 pure page crop from P01 with bottom pill painted white)
    p01 = Image.open(PLATES / "P01-lindholm-before.png").convert("RGB")
    page = Image.new("RGB", (1280, 1656), (255, 255, 255))
    top_slice = p01.crop((692, 140, 692 + 1280, 140 + 1260))
    page.paste(top_slice, (0, 0))
    page.save(OUT / "page1-base.png", optimize=True)
    print(f"Wrote {OUT / 'page1-base.png'} {page.size}")


if __name__ == "__main__":
    main()
