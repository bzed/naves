# SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
# SPDX-License-Identifier: CC0-1.0
"""Stems, shoot cards, cones, far pictures and collision hulls as meshes. Metres, Z up, faces and normals outward.

All but the hulls leave texture and material empty for the caller to set (`mlod.dressed`). Only `hull` needs scipy, and
imports it itself: the rest also runs in Blender's own Python, which has none.
"""
import math
from typing import NamedTuple

from plantkit.mlod import Face, Mesh, Vec3, join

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


def cross(a: Vec3, b: Vec3) -> Vec3:
    return (a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0])


def unit(a: Vec3) -> Vec3:
    length = math.hypot(*a)
    if length == 0.0:
        raise ValueError("a direction of length zero")
    return tuple(x / length for x in a)


def _perpendicular(direction):
    return unit(cross(direction, (1.0, 0.0, 0.0) if abs(direction[0]) < 0.9 else (0.0, 1.0, 0.0)))


def tube(stem: Stem, sides: int, uv_m: float) -> Mesh:
    """A stem of `sides` faces around, open below, closed at the tip.

    The bark picture is `uv_m` metres long on the stem, and goes around it a whole number of times.
    """
    line, radii = stem.line, stem.radii
    if len(line) < 2 or len(radii) != len(line):
        raise ValueError("a stem needs two points or more, and one radius for each")
    if sides < 3 or not uv_m > 0.0:
        raise ValueError(f"a tube needs 3 sides or more and a bark length above 0, not {sides} and {uv_m}")
    segments = [unit(_sub(b, a)) for a, b in zip(line, line[1:])]
    tangents = [segments[0], *(unit(_add(a, b)) for a, b in zip(segments, segments[1:])), segments[-1]]
    around = max(1, round(2.0 * math.pi * radii[0] / uv_m))
    points, rings, along = [], [], [0.0]
    for a, b in zip(line, line[1:]):
        along.append(along[-1] + math.dist(a, b))
    side = _perpendicular(tangents[0])
    for centre, radius, tangent in zip(line[:-1], radii, tangents):
        # carried on from the last ring, so that the tube does not twist
        carried = _add(side, tangent, -_dot(side, tangent))
        # after two sharp bends it can point along the stem; then start again
        side = unit(carried) if math.hypot(*carried) > 1e-6 else _perpendicular(tangent)
        other = cross(tangent, side)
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


class Twig(NamedTuple):
    line: list[Vec3]  # from inside the wood that it leaves to its end
    radii: list[float]  # one for each point of the line
    carries: int  # how many ends lie beyond it


class _Place(NamedTuple):
    """A place on the wood where a twig can leave it."""
    at: Vec3
    way: Vec3  # how the wood goes on there
    far: float  # metres along the wood to the root
    twig: int  # the number of the twig, or -1 on a stem
    along: float  # where on its twig, 0 to 1
    thick: float  # the radius of a stem here; that of a twig is not known before all twigs are there


# From where to where along a twig, as shares of its length, others can leave it. Beyond, it is already as thin as its end.
_FIRST_FORK, _LAST_FORK = 0.25, 0.80
_THICKER = 0.45  # wood that carries n ends is n to this power times as thick
# What makes one place on the wood a better start for a twig than another, against its length alone: how much a twig is to
# rise, to lead outwards and to go on in the way of the wood, as sines and cosines, and how much it counts to miss that; and
# what a metre of the way down to the root counts.
_RISE, _RISE_COUNTS = 0.45, 3.0
_OUT, _OUT_COUNTS = 0.35, 2.0
_ON, _ON_COUNTS = 0.5, 1.5
_ROOT_COUNTS = 0.25


def _bow(start, way, end, end_way, count):
    """Points of a bend from start to end that begins between `way` and straight and arrives nearly along `end_way`. It
    hardly sags."""
    far = math.dist(start, end)
    x, y, z = (0.5 * (a + b) + 0.16 * far * (w - v) for a, b, w, v in zip(start, end, way, end_way))
    middle = x, y, max(z, 0.5 * (start[2] + end[2]) - 0.05 * far)
    return [tuple((1.0 - t) ** 2 * a + 2.0 * t * (1.0 - t) * m + t * t * b for a, m, b in zip(start, middle, end))
            for t in (k / count for k in range(count + 1))]


def branching(stems: list[Stem], ends: list[tuple[Vec3, Vec3, float]], bend: float, lowest: float = 0.0) -> list[Twig]:
    """Twigs from the stems to all the ends, given as (place, way in which the shoot there goes on, radius of its twig).

    One after the other, the farthest first, each end gets a twig from the stems or from a twig that is there already: so
    there are limbs that fork, thicker the more they carry, and nothing hangs in the air. A twig rather goes on in the way
    of the wood that it leaves, rises, and leads away from the middle. It ends as thick as the shoot
    there, begins no thicker than the wood that it leaves, and is bent where it is longer than `bend`. None leaves a stem
    below the height `lowest`."""
    places = []
    for stem in stems:
        far = 0.0
        # the first part is below the ground, the last one runs out into a point
        for number, (a, b) in enumerate(zip(stem.line, stem.line[1:])):
            long, way = math.dist(a, b), unit(_sub(b, a))
            thick, thinner = stem.radii[number], stem.radii[number + 1] - stem.radii[number]
            last = number == len(stem.line) - 2
            count = max(2, round(long / 0.05))
            if number:
                places += [_Place(_add(a, way, long * k / count), way, far + long * k / count, -1, 0.0,
                                  thick + thinner * k / count)
                           for k in range(count) if not (last and k > 0.8 * count)
                           and a[2] + way[2] * long * k / count >= lowest]
            far += long if number else 0.0

    def cost(place, end):
        step = _sub(end, place.at)
        long = math.hypot(*step)
        if long < 1e-6:
            return 0.0
        step = tuple(c / long for c in step)
        flat = math.hypot(*end[:2])
        out = (step[0] * end[0] + step[1] * end[1]) / flat if flat > 0.0 else 0.0
        turn = _dot(step, place.way)
        return long * (1.0 + _RISE_COUNTS * max(0.0, _RISE - step[2]) + _OUT_COUNTS * max(0.0, _OUT - out)
                       + _ON_COUNTS * max(0.0, _ON - turn)) + _ROOT_COUNTS * place.far

    best = [min((cost(p, end), n) for n, p in enumerate(places)) for end, *_ in ends]
    waiting, lines, parents, thins = sorted(range(len(ends)), key=lambda k: -best[k][0]), [], [], []
    while waiting:
        chosen = waiting.pop(0)
        end, way, thin = ends[chosen]
        start = places[best[chosen][1]]
        long = math.dist(start.at, end)
        line = _bow(start.at, start.way, end, way, 2 if long > bend else 1)
        number, first = len(lines), len(places)
        lines.append(line)
        parents.append(start)
        thins.append(thin)
        walked, whole = 0.0, sum(math.dist(a, b) for a, b in zip(line, line[1:]))
        for a, b in zip(line, line[1:]):
            part = math.dist(a, b)
            if part > 1e-6:
                count = max(1, round(part / 0.05))
                for k in range(count):
                    along = (walked + part * (k + 1) / count) / whole
                    if _FIRST_FORK <= along <= _LAST_FORK:
                        places.append(_Place(_add(a, _sub(b, a), (k + 1) / count), unit(_sub(b, a)),
                                             start.far + along * whole, number, along, 0.0))
            walked += part
        for k in waiting:
            best[k] = min(best[k], min(((cost(p, ends[k][0]), first + n) for n, p in enumerate(places[first:])),
                                       default=best[k]))

    carried = [1] * len(lines)
    for number in reversed(range(len(lines))):
        if parents[number].twig >= 0:
            carried[parents[number].twig] += carried[number]
    twigs = []
    # the wood that a twig leaves comes before it
    for line, parent, thin, carries in zip(lines, parents, thins, carried):
        wood = _thick_at(twigs[parent.twig], parent.along) if parent.twig >= 0 else parent.thick
        first, parts = min(wood, thin * carries ** _THICKER), [math.dist(a, b) for a, b in zip(line, line[1:])]
        alongs = [sum(parts[:k]) / sum(parts) for k in range(len(line))]
        twigs.append(Twig(line, [first + (thin - first) * along for along in alongs], carries))
    return twigs


def _thick_at(twig, along):
    """The radius of a twig at a share of its length: `branching` makes it change evenly from end to end."""
    return twig.radii[0] + (twig.radii[-1] - twig.radii[0]) * along


def strip(twig: Twig, faces: int, uv_m: float) -> Mesh:
    """A twig, open at both ends. With 3 faces it is closed around; with 2 a ridge that looks like a round twig from all but
    the directions behind it; with 1 a band for the view from afar. Behind is towards the stem, where the crown hides it."""
    if faces not in (1, 2, 3):
        raise ValueError(f"a strip has 1 to 3 faces around, not {faces}")
    half = math.radians((90.0, 120.0, 180.0)[faces - 1])
    line = twig.line
    segments = [unit(_sub(b, a)) for a, b in zip(line, line[1:])]
    tangents = [segments[0], *(unit(_add(a, b)) for a, b in zip(segments, segments[1:])), segments[-1]]
    points, normals, uvs, far = [], [], [], 0.0
    for number, (at, radius, tangent) in enumerate(zip(line, twig.radii, tangents)):
        if number:
            far += math.dist(line[number - 1], at)
        # away from the stem, and a little up
        away = (at[0], at[1], 0.35 * math.hypot(at[0], at[1]) + 1e-3)
        out = _add(away, tangent, -_dot(away, tangent))
        out = unit(out) if math.hypot(*out) > 1e-6 else _perpendicular(tangent)
        side = cross(tangent, out)
        for k in range(faces + 1):
            angle = (2.0 * k / faces - 1.0) * half
            normal = _add(tuple(math.cos(angle) * c for c in out), side, math.sin(angle))
            points.append(_add(at, normal, radius))
            normals.append(normal)
            uvs.append((k / 3.0, far / uv_m))
    row = faces + 1
    found = []
    for ring in range(len(line) - 1):
        for k in range(faces):
            index = (ring * row + k, ring * row + k + 1, (ring + 1) * row + k + 1, (ring + 1) * row + k)
            found.append(Face(index, tuple(normals[i] for i in index), tuple(uvs[i] for i in index), "", ""))
    return Mesh(points, found)


def cards(shoots: list[Shoot], crown_centre: Vec3, sheet: dict[int, UvRect], width: float,
          both_sides: bool, own_share: float = 0.0, crossed: bool = True, front: Vec3 | None = None) -> Mesh:
    """Two crossed cards for each shoot, its picture upright from the shoot's base to its tip.

    The front of a card is the side away from the crown's centre, or the one that looks towards `front`, and the normals
    point away from that centre, so that the bush is shaded as one body. `own_share`, from 0 to 1, is how much of the
    direction of the card's front is mixed in: the game hides a card where its normals stand nearly across the view. With
    `both_sides` each card gets a back with the same normals. Without `crossed` a shoot has only the first card, whose lower
    and upper edges are level if the shoot is not turned.
    """
    if not 0.0 <= own_share <= 1.0:
        raise ValueError(f"the share of a card's own normal is from 0 to 1, not {own_share}")
    points, faces = [], []
    for shoot in shoots:
        along = unit(shoot.direction)
        flat = cross(along, (0.0, 0.0, 1.0))
        first = unit(flat) if math.hypot(*flat) > 1e-6 else (1.0, 0.0, 0.0)
        first = _add(tuple(math.cos(shoot.turn) * c for c in first), cross(along, first), math.sin(shoot.turn))
        tip = _add(shoot.at, along, shoot.length)
        outward = _sub(_add(shoot.at, along, shoot.length / 2.0), crown_centre)
        u0, v0, u1, v1 = sheet[shoot.kind]
        for right in (first, cross(along, first)) if crossed else (first,):
            # not 0: with the centre in the plane of the card, rounding must not choose the side
            if _dot(cross(right, along), front or outward) < -1e-9:
                right = tuple(-c for c in right)
            corners = [_add(shoot.at, right, -width / 2.0), _add(shoot.at, right, width / 2.0),
                       _add(tip, right, width / 2.0), _add(tip, right, -width / 2.0)]
            index = tuple(range(len(points), len(points) + 4))
            points += corners
            own = cross(right, along)
            away = (unit(_sub(p, crown_centre)) if math.dist(p, crown_centre) > 0.0 else along for p in corners)
            normals = tuple(unit(_add(tuple((1.0 - own_share) * c for c in n), own, own_share)) for n in away)
            face = Face(points=index, normals=normals, uvs=((u0, v0), (u1, v0), (u1, v1), (u0, v1)),
                        texture="", material="")
            faces.append(face)
            if both_sides:
                faces.append(Face(points=index[::-1], normals=normals[::-1], uvs=face.uvs[::-1],
                                  texture="", material=""))
    return Mesh(points, faces)


def cone(at: Vec3, way: Vec3, rect: UvRect, length: float) -> Mesh:
    """A solid cone of a conifer, 15 triangles, that grows from `at`, open where it sits on its twig. Its skin is the picture
    of the cone from the front, on both halves."""
    way = unit(way)
    side = unit((way[1], -way[0], 0.0)) if math.hypot(way[0], way[1]) > 1e-3 else (1.0, 0.0, 0.0)
    other = cross(way, side)
    u0, v0, u1, v1 = rect
    wide = length * (u1 - u0) / (v1 - v0)

    def place(up, out, k):
        c, s = math.cos(0.4 * math.pi * k), math.sin(0.4 * math.pi * k)
        around = tuple(c * a + s * b for a, b in zip(side, other))
        point = tuple(p + length * up * w + 0.5 * wide * out * n for p, w, n in zip(at, way, around))
        # the edges of the picture are clear, so it stays a little inside
        return point, around, (0.5 * (u0 + u1) + 0.42 * (u1 - u0) * out * c, v0 + (0.04 + 0.92 * up) * (v1 - v0))

    corners = [*(place(0.10, 0.90, k) for k in range(5)), *(place(0.62, 0.80, k) for k in range(5)),
               place(1.0, 0.0, 0)]
    faces = []
    for k in range(5):
        after = (k + 1) % 5
        low, next_low, high, next_high = k, after, 5 + k, 5 + after
        for corner in ((low, next_low, next_high, high), (high, next_high, 10)):
            normals = tuple(way if i == 10 else corners[i][1] for i in corner)
            faces.append(Face(corner, normals, tuple(corners[i][2] for i in corner), "", ""))
    return Mesh([c[0] for c in corners], faces)


class Fit(NamedTuple):
    """How a crown is stretched and moved a little, so that its box is as wide both ways and as high as wanted, with the
    foot of the stems in its middle."""
    stretch: tuple[float, float, float]
    move: tuple[float, float]
    stiff: float

    def crown(self, p: Vec3) -> Vec3:
        """Where a place of the crown comes to lie."""
        (a, b, c), (x, y) = self.stretch, self.move
        return p[0] * a + x, p[1] * b + y, p[2] * c

    def stem(self, p: Vec3) -> Vec3:
        """Where a place of a stem comes to lie: it bends after the crown, from the root outwards more and more until `stiff`
        metres away. Its height stays, and so does what is below the ground."""
        follow = min(1.0, math.hypot(p[0], p[1]) / self.stiff)
        x, y, _ = self.crown(p)
        return p[0] + follow * (x - p[0]), p[1] + follow * (y - p[1]), p[2]


def fit(crown: Mesh, width: float, height: float, stiff: float = 0.6) -> Fit:
    """What makes the box of the crown `width` wide both ways and `height` high."""
    low, high = ([f(p[i] for p in crown.points) for i in range(3)] for f in (min, max))
    stretch = [width / (b - a) for a, b in zip(low[:2], high[:2])]
    return Fit((*stretch, height / high[2]), tuple(-0.5 * f * (a + b) for f, a, b in zip(stretch, low, high)), stiff)


def pictures(quads: list[tuple[Vec3, Vec3, Vec3, Vec3]], rects: list[UvRect]) -> Mesh:
    """Flat pictures seen from both sides, each side with its own normals. A quad's corners are counter-clockwise from its
    front, the lower left one of the picture first."""
    points, faces = [], []
    for corners, (u0, v0, u1, v1) in zip(quads, rects):
        a, b, _, d = corners
        normal = unit(cross(_sub(b, a), _sub(d, a)))
        turned = tuple(-c for c in normal)
        uvs = ((u0, v0), (u1, v0), (u1, v1), (u0, v1))
        index = tuple(range(len(points), len(points) + 4))
        points += corners
        faces += [Face(index, (normal,) * 4, uvs, "", ""), Face(index[::-1], (turned,) * 4, uvs[::-1], "", "")]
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
            ratio = math.hypot(*cross(_sub(b, a), _sub(c, a))) / 2.0 / longest ** 2
            if ratio < thinnest:
                thinnest, drop = ratio, opposite
        if drop is None:
            break
        del kept[drop]

    used = sorted(result.vertices.tolist())
    new = {old: i for i, old in enumerate(used)}
    triangles = []
    for (a, b, c), equation in zip(result.simplices.tolist(), result.equations.tolist()):
        if _dot(cross(_sub(kept[b], kept[a]), _sub(kept[c], kept[a])), equation[:3]) < 0.0:
            b, c = c, b
        corners = (new[a], new[b], new[c])
        first = corners.index(min(corners))
        triangles.append(corners[first:] + corners[:first])
    vertices = [kept[i] for i in used]
    faces = []
    for corners in sorted(triangles):
        a, b, c = (vertices[i] for i in corners)
        normal = unit(cross(_sub(b, a), _sub(c, a)))
        faces.append(Face(points=corners, normals=(normal,) * 3, uvs=((0.0, 0.0),) * 3, texture="",
                          material=material, part=part))
    return Mesh(vertices, faces)


def stem_hull(a: Vec3, b: Vec3, thick: float, part: str, material: str) -> Mesh:
    """A box around the straight line between two places of a stem, `thick` to each side, for a collision LOD."""
    way = unit(tuple(y - x for x, y in zip(a, b)))
    side = unit((way[1], -way[0], 0.0))
    other = cross(way, side)
    return hull([tuple(c + thick * (i * s + j * o) for c, s, o in zip(p, side, other))
                 for p in (a, b) for i in (-1, 1) for j in (-1, 1)], part, material)
