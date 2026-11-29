#!/usr/bin/env python3
"""Capture screenshots from the headless host compositor (grim) with optional coordinate grid."""

from __future__ import annotations

import argparse
import os
import subprocess
import sys
from pathlib import Path


def load_env(path: str) -> dict[str, str]:
    env = os.environ.copy()
    p = Path(path)
    if p.exists():
        for line in p.read_text().splitlines():
            line = line.strip()
            if line.startswith("export "):
                line = line[7:]
            if "=" in line:
                k, v = line.split("=", 1)
                env[k] = v.strip().strip('"')
    return env


def add_grid(img_path: Path, step: int = 100) -> None:
    from PIL import Image, ImageDraw

    im = Image.open(img_path).convert("RGBA")
    overlay = Image.new("RGBA", im.size, (0, 0, 0, 0))
    draw = ImageDraw.Draw(overlay)
    w, h = im.size

    line_col = (255, 60, 60, 110)
    bg_col = (0, 0, 0, 175)
    txt_col = (255, 255, 110, 255)

    for x in range(0, w, step):
        draw.line([(x, 0), (x, h)], fill=line_col, width=1)
        label = str(x)
        draw.rectangle([x + 2, 2, x + 2 + len(label) * 7 + 4, 16], fill=bg_col)
        draw.text((x + 4, 3), label, fill=txt_col)

    for y in range(0, h, step):
        draw.line([(0, y), (w, y)], fill=line_col, width=1)
        if y > 0:
            label = str(y)
            draw.rectangle([2, y + 2, 2 + len(label) * 7 + 4, y + 16], fill=bg_col)
            draw.text((4, y + 3), label, fill=txt_col)

    merged = Image.alpha_composite(im, overlay).convert("RGB")
    merged.save(img_path)


def main() -> int:
    ap = argparse.ArgumentParser(description="Capture desktop screenshot via grim.")
    ap.add_argument("output", help="Output PNG path")
    ap.add_argument("--grid", action="store_true", help="Overlay 100px coordinate grid")
    ap.add_argument("--step", type=int, default=100, help="Grid spacing in px (default: 100)")
    args = ap.parse_args()

    env = load_env("/tmp/host.env")
    env["WAYLAND_DISPLAY"] = env.get("HOST_WAYLAND_DISPLAY", env.get("WAYLAND_DISPLAY", ""))
    out = Path(args.output)
    out.parent.mkdir(parents=True, exist_ok=True)

    res = subprocess.run(["grim", "-o", "HEADLESS-1", str(out)], env=env, capture_output=True, text=True)
    if res.returncode != 0:
        sys.stderr.write(f"grim failed: {res.stderr}\n")
        return res.returncode

    if args.grid:
        add_grid(out, step=args.step)

    print(str(out))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
