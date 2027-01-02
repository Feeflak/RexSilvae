#!/usr/bin/env python3
"""Render the PNGs the game loads from the SVG art: the three card backs, the
market mat and the background of the hero boards.

Needs ImageMagick (`magick`) and librsvg (`rsvg-convert`). Run again after changing an SVG:
    nix-shell -p librsvg --run 'python3 tools/render_art.py'
"""
import random
import subprocess
import sys
import tempfile
import xml.etree.ElementTree as ET
from pathlib import Path

sys.dont_write_bytecode = True
import generate_assets as g

# Same shape as a card (158 x 232), so the emblem is not stretched.
W, H = 632, 928
CREAM = "#e8dfc0"
SVG = "http://www.w3.org/2000/svg"
KINDS = {"action_cards": "#3b5a40", "hero_cards": "#6a3b3b", "item_cards": "#3b4a7a"}


def market_mat() -> None:
    """`MarketBackground.svg` on felt green. Card slots are placed from the SVG's
    coordinates in `crates/client/src/stations.rs`; keep the two in step."""
    out = g.ROOT / "market_background.png"
    subprocess.run([
        "magick", "-background", "none", str(g.ROOT / "MarketBackground.svg"),
        "-resize", "4096x", "-background", "#4a5a46", "-flatten", "-strip", f"PNG32:{out}",
    ], check=True)
    print(f"MarketBackground.svg -> {out.name}")


def hero_board() -> None:
    """The background texture of `ArmyBoard.svg` in greyscale, as `shade.png`. The
    game tints it with the country colour and draws the rest of the board.

    Uses `rsvg-convert`: ImageMagick's own SVG renderer drops the textures.
    """
    ET.register_namespace("", SVG)
    ET.register_namespace("xlink", "http://www.w3.org/1999/xlink")
    background = ET.parse(g.ROOT / "ArmyBoard.svg")
    for e in list(background.getroot()):
        is_background = e.get("fill") == "#661515" or e.get("fill", "").startswith("url(")
        if not (is_background or e.tag == f"{{{SVG}}}defs"):
            background.getroot().remove(e)
    out = g.ROOT / "army_board"
    out.mkdir(exist_ok=True)
    with tempfile.TemporaryDirectory() as tmp:
        svg, png = Path(tmp) / "shade.svg", Path(tmp) / "shade.png"
        background.write(svg)
        subprocess.run(["rsvg-convert", "-w", "1660", str(svg), "-o", str(png)], check=True)
        # The art's background red (0x66) becomes white, so a tint reads true.
        subprocess.run([
            "magick", str(png),
            "(", "+clone", "-alpha", "extract", ")",
            "(", "-clone", "0", "-channel", "R", "-separate", "+channel", "-evaluate", "multiply", "2.5", ")",
            "-delete", "0", "+swap", "-alpha", "off", "-compose", "copy_opacity", "-composite",
            "-strip", f"PNG32:{out / 'shade.png'}",
        ], check=True)
    print("ArmyBoard.svg -> army_board/shade.png")


def main() -> None:
    market_mat()
    hero_board()
    g.FORCE = True
    for folder, colour in KINDS.items():
        svgs = sorted((g.ROOT / folder).glob("*.svg"))
        if not svgs:
            print(f"{folder}: no SVG, keeping the current back")
            continue
        base = g.hexrgb(colour)
        canvas = g.Canvas(W, H)
        canvas.gradient(base, base)
        canvas.lowpoly(base, random.Random(folder), cell=68, jitter=0.1)
        with tempfile.TemporaryDirectory() as tmp:
            background = Path(tmp) / "background.png"
            canvas.save(background)
            out = g.ROOT / folder / "reverse_art.png"
            subprocess.run([
                "magick", str(background),
                # Cream frame just inside the card edge.
                "-fill", "none", "-stroke", CREAM, "-strokewidth", "8",
                "-draw", f"roundrectangle 32,32 {W - 33},{H - 33} 32,32",
                # The emblem, whatever its own colours, in cream.
                "(", "-background", "none", "-density", "600", str(svgs[0]),
                "-resize", "400x400", "-channel", "RGB", "-fill", CREAM, "-colorize", "100", "+channel", ")",
                "-gravity", "center", "-composite", "-strip", str(out),
            ], check=True)
            print(f"{folder}: {svgs[0].name} -> {out.name}")


if __name__ == "__main__":
    main()
