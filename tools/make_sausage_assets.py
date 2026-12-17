#!/usr/bin/env python3
"""Builds DS Thickener's embedded UI assets from the two Sausage Fattener screenshots.

    python3 tools/make_sausage_assets.py

Outputs (checked in; the crate includes them with include_bytes!):
    crates/ds-sausage/assets/panel.rgb  500x270 0xRRGGBB: the smiling screenshot (whole panel)
    crates/ds-sausage/assets/face.rgba  110x222 RGBA: the angry character, keyed off the yellow,
                                       resized to the smiling character's box and dilated until its
                                       alpha covers the whole smiling silhouette, so at full anger the
                                       smile is hidden.
"""
import pathlib

import numpy as np
from PIL import Image

ROOT = pathlib.Path(__file__).resolve().parent.parent
ASSETS = ROOT / "crates/ds-sausage/assets"
PANEL = (500, 270)
# The angry face's box in panel coordinates (the smiling character's bbox padded 3 px).
TARGET = (67, 17, 177, 239)


def key(a: np.ndarray) -> np.ndarray:
    """Character coverage: 0 on the yellow background, 1 on the character; drops the screenshots'
    black bars and stray edges."""
    yellow = np.minimum(a[:, :, 0], a[:, :, 1]) - a[:, :, 2]
    cover = np.clip((120 - yellow) / 70.0, 0, 1)
    luma = 0.299 * a[:, :, 0] + 0.587 * a[:, :, 1] + 0.114 * a[:, :, 2]
    chroma = a.max(axis=2) - a.min(axis=2)
    return cover * ~((luma < 40) & (chroma < 25))


def largest_bbox(mask: np.ndarray, x0: int, x1: int, y0: int, y1: int) -> tuple[int, int, int, int]:
    from collections import deque
    window = np.zeros_like(mask, bool)
    window[y0:y1, x0:x1] = mask[y0:y1, x0:x1]
    mask = window
    seen = np.zeros_like(mask, bool)
    best = None
    h, w = mask.shape
    for y in range(y0, y1):
        for x in range(x0, x1):
            if mask[y, x] and not seen[y, x]:
                q = deque([(y, x)]); seen[y, x] = True
                n = 0; bxs = bxe = x; bys = bye = y
                while q:
                    cy, cx = q.popleft(); n += 1
                    bxs, bxe, bys, bye = min(bxs, cx), max(bxe, cx), min(bys, cy), max(bye, cy)
                    for dy, dx in ((1, 0), (-1, 0), (0, 1), (0, -1)):
                        ny, nx = cy + dy, cx + dx
                        if 0 <= ny < h and 0 <= nx < w and mask[ny, nx] and not seen[ny, nx]:
                            seen[ny, nx] = True; q.append((ny, nx))
                if best is None or n > best[0]:
                    best = (n, bxs, bys, bxe, bye)
    return best[1:]


def main() -> None:
    smile = np.asarray(Image.open(ASSETS / "ui_smile.jpg").convert("RGB")).astype(np.float64)
    angry = np.asarray(Image.open(ASSETS / "ui_angry.jpg").convert("RGB")).astype(np.float64)
    assert smile.shape[1::-1] == PANEL, smile.shape
    (ASSETS / "panel.rgb").write_bytes(smile.astype(np.uint8).tobytes())

    tx0, ty0, tx1, ty1 = TARGET
    tw, th = tx1 - tx0, ty1 - ty0
    # The smiling character's opaque footprint inside the target (what must be covered at full anger).
    smile_region = smile[ty0:ty1, tx0:tx1]
    smile_mask = key(smile_region) > 0.4
    if not smile_mask.any():
        smile_mask = np.ones((th, tw), bool)  # nothing found: cover the box

    # The angry screenshot's character, away from its black bars and 2-px dark left edge.
    ax0, ay0, ax1, ay1 = largest_bbox(key(angry) > 0.5, 3, 430, 60, 902)
    rgb = np.asarray(Image.fromarray(angry[ay0:ay1, ax0:ax1].astype(np.uint8)).resize(
        (tw, th), Image.BILINEAR)).astype(np.float64)
    alpha = np.asarray(Image.fromarray((key(angry[ay0:ay1, ax0:ax1]) * 255).astype(np.uint8)).resize(
        (tw, th), Image.BILINEAR)).astype(np.float64) / 255.0

    # Dilate the angry alpha until it covers the whole smiling silhouette (colour inherits the angry
    # character's, so no smile leaks through at full anger).
    for _ in range(64):
        if not (smile_mask & (alpha < 0.85)).any():
            break
        known = alpha > 0.6
        acc = np.zeros_like(rgb); cnt = np.zeros((th, tw))
        for dy in (-1, 0, 1):
            for dx in (-1, 0, 1):
                if dx == 0 and dy == 0:
                    continue
                k = np.roll(np.roll(known, dy, 0), dx, 1)
                acc += np.roll(np.roll(rgb, dy, 0), dx, 1) * k[..., None]
                cnt += k
        fill = (~known) & (cnt > 0) & smile_mask
        if not fill.any():
            break
        rgb[fill] = acc[fill] / cnt[fill][:, None]
        alpha[fill] = 1.0
    alpha = np.clip(alpha, 0, 1)
    out = np.dstack([rgb, alpha * 255]).astype(np.uint8)
    (ASSETS / "face.rgba").write_bytes(out.tobytes())
    print(f"smile char box {(tx0, ty0, tx1, ty1)}, angry char box {(ax0, ay0, ax1, ay1)}")
    print(f"panel {PANEL[0]}x{PANEL[1]} RGB, face {tw}x{th} RGBA, covered {(alpha > 0.9).sum()}/{th * tw}")


if __name__ == "__main__":
    main()
