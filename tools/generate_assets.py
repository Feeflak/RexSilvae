#!/usr/bin/env python3
"""Paint procedural low-poly placeholder art for every card, tile and icon that
has none yet (pure stdlib, no PIL). The config.toml files are the source of
truth: add a folder with one, run this, and the card has a picture.

    python3 tools/generate_assets.py            # paint missing pictures only
    python3 tools/generate_assets.py --force    # repaint everything

Existing pictures are never touched without --force, so hand-made art survives.
"""
from __future__ import annotations

import math
import random
import struct
import sys
import tomllib
import zlib
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent / "assets"
FORCE = "--force" in sys.argv


# ------------------------------------------------------------- tiny rasterizer

def hexrgb(h: str):
    h = h.lstrip("#")
    return tuple(int(h[i:i + 2], 16) for i in (0, 2, 4))


def mix(a, b, t):
    return tuple(int(a[i] + (b[i] - a[i]) * t) for i in range(3))


class Canvas:
    def __init__(self, w, h, bg=(0, 0, 0, 0)):
        self.w, self.h = w, h
        self.px = [list(bg) for _ in range(w * h)]

    def blend(self, x, y, rgb, a=1.0):
        if 0 <= x < self.w and 0 <= y < self.h and a > 0:
            p = self.px[y * self.w + x]
            for i in range(3):
                p[i] = int(p[i] * (1 - a) + rgb[i] * a)
            p[3] = max(p[3], int(255 * a))

    def gradient(self, top, bottom):
        for y in range(self.h):
            c = mix(top, bottom, y / max(1, self.h - 1))
            for x in range(self.w):
                self.px[y * self.w + x] = [c[0], c[1], c[2], 255]

    def polygon(self, pts, rgb, a=1.0, ss=2):
        xs = [p[0] for p in pts]
        ys = [p[1] for p in pts]
        x0, x1 = max(0, int(min(xs))), min(self.w - 1, int(max(xs)) + 1)
        y0, y1 = max(0, int(min(ys))), min(self.h - 1, int(max(ys)) + 1)
        n = len(pts)
        for y in range(y0, y1 + 1):
            for x in range(x0, x1 + 1):
                hits = 0
                for sy in range(ss):
                    for sx in range(ss):
                        px, py = x + (sx + 0.5) / ss, y + (sy + 0.5) / ss
                        inside = False
                        j = n - 1
                        for i in range(n):
                            xi, yi = pts[i]
                            xj, yj = pts[j]
                            if (yi > py) != (yj > py) and px < (xj - xi) * (py - yi) / (yj - yi + 1e-9) + xi:
                                inside = not inside
                            j = i
                        hits += inside
                if hits:
                    self.blend(x, y, rgb, a * hits / (ss * ss))

    def circle(self, cx, cy, r, rgb, a=1.0):
        pts = [(cx + r * math.cos(t * math.tau / 24), cy + r * math.sin(t * math.tau / 24)) for t in range(24)]
        self.polygon(pts, rgb, a)

    def lowpoly(self, base, rnd, cell=16, jitter=0.18):
        """Fill the canvas with a jittered triangle mosaic around `base`."""
        cols, rows = self.w // cell + 2, self.h // cell + 2
        grid = [[(x * cell + rnd.uniform(-cell * .35, cell * .35), y * cell + rnd.uniform(-cell * .35, cell * .35))
                 for x in range(cols)] for y in range(rows)]
        for y in range(rows - 1):
            for x in range(cols - 1):
                a, b, c, d = grid[y][x], grid[y][x + 1], grid[y + 1][x], grid[y + 1][x + 1]
                for tri in ((a, b, c), (b, d, c)):
                    k = 1 + rnd.uniform(-jitter, jitter) - 0.25 * (tri[0][1] / self.h)
                    col = tuple(max(0, min(255, int(v * k))) for v in base)
                    self.polygon(list(tri), col, 1.0, ss=1)

    def save(self, path: Path):
        if path.exists() and not FORCE:
            return
        path.parent.mkdir(parents=True, exist_ok=True)
        raw = b"".join(b"\x00" + bytes(v for p in self.px[y * self.w:(y + 1) * self.w] for v in p) for y in range(self.h))

        def chunk(tag, data):
            return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", zlib.crc32(tag + data) & 0xFFFFFFFF)

        ihdr = struct.pack(">IIBBBBB", self.w, self.h, 8, 6, 0, 0, 0)
        path.write_bytes(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", ihdr) + chunk(b"IDAT", zlib.compress(raw, 9)) + chunk(b"IEND", b""))


# Emblems drawn on card illustrations (normalized -1..1 coordinates).
def star(n=5, r1=1.0, r2=0.45):
    return [((r1 if i % 2 == 0 else r2) * math.sin(i * math.pi / n), -(r1 if i % 2 == 0 else r2) * math.cos(i * math.pi / n)) for i in range(2 * n)]


EMBLEMS = {
    "star": [star()],
    "shield": [[(-0.8, -0.9), (0.8, -0.9), (0.8, 0.1), (0, 1.0), (-0.8, 0.1)]],
    "house": [[(-0.8, 0.9), (-0.8, -0.1), (0, -0.9), (0.8, -0.1), (0.8, 0.9)]],
    "tree": [[(0, -1), (0.75, 0.35), (-0.75, 0.35)], [(0, -0.45), (0.9, 0.75), (-0.9, 0.75)], [(-0.15, 0.75), (0.15, 0.75), (0.15, 1), (-0.15, 1)]],
    "bolt": [[(0.15, -1), (-0.55, 0.15), (-0.05, 0.15), (-0.25, 1), (0.6, -0.25), (0.1, -0.25), (0.35, -1)]],
    "coin": [[(math.cos(t * math.tau / 16) * 0.85, math.sin(t * math.tau / 16) * 0.85) for t in range(16)]],
    "crystal": [[(0, -1), (0.55, -0.3), (0.35, 0.9), (-0.35, 0.9), (-0.55, -0.3)]],
    "eye": [[(math.cos(t * math.tau / 20) * 0.95, math.sin(t * math.tau / 20) * 0.5) for t in range(20)]],
    "discard": [[(-0.3, -0.9), (0.3, -0.9), (0.3, 0.05), (0.8, 0.05), (0, 0.95), (-0.8, 0.05), (-0.3, 0.05)]],
    "chest": [[(-0.9, -0.6), (0.9, -0.6), (0.9, -0.2), (-0.9, -0.2)], [(-0.8, -0.05), (0.8, -0.05), (0.8, 0.75), (-0.8, 0.75)]],
    "cross": [[(-0.3, -0.9), (0.3, -0.9), (0.3, 0.9), (-0.3, 0.9)], [(-0.9, -0.3), (0.9, -0.3), (0.9, 0.3), (-0.9, 0.3)]],
    "boot": [[(-0.5, -0.9), (0.1, -0.9), (0.1, 0.3), (0.9, 0.5), (0.9, 0.9), (-0.5, 0.9)]],
    "flag": [[(-0.7, -0.9), (-0.55, -0.9), (-0.55, 1), (-0.7, 1)], [(-0.55, -0.9), (0.85, -0.6), (-0.55, -0.15)]],
    "scroll": [[(-0.8, -0.6), (0.8, -0.6), (0.8, 0.6), (-0.8, 0.6)]],
    "skull": [[(math.cos(t * math.tau / 18) * 0.75, math.sin(t * math.tau / 18) * 0.65 - 0.2) for t in range(18)], [(-0.4, 0.3), (0.4, 0.3), (0.3, 0.9), (-0.3, 0.9)]],
    "mushroom": [[(math.cos(t * math.pi / 12) * 0.95, -math.sin(t * math.pi / 12) * 0.75) for t in range(13)], [(-0.25, 0), (0.25, 0), (0.3, 0.95), (-0.3, 0.95)]],
    "anvil": [[(-0.9, -0.4), (0.9, -0.4), (0.5, 0.1), (0.3, 0.1), (0.4, 0.8), (-0.4, 0.8), (-0.3, 0.1), (-0.5, 0.1)]],
    "flame": [[(0, -1), (0.35, -0.45), (0.65, 0.15), (0.5, 0.75), (0, 1), (-0.5, 0.75), (-0.65, 0.1), (-0.3, -0.1), (-0.15, -0.5)]],
    "drop": [[(0, -1)] + [(math.cos(t * math.pi / 12) * 0.6, 0.35 + math.sin(t * math.pi / 12) * 0.6) for t in range(-1, 14)]],
    "axe": [[(-0.1, -0.95), (0.1, -0.95), (0.1, 1), (-0.1, 1)], [(0.1, -0.75), (0.8, -0.95), (0.95, -0.4), (0.8, 0.1), (0.1, -0.2)]],
    "hammer": [[(-0.1, -0.3), (0.1, -0.3), (0.1, 1), (-0.1, 1)], [(-0.75, -0.9), (0.75, -0.9), (0.75, -0.3), (-0.75, -0.3)]],
    "dagger": [[(0, -1), (0.2, -0.7), (0.2, 0.3), (-0.2, 0.3), (-0.2, -0.7)], [(-0.5, 0.3), (0.5, 0.3), (0.5, 0.45), (-0.5, 0.45)], [(-0.12, 0.45), (0.12, 0.45), (0.12, 1), (-0.12, 1)]],
    "bottle": [[(-0.2, -1), (0.2, -1), (0.2, -0.4), (0.55, 0), (0.55, 0.95), (-0.55, 0.95), (-0.55, 0), (-0.2, -0.4)]],
    "book": [[(-0.95, -0.6), (-0.06, -0.45), (-0.06, 0.8), (-0.95, 0.65)], [(0.95, -0.6), (0.06, -0.45), (0.06, 0.8), (0.95, 0.65)]],
    "door": [[(-0.6, -0.95), (0.6, -0.95), (0.6, 0.95), (-0.6, 0.95)]],
    "leaf": [[(0, -1), (0.55, -0.35), (0.5, 0.3), (0.06, 0.65), (0.06, 1), (-0.06, 1), (-0.06, 0.65), (-0.5, 0.3), (-0.55, -0.35)]],
    "helmet": [[(-0.7, 0.9), (-0.75, -0.2), (-0.4, -0.85), (0.4, -0.85), (0.75, -0.2), (0.7, 0.9), (0.15, 0.9), (0.15, 0.05), (0.5, 0.05), (0.5, -0.15), (-0.5, -0.15), (-0.5, 0.05), (-0.15, 0.05), (-0.15, 0.9)]],
    "beak": [[(math.cos(t * math.tau / 18) * 0.6 - 0.25, math.sin(t * math.tau / 18) * 0.6 - 0.3) for t in range(18)], [(0.1, -0.6), (1, 0.55), (0.15, 0.25)]],
    "ring": [[(math.cos(t * math.tau / 24) * 0.85, math.sin(t * math.tau / 24) * 0.85) for t in range(25)] +
             [(math.cos(-t * math.tau / 24) * 0.45, math.sin(-t * math.tau / 24) * 0.45) for t in range(25)]],
    "paw": [[(math.cos(t * math.tau / 16) * 0.5, math.sin(t * math.tau / 16) * 0.42 + 0.35) for t in range(16)]] +
           [[(cx + math.cos(t * math.tau / 10) * 0.2, cy + math.sin(t * math.tau / 10) * 0.24) for t in range(10)]
            for cx, cy in ((-0.6, -0.25), (-0.22, -0.65), (0.22, -0.65), (0.6, -0.25))],
}


def illustration(path: Path, accent: str, seed: str, emblem: str, w=160, h=112):
    if path.exists() and not FORCE:
        return
    rnd = random.Random(seed)
    base = hexrgb(accent)
    c = Canvas(w, h)
    c.gradient(mix(base, (30, 40, 30), 0.3), mix(base, (30, 40, 30), 0.5))
    c.lowpoly(mix(base, (30, 40, 30), 0.35), rnd, cell=18)
    # Distant hills / tree-line silhouettes for depth.
    for layer in range(3):
        col = mix(base, (20, 30, 22), 0.55 + layer * 0.12)
        yb = h * (0.62 + layer * 0.12)
        pts = [(0, h)] + [(x, yb - rnd.uniform(4, 22) * (1 - layer * 0.25)) for x in range(0, w + 16, 16)] + [(w, h)]
        c.polygon(pts, col, 0.85, ss=1)
    s = h * 0.32
    cx, cy = w / 2, h * 0.45
    for poly in EMBLEMS.get(emblem, EMBLEMS["star"]):
        shadow = [(cx + x * s + 3, cy + y * s + 3) for x, y in poly]
        c.polygon(shadow, (10, 14, 10), 0.45)
    for poly in EMBLEMS.get(emblem, EMBLEMS["star"]):
        pts = [(cx + x * s, cy + y * s) for x, y in poly]
        c.polygon(pts, mix(base, (255, 248, 225), 0.65))
    c.save(path)


def tile_texture(path: Path, color: str, seed: str, features: list[str], size=192):
    if path.exists() and not FORCE:
        return
    rnd = random.Random(seed)
    base = hexrgb(color)
    c = Canvas(size, size)
    c.gradient(base, base)
    c.lowpoly(base, rnd, cell=20, jitter=0.12)
    palette = {
        "tree": (24, 60, 32), "bush": (120, 40, 70), "rock": (125, 125, 130), "field": (214, 170, 70),
        "pond": (60, 120, 170), "crystal": (240, 240, 235), "ruin": (150, 140, 120), "flower": (230, 200, 90),
    }
    for f in features:
        for _ in range(rnd.randint(3, 6)):
            x, y = rnd.uniform(25, size - 25), rnd.uniform(25, size - 25)
            col = mix(palette.get(f, (90, 120, 80)), base, rnd.uniform(0, 0.25))
            r = rnd.uniform(6, 13)
            if f == "tree":
                c.polygon([(x, y - r * 1.6), (x + r, y + r * 0.6), (x - r, y + r * 0.6)], col)
            elif f in ("rock", "ruin"):
                c.polygon([(x + r * math.cos(t) * rnd.uniform(.7, 1.1), y + r * math.sin(t) * .8) for t in [i * math.tau / 6 for i in range(6)]], col)
            elif f == "crystal":
                c.polygon([(x, y - r * 1.4), (x + r * .6, y), (x, y + r * .8), (x - r * .6, y)], col)
            elif f == "field":
                c.polygon([(x - r * 1.5, y - r * .6), (x + r * 1.5, y - r * .9), (x + r * 1.4, y + r * .7), (x - r * 1.6, y + r * .6)], col, 0.8)
            else:
                c.circle(x, y, r, col, 0.9)
    c.save(path)


def icon(path: Path, emblem: str, color: str, size=128):
    if path.exists() and not FORCE:
        return
    c = Canvas(size, size)
    col = hexrgb(color)
    s, cx, cy = size * 0.42, size / 2, size / 2
    c.circle(cx, cy, size * 0.48, mix(col, (25, 30, 25), 0.75))
    for poly in EMBLEMS[emblem]:
        c.polygon([(cx + x * s * 0.8, cy + y * s * 0.8) for x, y in poly], col)
    c.save(path)


# ---------------------------------------------------------------- placeholders

# Emblem per action card effect, hero and item; anything else gets a star.
EFFECTS = {"move": "boot", "explore": "eye", "buy_from_market": "chest", "convert": "coin", "steal": "coin", "recruit": "skull",
           "add_node": "mushroom", "gather": "paw", "repair_item": "anvil", "heal_all": "cross", "heal_hero": "cross", "destroy_from_deck": "discard",
           "store_card": "chest", "sell_cards": "coin", "draw": "scroll", "gain": "bolt"}
HEROES = {"plague_doctor": "beak", "paladin": "helmet", "pyromaniac": "flame", "berserk": "axe", "rogue": "dagger", "blood_occultist": "drop"}
ITEMS = {"rusty_kukri": "dagger", "soldering_iron": "flame", "axe": "axe", "hammer": "hammer", "dagger_set": "dagger", "mace": "hammer",
         "ritual_knife": "dagger", "medkit": "cross", "bottle_of_paint": "bottle", "meditation_book": "book", "scutum_shield": "door",
         "small_shield": "shield", "bottle_of_acid": "bottle", "buckler": "coin", "blood_chalice": "drop", "relic": "star",
         "healing_wood": "tree", "bandage": "cross", "adhesive_tape": "ring", "pocket_mirror": "eye", "penicillin": "mushroom",
         "healing_herbs": "leaf", "healing_infusion": "bottle", "small_toolbox": "chest", "large_toolbox": "chest", "duct_tape": "ring"}
ICONS = {"ap": ("bolt", "#f1c40f"), "food": ("mushroom", "#e67e22"), "wood": ("tree", "#a9744f"), "metal": ("anvil", "#aab7b8"),
         "steel": ("crystal", "#5dade2"), "salt": ("crystal", "#f5f0e6"), "draw": ("scroll", "#48c9b0"), "move": ("boot", "#a3e4d7"),
         "recruit": ("flag", "#f1948a"), "explore": ("eye", "#f8c471"), "destroyed": ("skull", "#e74c3c"),
         "discard": ("discard", "#e74c3c"), "store": ("chest", "#85c1e9"), "heal": ("cross", "#82e0aa"),
         "gather": ("paw", "#58d68d"), "repair": ("anvil", "#bb8fce"),
         "bleeding": ("drop", "#e0403a"), "infection": ("skull", "#7fb53c"), "oily": ("bottle", "#b09a6a"), "marked": ("ring", "#f08a24"),
         "strength": ("bolt", "#d9532c"), "defense": ("shield", "#5a9bd8"), "stunned": ("star", "#d8b33a"), "daze": ("eye", "#a88ad0"),
         "curse": ("crystal", "#9a5cc0"), "regeneration": ("leaf", "#4fb877")}


def main() -> None:
    made = 0

    def paint(folder: str, emblem) -> None:
        nonlocal made
        for cfg in sorted((ROOT / folder).glob("*/config.toml")):
            path = cfg.parent / "ilustration.png"
            if path.exists() and not FORCE:
                continue
            data = tomllib.loads(cfg.read_text(encoding="utf-8"))
            illustration(path, data["Required"]["accent"], cfg.parent.name, emblem(cfg.parent.name, data))
            made += 1

    paint("action_cards/cards", lambda _, d: next((e for k, e in EFFECTS.items() if k in d.get("Effect", {})), "star"))
    paint("hero_cards/cards", lambda name, _: HEROES.get(name, "paw"))
    paint("item_cards/cards", lambda name, d: ITEMS.get(name, "shield" if d["Required"]["slot"] == "armor" else "star"))
    paint("factions", lambda *_: "flag")
    for cfg in sorted((ROOT / "tiles/tiles").glob("*/config.toml")):
        data = tomllib.loads(cfg.read_text(encoding="utf-8"))
        tile_texture(cfg.parent / "ilustration.png", data["Required"]["color"], cfg.parent.name, [])
    for name, (emblem, colour) in ICONS.items():
        icon(ROOT / f"ui/icons/{name}.png", emblem, colour)
    print(f"{made} illustrations painted")


if __name__ == "__main__":
    main()
