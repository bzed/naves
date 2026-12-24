# SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
# SPDX-License-Identifier: CC0-1.0
"""Mesh data to the "dayzmake-mlod" JSON that `dayzmake model import` reads.

Coordinates stay ours: metres, Z up, faces and normals outward. `dayzmake model edit --from-blender` converts them to
the axes of DayZ. Only the V coordinate is flipped, here and nowhere else. Mass is left to `model edit --mass`.
"""
import json
import math
from dataclasses import dataclass, field

Vec3 = tuple[float, float, float]

_SPECIAL_LODS = {1e13: "Geometry", 1e15: "Memory", 6e15: "View Geometry", 7e15: "Fire Geometry"}


@dataclass
class Face:
    points: tuple[int, ...]  # 3 or 4, counter-clockwise from outside
    normals: tuple[Vec3, ...]  # outward, one for each corner
    uvs: tuple[tuple[float, float], ...]  # v = 0 at the bottom of the picture
    texture: str
    material: str
    part: str | None = None  # "component01" and so on


@dataclass
class Mesh:
    points: list[Vec3]  # metres, Z up
    faces: list[Face]


@dataclass
class Lod:
    resolution: float
    mesh: Mesh
    properties: dict[str, str] = field(default_factory=dict)
    selections: dict[str, tuple[list[int], list[int]]] = field(default_factory=dict)  # points, faces


def triangles(mesh: Mesh) -> int:
    """The number of triangles; a quad counts as two."""
    return sum(len(f.points) - 2 for f in mesh.faces)


def to_json(lods: list[Lod]) -> str:
    """The model as text, one LOD on each line. The same input gives the same text.

    Raises ValueError for a value that is not finite, a normal without a direction, a face whose corners fall
    together, or a selection that has the name of a part.
    """
    head = json.dumps({"format": "dayzmake-mlod", "format_version": 1, "version": 257})
    body = ",\n".join(json.dumps(_lod(lod), allow_nan=False) for lod in lods)
    return f'{head[:-1]}, "lods": [\n{body}\n]}}\n'


def _rounded(values, digits):
    if not all(math.isfinite(v) for v in values):
        raise ValueError(f"not a finite value in {tuple(values)}")
    # "+ 0.0" turns -0.0 into 0.0
    return tuple(round(float(v), digits) + 0.0 for v in values)


def _normal(normal):
    rounded = _rounded(normal, 4)
    length = math.hypot(*rounded)
    if length == 0.0:
        raise ValueError(f"a normal without a direction: {tuple(normal)}")
    return tuple(v / length for v in rounded)


def _lod(lod):
    points, normals = {}, {}  # value -> index, in the order of first use
    point_index = [points.setdefault(_rounded(p, 5), len(points)) for p in lod.mesh.points]
    faces, uvs, parts = [], [], {}
    for number, face in enumerate(lod.mesh.faces):
        used = [point_index[i] for i in face.points]
        if len(used) not in (3, 4) or len(set(used)) != len(used):
            raise ValueError(f"face {number} needs 3 or 4 different points, not {used}")
        corners = []
        for point, normal, (u, v) in zip(used, face.normals, face.uvs, strict=True):
            u, v = float(u), 1.0 - float(v)
            if not (math.isfinite(u) and math.isfinite(v)):
                raise ValueError(f"face {number} has a UV that is not finite")
            corners.append([point, normals.setdefault(_normal(normal), len(normals)), u, v])
            uvs.append([u, v])
        faces.append({"corners": corners, "flags": 0, "texture": face.texture, "material": face.material,
                      "spare": None})
        if face.part is not None:
            part_points, part_faces = parts.setdefault(face.part, (set(), set()))
            part_points.update(used)
            part_faces.add(number)

    selections = dict(parts)
    for name, (selected_points, selected_faces) in lod.selections.items():
        if name in selections:
            raise ValueError(f"the selection {name!r} is also the name of a part")
        selections[name] = ({point_index[i] for i in selected_points}, set(selected_faces))

    tags = [{"property": [name, value]} for name, value in sorted(lod.properties.items())]
    tags += [{"selection": {"name": name, "points": [[i, 1] for i in sorted(p)], "faces": [[i, 1] for i in sorted(f)]}}
             for name, (p, f) in sorted(selections.items())]
    tags.append({"uv_set": {"id": 0, "uvs": uvs}})

    resolution = float(lod.resolution)
    return {"resolution": resolution, "name": _SPECIAL_LODS.get(resolution, f"Resolution {resolution:g}"),
            "version": [28, 256], "flags": 0, "points": [[*p, 0] for p in points], "normals": list(normals),
            "faces": faces, "tags": tags}
