# SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
# SPDX-License-Identifier: CC0-1.0
"""The two bushes of Pinus mugo: a flat one that creeps over the ground and a full-grown one.

    python3 models/pinus_mugo/bush.py --pictures DIR --out DIR     # with models/ on PYTHONPATH

The crown is a skin of cards. Branchlets, pictures of several shoots on one twig, stand upright on crossed cards with
their tips on the outline. Below the tips lie mats, pictures of the crown from above, which close it from there, and
behind them stands a fill of single cards, so that one does not look through the bush. Large mats low inside hide the
ground. The cards have a back, because the game does not draw faces seen from behind; only the mats need none. Twigs lead
from the stems to the foot of each branchlet (`plantkit.grow.branching`), so that none floats. Metres, Z up; the stem
stands at the origin.
"""
import argparse
import json
import math
import random
from pathlib import Path
from typing import NamedTuple

from plantkit.grow import Shoot, Stem, branching, cards, cone, fit, hull, pictures, stem_hull, strip, tube, unit
from plantkit.mlod import Face, Lod, Mesh, dressed, join, to_json

PATH = "naves\\plants\\pinus_mugo\\"
# texture and material
SHOOTS = PATH + "pinusmugo_ca.paa", PATH + "leaves.rvmat"
BRANCHES = PATH + "pinusmugo_branch_ca.paa", PATH + "branches.rvmat"
BARK = PATH + "pinusmugo_bark_co.paa", PATH + "trunk.rvmat"
BARK_M = 0.25  # what the bark picture shows
CONE_M = 0.048

# How much of a card's own direction goes into its normals; the rest points away from the crown's centre. The game hides
# a card where its normals stand nearly across the view, and pure outward normals thin out the edge of the bush.
OWN_NORMAL_SHARE = 0.5

TWIG = 0.0055  # half as thick as the twig at the foot of a branchlet's picture, where that is as large as on the sheet
LIMB = 4  # a twig that carries as many shoots is closed around, others have no face towards the stem
LOW_LEAN = 0.5  # of the lean that a branchlet at the ground would have
LOW_IN = 0.09  # how much further in it stands, in metres
# Thickets lower than this place on the outline face straight outwards: where one shows its edge, there is bush before it,
# and no green line on the ground.
LOW_FILL = 0.6
STUB = 0.3  # how far the stems go on below the ground
INNER_GROWS = 1.15  # mats and thickets do not get larger than this in the levels farther away
# the names in sheet.json of the crown from above and of its inside from the side; the branchlets are "0", "1", ...
MAT, THICKET = "mat", "thicket"


class Level(NamedTuple):
    """What a near level has of the whole bush."""
    share: float  # of the branchlets
    size: float  # how many times wider and longer the branchlets are
    swing: float  # radians that they are turned further, for cards into all directions in a small share too
    widest: float  # how many times wider a branchlet gets at most when the ground makes it shorter
    thickets: float  # share of the thickets
    mats: float  # share of the small mats
    floor: float  # share of the large mats low inside
    stems: float  # share of the stems
    sides: int  # of a stem
    places: tuple  # of stem_lines that the stems keep: the first two always, so that the lowest ring lies level
    twigs: int  # faces around the twigs that carry the branchlets, 0 for none


_NEAREST = Level(share=1.0, size=1.0, swing=0.0, widest=1.5, thickets=1.0, mats=1.0, floor=1.0, stems=1.0, sides=3,
                 places=(0, 1, 2, 4, 5), twigs=2)
# The sizes are nominal: what comes out is about 1.22 and 1.73 times, because the ground shortens the low branchlets and
# `fit` brings the crown back to its box.
_LEVELS = {
    "flat": {1: _NEAREST,
             2: Level(share=0.605, size=1.27, swing=0.27, widest=2.04, thickets=0.71, mats=0.61, floor=1.95, stems=0.5,
                      sides=3, places=(0, 1, 5), twigs=1),
             3: Level(share=0.315, size=1.88, swing=0.48, widest=1.73, thickets=0.07, mats=0.57, floor=1.20, stems=0.34,
                      sides=3, places=(0, 1, 5), twigs=0)},
    "full": {1: _NEAREST,
             2: Level(share=0.605, size=1.26, swing=0.32, widest=2.13, thickets=0.835, mats=0.93, floor=2.0, stems=0.5,
                      sides=3, places=(0, 1, 5), twigs=1),
             3: Level(share=0.315, size=1.83, swing=0.57, widest=1.70, thickets=0.64, mats=0.24, floor=2.19, stems=0.34,
                      sides=3, places=(0, 1, 5), twigs=0)}}

# where the pictures of the whole bush are in the far texture, twice as wide as high: front, side, from above
FAR_RECTS = ((0.01, 0.52, 0.49, 0.98), (0.01, 0.02, 0.49, 0.48), (0.51, 0.02, 0.99, 0.98))
ROOF = 0.72  # how high the middle of the picture from above is in the far level, as a share of the height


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
    mats_end: float  # how far down the outline they go: 0 is the top, 1 the lower edge
    mat_size: tuple  # from the smallest to the largest, as above
    depth: float  # how far below the outline the mats lie, in metres
    fill: int  # thickets behind the branchlets
    fill_size: tuple
    fill_seed: int  # chosen so that they stand where one would look into the bush from eye height
    stems: int
    creeping: float  # the share of a stem's length that lies on the ground
    bend: float  # longer twigs are bent, in metres
    lowest: float  # above the ground, where twigs leave the stems, in metres
    cones: int
    floor: int  # large mats low inside
    floor_size: float
    floor_out: float  # how far out they lie, as a share
    floor_up: tuple  # how high they lie, in the middle and at the edge, as shares of the height
    skirt: float  # the height at which the crown begins, as a share: there lies the far picture from above


FLAT = Shape(
    name="flat", height=1.0, width=3.0, seed=13,
    profile=((0.0, 0.86), (0.40, 0.92), (0.72, 0.84), (0.92, 0.62), (1.0, 0.36), (0.97, 0.20)),
    lean=(0.10, 0.36), lobes=0.64, bumps=0.20, centre=-0.9,
    branchlets=116, size=(0.78, 1.18), mats=45, mats_end=0.78, mat_size=(1.93, 2.23), depth=0.29,
    fill=16, fill_size=(2.29, 2.64), fill_seed=18, stems=7, creeping=0.7, bend=0.6, lowest=0.0, cones=8,
    floor=33, floor_size=2.95, floor_out=0.79, floor_up=(0.30, 0.06), skirt=0.08)
FULL = Shape(
    name="full", height=2.5, width=3.5, seed=1,
    profile=((0.0, 0.92), (0.30, 0.95), (0.60, 0.84), (0.85, 0.64), (1.0, 0.46), (0.98, 0.37), (0.90, 0.27)),
    lean=(0.08, 0.36), lobes=0.18, bumps=0.09, centre=0.05,
    branchlets=98, size=(0.87, 1.37), mats=55, mats_end=0.62, mat_size=(2.35, 2.65), depth=0.31,
    fill=36, fill_size=(3.01, 3.46), fill_seed=1159, stems=6, creeping=0.0, bend=0.89, lowest=0.12, cones=16,
    floor=16, floor_size=3.3, floor_out=0.60, floor_up=(0.30, 0.18), skirt=0.11)
SHAPES = FLAT, FULL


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


def _shoot_to(tip, way, length, width, turn, widest=1.5):
    """A shoot with its tip at the given place. No corner of its cards goes below the ground: it gets shorter, and
    wider by as much, up to `widest` times, or moves up."""
    way = unit(way)
    # the second card stands upright on its edge, so its corners are lower than the foot by this
    drop = 0.5 * width * math.hypot(way[0], way[1])
    room = max(0.55 * length, min(length, (tip[2] - drop - 0.005) / max(way[2], 0.05)))
    width *= min(widest, length / room)
    drop = 0.5 * width * math.hypot(way[0], way[1])
    foot = tuple(c - room * w for c, w in zip(tip, way))
    lift = max(0.0, drop + 0.005 - foot[2])
    return Shoot((foot[0], foot[1], foot[2] + lift), way, room, 0, turn), width


def _branchlets(shape, crown, sheet):
    """All branchlets of the nearest level, as (tip, way, kind, size, turn, whether it stands at the ground)."""
    rng = random.Random(shape.seed + 1)
    kinds = sorted(k for k in sheet["branches"] if k.isdigit())
    cones = [tip for tip, *_ in _cone_groups(shape, crown)]
    found = []
    for number, (angle, t) in enumerate(crown.spread(shape.branchlets, rng)):
        x, y, z = crown.point(angle, t)
        lean = shape.lean[0] + (shape.lean[1] - shape.lean[0]) * t ** 1.5
        # at most 0.6 in all, about 31 degrees
        side, far = rng.uniform(0.0, 2.0 * math.pi), 0.24 * math.sqrt(rng.random())
        way = unit((lean * math.cos(angle) + far * math.cos(side), lean * math.sin(angle) + far * math.sin(side), 1.0))
        out = rng.uniform(-0.12, 0.02)
        highest = (0.93 + 0.05 * rng.random()) * shape.height
        size, turn = rng.uniform(*shape.size), rng.uniform(0.0, 0.5 * math.pi)
        low = t > 0.5 and z < 0.05 + size * _size(sheet["branches"]["0"], sheet["branch_sheet_m"])[1]
        if low:
            # Nothing hides its foot. A card that leans out here, with its edge to the viewer, is a green line on the ground:
            # these stand nearly upright, and no card points outwards.
            lean *= LOW_LEAN
            way = unit((lean * math.cos(angle), lean * math.sin(angle), 1.0))
            # as far in as its foot would be with the whole lean, or it stands alone like a seedling
            x, y = x - LOW_IN * math.cos(angle), y - LOW_IN * math.sin(angle)
            turn = 0.25 * math.pi + 0.3 * (turn / (0.5 * math.pi) - 0.5)
        # no single tuft above all others
        tip = (x + out * way[0], y + out * way[1], min(z + out * way[2], highest))
        # it makes room for the cones, so that these hang in the light
        back = max((0.20 * (1.0 - math.dist(tip, c) / 0.42) for c in cones), default=0.0)
        if back > 0.0:
            tip = (tip[0] - back * math.cos(angle), tip[1] - back * math.sin(angle), tip[2] - 0.5 * back)
        found.append((tip, way, kinds[number % len(kinds)], size, turn, low))
    return found


def _mats(shape, crown):
    """The pieces of the crown seen from above that close it behind the tips, as (middle, way, size). They stand like the
    side of a tent, 32 degrees and more: a lying one is a dark line from the side, and the straight edge of its shadow
    falls on the cards below."""
    rng = random.Random(shape.seed + 2)
    found = []
    for angle, t in crown.spread(shape.mats, rng, lowest=shape.mats_end):
        x, y, z = crown.point(angle, t)
        edge = max(0.0, t - 0.4)
        turn = angle + rng.uniform(-0.9, 0.9) * (1.0 - t)
        slope = math.radians(rng.uniform(32.0, 50.0) + 35.0 * edge)
        way = math.cos(slope) * math.cos(turn), math.cos(slope) * math.sin(turn), -math.sin(slope)
        inside = 0.90 - 0.40 * edge
        found.append(((inside * x, inside * y, max(0.18, z - rng.uniform(0.7, 1.3) * shape.depth)), way,
                      rng.uniform(*shape.mat_size)))
    return found


def _fill(shape, crown):
    """The thickets that close the crown behind the branchlets, as (tip, way, size, turn)."""
    rng = random.Random(shape.fill_seed)
    found = []
    for angle, t in crown.spread(shape.fill, rng, highest=0.25):
        x, y, z = crown.point(angle, t)
        inside = 1.0 - rng.uniform(0.6, 1.2) * shape.depth / math.hypot(x, y)
        way = unit((0.55 * math.cos(angle) + rng.gauss(0.0, 0.1), 0.55 * math.sin(angle) + rng.gauss(0.0, 0.1), 1.0))
        size, turn = rng.uniform(*shape.fill_size), rng.uniform(-0.45, 0.45)
        turn = 0.0 if t > LOW_FILL else turn
        found.append(((inside * x, inside * y, z - 0.25 * shape.depth), way, size, turn))
    return found


def _floor(shape, crown, count):
    """Large mats low inside the crown, as (middle, way, size): the dark that one sees between the shoots from a slope or
    from above instead of the ground. They lie on a sunflower's spiral, so that few of them leave no gap."""
    rng = random.Random(shape.seed + 6)
    found = []
    for k in range(count):
        angle = k * math.pi * (3.0 - math.sqrt(5.0)) + shape.seed
        out = math.sqrt((k + 0.5) / count) * shape.floor_out
        reach = out * crown.reach(angle)
        turn, slope = rng.uniform(0.0, 2.0 * math.pi), math.radians(rng.uniform(28.0, 34.0))
        way = math.cos(slope) * math.cos(turn), math.cos(slope) * math.sin(turn), -math.sin(slope)
        up = (shape.floor_up[0] + (shape.floor_up[1] - shape.floor_up[0]) * out) * shape.height
        found.append(((reach * math.cos(angle), reach * math.sin(angle), up), way, shape.floor_size))
    return found


def _below_the_tips(middle, way, long, wide, tips, reach, crown):
    """The foot of a mat, moved until each corner is inside the crown and below the tip of a branchlet within `reach`: its
    edge between the tips is a dark slanted line against the sky. None where that is below the ground."""
    side = unit((way[1], -way[0], 0.0))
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
        way = unit((0.45 * math.cos(angle), 0.45 * math.sin(angle), 1.0))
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


def _stems(shape, level, place):
    """The stems that a level has, with only the places that it keeps, and each of these where `place` puts it."""
    lines = stem_lines(shape)
    count, last = int(level.stems * len(lines)), len(lines[0]) - 1
    found = []
    for number in (k * len(lines) // count for k in range(count)):
        thick = (0.040 if shape.creeping else 0.050) * (1.0 - 0.08 * (number % 3))
        found.append(Stem([place(lines[number][k]) for k in level.places],
                          [thick * (1.0 - 0.75 * k / last) for k in level.places]))
    return found


def _wood(shape, level, stems, shoots, sizes):
    """The stems, and the twigs from them to the feet of the shoots, whose pictures are `sizes` times as wide as on the
    sheet."""
    twigs = []
    if level.twigs:
        # a little into the shoot, so that no gap shows
        ends = [(tuple(a + 0.01 * w for a, w in zip(s.at, s.direction)), s.direction, TWIG * size)
                for s, size in zip(shoots, sizes)]
        twigs = [strip(twig, level.twigs + (level.twigs > 1 and twig.carries >= LIMB), BARK_M)
                 for twig in branching(stems, ends, shape.bend, shape.lowest)]
    return dressed(join(*(tube(stem, level.sides, BARK_M) for stem in stems), *twigs), *BARK)


def _card(shape, shoot, rect, width, look, crossed=False, back=True):
    """The card or the crossed cards of one shoot, with the picture at `rect`. Without a back it looks up."""
    return dressed(cards([shoot], crown_centre=(0.0, 0.0, shape.centre * shape.height), sheet={0: rect}, width=width,
                         both_sides=back, own_share=OWN_NORMAL_SHARE, crossed=crossed,
                         front=None if back else (0.0, 0.0, 1.0)), *look)


def _branchlet_cards(shape, crown, sheet, level):
    """The meshes of the branchlets, where these came to stand, and how many times wider than on the sheet they are."""
    everything = _branchlets(shape, crown, sheet)
    meshes, stand, sizes = [], [], []
    for tip, way, kind, own, turn, low in everything[:round(level.share * len(everything))]:
        rect = sheet["branches"][kind]
        wide, length = _size(rect, sheet["branch_sheet_m"])
        shoot, width = _shoot_to(tip, way, own * level.size * length, own * level.size * wide,
                                 turn + (0.0 if low else level.swing), level.widest)
        meshes.append(_card(shape, shoot, rect, width, BRANCHES, crossed=True))
        stand.append(shoot)
        sizes.append(width / wide)
    return meshes, stand, sizes


def _thicket_cards(shape, crown, sheet, level):
    fill = _fill(shape, crown)
    rect = sheet["branches"][THICKET]
    grown = min(level.size, INNER_GROWS)
    meshes = []
    for tip, way, own, turn in fill[:round(level.thickets * len(fill))]:
        width, length = _size(rect, sheet["branch_sheet_m"])
        shoot, width = _shoot_to(tip, way, own * grown * length, own * grown * width, turn)
        meshes.append(_card(shape, shoot, rect, width, BRANCHES))
    return meshes


def _mat_cards(shape, crown, sheet, level, tips):
    """The small mats below the tips, and the large ones low inside."""
    mats = _mats(shape, crown)
    rect = sheet["branches"][MAT]
    width, length = _size(rect, sheet["branch_sheet_m"])
    grown = min(level.size, INNER_GROWS)
    upper = [(middle, way, grown * own) for middle, way, own in mats[:round(level.mats * len(mats))]]
    meshes = []
    for middle, way, own in upper + _floor(shape, crown, round(level.floor * shape.floor)):
        long, wide = own * length, own * width
        foot = _below_the_tips(middle, way, long, wide, tips, 0.25 + 0.17 * level.size, crown)
        if foot is not None:
            meshes.append(_card(shape, Shoot(foot, way, long, 0), rect, wide, BRANCHES, back=False))
    return meshes


def _cone_cards(shape, crown, sheet, solid):
    """The shoots with cones, solid ones on a shoot without or the pictures 2 and 3, which have some, and where they
    stand."""
    meshes, stand = [], []
    for tip, way, colour, count in _cone_groups(shape, crown):
        rect = sheet["shoots"]["0" if solid else {"violet": "2", "brown": "3"}[colour]]
        width, length = _size(rect, sheet["shoot_sheet_m"])
        shoot, width = _shoot_to(tip, way, 1.25 * length, 1.25 * width, 0.0)
        meshes.append(_card(shape, shoot, rect, width, SHOOTS, crossed=True))
        stand.append(shoot)
        if solid:
            outward = math.atan2(tip[1], tip[0])
            at = _along(shoot.at, tip, 0.72 if colour == "violet" else 0.52)
            for k in range(count):
                # side by side around the outer half of the twig, at slightly different heights
                angle = outward + (k - 0.5 * (count - 1)) * 1.15
                flat = math.cos(angle), math.sin(angle)
                foot = (at[0] + 0.022 * flat[0], at[1] + 0.022 * flat[1], at[2] + 0.012 * (k % 2))
                meshes.append(dressed(cone(foot, (*flat, 0.55), sheet["cones"][colour], CONE_M), *SHOOTS))
    return meshes, stand


def _near_level(shape, sheet, number):
    """The cards, the cones and the wood of a level."""
    crown, level = _Crown(shape), _LEVELS[shape.name][number]
    branchlets, shoots, sizes = _branchlet_cards(shape, crown, sheet, level)
    tips = [_along(s.at, tuple(a + w for a, w in zip(s.at, s.direction)), s.length) for s in shoots]
    cones, with_cones = _cone_cards(shape, crown, sheet, solid=number == 1) if number < 3 else ([], [])
    leaves = join(*branchlets, *_thicket_cards(shape, crown, sheet, level),
                  *_mat_cards(shape, crown, sheet, level, tips), *cones)
    fitted = fit(leaves, shape.width, shape.height)
    shoots = [s._replace(at=fitted.crown(s.at)) for s in shoots + with_cones]
    squeezed = math.sqrt(fitted.stretch[0] * fitted.stretch[1])
    sizes = [squeezed * size for size in sizes + [1.0] * len(with_cones)]
    return join(Mesh([fitted.crown(p) for p in leaves.points], leaves.faces),
                _wood(shape, level, _stems(shape, level, fitted.stem), shoots, sizes))


def far_cards(shape):
    """The planes from which the pictures of the whole bush are taken: two upright ones, which the far level shows as they
    are, and one from above, which it shows as a roof (`_roof`). For each the corners, counter-clockwise from its front with
    the lower left one first."""
    w, h = 0.5 * shape.width, shape.height
    # where the crown begins; the eaves of the roof are at this height
    z = shape.skirt * h
    return [((-w, 0.0, 0.0), (w, 0.0, 0.0), (w, 0.0, h), (-w, 0.0, h)),
            ((0.0, -w, 0.0), (0.0, w, 0.0), (0.0, w, h), (0.0, -w, h)),
            ((-w, -w, z), (w, -w, z), (w, w, z), (-w, w, z))]


def _roof(shape):
    """The picture from above, raised to a roof of four triangles that show their upper side only. From a slope it hides the
    dark foot of the upright pictures, and none of the ground shows between them.

    The game leaves out a face where its normal is square to the view. So these normals point straight up, and the roof is
    gone for a viewer at eye level, who sees the upright pictures; and those keep one normal all over, because normals that
    spread out like a crown's cut holes into both of them."""
    corners, (u0, v0, u1, v1) = far_cards(shape)[2], FAR_RECTS[2]
    points = [(0.0, 0.0, ROOF * shape.height), *corners]
    uvs = [(0.5 * (u0 + u1), 0.5 * (v0 + v1)), (u0, v0), (u1, v0), (u1, v1), (u0, v1)]
    sides = [(0, k, k % 4 + 1) for k in range(1, 5)]
    return Mesh(points, [Face(side, ((0.0, 0.0, 1.0),) * 3, tuple(uvs[i] for i in side), "", "") for side in sides])


def _far(shape):
    return dressed(join(pictures(far_cards(shape)[:2], FAR_RECTS[:2]), _roof(shape)),
                   PATH + f"pinusmugo_{shape.name}_far_ca.paa", PATH + "far.rvmat")


def _crown_hull(shape, material):
    """The crown as players, bullets and eyes meet it: smaller than what is seen, because its edge is thin."""
    w, h = 0.5 * shape.width, shape.height
    points = [(0.0, 0.0, 0.92 * h)]
    for count, out, up in ((5, 0.45, 0.82), (6, 0.80, 0.42), (4, 0.50, 0.12)):
        points += [(out * w * math.cos(2.0 * math.pi * (k + 0.25 * count) / count),
                    out * w * math.sin(2.0 * math.pi * (k + 0.25 * count) / count), up * h) for k in range(count)]
    return hull(points, "component01", material)


def _collision(shape, foliage, wood):
    # two stems on opposite sides; the first point is the stub below the ground
    lines = stem_lines(shape)
    first, second = lines[0], lines[len(lines) // 2]
    return join(_crown_hull(shape, foliage), stem_hull(first[1], first[3], 0.05, "component02", wood),
                 stem_hull(second[1], second[3], 0.05, "component03", wood))


def levels(shape: Shape, sheet: dict) -> list[Lod]:
    """The LODs of a bush; `sheet` is what sheet.json holds."""
    quiet = {"lodnoshadow": "1"}
    visual = []
    for number in _LEVELS[shape.name]:
        visual.append(Lod(float(number), _near_level(shape, sheet, number), dict(quiet)))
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
