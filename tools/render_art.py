#!/usr/bin/env python3
"""Render the PNGs the game loads from the SVG art: the three card backs and
the market mat.

Needs ImageMagick (`magick`). Run again after changing an SVG:
    python3 tools/render_art.py
"""
import random
import subprocess
import sys
import tempfile
from pathlib import Path

sys.dont_write_bytecode = True
import generate_assets as g

# Same shape as a card (158 x 232), so the emblem is not stretched.
W, H = 316, 464
CREAM = "#e8dfc0"
KINDS = {"action_cards": "#3b5a40", "unit_cards": "#6a3b3b", "building_cards": "#3b4a7a"}


def market_mat() -> None:
    """`MarketBackground.svg` on felt green. Card slots are placed from the SVG's
    coordinates in `crates/client/src/stations.rs`; keep the two in step."""
    out = g.ROOT / "market_background.png"
    subprocess.run([
        "magick", "-background", "none", str(g.ROOT / "MarketBackground.svg"),
        "-resize", "2048x", "-background", "#4a5a46", "-flatten", "-strip", f"PNG32:{out}",
    ], check=True)
    print(f"MarketBackground.svg -> {out.name}")


def main() -> None:
    market_mat()
    g.FORCE = True
    for folder, colour in KINDS.items():
        svgs = sorted((g.ROOT / folder).glob("*.svg"))
        if not svgs:
            print(f"{folder}: no SVG, keeping the current back")
            continue
        base = g.hexrgb(colour)
        canvas = g.Canvas(W, H)
        canvas.gradient(base, base)
        canvas.lowpoly(base, random.Random(folder), cell=34, jitter=0.1)
        with tempfile.TemporaryDirectory() as tmp:
            background = Path(tmp) / "background.png"
            canvas.save(background)
            out = g.ROOT / folder / "reverse_art.png"
            subprocess.run([
                "magick", str(background),
                # Cream frame just inside the card edge.
                "-fill", "none", "-stroke", CREAM, "-strokewidth", "4",
                "-draw", f"roundrectangle 16,16 {W - 17},{H - 17} 16,16",
                # The emblem, whatever its own colours, in cream.
                "(", "-background", "none", "-density", "600", str(svgs[0]),
                "-resize", "200x200", "-channel", "RGB", "-fill", CREAM, "-colorize", "100", "+channel", ")",
                "-gravity", "center", "-composite", "-strip", str(out),
            ], check=True)
            print(f"{folder}: {svgs[0].name} -> {out.name}")


if __name__ == "__main__":
    main()
