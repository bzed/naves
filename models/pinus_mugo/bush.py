# SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
# SPDX-License-Identifier: CC0-1.0
"""The two bushes of Pinus mugo: a flat one that creeps over the ground and a full-grown one.

    python3 models/pinus_mugo/bush.py --pictures DIR --out DIR     # with models/ on PYTHONPATH

The crown is a skin of cards. Branchlets, pictures of several shoots on one twig, stand upright on crossed cards with
their tips on the outline. Below the tips lie mats, pictures of the crown from above, which close it from there, and
behind them stands a fill of single cards, so that one does not look through the bush. All cards have a back, because
the game does not draw faces seen from behind. Metres, Z up; the stem stands at the origin.
"""
import argparse
import json
import math
import random
from dataclasses import replace
from pathlib import Path
from typing import NamedTuple

from plantkit.grow import Shoot, Stem, cards, hull, tube
from plantkit.mlod import Face, Lod, Mesh, to_json

PATH = "naves\\plants\\pinus_mugo\\"
SHOOTS = "pinusmugo_ca.paa", "leaves.rvmat"
BRANCHES = "pinusmugo_branch_ca.paa", "branches.rvmat"
BARK = "pinusmugo_bark_co.paa", "trunk.rvmat"
BARK_M = 0.25  # what the bark picture shows

# How much of a card's own direction goes into its normals; the rest points away from the crown's centre. The game hides
# a card where its normals stand nearly across the view, and pure outward normals thin out the edge of the bush.
OWN_NORMAL_SHARE = 0.5

STUB = 0.3  # how far the stems go on below the ground
MAT = "mat"  # the name of the lying picture in sheet.json; the branchlets are "0", "1", ...

# level: share of the cards, how many times wider and longer they are, share of the stems, their sides, and which places
# of stem_lines they keep: the first two always, so that the lowest ring lies level
_LEVELS = {1: (1.0, 1.0, 1.0, 5, (0, 1, 2, 3, 4, 5)), 2: (2.0 / 3.0, 1.22, 1.0, 3, (0, 1, 2, 4, 5)),
           3: (1.0 / 3.0, 1.73, 0.5, 3, (0, 1, 3, 5))}

# where the pictures of the whole bush are in the far texture, twice as wide as high: front, side, from above
FAR_RECTS = ((0.01, 0.52, 0.49, 0.98), (0.01, 0.02, 0.49, 0.48), (0.51, 0.02, 0.99, 0.98))


class Shape(NamedTuple):
    name: str
    height: float
    width: float
    seed: int
    profile: tuple  # the outline from the top to the lower edge: share of the half width, share of the height
    lean: tuple  # how far the branchlets lean outwards, at the top and at the edge: 0 upright, 1 is 45 degrees
    lobes: float  # how much further the crown reaches in some directions than in others, as a share
    bumps: float  # how far its surface goes up and down, as a share
    centre: float  # the height that the normals point away from, as a share
    branchlets: int
    size: tuple  # from the smallest to the largest branchlet, 1 is as on the sheet
    mats: int
    depth: float  # how far below the outline the mats lie, in metres
    fill: int
    stems: int
    creeping: float  # the share of a stem's length that lies on the ground
    twigs: int  # bare side branches in the nearest level
    cones: int
    tilt: float  # degrees between the ground and the far picture from above; more than 10 would show from the side


FLAT = Shape("flat", 1.0, 3.0, 10, ((0.0, 0.86), (0.40, 0.92), (0.72, 0.84), (0.92, 0.62), (1.0, 0.36), (0.97, 0.16)),
             (0.10, 0.65), 0.32, 0.16, -0.5, 118, (0.85, 1.25), 40, 0.34, 12, 7, 0.7, 16, 8, 0.0)
FULL = Shape("full", 2.5, 3.5, 1, ((0.0, 0.92), (0.30, 0.95), (0.60, 0.84), (0.85, 0.64), (1.0, 0.46), (0.96, 0.33),
                                    (0.82, 0.24)),
             (0.12, 0.60), 0.16, 0.12, 0.25, 104, (1.1, 1.5), 20, 0.65, 42, 6, 0.0, 16, 16, 10.0)
SHAPES = FLAT, FULL


def _join(*meshes):
    points, faces = [], []
    for mesh in meshes:
        faces += [replace(f, points=tuple(i + len(points) for i in f.points)) for f in mesh.faces]
        points += mesh.points
    return Mesh(points, faces)


def _dressed(mesh, look):
    return Mesh(mesh.points, [replace(f, texture=PATH + look[0], material=PATH + look[1]) for f in mesh.faces])


def _unit(a):
    length = math.hypot(*a)
    return tuple(c / length for c in a)


def _cross(a, b):
    return a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]


def _along(a, b, t):
    return tuple(x + (y - x) * t for x, y in zip(a, b))


class _Crown:
    """The outline of a bush: a dome with bumps, wider in some directions than in others."""

    def __init__(self, shape):
        self.shape = shape
        rng = random.Random(shape.seed)
        self.waves = [(rng.uniform(0.0, 2.0 * math.pi), 2.0 * math.pi / rng.uniform(0.7, 1.6),
                       rng.uniform(0.0, 2.0 * math.pi)) for _ in range(7)]
        self.lobes = [(k, rng.uniform(0.0, 2.0 * math.pi), 0.5 / k) for k in (2, 3, 5)]

    def reach(self, angle):
        """The half width in one direction."""
        swell = sum(size * math.sin(k * angle + shift) for k, shift, size in self.lobes)
        return 0.5 * self.shape.width * (0.95 + self.shape.lobes * swell)

    def point(self, angle, t):
        """A place on the outline: t is 0 at the top and 1 at the lower edge."""
        profile = self.shape.profile
        place = t * (len(profile) - 1)
        low = min(int(place), len(profile) - 2)
        out, up = _along(profile[low], profile[low + 1], place - low)
        out *= self.reach(angle)
        x, y = out * math.cos(angle), out * math.sin(angle)
        bump = sum(math.sin((x * math.cos(a) + y * math.sin(a)) * f + shift) for a, f, shift in self.waves) / 3.0
        return x, y, self.shape.height * up * (1.0 + self.shape.bumps * bump)

    def spread(self, count, rng, highest=0.0, lowest=1.0):
        """`count` places (angle, t) spread evenly, in an order in which every beginning is spread evenly too."""
        found, weights = [], []
        for _ in range(3000):
            angle, t = rng.uniform(0.0, 2.0 * math.pi), rng.uniform(highest, lowest)
            here = self.point(angle, t)
            # the area that belongs to the place
            a = math.dist(here, self.point(angle, t + 0.01)) / 0.01
            b = math.dist(here, self.point(angle + 0.01, t)) / 0.01
            found.append((angle, t, here))
            weights.append(a * b)
        pool = rng.choices(found, weights, k=20 * count)
        chosen = [pool[0]]
        away = [math.dist(p[2], pool[0][2]) for p in pool]
        while len(chosen) < count:
            best = max(range(len(pool)), key=away.__getitem__)
            chosen.append(pool[best])
            away = [min(d, math.dist(p[2], pool[best][2])) for d, p in zip(away, pool)]
        return [(angle, t) for angle, t, _ in chosen]


def _size(rect, sheet_m):
    return (rect[2] - rect[0]) * sheet_m, (rect[3] - rect[1]) * sheet_m


def _shoot_to(tip, way, length, width, kind):
    """A shoot with its tip at the given place. No corner of its cards goes below the ground: it gets shorter, and
    wider by as much, or moves up."""
    way = _unit(way)
    # the second card stands upright on its edge, so its corners are lower than the foot by this
    drop = 0.5 * width * math.hypot(way[0], way[1])
    room = max(0.55 * length, min(length, (tip[2] - drop - 0.005) / max(way[2], 0.05)))
    width *= min(1.5, length / room)
    drop = 0.5 * width * math.hypot(way[0], way[1])
    foot = tuple(c - room * w for c, w in zip(tip, way))
    lift = max(0.0, drop + 0.005 - foot[2])
    return Shoot((foot[0], foot[1], foot[2] + lift), way, room, kind), width


def _branchlets(shape, crown, sheet):
    """All branchlets of the nearest level, as (tip, way, kind, size)."""
    rng = random.Random(shape.seed + 1)
    kinds = sorted(k for k in sheet["branches"] if k != MAT)
    found = []
    for number, (angle, t) in enumerate(crown.spread(shape.branchlets, rng)):
        x, y, z = crown.point(angle, t)
        lean = shape.lean[0] + (shape.lean[1] - shape.lean[0]) * t ** 1.5
        way = _unit((lean * math.cos(angle) + rng.gauss(0.0, 0.18), lean * math.sin(angle) + rng.gauss(0.0, 0.18), 1.0))
        out = rng.uniform(-0.12, 0.05)
        # no single tuft above all others
        tip = (x + out * way[0], y + out * way[1], min(z + out * way[2], (0.95 + 0.03 * rng.random()) * shape.height))
        found.append((tip, way, kinds[number % len(kinds)], rng.uniform(*shape.size)))
    return found


def _mats(shape, crown):
    """The lying pictures below the tips, as (middle, way, size). They lie flatter than the crown, so that they are seen
    from above and not from the side. A deep crown shows its inside from the side: there they are steeper, because a level
    one draws the straight edge of its shadow across the cards below."""
    rng = random.Random(shape.seed + 2)
    steep = 1.2 * (shape.depth - 0.34)
    found = []
    for angle, t in crown.spread(shape.mats, rng, lowest=0.8):
        x, y, z = crown.point(angle, t)
        edge = max(0.0, t - 0.4)
        turn = angle + rng.uniform(-0.8, 0.8) * (1.0 - t)
        way = _unit((math.cos(turn), math.sin(turn), -rng.uniform(-0.1, 0.4) - steep - 1.5 * edge))
        inside = 0.92 - 0.35 * edge - (shape.depth - 0.34) * min(1.0, 2.0 * t)
        found.append(((inside * x, inside * y, z - rng.uniform(0.8, 1.2) * shape.depth), way, rng.uniform(1.2, 1.5)))
    return found


def _fill(shape, crown):
    """The single cards behind the branchlets, as (tip, way, kind, size)."""
    rng = random.Random(shape.seed + 5)
    found = []
    for number, (angle, t) in enumerate(crown.spread(shape.fill, rng, highest=0.3)):
        x, y, z = crown.point(angle, t)
        inside = 1.0 - rng.uniform(0.20, 0.55) / math.hypot(x, y)
        way = _unit((0.3 * math.cos(angle) + rng.gauss(0.0, 0.1), 0.3 * math.sin(angle) + rng.gauss(0.0, 0.1), 1.0))
        found.append(((inside * x, inside * y, z + 0.05), way, str(number % 2), 1.2 * shape.size[1]))
    return found


def _cone_places(shape, crown):
    """Where the shoots with cones stand, as (tip, way, violet or brown)."""
    rng = random.Random(shape.seed + 3)
    found = []
    for number, (angle, t) in enumerate(crown.spread(shape.cones, rng, lowest=0.75)):
        x, y, z = crown.point(angle, t)
        lean = 0.15 + 0.7 * t
        way = _unit((lean * math.cos(angle), lean * math.sin(angle), 1.0))
        tip = (x + 0.04 * way[0], y + 0.04 * way[1], min(z, 0.93 * shape.height))
        found.append((tip, way, ("violet", "brown")[number % 2]))
    return found


def stem_lines(shape):
    """The middle lines of the stems, from 0.3 m below the ground to inside the crown."""
    crown, rng = _Crown(shape), random.Random(shape.seed + 4)
    lines = []
    for k in range(shape.stems):
        angle = 2.0 * math.pi * (k + rng.uniform(-0.22, 0.22)) / shape.stems
        reach, turn = crown.reach(angle), rng.uniform(-0.35, 0.35)

        def at(far, up):
            # it does not grow straight
            swing = angle + turn * math.sin(2.6 * far) * far
            return far * reach * math.cos(swing), far * reach * math.sin(swing), up

        foot = 0.05 * math.cos(angle), 0.05 * math.sin(angle)
        if shape.creeping:
            line = [(*foot, -STUB), (*foot, -0.02), at(0.25, 0.045), at(0.50, 0.03), at(0.72, 0.06),
                    at(0.84, 0.30 * shape.height)]
        else:
            high = shape.height * rng.uniform(0.62, 0.78)
            lean = 0.34 * high * math.tan(math.radians(rng.uniform(28.0, 46.0))) / (0.72 * reach)
            line = [(*foot, -STUB), (*foot, 0.0), at(0.30 * lean, 0.10 * high), at(0.72 * lean, 0.34 * high),
                    at(0.95 * lean, 0.66 * high), at(1.02 * lean, high)]
        lines.append(line)
    return lines


def _stems(shape, share, sides, keep):
    lines = stem_lines(shape)
    count = int(share * len(lines))
    meshes = []
    for number in (k * len(lines) // count for k in range(count)):
        line = lines[number]
        thick = (0.040 if shape.creeping else 0.050) * (1.0 - 0.08 * (number % 3))
        last = len(line) - 1
        radii = [thick * (1.0 - 0.75 * k / last) for k in keep]
        meshes.append(tube(Stem([line[k] for k in keep], radii), sides, BARK_M))
    return _join(*meshes)


def _twigs(shape, feet):
    """Bare side branches from the stems up to some of the branchlets."""
    lines = stem_lines(shape)
    meshes = []
    for foot in feet[:shape.twigs]:
        start = min((_along(a, b, t) for line in lines for a, b in zip(line[2:], line[3:]) for t in (0.0, 0.33, 0.67)),
                    key=lambda p: math.dist(p, foot) + (0.0 if p[2] < foot[2] else 1.0))
        middle = _along(start, foot, 0.55)
        middle = (middle[0], middle[1], max(0.03, middle[2] - 0.15 * math.dist(start, foot)))
        meshes.append(tube(Stem([start, middle, foot], [0.016, 0.011, 0.005]), 3, BARK_M))
    return _join(*meshes)


CONE_M = 0.042


def _cone(at, way, rect):
    """A solid cone of 20 triangles. Its skin is the picture of the cone from the front, on both halves."""
    way = _unit(way)
    side = _unit((way[1], -way[0], 0.0)) if math.hypot(way[0], way[1]) > 1e-3 else (1.0, 0.0, 0.0)
    other = _cross(way, side)
    u0, v0, u1, v1 = rect
    wide = CONE_M * (u1 - u0) / (v1 - v0)

    def place(up, out, k):
        c, s = math.cos(0.4 * math.pi * k), math.sin(0.4 * math.pi * k)
        around = tuple(c * a + s * b for a, b in zip(side, other))
        point = tuple(p + CONE_M * up * w + 0.5 * wide * out * n for p, w, n in zip(at, way, around))
        # the edges of the picture are clear, so it stays a little inside
        return point, around, (0.5 * (u0 + u1) + 0.42 * (u1 - u0) * out * c, v0 + (0.04 + 0.92 * up) * (v1 - v0))

    corners = [place(0.0, 0.0, 0), *(place(0.26, 1.0, k) for k in range(5)), *(place(0.66, 0.74, k) for k in range(5)),
               place(1.0, 0.0, 0)]
    faces = []
    for k in range(5):
        after = (k + 1) % 5
        low, next_low, high, next_high = 1 + k, 1 + after, 6 + k, 6 + after
        for corner in ((0, next_low, low), (low, next_low, next_high, high), (high, next_high, 11)):
            normals = tuple(tuple(-c for c in way) if i == 0 else way if i == 11 else corners[i][1] for i in corner)
            faces.append(Face(corner, normals, tuple(corners[i][2] for i in corner), "", ""))
    return Mesh([c[0] for c in corners], faces)


def _crown_mesh(shape, sheet, level):
    """The cards of a level and its cones, in the size that they come out."""
    share, size, *_ = _LEVELS[level]
    crown = _Crown(shape)
    centre = (0.0, 0.0, shape.centre * shape.height)
    look = {"crown_centre": centre, "both_sides": True, "own_share": OWN_NORMAL_SHARE}
    branch = {k: _size(rect, sheet["branch_sheet_m"]) for k, rect in sheet["branches"].items()}
    shoot = {k: _size(rect, sheet["shoot_sheet_m"]) for k, rect in sheet["shoots"].items()}
    meshes, feet = [], []

    def add(tip, way, length, width, rects, kind, texture, crossed=True):
        placed, width = _shoot_to(tip, way, length, width, 0)
        meshes.append(_dressed(cards([placed], sheet={0: rects[kind]}, width=width, crossed=crossed, **look),
                               texture))
        return placed

    everything = _branchlets(shape, crown, sheet)
    for tip, way, kind, own in everything[:round(share * len(everything))]:
        width, length = branch[kind]
        feet.append(add(tip, way, own * size * length, own * size * width, sheet["branches"], kind, BRANCHES).at)
    fill = _fill(shape, crown)
    for tip, way, kind, own in fill[:round(share * len(fill))]:
        width, length = branch[kind]
        add(tip, way, own * size * length, own * size * width, sheet["branches"], kind, BRANCHES, crossed=False)
    mats = _mats(shape, crown)
    width, length = branch[MAT]
    for middle, way, own in mats[:round(share * len(mats))]:
        long, wide = own * size * length, own * size * width
        lowest = min(0.0, middle[2] - 0.5 * long * abs(way[2]) - 0.02)
        foot = tuple(c - 0.5 * long * w for c, w in zip(middle, way))
        meshes.append(_dressed(cards([Shoot((foot[0], foot[1], foot[2] - lowest), way, long, 0)],
                                     sheet={0: sheet["branches"][MAT]}, width=wide, crossed=False, **look), BRANCHES))
    if level < 3:
        for number, (tip, way, colour) in enumerate(_cone_places(shape, crown)):
            # the pictures 2 and 3 have cones; beside a solid one stands a shoot without
            kind = {"violet": "2", "brown": "3"}[colour] if level == 2 else ("0", "5", "4")[number % 3]
            width, length = shoot[kind]
            placed = add(tip, way, 1.25 * length, 1.25 * width, sheet["shoots"], kind, SHOOTS)
            if level == 1:
                flat = _unit((tip[0], tip[1], 0.0))
                at = _along(placed.at, tip, 0.74 if colour == "violet" else 0.58)
                at = tuple(a + 0.035 * f for a, f in zip(at, flat))
                meshes.append(_dressed(_cone(at, (flat[0], flat[1], 0.45), sheet["cones"][colour]), SHOOTS))
    return _join(*meshes), feet


def _fitted(shape, crown, wood):
    """Crown and wood in one mesh whose box has the size of the shape, with the foot of the stems in the middle.

    The crown is stretched and moved a little; the stems bend after it, and what is below the ground stays."""
    low, high = ([f(p[i] for p in crown.points) for i in range(3)] for f in (min, max))
    stretch = [shape.width / (b - a) for a, b in zip(low[:2], high[:2])]
    move = [-0.5 * f * (a + b) for f, a, b in zip(stretch, low, high)]
    up = shape.height / high[2]

    def bent(x, y, z):
        follow = min(1.0, math.hypot(x, y) / 0.6)
        return x + follow * ((stretch[0] - 1.0) * x + move[0]), y + follow * ((stretch[1] - 1.0) * y + move[1]), z

    leaves = [(x * stretch[0] + move[0], y * stretch[1] + move[1], z * up) for x, y, z in crown.points]
    return _join(Mesh(leaves, crown.faces), Mesh([bent(*p) for p in wood.points], wood.faces))


def far_cards(shape):
    """The pictures of the whole bush: two upright ones and one lying or tilted. For each the corners, counter-clockwise
    from its front with the lower left one first."""
    w, h = 0.5 * shape.width, shape.height
    tilt = math.radians(shape.tilt)
    # low, because its shadow makes everything below it dark
    middle, back, up = 0.30 * h, w * math.cos(tilt), w * math.sin(tilt)
    return [((-w, 0.0, 0.0), (w, 0.0, 0.0), (w, 0.0, h), (-w, 0.0, h)),
            ((0.0, -w, 0.0), (0.0, w, 0.0), (0.0, w, h), (0.0, -w, h)),
            ((-w, -back, middle - up), (w, -back, middle - up), (w, back, middle + up), (-w, back, middle + up))]


def _far(shape):
    look = f"pinusmugo_{shape.name}_far_ca.paa", "far.rvmat"
    meshes = []
    for corners, (u0, v0, u1, v1) in zip(far_cards(shape), FAR_RECTS):
        (ax, ay, az), (bx, by, bz), _, (cx, cy, cz) = corners
        p, q = (bx - ax, by - ay, bz - az), (cx - ax, cy - ay, cz - az)
        normal = _unit(_cross(p, q))
        turned = tuple(-c for c in normal)
        uvs = ((u0, v0), (u1, v0), (u1, v1), (u0, v1))
        meshes.append(_dressed(Mesh(list(corners), [Face((0, 1, 2, 3), (normal,) * 4, uvs, "", ""),
                                                    Face((3, 2, 1, 0), (turned,) * 4, uvs[::-1], "", "")]), look))
    return _join(*meshes)


def _crown_hull(shape, material):
    """The crown as players, bullets and eyes meet it: smaller than what is seen, because its edge is thin."""
    w, h = 0.5 * shape.width, shape.height
    points = [(0.0, 0.0, 0.92 * h)]
    for count, out, up in ((5, 0.45, 0.82), (6, 0.80, 0.42), (4, 0.50, 0.12)):
        points += [(out * w * math.cos(2.0 * math.pi * (k + 0.25 * count) / count),
                    out * w * math.sin(2.0 * math.pi * (k + 0.25 * count) / count), up * h) for k in range(count)]
    return hull(points, "component01", material)


def _stem_hull(a, b, thick, part, material):
    """A box around the straight line between two places of a stem."""
    way = _unit(tuple(y - x for x, y in zip(a, b)))
    side = _unit((way[1], -way[0], 0.0))
    other = _cross(way, side)
    return hull([tuple(c + thick * (i * s + j * o) for c, s, o in zip(p, side, other))
                 for p in (a, b) for i in (-1, 1) for j in (-1, 1)], part, material)


def _collision(shape, foliage, wood):
    # two stems on opposite sides; the first point is the stub below the ground
    lines = stem_lines(shape)
    first, second = lines[0], lines[len(lines) // 2]
    return _join(_crown_hull(shape, foliage), _stem_hull(first[1], first[3], 0.05, "component02", wood),
                 _stem_hull(second[1], second[3], 0.05, "component03", wood))


def levels(shape: Shape, sheet: dict) -> list[Lod]:
    """The LODs of a bush; `sheet` is what sheet.json holds."""
    quiet = {"lodnoshadow": "1"}
    visual = []
    for level, (_, _, share, sides, keep) in _LEVELS.items():
        crown, feet = _crown_mesh(shape, sheet, level)
        wood = _join(_stems(shape, share, sides, keep), *([_twigs(shape, feet)] if level == 1 else []))
        visual.append(Lod(float(level), _fitted(shape, crown, _dressed(wood, BARK)), dict(quiet)))
    last = _far(shape)
    everything = {"lod4": (list(range(len(last.points))), list(range(len(last.faces))))}
    middle = 0.5 * shape.height
    return [
        *visual,
        Lod(4.0, last, {}, everything),
        Lod(1e13, _collision(shape, "", ""), {"canocclude": "0", "dammage": "tree", "map": "bush", "class": "bushsoft",
                                              "frequent": "1", "style": "plant", "drawimportance": "0.1"}),
        Lod(1e15, Mesh([(0.0, 0.0, 0.6 * middle), (0.0, 0.0, middle)], []), dict(quiet),
            {"action": ([0], []), "sound_treesmallevergreen": ([1], [])}),
        Lod(6e15, _crown_hull(shape, "")),
        Lod(7e15, _collision(shape, PATH + "foliage.rvmat", PATH + "wood.rvmat")),
    ]


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--pictures", type=Path, required=True, help="the folder with sheet.json")
    parser.add_argument("--out", type=Path, required=True)
    options = parser.parse_args()
    layout = json.loads((options.pictures / "sheet.json").read_text(encoding="utf-8"))
    for bush in SHAPES:
        (options.out / f"b_pinusmugo_{bush.name}.json").write_text(to_json(levels(bush, layout)), encoding="utf-8")
