#!/usr/bin/env python3
"""Build the game font: `assets/Font/Eater-Regular.ttf` plus the symbols it lacks
(stars, hearts, arrows...) copied from DejaVu Sans.

The result is renamed because the OFL reserves the name "Eater" for the
unmodified font. Needs fontTools:
    nix-shell -p 'python3.withPackages(p: [p.fonttools])' --run 'python3 tools/make_font.py'
"""
from pathlib import Path

from fontTools.pens.recordingPen import DecomposingRecordingPen
from fontTools.pens.ttGlyphPen import TTGlyphPen
from fontTools.ttLib import TTFont

ASSETS = Path(__file__).resolve().parent.parent / "assets"
NAME = "Rex Silvae Display"
# Latin-1 and Latin Extended, then punctuation, arrows and symbols.
RANGES = [(0x00A0, 0x024F), (0x2000, 0x2BFF)]
# Taken from DejaVu even though Eater has them: its "×" reads as a plus.
REPLACE = {0x00D7}


def main() -> None:
    font = TTFont(ASSETS / "Font/Eater-Regular.ttf")
    donor = TTFont(ASSETS / "ui/fonts/DejaVuSans.ttf")
    assert font["head"].unitsPerEm == donor["head"].unitsPerEm
    have, extra = font.getBestCmap(), donor.getBestCmap()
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
