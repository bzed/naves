# SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
# SPDX-License-Identifier: CC0-1.0
"""Stems, shoot cards and collision hulls as meshes. Metres, Z up, faces and normals outward.

`tube` and `cards` leave texture and material empty for the caller to set. Only `hull` needs scipy, and imports it
itself: the rest also runs in Blender's own Python, which has none.
"""
import math
from typing import NamedTuple

from plantkit.mlod import Face, Mesh, Vec3

UvRect = tuple[float, float, float, float]  # u0, v0, u1, v1; v0 is the bottom of the picture

_WELD = 0.001  # metres
_THIN = 1e-4  # a triangle's area over the square of its longest edge


class Stem(NamedTuple):
    line: list[Vec3]  # from the foot to the tip
    radii: list[float]  # one for each point of the line; that of the tip is not used


class Shoot(NamedTuple):
    at: Vec3
    direction: Vec3
    length: float
    kind: int  # which rectangle of the sheet
    turn: float = 0.0  # radians that its cards are turned around its direction


def _add(a, b, scale=1.0):
    return tuple(x + scale * y for x, y in zip(a, b))


def _sub(a, b):
    return tuple(x - y for x, y in zip(a, b))


def _dot(a, b):
    return sum(x * y for x, y in zip(a, b))


def _cross(a, b):
    return (a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0])


def _unit(a):
    length = math.hypot(*a)
    if length == 0.0:
        raise ValueError("a direction of length zero")
    return tuple(x / length for x in a)


def _perpendicular(direction):
    return _unit(_cross(direction, (1.0, 0.0, 0.0) if abs(direction[0]) < 0.9 else (0.0, 1.0, 0.0)))


def tube(stem: Stem, sides: int, uv_m: float) -> Mesh:
    """A stem of `sides` faces around, open below, closed at the tip.

    The bark picture is `uv_m` metres long on the stem, and goes around it a whole number of times.
    """
    line, radii = stem.line, stem.radii
    if len(line) < 2 or len(radii) != len(line):
        raise ValueError("a stem needs two points or more, and one radius for each")
    if sides < 3 or not uv_m > 0.0:
        raise ValueError(f"a tube needs 3 sides or more and a bark length above 0, not {sides} and {uv_m}")
    segments = [_unit(_sub(b, a)) for a, b in zip(line, line[1:])]
    tangents = [segments[0], *(_unit(_add(a, b)) for a, b in zip(segments, segments[1:])), segments[-1]]
    around = max(1, round(2.0 * math.pi * radii[0] / uv_m))
    points, rings, along = [], [], [0.0]
    for a, b in zip(line, line[1:]):
        along.append(along[-1] + math.dist(a, b))
    side = _perpendicular(tangents[0])
    for centre, radius, tangent in zip(line[:-1], radii, tangents):
        # carried on from the last ring, so that the tube does not twist
        carried = _add(side, tangent, -_dot(side, tangent))
        # after two sharp bends it can point along the stem; then start again
        side = _unit(carried) if math.hypot(*carried) > 1e-6 else _perpendicular(tangent)
        other = _cross(tangent, side)
        ring = []
        for k in range(sides):
            angle = 2.0 * math.pi * k / sides
            normal = _add(tuple(math.cos(angle) * c for c in side), other, math.sin(angle))
            ring.append((len(points), normal))
            points.append(_add(centre, normal, radius))
        rings.append(ring)
    tip = len(points)
    points.append(tuple(line[-1]))

    def face(corners):
        index, normals, uvs = zip(*corners)
        return Face(points=index, normals=normals, uvs=uvs, texture="", material="")

    def corner(ring, k, around_k):
        index, normal = rings[ring][k % sides]
        return index, normal, (around * around_k / sides, along[ring] / uv_m)

    def apex(k):
        return tip, tangents[-1], (around * (k + 0.5) / sides, along[-1] / uv_m)

    faces = [face((corner(i, k, k), corner(i, k + 1, k + 1), corner(i + 1, k + 1, k + 1), corner(i + 1, k, k)))
             for i in range(len(rings) - 1) for k in range(sides)]
    last = len(rings) - 1
    faces += [face((corner(last, k, k), corner(last, k + 1, k + 1), apex(k))) for k in range(sides)]
    return Mesh(points, faces)


def cards(shoots: list[Shoot], crown_centre: Vec3, sheet: dict[int, UvRect], width: float,
          both_sides: bool, own_share: float = 0.0, crossed: bool = True) -> Mesh:
    """Two crossed cards for each shoot, its picture upright from the shoot's base to its tip.

    The front of a card is the side away from the crown's centre, and the normals point away from that centre, so
    that the bush is shaded as one body. `own_share`, from 0 to 1, is how much of the direction of the card's front is
    mixed in: the game hides a card where its normals stand nearly across the view. With `both_sides` each card gets a
    back with the same normals. Without `crossed` a shoot has only the first card, whose lower and
    upper edges are level if the shoot is not turned.
    """
    if not 0.0 <= own_share <= 1.0:
        raise ValueError(f"the share of a card's own normal is from 0 to 1, not {own_share}")
    points, faces = [], []
    for shoot in shoots:
        along = _unit(shoot.direction)
        flat = _cross(along, (0.0, 0.0, 1.0))
        first = _unit(flat) if math.hypot(*flat) > 1e-6 else (1.0, 0.0, 0.0)
        first = _add(tuple(math.cos(shoot.turn) * c for c in first), _cross(along, first), math.sin(shoot.turn))
        tip = _add(shoot.at, along, shoot.length)
        outward = _sub(_add(shoot.at, along, shoot.length / 2.0), crown_centre)
        u0, v0, u1, v1 = sheet[shoot.kind]
        for right in (first, _cross(along, first)) if crossed else (first,):
            # not 0: with the centre in the plane of the card, rounding must not choose the side
            if _dot(_cross(right, along), outward) < -1e-9:
                right = tuple(-c for c in right)
            corners = [_add(shoot.at, right, -width / 2.0), _add(shoot.at, right, width / 2.0),
                       _add(tip, right, width / 2.0), _add(tip, right, -width / 2.0)]
            index = tuple(range(len(points), len(points) + 4))
            points += corners
            own = _cross(right, along)
            away = (_unit(_sub(p, crown_centre)) if math.dist(p, crown_centre) > 0.0 else along for p in corners)
            normals = tuple(_unit(_add(tuple((1.0 - own_share) * c for c in n), own, own_share)) for n in away)
            front = Face(points=index, normals=normals, uvs=((u0, v0), (u1, v0), (u1, v1), (u0, v1)),
                         texture="", material="")
            faces.append(front)
            if both_sides:
                faces.append(Face(points=index[::-1], normals=normals[::-1], uvs=front.uvs[::-1],
                                  texture="", material=""))
    return Mesh(points, faces)


def hull(points: list[Vec3], part: str, material: str) -> Mesh:
    """The closed convex hull of the points, as triangles with flat normals, for a collision LOD.

    Points closer than 1 mm are one, and a point that makes a needle triangle is left out. Raises ValueError for a
    coordinate that is not finite, and when the points span no volume.
    """
    from scipy.spatial import ConvexHull, QhullError

    kept = []
    for p in points:
        if not all(math.isfinite(c) for c in p):
            raise ValueError(f"a point of {part} is not finite: {tuple(p)}")
        if all(math.dist(p, q) >= _WELD for q in kept):
            kept.append(tuple(float(c) for c in p))
    while True:
        if len(kept) < 4:
            raise ValueError(f"the points of {part} span no volume")
        try:
            result = ConvexHull(kept)
        except QhullError as error:
            raise ValueError(f"the points of {part} span no volume") from error
        thinnest, drop = _THIN, None
        for simplex in result.simplices.tolist():
            a, b, c = (kept[i] for i in simplex)
            # each edge with the corner opposite to it
            edges = ((math.dist(b, c), simplex[0]), (math.dist(c, a), simplex[1]), (math.dist(a, b), simplex[2]))
            longest, opposite = max(edges)
            ratio = math.hypot(*_cross(_sub(b, a), _sub(c, a))) / 2.0 / longest ** 2
            if ratio < thinnest:
                thinnest, drop = ratio, opposite
        if drop is None:
            break
        del kept[drop]

    used = sorted(result.vertices.tolist())
    new = {old: i for i, old in enumerate(used)}
    triangles = []
    for (a, b, c), equation in zip(result.simplices.tolist(), result.equations.tolist()):
        if _dot(_cross(_sub(kept[b], kept[a]), _sub(kept[c], kept[a])), equation[:3]) < 0.0:
            b, c = c, b
        corners = (new[a], new[b], new[c])
        first = corners.index(min(corners))
        triangles.append(corners[first:] + corners[:first])
    vertices = [kept[i] for i in used]
    faces = []
    for corners in sorted(triangles):
        a, b, c = (vertices[i] for i in corners)
        normal = _unit(_cross(_sub(b, a), _sub(c, a)))
        faces.append(Face(points=corners, normals=(normal,) * 3, uvs=((0.0, 0.0),) * 3, texture="",
                          material=material, part=part))
    return Mesh(vertices, faces)
