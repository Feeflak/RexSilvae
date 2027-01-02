#!/usr/bin/env python3
"""Build the game font: `assets/Font/Eater-Regular.ttf` plus the symbols it lacks
(stars, hearts, arrows...) copied from DejaVu Sans. The digits come from DejaVu
Serif Bold: Eater's are too ornate to tell apart when small.

The result is renamed because the OFL reserves the name "Eater" for the
unmodified font. Needs fontTools:
    nix-shell -p 'python3.withPackages(p: [p.fonttools])' --run 'python3 tools/make_font.py'
"""
from pathlib import Path

from fontTools.misc.transform import Transform
from fontTools.pens.recordingPen import DecomposingRecordingPen
from fontTools.pens.transformPen import TransformPen
from fontTools.pens.ttGlyphPen import TTGlyphPen
from fontTools.ttLib import TTFont

ASSETS = Path(__file__).resolve().parent.parent / "assets"
NAME = "Rex Silvae Display"
# Latin-1 and Latin Extended, then punctuation, arrows and symbols.
RANGES = [(0x00A0, 0x024F), (0x2000, 0x2BFF)]
# Taken from DejaVu even though Eater has them: its "×" reads as a plus.
REPLACE = {0x00D7}


def replace_digits(font, donor) -> None:
    """Take the digits from `donor`, scaled to the height of the capitals."""
    cmap, source, glyphs = font.getBestCmap(), donor.getBestCmap(), donor.getGlyphSet()
    k = font["glyf"][cmap[ord("H")]].yMax / donor["glyf"][source[ord("1")]].yMax
    for digit in "0123456789":
        name, old = cmap[ord(digit)], source[ord(digit)]
        recording = DecomposingRecordingPen(glyphs)
        glyphs[old].draw(recording)
        pen = TTGlyphPen(None)
        recording.replay(TransformPen(pen, Transform(k, 0, 0, k, 0, 0)))
        font["glyf"][name] = pen.glyph()
        font["hmtx"][name] = tuple(round(v * k) for v in donor["hmtx"][old])


def main() -> None:
    font = TTFont(ASSETS / "Font/Eater-Regular.ttf")
    donor = TTFont(ASSETS / "ui/fonts/DejaVuSans.ttf")
    assert font["head"].unitsPerEm == donor["head"].unitsPerEm
    have, extra = font.getBestCmap(), donor.getBestCmap()
    replace_digits(font, TTFont(ASSETS / "ui/fonts/DejaVuSerif-Bold.ttf"))
    glyphs, order = donor.getGlyphSet(), list(font.getGlyphOrder())
    added = {}
    for low, high in RANGES:
        for code in range(low, high + 1):
            if (code in have and code not in REPLACE) or code not in extra:
                continue
            recording = DecomposingRecordingPen(glyphs)
            glyphs[extra[code]].draw(recording)
            pen = TTGlyphPen(None)
            recording.replay(pen)
            name = f"dejavu{code:04X}"
            order.append(name)
            font["glyf"].glyphs[name] = pen.glyph()
            font["hmtx"][name] = donor["hmtx"][extra[code]]
            added[code] = name
    font.setGlyphOrder(order)
    font["glyf"].glyphOrder = order
    for table in font["cmap"].tables:
        if table.isUnicode():
            table.cmap.update(added)
    for record in font["name"].names:
        if record.nameID in (1, 4, 16):
            record.string = NAME
        elif record.nameID in (3, 6):
            record.string = NAME.replace(" ", "")
    out = ASSETS / "ui/fonts/RexSilvaeDisplay.ttf"
    font.save(out)
    print(f"{out.name}: {len(added)} symbols added")


if __name__ == "__main__":
    main()
