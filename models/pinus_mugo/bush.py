# SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
# SPDX-License-Identifier: CC0-1.0
"""The two bushes of Pinus mugo: a flat one that creeps over the ground and a full-grown one.

    python3 models/pinus_mugo/bush.py --pictures DIR --out DIR     # with models/ on PYTHONPATH

The crown is a skin of cards. Branchlets, pictures of several shoots on one twig, stand upright on crossed cards with
their tips on the outline. Below the tips lie mats, pictures of the crown from above, which close it from there, and
behind them stands a fill of single cards, so that one does not look through the bush. Large mats low inside hide the
ground. All cards have a back, because the game does not draw faces seen from behind. Metres, Z up; the stem stands at
the origin.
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
MAT_GROWS = 1.15  # a mat does not get larger than this in the levels farther away
# the names in sheet.json of the crown from above and of its inside from the side; the branchlets are "0", "1", ...
MAT, THICKET = "mat", "thicket"

# level: share of the cards, how many times wider and longer they are, share of the mats, share of the stems, their sides,
# and which places of stem_lines they keep: the first two always, so that the lowest ring lies level. The mats of _floor are
# in all levels, whole
_LEVELS = {1: (1.0, 1.0, 1.0, 1.0, 4, (0, 1, 2, 3, 4, 5)), 2: (0.54, 1.36, 0.5, 0.6, 3, (0, 1, 3, 5)),
           3: (0.235, 1.95, 0.0, 0.34, 3, (0, 1, 5))}

# where the pictures of the whole bush are in the far texture, twice as wide as high: front, side, from above
FAR_RECTS = ((0.01, 0.52, 0.49, 0.98), (0.01, 0.02, 0.49, 0.48), (0.51, 0.02, 0.99, 0.98))


class Shape(NamedTuple):
    name: str
    height: float
    width: float
    seed: int
    profile: tuple  # the outline from the top to the lower edge: share of the half width, share of the height
    lean: tuple  # how far the branchlets lean outwards, at the top and at the edge: 0 upright, 1 is 45 degrees. Small at the
    # edge too: the branches go out there, but the ends of the shoots turn up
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
    floor: int  # large mats low inside
    floor_size: float
    floor_out: float  # how far out they lie, as a share
    skirt: float  # the height at which the crown begins, as a share: there lies the far picture from above


FLAT = Shape("flat", 1.0, 3.0, 13, ((0.0, 0.86), (0.40, 0.92), (0.72, 0.84), (0.92, 0.62), (1.0, 0.36), (0.97, 0.20)),
             (0.10, 0.36), 0.64, 0.20, -0.9, 124, (0.78, 1.18), 40, 0.22, 18, 7, 0.7, 3, 8, 33, 2.95, 0.86, 0.08)
FULL = Shape("full", 2.5, 3.5, 1, ((0.0, 0.92), (0.30, 0.95), (0.60, 0.84), (0.85, 0.64), (1.0, 0.46), (0.98, 0.37),
                                    (0.90, 0.27)),
             (0.08, 0.36), 0.18, 0.09, 0.05, 110, (0.87, 1.37), 44, 0.32, 49, 6, 0.0, 2, 16, 28, 3.3, 0.74, 0.11)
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


def _shoot_to(tip, way, length, width, kind, turn):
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
    return Shoot((foot[0], foot[1], foot[2] + lift), way, room, kind, turn), width


def _branchlets(shape, crown, sheet):
    """All branchlets of the nearest level, as (tip, way, kind, size, turn)."""
    rng = random.Random(shape.seed + 1)
    kinds = sorted(k for k in sheet["branches"] if k.isdigit())
    cones = [tip for tip, *_ in _cone_groups(shape, crown)]
    found = []
    for number, (angle, t) in enumerate(crown.spread(shape.branchlets, rng)):
        x, y, z = crown.point(angle, t)
        lean = shape.lean[0] + (shape.lean[1] - shape.lean[0]) * t ** 1.5
        # at most 0.6 in all, about 31 degrees
        side, far = rng.uniform(0.0, 2.0 * math.pi), 0.24 * math.sqrt(rng.random())
        way = _unit((lean * math.cos(angle) + far * math.cos(side), lean * math.sin(angle) + far * math.sin(side), 1.0))
        out = rng.uniform(-0.12, 0.02)
        # no single tuft above all others
        tip = (x + out * way[0], y + out * way[1], min(z + out * way[2], (0.93 + 0.05 * rng.random()) * shape.height))
        # it makes room for the cones, so that these hang in the light
        back = max((0.20 * (1.0 - math.dist(tip, c) / 0.42) for c in cones), default=0.0)
        if back > 0.0:
            tip = (tip[0] - back * math.cos(angle), tip[1] - back * math.sin(angle), tip[2] - 0.5 * back)
        found.append((tip, way, kinds[number % len(kinds)], rng.uniform(*shape.size), rng.uniform(0.0, 0.5 * math.pi)))
    return found


def _mats(shape, crown):
    """The pieces of the crown seen from above that close it behind the tips, as (middle, way, size). They stand like the
    side of a tent, 32 degrees and more: a lying one is a dark line from the side, and the straight edge of its shadow
    falls on the cards below."""
    rng = random.Random(shape.seed + 2)
    found = []
    for angle, t in crown.spread(shape.mats, rng, lowest=0.78):
        x, y, z = crown.point(angle, t)
        edge = max(0.0, t - 0.4)
        turn = angle + rng.uniform(-0.9, 0.9) * (1.0 - t)
        slope = math.radians(rng.uniform(32.0, 50.0) + 35.0 * edge)
        way = math.cos(slope) * math.cos(turn), math.cos(slope) * math.sin(turn), -math.sin(slope)
        inside = 0.90 - 0.40 * edge
        found.append(((inside * x, inside * y, max(0.18, z - rng.uniform(0.7, 1.3) * shape.depth)), way,
                      rng.uniform(1.5, 1.7) * shape.size[1]))
    return found


def _fill(shape, crown):
    """The thickets that close the crown behind the branchlets, as (tip, way, size, turn)."""
    rng = random.Random(shape.seed + 5)
    found = []
    for angle, t in crown.spread(shape.fill, rng, highest=0.25):
        x, y, z = crown.point(angle, t)
        inside = 1.0 - rng.uniform(0.6, 1.2) * shape.depth / math.hypot(x, y)
        way = _unit((0.55 * math.cos(angle) + rng.gauss(0.0, 0.1), 0.55 * math.sin(angle) + rng.gauss(0.0, 0.1), 1.0))
        found.append(((inside * x, inside * y, z - 0.25 * shape.depth), way, rng.uniform(1.6, 2.0) * shape.size[1],
                      rng.uniform(-0.45, 0.45)))
    return found


def _floor(shape, crown):
    """Large mats low inside the crown, as (middle, way, size): the dark that one sees between the shoots from a slope or
    from above instead of the ground. They lie on a sunflower's spiral, so that few of them leave no gap."""
    rng = random.Random(shape.seed + 6)
    found = []
    for k in range(shape.floor):
        angle = k * math.pi * (3.0 - math.sqrt(5.0)) + shape.seed
        out = math.sqrt((k + 0.5) / shape.floor) * shape.floor_out
        reach = out * crown.reach(angle)
        turn, slope = rng.uniform(0.0, 2.0 * math.pi), math.radians(rng.uniform(28.0, 34.0))
        way = math.cos(slope) * math.cos(turn), math.cos(slope) * math.sin(turn), -math.sin(slope)
        up = (0.30 - 0.24 * out) * shape.height
        found.append(((reach * math.cos(angle), reach * math.sin(angle), up), way, shape.floor_size))
    return found


def _below_the_tips(middle, way, long, wide, tips, reach, crown):
    """The foot of a mat, moved until each corner is inside the crown and below the tip of a branchlet within `reach`: its
    edge between the tips is a dark slanted line against the sky. None where that is below the ground."""
    side = _unit((way[1], -way[0], 0.0))
    # the picture is round: nothing is in the corners of the card
    offsets = [tuple(far * w + out * s for w, s in zip(way, side))
               for far in (-0.38 * long, 0.38 * long) for out in (-0.38 * wide, 0.38 * wide)]
    # towards the stem, until it does not show at the edge of the crown either
    for _ in range(40):
        if all(math.hypot(middle[0] + a, middle[1] + b) < 0.95 * crown.reach(math.atan2(middle[1] + b, middle[0] + a))
               for a, b, _ in offsets):
            break
        middle = 0.96 * middle[0], 0.96 * middle[1], middle[2]
    foot = tuple(m - 0.5 * long * w for m, w in zip(middle, way))
    down = 0.0
    for offset in offsets:
        x, y, z = (m + o for m, o in zip(middle, offset))
        # a tip further in does not hide it: the crown is higher there
        near = [tip[2] for tip in tips if math.hypot(tip[0] - x, tip[1] - y) < reach
                and math.hypot(tip[0], tip[1]) > math.hypot(x, y) - 0.10]
        if not near:
            return None
        down = max(down, z + 0.08 - min(0.90 * crown.shape.height, max(near)))
    up = max(0.0, 0.02 - min(foot[2], foot[2] + long * way[2]))
    lowest = min(foot[2], foot[2] + long * way[2]) - down
    if down > 0.0 and lowest < 0.02:
        return None
    return foot[0], foot[1], foot[2] - down + up


def _cone_groups(shape, crown):
    """The shoots with cones, as (tip, way, violet or brown, how many). They stand a little out of the crown."""
    rng = random.Random(shape.seed + 3)
    sizes = [3] * (shape.cones // 3) + ([shape.cones % 3] if shape.cones % 3 else [])
    if sizes[-1] == 1:
        sizes[-2:] = [2, 2]
    found = []
    for number, (angle, t) in enumerate(crown.spread(len(sizes), rng, highest=0.40, lowest=0.72)):
        x, y, z = crown.point(angle, t)
        way = _unit((0.45 * math.cos(angle), 0.45 * math.sin(angle), 1.0))
        tip = (x + 0.05 * math.cos(angle), y + 0.05 * math.sin(angle), min(z + 0.03, 0.93 * shape.height))
        found.append((tip, way, ("violet", "brown")[number % 2], sizes[number]))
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


def _boughs(shape, feet):
    """A straight bough from the stems to each of the lowest branchlets at the edge, whose feet can be seen: without it they
    stand there like seedlings."""
    lines = stem_lines(shape)
    places = [_along(a, b, t / 6.0) for line in lines for a, b in zip(line[1:], line[2:]) for t in range(7)]
    meshes = [Mesh([], [])]
    for foot in feet:
        if foot[2] < 0.10 * shape.height + 0.10 and math.hypot(foot[0], foot[1]) > 0.27 * shape.width:
            start = min((p for p in places if p[2] <= max(foot[2], 0.15)), key=lambda p: math.dist(p, foot))
            start = start[0], start[1], max(start[2], 0.03)
            meshes.append(tube(Stem([start, foot], [0.014, 0.005]), 3, BARK_M))
    return _join(*meshes)


CONE_M = 0.048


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
    share, size, mat_share, *_ = _LEVELS[level]
    crown = _Crown(shape)
    centre = (0.0, 0.0, shape.centre * shape.height)
    look = {"crown_centre": centre, "both_sides": True, "own_share": OWN_NORMAL_SHARE}
    branch = {k: _size(rect, sheet["branch_sheet_m"]) for k, rect in sheet["branches"].items()}
    shoot = {k: _size(rect, sheet["shoot_sheet_m"]) for k, rect in sheet["shoots"].items()}
    meshes, feet, tips = [], [], []

    def add(tip, way, length, width, rects, kind, texture, turn=0.0, crossed=True):
        placed, width = _shoot_to(tip, way, length, width, 0, turn)
        meshes.append(_dressed(cards([placed], sheet={0: rects[kind]}, width=width, crossed=crossed, **look),
                               texture))
        return placed

    everything = _branchlets(shape, crown, sheet)
    for tip, way, kind, own, turn in everything[:round(share * len(everything))]:
        width, length = branch[kind]
        placed = add(tip, way, own * size * length, own * size * width, sheet["branches"], kind, BRANCHES, turn)
        feet.append(placed.at)
        tips.append(_along(placed.at, tuple(a + w for a, w in zip(placed.at, placed.direction)), placed.length))
    fill = _fill(shape, crown)
    for tip, way, own, turn in fill[:round(share * len(fill))]:
        width, length = branch[THICKET]
        add(tip, way, own * size * length, own * size * width, sheet["branches"], THICKET, BRANCHES, turn, crossed=False)
    mats = _mats(shape, crown)
    width, length = branch[MAT]
    grown = min(size, MAT_GROWS)
    upper = [(middle, way, grown * own) for middle, way, own in mats[:round(mat_share * len(mats))]]
    for middle, way, own in upper + _floor(shape, crown):
        long, wide = own * length, own * width
        foot = _below_the_tips(middle, way, long, wide, tips, 0.25 + 0.17 * size, crown)
        if foot is None:
            continue
        meshes.append(_dressed(cards([Shoot(foot, way, long, 0)], sheet={0: sheet["branches"][MAT]}, width=wide,
                                     crossed=False, **look), BRANCHES))
    if level < 3:
        for tip, way, colour, count in _cone_groups(shape, crown):
            # the pictures 2 and 3 have cones; the solid ones hang on a shoot without
            kind = {"violet": "2", "brown": "3"}[colour] if level == 2 else "0"
            width, length = shoot[kind]
            placed = add(tip, way, 1.25 * length, 1.25 * width, sheet["shoots"], kind, SHOOTS)
            if level == 1:
                outward = math.atan2(tip[1], tip[0])
                at = _along(placed.at, tip, 0.72 if colour == "violet" else 0.52)
                for k in range(count):
                    # side by side around the outer half of the twig, at slightly different heights
                    angle = outward + (k - 0.5 * (count - 1)) * 1.15
                    flat = math.cos(angle), math.sin(angle)
                    foot = (at[0] + 0.022 * flat[0], at[1] + 0.022 * flat[1], at[2] + 0.012 * (k % 2))
                    meshes.append(_dressed(_cone(foot, (*flat, 0.55), sheet["cones"][colour]), SHOOTS))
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
    """The pictures of the whole bush: two upright ones and one that lies, for the view from a slope. For each the corners,
    counter-clockwise from its front with the lower left one first."""
    w, h = 0.5 * shape.width, shape.height
    # where the crown begins: any higher, and what is below it is black in its shadow, with a straight edge
    z = shape.skirt * h
    return [((-w, 0.0, 0.0), (w, 0.0, 0.0), (w, 0.0, h), (-w, 0.0, h)),
            ((0.0, -w, 0.0), (0.0, w, 0.0), (0.0, w, h), (0.0, -w, h)),
            ((-w, -w, z), (w, -w, z), (w, w, z), (-w, w, z))]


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
    for level, (_, _, _, share, sides, keep) in _LEVELS.items():
        crown, feet = _crown_mesh(shape, sheet, level)
        wood = _join(_stems(shape, share, sides, keep), _boughs(shape, feet),
                     *([_twigs(shape, feet)] if level == 1 else []))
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
