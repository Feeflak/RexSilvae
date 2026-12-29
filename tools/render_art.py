#!/usr/bin/env python3
"""Render the PNGs the game loads from the SVG art: the three card backs, the
market mat and the army board.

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


def army_board() -> None:
    """Split `ArmyBoard.svg` into the two layers the game composes per army:
    `shade.png`, the background texture in greyscale (tinted with the country
    colour), and `overlay.png`, the line art. The sample army number and supply
    figures are left out; the game writes the real ones. Card slots are placed
    from the SVG's coordinates in `crates/client/src/stations.rs`.

    Uses `rsvg-convert`: ImageMagick's own SVG renderer drops the textures.
    """
    ET.register_namespace("", SVG)
    ET.register_namespace("xlink", "http://www.w3.org/1999/xlink")
    source = g.ROOT / "ArmyBoard.svg"
    background, overlay = ET.parse(source), ET.parse(source)

    def is_background(e):
        return e.get("fill") == "#661515" or e.get("fill", "").startswith("url(")

    for e in list(background.getroot()):
        if not (is_background(e) or e.tag == f"{{{SVG}}}defs"):
            background.getroot().remove(e)

    root, after_index_box, dropped = overlay.getroot(), False, 0
    for e in list(root):
        sample_supply = e.get("fill") in ("#A4E87D", "#D71414")
        sample_index = after_index_box and e.tag == f"{{{SVG}}}path"
        after_index_box = e.tag == f"{{{SVG}}}rect" and e.get("x") == "167"
        if is_background(e) or sample_supply or sample_index:
            dropped += sample_supply or sample_index
            root.remove(e)
    if dropped != 3:
        sys.exit(f"ArmyBoard.svg: expected the sample number and two supply figures, found {dropped}")

    out = g.ROOT / "army_board"
    out.mkdir(exist_ok=True)
    with tempfile.TemporaryDirectory() as tmp:
        for name, tree in (("shade", background), ("overlay", overlay)):
            svg = Path(tmp) / f"{name}.svg"
            tree.write(svg)
            subprocess.run(["rsvg-convert", "-w", "1660", str(svg), "-o", str(Path(tmp) / f"{name}.png")], check=True)
        # The art's background red (0x66) becomes white, so a tint reads true.
        subprocess.run([
            "magick", str(Path(tmp) / "shade.png"),
            "(", "+clone", "-alpha", "extract", ")",
            "(", "-clone", "0", "-channel", "R", "-separate", "+channel", "-evaluate", "multiply", "2.5", ")",
            "-delete", "0", "+swap", "-alpha", "off", "-compose", "copy_opacity", "-composite",
            "-strip", f"PNG32:{out / 'shade.png'}",
        ], check=True)
        subprocess.run(["magick", str(Path(tmp) / "overlay.png"), "-strip", f"PNG32:{out / 'overlay.png'}"], check=True)
    print("ArmyBoard.svg -> army_board/shade.png, overlay.png")


def main() -> None:
    market_mat()
    army_board()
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
