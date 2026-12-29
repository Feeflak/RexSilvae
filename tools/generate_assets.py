#!/usr/bin/env python3
"""Bootstrap the Rex Silvae /assets folder: every config.toml plus procedural
low-poly placeholder art (pure stdlib, no PIL).

    python3 tools/generate_assets.py            # create missing files only
    python3 tools/generate_assets.py --force    # overwrite everything

Existing files are never touched without --force, so hand-made art and edited
configs survive re-runs. All numbers are tunable defaults (GameDesignSpec 16).
"""
from __future__ import annotations

import math
import random
import shutil
import struct
import sys
import zlib
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent / "assets"
FORCE = "--force" in sys.argv


# ---------------------------------------------------------------- file output

def write(rel: str, content: str) -> None:
    p = ROOT / rel
    if p.exists() and not FORCE:
        return
    p.parent.mkdir(parents=True, exist_ok=True)
    p.write_text(content.strip() + "\n", encoding="utf-8")


def toml_val(v) -> str:
    if isinstance(v, bool):
        return "true" if v else "false"
    if isinstance(v, (int, float)):
        return str(v)
    if isinstance(v, str):
        return '"' + v.replace("\\", "\\\\").replace('"', '\\"') + '"'
    if isinstance(v, (list, tuple)):
        return "[" + ", ".join(toml_val(x) for x in v) + "]"
    if isinstance(v, dict):
        return "{ " + ", ".join(f"{k} = {toml_val(x)}" for k, x in v.items()) + " }"
    raise TypeError(v)


def table(name: str, d: dict) -> str:
    if not d:
        return ""
    lines = [f"[{name}]"] + [f"{k} = {toml_val(v)}" for k, v in d.items() if v is not None]
    return "\n".join(lines) + "\n"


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


def reverse_art(path: Path, color: str, size=192):
    if path.exists() and not FORCE:
        return
    rnd = random.Random(str(path))
    c = Canvas(size, size)
    c.gradient(hexrgb(color), hexrgb(color))
    c.lowpoly(hexrgb(color), rnd, cell=22, jitter=0.1)
    s, cx, cy = size * 0.3, size / 2, size / 2
    for poly in EMBLEMS["tree"]:
        c.polygon([(cx + x * s, cy + y * s) for x, y in poly], mix(hexrgb(color), (240, 230, 200), 0.35), 0.8)
    c.save(path)


# ====================================================================== CONTENT

DICE = {
    # id: (name, color, category, faces, description)
    "rat_bite": ("Rat Bite", "#c0392b", "melee", [0, 1, 0, 1, 0, 2], "Nasty little teeth. Often misses, sometimes draws blood twice."),
    "militia_club": ("Militia Club", "#d35400", "melee", [0, 0, 1, 1, 2, 0], "A stick with ambition."),
    "pebble_sling": ("Pebble Sling", "#7f8c8d", "ranged", [0, 0, 1, 0, 1, 1], "Cheap, plentiful, mildly annoying."),
    "longbow": ("Longbow Volley", "#2980b9", "ranged", [0, 1, 1, 2, 0, 1], "Reliable fox-made yew bows."),
    "claw_rake": ("Claw Rake", "#e84393", "melee", [0, 1, 1, 0, 1, 2], "Republican claws, freshly sharpened."),
    "burrow_mace": ("Burrow Mace", "#b7950b", "melee", [0, 1, 2, 1, 0, 1], "Forged in the dark, swung in the dark."),
    "rot_touch": ("Rot Touch", "#556b2f", "melee", [0, 0, 1, 0, 1, 0], "The dead hit weakly — but there are so many of them."),
    "spore_spit": ("Spore Spit", "#27ae60", "ranged", [0, 1, 0, 1, 1, 2], "A cough of choking green spores."),
    "hornet_sting": ("Hornet Sting", "#f39c12", "ranged", [1, 1, 0, 1, 0, 1], "Small, steady and infuriating."),
    "owl_talon": ("Owl Talon", "#34495e", "ranged", [0, 2, 0, 2, 0, 1], "Silent dives from above: all or nothing."),
    "tusk_gore": ("Tusk Gore", "#a04000", "melee", [1, 1, 2, 0, 1, 2], "A boar charge rarely leaves anyone standing."),
    "antler_charge": ("Antler Charge", "#6d4c41", "melee", [0, 0, 2, 2, 0, 2], "Majestic, swingy, devastating."),
    "steel_axe": ("Steel Axe", "#8e44ad", "melee", [1, 0, 2, 1, 2, 0], "Precious steel, well spent."),
    "salt_bomb": ("Salt Bomb", "#d5dbdb", "ranged", [0, 0, 2, 0, 2, 1], "Raccoon alchemy: it stings in every wound."),
    "crown_hammer": ("Crown Hammer", "#d4ac0d", "melee", [1, 2, 1, 2, 1, 2], "The Coalition's lion-forged warhammers never miss."),
}

NODES = {
    # id: (title, kind, shape, color, production dict)
    "berry_bushes": ("Berry Bushes", "food", "bush", "#a93266", {"food": 1, "supply": 1}),
    "mushroom_field": ("Mushroom Field", "food", "field", "#c39b77", {"food": 3, "supply": 2}),
    "fishing_pond": ("Fishing Pond", "food", "pond", "#2e86c1", {"food": 2, "supply": 1}),
    "birch_copse": ("Birch Copse", "wood", "tree", "#58a55c", {"wood": 1}),
    "old_oaks": ("Old Oaks", "wood", "tree", "#1e8449", {"wood": 3, "supply": 1}),
    "iron_seam": ("Iron Seam", "metal", "rock", "#839192", {"metal": 1}),
    "deep_lode": ("Deep Lode", "metal", "rock", "#5d6d7e", {"metal": 2, "supply": 1}),
    "salt_lick": ("Salt Lick", "salt", "crystal", "#f4f6f6", {"salt": 2}),
    "wild_hive": ("Wild Hive", "food", "hive", "#f5b041", {"food": 2, "salt": 1}),
}

NEUTRAL_UNITS = {
    # id: title, class, hp, dice(melee), dice(ranged), accent, flavor
    "grey_wolf": ("Grey Wolf", "melee", 4, {"rat_bite": 2}, {}, "#7b7d7d", "Hungry, organized, unimpressed by banners."),
    "crow_bandit": ("Crow Bandit", "ranged", 2, {}, {"pebble_sling": 2}, "#283747", "Steals shiny things. Throws the rest."),
    "ancient_treant": ("Ancient Treant", "melee", 12, {"antler_charge": 2}, {}, "#145a32", "It was here before the forest had a name."),
    "coalition_footman": ("Coalition Footman", "melee", 5, {"militia_club": 2}, {}, "#b03a2e", "Lion-sworn infantry from beyond the river."),
    "coalition_crossbow": ("Coalition Crossbow", "ranged", 3, {}, {"longbow": 2}, "#922b21", "Disciplined, mechanical, relentless."),
    "coalition_paladin": ("Coalition Paladin", "melee", 10, {"crown_hammer": 2}, {}, "#d4ac0d", "A lion in gilded plate. The Coalition's fist."),
}

UNITS = {
    # id: (title, tier, class, hp, supply, melee, ranged, recruit, accent, market, copies, faction, flavor)
    "rat_militia": ("Rat Militia", 1, "melee", 3, -1, {"rat_bite": 2}, {}, {"food": 2}, "#8d6e63", True, 3, "", "Cheap, cheerful and mostly expendable."),
    "hedgehog_pikes": ("Hedgehog Pikeline", 1, "melee", 5, -1, {"militia_club": 2}, {}, {"food": 3, "wood": 1}, "#a0522d", True, 2, "", "When in doubt: roll into a ball."),
    "sparrow_slingers": ("Sparrow Slingers", 1, "ranged", 2, -1, {}, {"pebble_sling": 3}, {"food": 2}, "#85929e", True, 2, "", "A cloud of pebbles and opinions."),
    "badger_baggage": ("Badger Baggage Train", 1, "supply", 4, 3, {}, {"pebble_sling": 1}, {"food": 2, "wood": 1}, "#616a6b", True, 2, "", "Carts, casks and a very grumpy badger."),
    "fox_longbows": ("Fox Longbowmen", 2, "ranged", 3, -2, {}, {"longbow": 2}, {"food": 2, "wood": 2}, "#dc7633", True, 2, "", "They never miss a party, nor a target."),
    "boar_chargers": ("Boar Chargers", 2, "melee", 7, -3, {"tusk_gore": 2}, {}, {"food": 4, "wood": 2}, "#784212", True, 2, "", "Steering is optional. Stopping is impossible."),
    "beaver_lumber_corps": ("Beaver Lumber Corps", 2, "supply", 5, 2, {"militia_club": 1}, {}, {"wood": 3}, "#6e2c00", True, 1, "", "Builds palisades, bridges and morale."),
    "owl_sentinels": ("Owl Sentinels", 2, "ranged", 3, -2, {}, {"owl_talon": 2}, {"food": 2, "metal": 1}, "#2c3e50", True, 2, "", "Who? Them. Right before it hits."),
    "hornet_swarm": ("Hornet Swarm", 2, "ranged", 2, -1, {}, {"hornet_sting": 3}, {"food": 1, "wood": 1, "metal": 1}, "#f1c40f", True, 1, "", "Hired by the hour, paid in honey."),
    "stag_knights": ("Stag Knights", 3, "melee", 9, -4, {"antler_charge": 3}, {}, {"food": 3, "wood": 2, "metal": 2}, "#5d4037", True, 1, "", "Noble, proud and frankly enormous."),
    "iron_guard": ("Badger Iron Guard", 3, "melee", 8, -4, {"steel_axe": 2}, {}, {"food": 2, "metal": 2, "steel": 1}, "#4a235a", True, 1, "", "Steel-shod badgers who hold the line."),
    "heron_quartermasters": ("Heron Quartermasters", 3, "supply", 4, 5, {}, {}, {"food": 3, "wood": 2, "metal": 1}, "#aab7b8", True, 1, "", "Lists, ledgers and impeccable posture."),
    "bear_juggernaut": ("Bear Juggernaut", 4, "melee", 14, -6, {"steel_axe": 3, "tusk_gore": 1}, {}, {"food": 6, "metal": 2, "steel": 2}, "#3e2723", True, 1, "", "A siege engine with opinions about honey."),
    "eagle_riders": ("Eagle Riders", 4, "ranged", 6, -4, {"owl_talon": 1}, {"longbow": 3}, {"food": 3, "metal": 2, "steel": 1}, "#1a5276", True, 1, "", "Death from very, very far above."),
    # Salt-priced market units (Raccoon trade network, buyable by anyone)
    "salt_grenadiers": ("Raccoon Salt Grenadiers", 2, "ranged", 3, -1, {}, {"salt_bomb": 2}, {"salt": 5}, "#bdc3c7", True, 2, "raccoons", "Salt in the wound, delivered by hand."),
    "weasel_mercenaries": ("Weasel Mercenaries", 2, "melee", 5, -2, {"rat_bite": 3}, {}, {"salt": 6}, "#a04000", True, 2, "raccoons", "Loyal to whoever paid last."),
    # Faction units (not in the market)
    "raccoon_bandits": ("Raccoon Bandits", 1, "melee", 3, -1, {"rat_bite": 2}, {}, {"food": 2}, "#5d6d7e", False, 1, "raccoons", "Masked, nimble, and already in your pantry."),
    "dead_militia": ("Dead Militia", 1, "melee", 2, -1, {"rot_touch": 1}, {}, {"food": 1}, "#566573", False, 1, "zombie_fungus", "They don't complain about the rations."),
    "fungal_shambler": ("Sporebloated Shambler", 2, "melee", 6, -1, {"rot_touch": 2}, {"spore_spit": 1}, {"food": 3}, "#1e8449", False, 1, "zombie_fungus", "Bursting with ideas. And spores."),
    "spore_drifters": ("Spore Drifters", 1, "supply", 3, 2, {}, {"spore_spit": 1}, {"food": 2}, "#52be80", False, 1, "zombie_fungus", "The fungus feeds itself on the march."),
    "republican_guard": ("Republican Guard", 1, "melee", 4, -1, {"claw_rake": 2}, {}, {"food": 2}, "#c0392b", False, 1, "cat_republic", "Volunteers. Reluctant ones."),
    "mole_miners": ("Mole Miners", 1, "melee", 4, -1, {"burrow_mace": 1}, {}, {"food": 2, "metal": 1}, "#7e5109", True, 1, "mole_guild", "They prefer to fight underground. Everything does, down there."),
}

NEUTRAL_STACKS = {
    "wolf_pack": ("Wolf Pack", {"grey_wolf": 2}, {}, {}),
    "crow_bandits": ("Crow Bandits", {"crow_bandit": 2, "grey_wolf": 1}, {}, {}),
    "bandit_warband": ("Bandit Warband", {"crow_bandit": 3, "grey_wolf": 3}, {}, {}),
    "awakened_grove": ("Awakened Grove", {"ancient_treant": 1, "grey_wolf": 2}, {}, {}),
    "coalition_patrol": ("Coalition Patrol", {"coalition_footman": 2, "coalition_crossbow": 1}, {}, {}),
    "heartwood_wardens": ("Heartwood Wardens", {"ancient_treant": 1, "coalition_footman": 2, "coalition_crossbow": 2}, {}, {}),
    "coalition": ("Coalition Host", {"coalition_footman": 3, "coalition_crossbow": 2},
                  {"coalition_footman": 1}, {"coalition_paladin": 1}),
}

BUILDINGS = {
    # id: (title, tier, build, production, upkeep, bonus, accent, market, copies, faction, desc, flavor)
    "granary": ("Granary", 2, {"wood": 4, "metal": 1}, {"food": 3, "supply": 1}, {}, None, "#d68910", True, 2, "",
                "+3 <food> and +1 <supply> every round.", "Acorns for the winter, and the winter after."),
    "lumber_mill": ("Beaver Lumber Mill", 2, {"wood": 3, "food": 2}, {"wood": 1}, {"food": 1}, ("wood", {"wood": 1}), "#935116", True, 2, "",
                    "+1 <wood>, and +1 <wood> per wood node on this tile. Upkeep 1 <food>.", "Gnaw twice, cut once."),
    "smokehouse": ("Smokehouse", 1, {"wood": 2, "food": 1}, {"food": 1}, {"wood": 1}, ("food", {"food": 1}), "#a04000", True, 2, "",
                   "+1 <food>, and +1 <food> per food node on this tile. Upkeep 1 <wood>.", "Smells like victory. And trout."),
    "foundry": ("Foundry", 3, {"wood": 5, "metal": 4}, {"metal": 1}, {"wood": 1}, ("metal", {"metal": 1}), "#717d7e", True, 1, "",
                "+1 <metal>, and +1 <metal> per metal node on this tile. Upkeep 1 <wood>.", "The forest's first chimney."),
    "steelworks": ("Steelworks", 4, {"wood": 4, "metal": 5}, {"steel": 1}, {"wood": 1, "metal": 1}, None, "#2e4053", True, 1, "",
                   "+1 <steel> every round. Upkeep 1 <wood>, 1 <metal>.", "Where metal learns discipline."),
    "war_camp": ("War Camp", 2, {"wood": 4, "food": 3}, {"supply": 3}, {"food": 2}, None, "#922b21", False, 2, "",
                 "+3 <supply> production for your armies. Upkeep 2 <food>.", "Tents, drums and a lot of porridge."),
    "owl_library": ("Owl Library", 3, {"wood": 3, "metal": 2}, {"draw": 1}, {"food": 1}, None, "#1f618d", True, 1, "",
                    "Draw +1 card every round. Upkeep 1 <food>.", "Shhh."),
    "council_hall": ("Council Hall", 3, {"wood": 5, "metal": 2}, {"ap": 1}, {"food": 2}, None, "#7d3c98", True, 1, "",
                     "+1 <ap> every round. Upkeep 2 <food>.", "Motions are tabled. Snacks are not."),
    "trading_post": ("Raccoon Trading Post", 2, {"salt": 6}, {"salt": 2, "food": 1}, {}, None, "#b3b6b7", True, 2, "raccoons",
                     "+2 <salt> and +1 <food> every round. Paid in salt.", "Everything has a price. Especially that."),
    "salt_mine": ("Salt Mine", 2, {"food": 3, "wood": 3}, {"salt": 2, "supply": 1}, {"food": 1}, ("salt", {"salt": 1}), "#f0f3f4", False, 1, "raccoons",
                  "+2 <salt> (+1 per salt node here), +1 <supply>. Upkeep 1 <food>.", "Dig deep. Lick responsibly."),
}

# ------------------------------------------------------------------ action cards
# id: dict(title, tier, desc, flavor, accent, emblem, view, play, effect, buy, market, copies, faction)
A = {}


def action(cid, title, tier, desc, *, play, effect=None, buy=None, view=None, flavor="", accent=None, emblem="star",
           market=True, copies=1, faction=""):
    accents = {0: "#7b7d7d", 1: "#5d8a4e", 2: "#2e86c1", 3: "#8e44ad", 4: "#d4ac0d"}
    A[cid] = dict(title=title, tier=tier, desc=desc, flavor=flavor, accent=accent or accents.get(tier, "#5d8a4e"),
                  emblem=emblem, view=view, play=play, effect=effect or {}, buy=buy or {}, market=market,
                  copies=copies, faction=faction)


# --- Basics (starting decks & market) ---
action("scout_the_woods", "Scout the Woods", 1, "<explore> a face-down tile next to your land or armies.",
       play={"ap": 1, "food": 1}, effect={"explore": 1}, buy={"food": 2}, view="map", emblem="eye", copies=2,
       flavor="Something rustles. Something always rustles.")
action("march", "March", 1, "<move> one of your armies up to 2 revealed tiles.",
       play={"ap": 1, "food": 2}, effect={"move": 2}, buy={"food": 3}, view="map", emblem="boot", copies=2,
       flavor="Left paw, right paw, repeat.")
action("forage", "Forage", 1, "Gain 3 <food>.", play={"ap": 1}, effect={"gain": {"food": 3}}, buy={"food": 2},
       emblem="mushroom", copies=2, flavor="Mushrooms: probably edible.")
action("timber_call", "Call the Lumberjacks", 1, "Gain 2 <wood>.", play={"ap": 1}, effect={"gain": {"wood": 2}},
       buy={"food": 2}, emblem="tree", copies=2, flavor="Timberrr!")
action("claim_land", "Plant the Banner", 2, "<integrate> a revealed tile next to your land (or under your army) that is free of enemies.",
       play={"ap": 2, "food": 3, "wood": 2}, effect={"integrate": True}, buy={"food": 3, "wood": 2}, view="map",
       emblem="flag", copies=2, flavor="Mine now. Mine forever. Mine until next Tuesday.")
action("trade_caravan", "Trade Caravan", 1, "Buy any card from the market at its listed price.",
       play={"ap": 1}, effect={"buy_from_market": {"kind": "any"}}, buy={"food": 2}, view="market", emblem="coin", copies=2,
       flavor="Two carts, one squeaky wheel.")
action("quartermaster", "Quartermaster's Ledger", 1, "Give one of your armies +3 <supply>.",
       play={"ap": 1, "food": 1}, effect={"supply_army": 3}, buy={"food": 2}, view="army", emblem="scroll",
       flavor="Every acorn accounted for.")
action("squirrel_couriers", "Squirrel Couriers", 1, "<draw> 2 cards.", play={"ap": 1, "food": 1}, effect={"draw": 2},
       buy={"food": 3}, emblem="scroll", copies=2, flavor="Fast, forgetful, mostly reliable.")
action("acorn_cache", "Acorn Cache", 1, "<store> 1 card from your hand off-hand (it is kept between rounds). Gain 1 <food>.",
       play={"ap": 1}, effect={"store_card": 1, "gain": {"food": 1}}, buy={"food": 2}, view="deck", emblem="coin",
       flavor="Buried for later. Probably found by someone else.")

# --- Tier 2 market ---
action("forced_march", "Forced March", 2, "<move> one of your armies up to 3 revealed tiles.",
       play={"ap": 1, "food": 3}, effect={"move": 3}, buy={"food": 4}, view="map", emblem="boot",
       flavor="Sleep is for the victorious.")
action("recruiting_drum", "Recruiting Drum", 2, "Buy a unit card from the market with each cost reduced by 1. It joins an army on your land.",
       play={"ap": 1, "food": 1}, effect={"buy_from_market": {"kind": "unit", "discount": {"food": 1, "wood": 1, "metal": 1, "steel": 1, "salt": 1}}}, buy={"food": 3, "wood": 1},
       view="market", emblem="shield", copies=2, flavor="Boom. Boom. Sign here.")
action("architects_plans", "Architect's Plans", 2, "Buy a building from the market with cost of wood reduced by 2 and <build> it on your land.",
       play={"ap": 1}, effect={"buy_from_market": {"kind": "building", "discount": {"wood": 2}}}, buy={"wood": 3},
       view="market", emblem="house", copies=2, flavor="Measure twice, gnaw once.")
action("hedgehog_herbalists", "Hedgehog Herbalists", 2, "<heal> every unit in one army by 3 HP and add 2 <supply>.",
       play={"ap": 1, "food": 2}, effect={"heal_army": 3, "supply_army": 2}, buy={"food": 4}, view="army", emblem="mushroom",
       flavor="Rub some moss on it.")
action("call_to_banners", "Call to Banners", 2, "Raise a new army with one Hedgehog Pikeline on one of your tiles.",
       play={"ap": 2, "food": 3, "wood": 1}, effect={"raise_army": "hedgehog_pikes"}, buy={"food": 4, "wood": 2},
       view="map", emblem="flag", flavor="A second banner, a second front.")
action("owls_counsel", "Owl's Counsel", 2, "<discard> 1 card, then <draw> 3.",
       play={"ap": 1}, effect={"discard": 1, "draw": 3}, buy={"food": 3, "wood": 1}, emblem="eye",
       flavor="The owl says: 'Hoo needs that card anyway?'")
action("lantern_expedition", "Lantern Expedition", 2, "<explore> a face-down tile up to 2 away from your land or armies, then <draw> 1.",
       play={"ap": 1, "food": 2}, effect={"explore": 2, "draw": 1}, buy={"food": 3, "wood": 1}, view="map", emblem="eye",
       flavor="Fireflies make excellent guides and terrible gossips.")
action("woodcutters_trade", "Woodcutter's Trade", 2, "Convert 3 <wood> into 1 <metal>, up to twice.",
       play={"ap": 1}, effect={"convert": {"from": {"wood": 3}, "to": {"metal": 1}, "times": 2}}, buy={"food": 3},
       emblem="anvil", flavor="Planks for pickaxes.")
action("harvest_festival", "Harvest Festival", 2, "Gain 2 <food> and 1 <wood> for each tile you own.",
       play={"ap": 2}, effect={"gain_per_tile": {"food": 2, "wood": 1}}, buy={"food": 4, "wood": 2}, emblem="mushroom",
       flavor="The whole forest is invited. The bears bring dessert.")

# --- Tier 3 market ---
action("blitz", "Blitz", 3, "<move> an army up to 3 tiles and gain 1 <ap>. Gets <destroyed> after use.",
       play={"ap": 1, "food": 2}, effect={"move": 3, "gain": {"ap": 1}, "destroy_itself": True}, buy={"food": 4, "wood": 1},
       view="map", emblem="bolt", flavor="Here, then there, then gone.")
action("hidden_larder", "Hidden Larder", 3, "<store> up to 2 cards from your hand off-hand.",
       play={"ap": 1}, effect={"store_card": 2}, buy={"food": 3, "wood": 2}, view="deck", emblem="house",
       flavor="Under the third root from the left.")
action("supply_wagons", "Supply Wagons", 3, "Give one of your armies +6 <supply>.",
       play={"ap": 1, "wood": 2}, effect={"supply_army": 6}, buy={"food": 3, "wood": 3}, view="army", emblem="house",
       flavor="An army marches on its stomach. And on wheels.")
action("smelters_secret", "Smelter's Secret", 3, "Convert 2 <metal> + 1 <wood> into 1 <steel>, up to twice.",
       play={"ap": 1}, effect={"convert": {"from": {"metal": 2, "wood": 1}, "to": {"steel": 1}, "times": 2}},
       buy={"metal": 2, "wood": 3}, emblem="anvil", flavor="Hotter. No — hotter.")
action("bounty_of_the_wild", "Bounty of the Wild", 3, "Add 2 random tier-2 cards to your hand.",
       play={"ap": 1, "food": 2}, effect={"boosters": {"tier": 2, "count": 2}}, buy={"food": 4, "wood": 2}, emblem="star",
       flavor="The forest provides. Unpredictably.")
action("treasure_hoard", "Treasure Hoard", 3, "Gain 4 <food>, 4 <wood> and 2 <metal>. Gets <destroyed> after use.",
       play={"ap": 1}, effect={"gain": {"food": 4, "wood": 4, "metal": 2}, "destroy_itself": True}, buy={"food": 3, "wood": 3},
       emblem="coin", flavor="Finders keepers.")
action("trailblazers_charter", "Trailblazer's Charter", 3, "<integrate> a tile, then <draw> 1.",
       play={"ap": 2, "food": 3, "wood": 2}, effect={"integrate": True, "draw": 1}, buy={"food": 4, "wood": 3},
       view="map", emblem="flag", flavor="Signed, sealed, colonized.")
action("veteran_sergeant", "Veteran Sergeant", 3, "<recruit> 2 Rat Militia into one of your armies.",
       play={"ap": 1, "food": 3}, effect={"recruit": {"unit": "rat_militia", "count": 2}}, buy={"food": 5},
       view="army", emblem="shield", flavor="'Back in my day we fought with twigs.'")

# --- Tier 4 market ---
action("ritual_of_renewal", "Ritual of Renewal", 4, "<destroyed>: permanently remove up to 2 cards from your hand or discard pile.",
       play={"ap": 2, "food": 3, "metal": 1}, effect={"destroy_from_deck": 2}, buy={"food": 6, "metal": 2}, view="deck",
       emblem="skull", flavor="Let the old leaves fall.")
action("royal_proclamation", "Royal Proclamation", 4, "Gain 4 <ap> and <draw> 2. Gets <destroyed> after use.",
       play={}, effect={"gain": {"ap": 4}, "draw": 2, "destroy_itself": True}, buy={"food": 4, "steel": 1}, emblem="star",
       flavor="By order of the Crown that does not yet exist.")
action("legendary_bestiary", "Legendary Bestiary", 4, "Add 2 random tier-3 cards to your hand.",
       play={"ap": 2, "metal": 1}, effect={"boosters": {"tier": 3, "count": 2}}, buy={"metal": 3, "steel": 1}, emblem="scroll",
       flavor="Chapter 7: Things That Bite Back.")
action("moonlit_blitz", "Moonlit Blitz", 4, "<move> an army up to 4 tiles, give it +4 <supply> and gain 2 <ap>. Gets <destroyed> after use.",
       play={"ap": 1, "food": 3}, effect={"move": 4, "supply_army": 4, "gain": {"ap": 2}, "destroy_itself": True},
       buy={"food": 5, "metal": 1}, view="map", emblem="bolt", flavor="The owls saw nothing. The owls are paid well.")

# --- Faction-flavored market cards (anyone can buy) ---
action("brine_barter", "Brine Barter", 1, "Convert 2 <salt> into 2 <wood>, up to 3 times.",
       play={"ap": 1}, effect={"convert": {"from": {"salt": 2}, "to": {"wood": 2}, "times": 3}}, buy={"salt": 3},
       emblem="crystal", faction="raccoons", copies=2, flavor="Pickled planks, the raccoon specialty.")
action("smugglers_run", "Smugglers' Run", 2, "Convert 5 <salt> into 2 <metal>, up to twice.",
       play={"ap": 1}, effect={"convert": {"from": {"salt": 5}, "to": {"metal": 2}, "times": 2}}, buy={"salt": 6},
       emblem="boot", faction="raccoons", flavor="No questions. Especially not 'where from'.")
action("black_market", "Black Market Deal", 2, "Buy any market card with each cost of salt reduced by 3.",
       play={"ap": 1, "salt": 3}, effect={"buy_from_market": {"kind": "any", "discount": {"salt": 3}}}, buy={"salt": 6},
       view="market", emblem="coin", faction="raccoons", flavor="It fell off a cart.")
action("gilded_bribe", "Gilded Bribe", 3, "<recruit> 2 Weasel Mercenaries into one of your armies.",
       play={"ap": 1, "salt": 10}, effect={"recruit": {"unit": "weasel_mercenaries", "count": 2}}, buy={"salt": 8},
       view="army", emblem="coin", faction="raccoons", flavor="Loyalty: rented by the hour.")
action("corpse_bloom", "Corpse Bloom", 3, "<recruit> 2 Sporebloated Shamblers into one of your armies.",
       play={"ap": 2, "food": 4}, effect={"recruit": {"unit": "fungal_shambler", "count": 2}}, buy={"food": 6, "wood": 2},
       view="army", emblem="mushroom", faction="zombie_fungus", flavor="Last week's casualties, this week's vanguard.")
action("census", "Census of the Republic", 3, "Gain 1 <ap> and 1 <food> for each tile you own.",
       play={"food": 1}, effect={"gain_per_tile": {"ap": 1, "food": 1}}, buy={"food": 4, "metal": 1},
       emblem="scroll", faction="cat_republic", flavor="Count every whisker.")
action("prospectors_lantern", "Prospector's Lantern", 2, "<explore> up to 2 tiles away and gain 1 <metal>.",
       play={"ap": 1, "food": 1}, effect={"explore": 2, "gain": {"metal": 1}}, buy={"food": 2, "metal": 1},
       view="map", emblem="crystal", faction="mole_guild", flavor="The glint of ore in the dark.")

# --- Faction starters (not in the market) ---
action("salt_for_time", "Salt for Time", 2, "Pay 8 <salt>: gain 2 <ap> and <draw> 1.",
       play={}, effect={"faction_hook": "salt_to_ap"}, buy={"salt": 4}, emblem="crystal", market=False, faction="raccoons",
       accent="#aeb6bf", flavor="Time is money. Money is salt.")
action("midnight_pawn_shop", "Midnight Pawn Shop", 2, "Sell any cards from your hand for 2× their market price in <salt>.",
       play={"ap": 1}, effect={"faction_hook": "sell_hand_for_salt"}, buy={"salt": 4}, view="deck", emblem="coin",
       market=False, faction="raccoons", accent="#aeb6bf", flavor="No receipts. No refunds. No questions.")
action("dig_salt_mine", "Dig a Salt Mine", 2, "<build> a Salt Mine on one of your tiles.",
       play={"ap": 1, "food": 3, "wood": 3}, effect={"faction_hook": "build_salt_mine"}, buy={"food": 3, "wood": 3},
       view="map", emblem="house", market=False, faction="raccoons", accent="#aeb6bf", flavor="Dig until it tastes right.")
action("sticky_fingers", "Sticky Fingers", 2, "Steal 2 <food> and 2 <salt> from another player.",
       play={"ap": 1}, effect={"steal": {"food": 2, "salt": 2}}, buy={"salt": 5}, emblem="paw", market=False,
       faction="raccoons", accent="#aeb6bf", flavor="It was just lying there. In your house.")
action("raise_the_dead", "Raise the Dead", 1, "<recruit> 2 Dead Militia into one of your armies.",
       play={"ap": 1, "food": 2}, effect={"recruit": {"unit": "dead_militia", "count": 2}}, buy={"food": 2},
       view="army", emblem="skull", market=False, faction="zombie_fungus", accent="#1e8449",
       flavor="Nobody stays down in the Fungal Crypt.")
action("spore_bloom", "Spore Bloom", 1, "Give one army +2 <supply> and <heal> its units by 1.",
       play={"ap": 1}, effect={"supply_army": 2, "heal_army": 1}, buy={"food": 2}, view="army", emblem="mushroom",
       market=False, faction="zombie_fungus", accent="#1e8449", flavor="Breathe deep. Deeper.")
action("mycelial_network", "Mycelial Network", 1, "<draw> 2 cards.", play={"ap": 1, "food": 1}, effect={"draw": 2},
       buy={"food": 2}, emblem="mushroom", market=False, faction="zombie_fungus", accent="#1e8449",
       flavor="Every root is listening.")
action("shambling_horde", "Shambling Horde", 2, "<move> an army 1 tile and <recruit> 1 Dead Militia into it.",
       play={"ap": 1, "food": 2}, effect={"move": 1, "recruit": {"unit": "dead_militia", "count": 1}}, buy={"food": 3},
       view="map", emblem="skull", market=False, faction="zombie_fungus", accent="#1e8449",
       flavor="They pick up stragglers. Literally.")
action("message_to_the_nation", "Message to the Nation", 2, "Gain 2 <ap>.", play={"food": 1}, effect={"gain": {"ap": 2}},
       buy={"food": 3}, emblem="scroll", market=False, faction="cat_republic", accent="#c0392b",
       flavor="'My fellow felines...'")
action("nationalist_rally", "Hold a Nationalist Rally", 2, "Gain 2 <ap> and <draw> 1.", play={"food": 2},
       effect={"gain": {"ap": 2}, "draw": 1}, buy={"food": 4}, emblem="flag", market=False, faction="cat_republic",
       accent="#c0392b", flavor="Purr for the Republic!")
action("nationalize_industry", "Nationalize Industry", 2, "<draw> 3 cards.", play={"ap": 2}, effect={"draw": 3},
       buy={"food": 4}, emblem="anvil", market=False, faction="cat_republic", accent="#c0392b",
       flavor="The yarn mills belong to the people now.")
action("censor_the_press", "Censor the Press", 1, "<destroyed>: remove up to 3 Propaganda Pamphlets from your hand and discard pile.",
       play={"ap": 1}, effect={"purge_clog": 3}, buy={"food": 2}, view="deck", emblem="scroll", market=False,
       faction="cat_republic", accent="#c0392b", flavor="Print less. Purr more.")
action("propaganda_pamphlet", "Propaganda Pamphlet", 0, "Cannot be played. The people are unhappy about the war.",
       play={}, effect={"unplayable": True}, buy={}, emblem="scroll", market=False, faction="cat_republic",
       accent="#7b7d7d", flavor="'WAR IS BAD (FOR THE ECONOMY)'")
action("forge_steel", "Forge Steel", 2, "Convert 2 <wood> + 2 <metal> into 1 <steel>, up to twice.",
       play={"ap": 1}, effect={"convert": {"from": {"wood": 2, "metal": 2}, "to": {"steel": 1}, "times": 2}},
       buy={"metal": 2}, emblem="anvil", market=False, faction="mole_guild", accent="#b7950b",
       flavor="Mole guild secret #1: hit it harder.")
action("deep_dig", "Deep Dig", 1, "Gain 2 <metal>.", play={"ap": 1, "food": 1}, effect={"gain": {"metal": 2}},
       buy={"food": 2}, emblem="anvil", market=False, faction="mole_guild", accent="#b7950b",
       flavor="Down is the only direction that matters.")
action("tunnel_march", "Tunnel March", 2, "<move> an army up to 3 revealed tiles — underground.",
       play={"ap": 1, "food": 2}, effect={"move": 3}, buy={"food": 3}, view="map", emblem="boot", market=False,
       faction="mole_guild", accent="#b7950b", flavor="Surprise! (From below.)")

FACTIONS = {
    "raccoons": dict(
        title="Greedy Raccoons", accent="#95a5a6", start_tile="raccoon_den", emblem="coin",
        description="Masked merchants who trade in salt. Few action points, but everything is for sale — including your own hand.",
        palace=dict(title="The Glittering Trash Heap", ap=2, food=3, supply=2),
        start=dict(food=4, wood=3, salt=10),
        deck={"scout_the_woods": 2, "march": 1, "forage": 1, "trade_caravan": 2, "claim_land": 1,
              "salt_for_time": 2, "midnight_pawn_shop": 1, "dig_salt_mine": 1, "sticky_fingers": 1},
        army={"raccoon_bandits": 3, "badger_baggage": 1}, hooks={}),
    "zombie_fungus": dict(
        title="Zombie Fungus", accent="#27ae60", start_tile="fungal_crypt", emblem="mushroom",
        description="A spreading mycelium that raises cheap hordes of the dead and feeds on every battle.",
        palace=dict(title="The Spore Throne", ap=3, food=4, supply=2),
        start=dict(food=6, wood=2),
        deck={"scout_the_woods": 1, "march": 2, "forage": 1, "claim_land": 1, "trade_caravan": 1,
              "raise_the_dead": 3, "spore_bloom": 1, "mycelial_network": 1, "shambling_horde": 1},
        army={"dead_militia": 4, "fungal_shambler": 1, "spore_drifters": 1}, hooks={"combat_food": 3}),
    "cat_republic": dict(
        title="Cat Republic", accent="#e74c3c", start_tile="cat_capitol", emblem="paw",
        description="Brilliant bureaucrats with powerful action cards — but the population hates war. Every military act clogs your deck with Propaganda Pamphlets.",
        palace=dict(title="The Hall of the People", ap=1, food=4, supply=2),
        start=dict(food=6, wood=3),
        deck={"message_to_the_nation": 2, "nationalist_rally": 1, "nationalize_industry": 1, "censor_the_press": 1,
              "scout_the_woods": 2, "march": 1, "claim_land": 1, "trade_caravan": 2, "forage": 1},
        army={"republican_guard": 3, "sparrow_slingers": 1, "badger_baggage": 1},
        hooks={"military_clog": 2, "clog_card": "propaganda_pamphlet"}),
    "mole_guild": dict(
        title="Mole Guild", accent="#b7950b", start_tile="mole_warrens", emblem="anvil",
        description="Master miners who dig up metal and forge it into steel, unlocking the priciest cards early. Mediocre at everything else.",
        palace=dict(title="The Undermarket", ap=3, food=3, metal=2, supply=2),
        start=dict(food=5, wood=4, metal=2),
        deck={"forge_steel": 2, "deep_dig": 2, "tunnel_march": 1, "scout_the_woods": 2, "forage": 2,
              "claim_land": 1, "trade_caravan": 2},
        army={"mole_miners": 3, "badger_baggage": 1}, hooks={}),
}

TILES = {
    # id: (title, ring, weight, color, nodes, neutrals, features, extra)
    "birch_meadow": ("Birch Meadow", [2, 3], 3, "#7dab55", {"birch_copse": 1, "berry_bushes": 1}, {}, ["tree", "flower"], {}),
    "berry_thicket": ("Berry Thicket", [2, 3], 3, "#6f9a4a", {"berry_bushes": 2}, {"wolf_pack": 1}, ["bush", "bush"], {}),
    "mossy_hollow": ("Mossy Hollow", [3, 3], 2, "#5f8f4f", {"birch_copse": 1}, {}, ["tree", "rock"], {}),
    "reed_marsh": ("Reed Marsh", [2, 3], 2, "#5b8a6b", {"fishing_pond": 1}, {"wolf_pack": 1}, ["pond", "flower"], {}),
    "salt_flats": ("Salt Flats", [2, 3], 2, "#c9c3a8", {"salt_lick": 1}, {"wolf_pack": 1}, ["crystal", "rock"], {}),
    "stony_ridge": ("Stony Ridge", [2, 3], 2, "#8a8f78", {"iron_seam": 1}, {"crow_bandits": 1}, ["rock", "rock"], {}),
    "bandit_crossing": ("Bandit Crossing", [3, 3], 1, "#7c8a55", {"berry_bushes": 1, "birch_copse": 1}, {"crow_bandits": 1}, ["tree", "ruin"], {}),
    "old_oak_grove": ("Old Oak Grove", [2, 2], 3, "#3f7f3a", {"old_oaks": 1, "berry_bushes": 1}, {"crow_bandits": 1}, ["tree", "tree"], {}),
    "mushroom_glade": ("Mushroom Glade", [1, 2], 3, "#8c7a5b", {"mushroom_field": 1}, {"crow_bandits": 1}, ["field", "bush"], {}),
    "iron_creek": ("Iron Creek", [2, 2], 2, "#6d8a7a", {"iron_seam": 1, "fishing_pond": 1}, {"coalition_patrol": 1}, ["pond", "rock"], {}),
    "wisp_bog": ("Will-o'-Wisp Bog", [2, 2], 2, "#4d6b5a", {"fishing_pond": 1, "salt_lick": 1}, {"wolf_pack": 2}, ["pond", "flower"], {}),
    "amber_vale": ("Amber Vale", [1, 1], 2, "#b08d3c", {"old_oaks": 1, "mushroom_field": 1}, {"bandit_warband": 1}, ["tree", "field"], {}),
    "deep_lode_canyon": ("Deep Lode Canyon", [1, 1], 2, "#7a6a5a", {"deep_lode": 1, "iron_seam": 1}, {"bandit_warband": 1}, ["rock", "rock"], {}),
    "elder_grove": ("Elder Grove", [1, 1], 2, "#2e6b34", {"old_oaks": 2, "mushroom_field": 1}, {"awakened_grove": 1}, ["tree", "tree", "flower"], {}),
    "hive_cliffs": ("Hive Cliffs", [1, 2], 2, "#a8843f", {"wild_hive": 1, "salt_lick": 1, "iron_seam": 1}, {"coalition_patrol": 1}, ["rock", "flower"], {}),
    # Center & faction starts
    "heartwood": ("The Heartwood", [0, 0], 1, "#d4ac0d", {}, {"heartwood_wardens": 1}, ["tree", "flower", "ruin"],
                  {"center": True, "integrable": False, "model": "great_oak",
                   "description": "Hold the Heartwood at the end of a round to earn a point toward the crown."}),
    "raccoon_den": ("Raccoon Den", [], 1, "#8f9a7a", {"berry_bushes": 1, "salt_lick": 1, "birch_copse": 1}, {}, ["bush", "crystal"],
                    {"start_tile": True, "model": "palace", "building_slots": 3}),
    "fungal_crypt": ("Fungal Crypt", [], 1, "#4a5d3a", {"berry_bushes": 2, "birch_copse": 1}, {}, ["field", "ruin"],
                     {"start_tile": True, "model": "palace", "building_slots": 3}),
    "cat_capitol": ("Cat Capitol", [], 1, "#9a7d5a", {"berry_bushes": 1, "birch_copse": 1, "fishing_pond": 1}, {}, ["pond", "flower"],
                    {"start_tile": True, "model": "palace", "building_slots": 3}),
    "mole_warrens": ("Mole Warrens", [], 1, "#7a6248", {"iron_seam": 2, "berry_bushes": 1}, {}, ["rock", "rock"],
                     {"start_tile": True, "model": "palace", "building_slots": 3}),
}

EVENTS = {
    "abandoned_camp": ("Abandoned Camp", [2, 3], 3, "Cold ashes, torn tents — and someone left in a hurry.", [
        dict(label="Loot the tents", reward={"food": 3}),
        dict(label="Search thoroughly", cost={"food": 1}, reward={"wood": 2, "metal": 1}, spawn_neutrals={"wolf_pack": 1},
             description="The noise draws a wolf pack."),
        dict(label="Leave it be", draw=1, description="Better safe. Draw a card."),
    ]),
    "lost_merchant": ("Lost Merchant", [2, 3], 3, "A raccoon peddler, hopelessly lost, cart piled high.", [
        dict(label="Trade fairly", cost={"food": 3}, reward={"salt": 4, "metal": 1}),
        dict(label="Rob him", reward={"salt": 6}, spawn_neutrals={"crow_bandits": 1}, description="His crow bodyguards take offence."),
        dict(label="Escort him home", draw=2, description="He tells you everything he knows. Draw 2."),
    ]),
    "rich_glade": ("Rich Glade", [2, 3], 3, "Sunlight, clover and fat bumblebees.", [
        dict(label="Harvest carefully", cost={"ap": 1, "food": 2}, reward={"wood": 4, "food": 2}),
        dict(label="Press deeper", cost={"ap": 1, "food": 2}, reward={"metal": 3}, draw=1, spawn_neutrals={"wolf_pack": 2}),
        dict(label="Just rest", reward={"food": 1}),
    ]),
    "wolf_den": ("Wolf Den", [2, 3], 2, "Yellow eyes in the dark. Cubs tumble at the entrance.", [
        dict(label="Sneak past", description="Nothing gained, nothing lost."),
        dict(label="Tame the cubs", cost={"food": 4}, recruit={"grey_wolf": 2}, description="Two wolves join your nearest army."),
        dict(label="Raid the den", reward={"food": 5}, spawn_neutrals={"wolf_pack": 2}),
    ]),
    "bandit_toll": ("Bandit Toll", [2, 3], 2, "A rope across the path and a crow in a feathered hat. 'Toll's due.'", [
        dict(label="Pay the toll", cost={"food": 2}, clear_neutrals=True, description="The garrison here lets you pass — they leave."),
        dict(label="Refuse", spawn_neutrals={"crow_bandits": 1}, description="More crows arrive."),
        dict(label="Bribe them to fight for you", cost={"salt": 6}, recruit={"crow_bandit": 2}, clear_neutrals=True),
    ]),
    "ruined_shrine": ("Ruined Shrine", [1, 3], 2, "A moss-eaten altar to a forgotten forest king.", [
        dict(label="Pray", reward={"ap": 1}, draw=1),
        dict(label="Pry out the gems", reward={"metal": 2, "salt": 3}, spawn_neutrals={"coalition_patrol": 1},
             description="A Coalition patrol was watching the shrine."),
    ]),
    "honey_trove": ("Wild Hive", [1, 3], 2, "A hollow oak dripping with golden honey. Buzzing intensifies.", [
        dict(label="Smoke them out", cost={"wood": 1}, reward={"food": 5}),
        dict(label="Grab and run", reward={"food": 3}, spawn_neutrals={"wolf_pack": 1}, description="The bears were here first."),
        dict(label="Befriend the bees", cost={"food": 2}, cards=["bounty_of_the_wild"]),
    ]),
    "ancient_forge": ("Ancient Forge", [1, 2], 2, "A mole-built forge, still warm after a hundred years.", [
        dict(label="Rekindle it", cost={"wood": 4}, reward={"steel": 2}),
        dict(label="Salvage the ironwork", reward={"metal": 3}),
        dict(label="Copy the designs", cost={"food": 2}, cards=["smelters_secret"]),
    ]),
    "coalition_deserters": ("Coalition Deserters", [1, 2], 2, "Three footmen in torn lion tabards, hiding from their own army.", [
        dict(label="Recruit them", cost={"food": 4}, recruit={"coalition_footman": 2}),
        dict(label="Interrogate them", draw=2),
        dict(label="Turn them in for a bounty", reward={"salt": 4, "metal": 1}),
    ]),
    "hollow_king_tomb": ("Tomb of the Hollow King", [1, 1], 2, "The last Rex Silvae sleeps here. So do his guards.", [
        dict(label="Loot the tomb", reward={"steel": 1, "metal": 2}, spawn_neutrals={"bandit_warband": 1},
             description="Grave-robbers were already inside."),
        dict(label="Pay respects", reward={"ap": 2}),
        dict(label="Claim his crown-cards", cost={"food": 3, "metal": 1}, cards=["royal_proclamation"]),
    ]),
    "sacred_spring": ("Sacred Spring", [1, 2], 2, "Clear water bubbling from white stones. The forest feels calmer here.", [
        dict(label="Bottle the water", reward={"food": 3}),
        dict(label="Consecrate the land", cost={"ap": 1, "food": 2}, integrate=True,
             description="If no enemy stands here, the tile becomes yours."),
    ]),
    "owl_parliament": ("Parliament of Owls", [1, 2], 2, "Forty owls, one tree, zero agreement.", [
        dict(label="Seek wisdom", cost={"food": 2}, draw=3),
        dict(label="Seek allies", cost={"food": 3, "metal": 1}, recruit={"owl_sentinels": 1}),
        dict(label="Leave quietly", reward={"wood": 1}),
    ]),
    "grove_awakens": ("The Grove Awakens", [1, 2], 2, "The trees are... moving?", [
        dict(label="Bow respectfully", reward={"wood": 2}),
        dict(label="Harvest the elder trees", reward={"wood": 6}, spawn_neutrals={"awakened_grove": 1}),
    ]),
    "fairy_ring": ("Fairy Ring", [1, 3], 1, "A perfect circle of glowing mushrooms.", [
        dict(label="Step inside", cards=["moonlit_blitz"], spawn_neutrals={"wolf_pack": 1},
             description="You wake up somewhere else, holding a strange card."),
        dict(label="Walk around it", reward={"food": 2}),
    ]),
    "mole_prospectors": ("Mole Prospectors", [2, 3], 2, "A team of moles surveying the ground with tiny brass instruments.", [
        dict(label="Buy their maps", cost={"food": 2}, cards=["prospectors_lantern"]),
        dict(label="Hire them", cost={"food": 3}, reward={"metal": 3}),
        dict(label="Wave goodbye", reward={"food": 1}),
    ]),
}


# ======================================================================== WRITE

def main() -> None:
    write("rules.toml", f"""
# Global tunables (GameDesignSpec §16). Lobby settings may override some.
[Settings]
map_radius = 3
win_points = 5
max_combat_rounds = 5
reserve_slots = 2
building_slots = 2

[Market]
action = 5
unit = 4
building = 3

[Coalition]
army = "coalition"
# Only march on the Heartwood while a player holds it.
only_when_contested = true

[Neutrals]
stock_rounds = 3
min_production = 2
""")

    # dice
    for did, (name, color, cat, faces, desc) in DICE.items():
        write(f"dice/{did}/config.toml", table("Required", dict(name=name, color=color, category=cat, faces=faces, description=desc)))

    # nodes
    for nid, (title, kind, shape, color, prod) in NODES.items():
        write(f"tiles/nodes/{nid}/config.toml",
              table("Required", dict(title=title, kind=kind, shape=shape, color=color)) + "\n" + table("Production", prod))

    # units
    for uid, (title, cls, hp, melee, ranged, accent, flavor) in NEUTRAL_UNITS.items():
        UNITS[uid] = (title, 2, cls, hp, 0, melee, ranged, {"food": 3}, accent, False, 1, "neutral", flavor)
    for uid, (title, tier, cls, hp, supply, melee, ranged, recruit, accent, market, copies, faction, flavor) in UNITS.items():
        dice_txt = ", ".join(f"{n}× {DICE[d][0]}" for d, n in {**melee, **ranged}.items()) or "no dice"
        desc = f"{cls.title()} · {hp} HP · supply {supply:+d} · {dice_txt}"
        cfg = table("Required", dict(title=title, description=desc, tier=tier, ilustration="./ilustration.png",
                                     accent=accent, **{"class": cls}, flavor=flavor, market=market, copies=copies,
                                     faction=faction))
        cfg += "\n[Stats]\n" + f"hp = {hp}\nsupply = {supply}\nmelee_dice = {toml_val(melee)}\nranged_dice = {toml_val(ranged)}\n"
        cfg += "\n" + table("Recruit", recruit)
        write(f"unit_cards/cards/{uid}/config.toml", cfg)
        illustration(ROOT / f"unit_cards/cards/{uid}/ilustration.png", accent, uid, "shield" if cls == "melee" else ("house" if cls == "supply" else "eye"))

    for sid, (title, units, per_round, per_two) in NEUTRAL_STACKS.items():
        cfg = table("Required", dict(title=title)) + "\n" + table("Units", units)
        if per_round or per_two:
            cfg += "\n[Scaling]\n"
            if per_round:
                cfg += f"per_round = {toml_val(per_round)}\n"
            if per_two:
                cfg += f"per_two_rounds = {toml_val(per_two)}\n"
        cfg += "\n" + table("banner", dict(color="#7f8c8d" if not sid.startswith("coalition") else "#922b21"))
        write(f"unit_cards/neutral_armies/{sid}/config.toml", cfg)

    # buildings
    for bid, (title, tier, build, prod, upkeep, bonus, accent, market, copies, faction, desc, flavor) in BUILDINGS.items():
        cfg = table("Required", dict(title=title, description=desc, tier=tier, ilustration="./ilustration.png",
                                     accent=accent, flavor=flavor, market=market, copies=copies, faction=faction))
        cfg += "\n" + table("Build", build) + "\n" + table("Production", prod)
        if upkeep:
            cfg += "\n" + table("Upkeep", upkeep)
        if bonus:
            cfg += "\n" + table("Bonus", dict(node_kind=bonus[0], **bonus[1]))
        write(f"building_cards/cards/{bid}/config.toml", cfg)
        illustration(ROOT / f"building_cards/cards/{bid}/ilustration.png", accent, bid, "house")

    # action cards
    for cid, c in A.items():
        cfg = table("Required", dict(title=c["title"], description=c["desc"], tier=c["tier"], ilustration="./ilustration.png",
                                     accent=c["accent"], view=c["view"], flavor=c["flavor"], market=c["market"],
                                     copies=c["copies"], faction=c["faction"]))
        cfg += "\n[Play]\n" + "".join(f"{k} = {toml_val(v)}\n" for k, v in c["play"].items())
        cfg += "\n" + table("Effect", c["effect"])
        cfg += "\n[Buy]\n" + "".join(f"{k} = {toml_val(v)}\n" for k, v in c["buy"].items())
        write(f"action_cards/cards/{cid}/config.toml", cfg)
        illustration(ROOT / f"action_cards/cards/{cid}/ilustration.png", c["accent"], cid, c["emblem"])

    # factions
    for fid, f in FACTIONS.items():
        cfg = table("Required", dict(title=f["title"], description=f["description"], start_tile=f["start_tile"],
                                     accent=f["accent"], ilustration="./ilustration.png"))
        cfg += "\n" + table("Palace", f["palace"]) + "\n" + table("Start", f["start"])
        cfg += "\n[Settings]\ndraw_per_round = 5\n"
        cfg += "\n[StartingDeck]\ncards = " + toml_val(f["deck"]) + "\n"
        cfg += "\n[StartingArmy]\nunits = " + toml_val(f["army"]) + "\n"
        cfg += "\n" + table("Hooks", f["hooks"]) if f["hooks"] else ""
        write(f"factions/{fid}/config.toml", cfg)
        illustration(ROOT / f"factions/{fid}/ilustration.png", f["accent"], fid, f["emblem"])
        assert sum(f["deck"].values()) == 12, (fid, sum(f["deck"].values()))

    # tiles
    for tid, (title, ring, weight, color, nodes, neutrals, features, extra) in TILES.items():
        req = dict(title=title, ring=ring, weight=weight, color=color, ilustration="./ilustration.png")
        req.update(extra)
        cfg = table("Required", req) + "\n" + table("Nodes", nodes) + "\n" + table("Neutrals", neutrals)
        write(f"tiles/tiles/{tid}/config.toml", cfg)
        tile_texture(ROOT / f"tiles/tiles/{tid}/ilustration.png", color, tid, features)

    # events
    for eid, (title, ring, weight, desc, options) in EVENTS.items():
        cfg = table("Required", dict(title=title, description=desc, ring=ring, weight=weight))
        for o in options:
            cfg += "\n[[Option]]\n" + "".join(f"{k} = {toml_val(v)}\n" for k, v in o.items())
        write(f"events/{eid}/config.toml", cfg)

    # shared art
    reverse_art(ROOT / "tiles/reverse_art.png", "#2f4a32")
    for kind, col in (("action_cards", "#3b5a40"), ("unit_cards", "#5a3b3b"), ("building_cards", "#4a4a5a")):
        reverse_art(ROOT / f"{kind}/reverse_art.png", col)
    icons = {"ap": ("bolt", "#f1c40f"), "food": ("mushroom", "#e67e22"), "wood": ("tree", "#a9744f"),
             "metal": ("anvil", "#aab7b8"), "steel": ("crystal", "#5dade2"), "salt": ("crystal", "#f5f0e6"),
             "draw": ("scroll", "#48c9b0"), "supply": ("house", "#bb8fce"), "hp": ("shield", "#e74c3c"),
             "star": ("star", "#f7dc6f"), "win": ("star", "#d4ac0d"),
             "move": ("boot", "#a3e4d7"), "recruit": ("flag", "#f1948a"), "build": ("house", "#d4ac0d"),
             "explore": ("eye", "#f8c471"), "integrate": ("flag", "#58d68d"), "destroyed": ("skull", "#e74c3c"),
             "discard": ("discard", "#e74c3c"), "store": ("chest", "#85c1e9"), "heal": ("cross", "#82e0aa")}
    for name, (emb, col) in icons.items():
        icon(ROOT / f"ui/icons/{name}.png", emb, col)

    # fonts (DejaVu, Bitstream Vera license) — copied from the system if present
    fonts = ROOT / "ui/fonts"
    fonts.mkdir(parents=True, exist_ok=True)
    for name in ("DejaVuSans.ttf", "DejaVuSans-Bold.ttf", "DejaVuSerif-Bold.ttf"):
        if (fonts / name).exists():
            continue
        for cand in list(Path("/nix/store").glob("*dejavu-fonts-2*/share/fonts/truetype/" + name)) + \
                    [Path("/usr/share/fonts/truetype/dejavu") / name, Path("/usr/share/fonts/TTF") / name]:
            if cand.exists():
                shutil.copy(cand, fonts / name)
                break

    write("ui/config.toml", r"""
# Rex Silvae — presentation settings. Every value is optional (defaults apply).
# The server reads this at startup and sends it to every client, browsers included.
# Restart the server after editing.

[hand]
card_scale = 0.42          # size of cards held in your hand
hover_scale = 1.3          # extra scale while the mouse is over a hand card
hover_lift = 0.42          # how far a hovered hand card rises
spacing = 0.48             # gap between hand cards (shrinks for big hands)
fan_degrees = 3.2          # fan tilt per card
height = -1.24             # vertical position; more negative = more hidden
stored_card_scale = 0.36   # stored (off-hand) cards on the right
stored_hover_scale = 1.5

[market]
hover_scale = 1.25         # extra scale of a hovered market card
hover_lift = 0.6           # how far it rises toward the camera
card_spacing = 1.18        # distance between cards in a row (card widths)
row_spacing = 2.15         # distance between the three rows

[deck]
hover_scale = 1.25
hover_lift = 0.6
card_spacing = 1.1
row_spacing = 2.3

[army]
hover_scale = 1.4
hover_lift = 0.8
cascade = 0.22             # visible strip of each stacked unit card
row_width = 20.0           # max width of a row of army plates

[camera]
map_distance = 13.0
market_distance = 9.5
deck_distance = 11.0
army_distance = 12.0
min_distance = 4.0         # closest zoom
max_distance = 28.0        # zooming out past this returns to the Overview
pan_speed = 1.0
zoom_speed = 1.0
transition_time = 1.0      # higher = slower view changes

[animation]
speed = 1.0                # base speed; the in-game +/- buttons adjust it further
deal_interval = 0.28       # seconds between cards when a new hand is dealt
round_end_deck_seconds = 2.6
tile_flip_seconds = 1.1
hover_speed = 12.0         # how snappily hovered cards move

[notifications]
max_visible = 6
info_seconds = 3.5
warning_seconds = 5.0
error_seconds = 6.0
show_other_players = true  # show "X played Y" messages
""")

    write("README.md", """
# Rex Silvae assets

Everything the game reads at runtime lives here. Add a folder with a
`config.toml` (and optionally `ilustration.png`) to add content — no code changes.

| Folder | Contents |
|---|---|
| `rules.toml` | global tunables (map radius, win points, market sizes, Coalition) |
| `factions/<id>/` | palace production, start tile, starting deck & army, hooks |
| `tiles/tiles/<id>/` | tile pools by ring, nodes, neutral garrisons, top texture |
| `tiles/nodes/<id>/` | resource nodes (`kind`, `shape`, production, optional `models/*.glb`) |
| `dice/<id>/` | named dice: color + faces (0/1/2 stars) |
| `unit_cards/cards/<id>/` | units: class, HP, supply, dice, recruit cost |
| `unit_cards/neutral_armies/<id>/` | neutral stacks; `coalition` has `[Scaling]` |
| `building_cards/cards/<id>/` | buildings: build cost, production, upkeep, node bonus |
| `action_cards/cards/<id>/` | action cards: `[Play]` cost, `[Effect]`, `[Buy]` market price |
| `events/<id>/` | exploration events with 2+ `[[Option]]`s |
| `ui/config.toml` | presentation: card/hover sizes per view, camera, animation, notifications |
| `ui/icons`, `ui/fonts` | material icons and fonts (DejaVu, Bitstream Vera license) |

## Action card effect keys

`move`, `explore`, `integrate`, `gain`, `gain_per_tile`, `convert = {from, to, times}`,
`draw`, `discard`, `boosters = {tier, count}`, `store_card`, `destroy_from_deck`,
`buy_from_market = {kind, discount = {wood = 2, ...}}`, `recruit = {unit, count}`, `raise_army`, `build`,
`heal_army`, `supply_army`, `sell_cards = {to, multiplier}`, `steal`, `purge_clog`,
`destroy_itself`, `unplayable`, `military`, `faction_hook`.

Description text supports `<ap> <food> <wood> <metal> <steel> <salt> <discard> <draw>
<move> <destroyed> <integrate> <explore> <supply> <recruit> <build> <store> <heal>`.

Regenerate missing placeholder files with `python3 tools/generate_assets.py`
(`--force` overwrites).
""")
    print(f"assets written to {ROOT}")


if __name__ == "__main__":
    main()
