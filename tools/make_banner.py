#!/usr/bin/env python3
"""Turn the Onshape export `assets/banner/Banner.glb` into what the game loads,
in `assets/banner/game/`:

* `banner.glb` — three meshes (wooden pole, flag cloth, number layer), upright,
  scaled to game size, with texture coordinates and tangents;
* wood and cloth textures, scaled down from the material zips;
* `numbers.png` — a 10×10 sheet of army numbers 0–99 in the game font.

Needs ImageMagick. Run again after changing the model: python3 tools/make_banner.py
"""
import json
import struct
import subprocess
import tempfile
import zipfile
from pathlib import Path

ASSETS = Path(__file__).resolve().parent.parent / "assets"
SRC = ASSETS / "banner"
OUT = SRC / "game"
HEIGHT = 0.8          # banner height in game units
WOOD_TILE = 0.3       # game units per repeat of the wood texture
NUMBER_LIFT = 0.0015  # how far the number layer floats above the cloth
FONT = ASSETS / "ui/fonts/RexSilvaeDisplay.ttf"


def sub(a, b): return [x - y for x, y in zip(a, b)]
def dot(a, b): return sum(x * y for x, y in zip(a, b))
def cross(a, b): return [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]


def unit(a, fallback=(1.0, 0.0, 0.0)):
    length = dot(a, a) ** 0.5
    return [x / length for x in a] if length > 1e-12 else list(fallback)


def read_parts() -> dict:
    """{node name: (positions, normals, triangles)} of the source model."""
    data = (SRC / "Banner.glb").read_bytes()
    json_length = struct.unpack("<I", data[12:16])[0]
    doc = json.loads(data[20:20 + json_length])
    blob = data[28 + json_length:]

    def read(index):
        acc = doc["accessors"][index]
        view = doc["bufferViews"][acc["bufferView"]]
        fmt = {5126: "f", 5125: "I", 5123: "H", 5121: "B"}[acc["componentType"]]
        width = {"SCALAR": 1, "VEC2": 2, "VEC3": 3}[acc["type"]]
        size = width * struct.calcsize(fmt)
        start = view.get("byteOffset", 0) + acc.get("byteOffset", 0)
        stride = view.get("byteStride", size)
        return [list(struct.unpack_from(f"<{width}{fmt}", blob, start + i * stride)) for i in range(acc["count"])]

    parts = {}
    for node in doc["nodes"]:
        positions, normals, triangles = [], [], []
        for prim in doc["meshes"][node["mesh"]]["primitives"]:
            base = len(positions)
            positions += read(prim["attributes"]["POSITION"])
            normals += read(prim["attributes"]["NORMAL"])
            index = [i[0] + base for i in read(prim["indices"])]
            triangles += [index[i:i + 3] for i in range(0, len(index), 3)]
        parts[node["name"]] = (positions, normals, triangles)
    return parts


def upright(parts: dict) -> dict:
    """Onshape is Z-up and in metres: stand it on Y, pole at the origin, game size."""
    pole, flag = parts["Wooden base (and pole)"], parts["Flag cloth"]
    xs, ys, zs = zip(*pole[0])
    bottom, scale = min(zs), HEIGHT / (max(zs) - min(zs))
    foot = [p for p in pole[0] if p[2] < bottom + 0.001]
    cx = (min(p[0] for p in foot) + max(p[0] for p in foot)) / 2
    cy = (min(p[1] for p in foot) + max(p[1] for p in foot)) / 2
    out = {}
    for key, (positions, normals, triangles) in (("pole", pole), ("flag", flag)):
        out[key] = ([[(x - cx) * scale, (z - bottom) * scale, -(y - cy) * scale] for x, y, z in positions],
                    [unit([x, z, -y]) for x, y, z in normals], triangles)
    return out


def vertices(positions, normals, triangles, uv_of):
    """Unshare vertices per triangle and give each a UV and tangent.
    `uv_of(point, face_normal)` returns (uv, direction of +u, direction of +v)."""
    pos, nor, uvs, tan = [], [], [], []
    for tri in triangles:
        a, b, c = (positions[i] for i in tri)
        face = unit(cross(sub(b, a), sub(c, a)))
        for i in tri:
            n = normals[i]
            uv, along_u, along_v = uv_of(positions[i], face)
            t = unit(sub(along_u, [x * dot(n, along_u) for x in n]), cross(n, [0, 0, 1]))
            w = 1.0 if dot(cross(n, t), along_v) < 0 else -1.0
            pos.append(positions[i])
            nor.append(n)
            uvs.append(uv)
            tan.append(t + [w])
    return pos, nor, uvs, tan


def write_glb(path: Path, meshes: list) -> None:
    blob, views, accessors, out_meshes = bytearray(), [], [], []

    def add(rows, kind, fmt="f", bounds=False):
        flat = [v for row in rows for v in row]
        views.append({"buffer": 0, "byteOffset": len(blob), "byteLength": 4 * len(flat)})
        blob.extend(struct.pack(f"<{len(flat)}{fmt}", *flat))
        acc = {"bufferView": len(views) - 1, "componentType": 5126 if fmt == "f" else 5125, "count": len(rows), "type": kind}
        if bounds:
            acc["min"] = [min(c) for c in zip(*rows)]
            acc["max"] = [max(c) for c in zip(*rows)]
        accessors.append(acc)
        return len(accessors) - 1

    for name, (pos, nor, uvs, tan) in meshes:
        attributes = {"POSITION": add(pos, "VEC3", bounds=True), "NORMAL": add(nor, "VEC3"),
                      "TEXCOORD_0": add(uvs, "VEC2"), "TANGENT": add(tan, "VEC4")}
        indices = add([[i] for i in range(len(pos))], "SCALAR", "I")
        out_meshes.append({"name": name, "primitives": [{"attributes": attributes, "indices": indices}]})
    doc = {"asset": {"version": "2.0"}, "scene": 0, "scenes": [{"nodes": list(range(len(meshes)))}],
           "nodes": [{"mesh": i, "name": n} for i, (n, _) in enumerate(meshes)], "meshes": out_meshes,
           "accessors": accessors, "bufferViews": views, "buffers": [{"byteLength": len(blob)}]}
    text = json.dumps(doc).encode()
    text += b" " * (-len(text) % 4)
    path.write_bytes(struct.pack("<4sII", b"glTF", 2, 28 + len(text) + len(blob))
                     + struct.pack("<I4s", len(text), b"JSON") + text + struct.pack("<I4s", len(blob), b"BIN\0") + blob)


def model() -> None:
    parts = upright(read_parts())

    def wood(p, face):
        # Box projection with the grain running up the pole.
        axis = max(range(3), key=lambda i: abs(face[i]))
        u, v = {0: (1, 2), 1: (0, 2), 2: (1, 0)}[axis]
        ex, ey = [0.0] * 3, [0.0] * 3
        ex[u], ey[v] = 1.0, 1.0
        return [p[u] / WOOD_TILE, p[v] / WOOD_TILE], ex, ey

    positions, normals, triangles = parts["flag"]
    xs, ys, _ = zip(*positions)

    def cloth(p, _face):
        # Projected from the front, so the number follows the waves.
        return [(p[0] - min(xs)) / (max(xs) - min(xs)), (max(ys) - p[1]) / (max(ys) - min(ys))], [1, 0, 0], [0, -1, 0]

    front = [t for t in triangles if sum(normals[i][2] for i in t) / 3 > 0.3]
    lifted = [[p[i] + n[i] * NUMBER_LIFT for i in range(3)] for p, n in zip(positions, normals)]
    write_glb(OUT / "banner.glb", [
        ("pole", vertices(*parts["pole"], wood)),
        ("flag", vertices(positions, normals, triangles, cloth)),
        ("number", vertices(lifted, normals, front, cloth)),
    ])


def magick(*args) -> None:
    subprocess.run(["magick", *map(str, args)], check=True)


def textures(tmp: Path) -> None:
    for zip_name, stem, prefix in (("matterial.zip", "bi_stretch", "cloth"), ("wooden_texture.zip", "flamed_black_veneer", "wood")):
        with zipfile.ZipFile(SRC / zip_name) as z:
            for suffix, short in (("diff_4k.jpg", "diff"), ("nor_gl_4k.exr", "norm"), ("arm_4k.jpg", "arm")):
                raw = tmp / f"{prefix}_{short}{Path(suffix).suffix}"
                raw.write_bytes(z.read(f"textures/{stem}_{suffix}"))
                # The cloth colour is made neutral so it can take each player's colour.
                tone = ["-colorspace", "Gray", "-auto-level", "+level", "75%,100%", "-colorspace", "sRGB"] if (prefix, short) == ("cloth", "diff") else []
                magick(raw, "-resize", "512x512!", *tone, "-depth", "8", "-quality", "90", "-strip", f"{OUT / prefix}_{short}.jpg")


def numbers(tmp: Path) -> None:
    cell = 200
    # A cell is stretched over the whole flag, which is wider than tall.
    aspect = 1.56
    sheet = []
    for n in range(100):
        glyph = tmp / f"{n}.png"
        magick("-background", "none", "-font", FONT, "-pointsize", "260", "-fill", "white",
               "-stroke", "#1a120c", "-strokewidth", "7", f"label:{n}", "-trim", "+repage",
               "-resize", "x130", "-resize", f"{100 / aspect:.0f}x100%!", "-gravity", "center",
               "-extent", f"{cell}x{cell}", f"PNG32:{glyph}")
        sheet.append(glyph)
    rows = []
    for r in range(10):
        row = tmp / f"row{r}.png"
        magick(*sheet[r * 10:r * 10 + 10], "+append", f"PNG32:{row}")
        rows.append(row)
    magick(*rows, "-append", "-strip", f"PNG32:{OUT / 'numbers.png'}")


def main() -> None:
    OUT.mkdir(exist_ok=True)
    model()
    with tempfile.TemporaryDirectory() as tmp:
        textures(Path(tmp))
        numbers(Path(tmp))
    for f in sorted(OUT.iterdir()):
        print(f"{f.name}: {f.stat().st_size // 1024} KB")


if __name__ == "__main__":
    main()
