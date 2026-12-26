# SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
# SPDX-License-Identifier: CC0-1.0
"""The textures of Pinus mugo: shoots, cones and bark, all from numbers, none from a photo.

    blender --background --factory-startup --python-exit-code 1 --python models/pinus_mugo/textures.py -- --out DIR
    python3 models/pinus_mugo/textures.py --check DIR

`--out` models the shoots and cones as meshes, renders them with Cycles and writes the pictures and `sheet.json`.
`--check` needs no Blender. Both need numpy and PIL, in Blender's own Python too (Debian's Blender uses the system's).

All shoots have the same scale in the picture, SHOOT_PX_M pixels for one metre, and stand in the middle of the lower
edge of their rectangle, up to 6 pixels above it. The cones stand base down. The pictures hold colour without directed
light, only with a soft occlusion.
"""
import argparse
import json
import math
import sys
from pathlib import Path
from typing import NamedTuple

import numpy as np
from PIL import Image

# pixels along each side
SIZES = {"pinusmugo_ca": 2048, "pinusmugo_no": 2048, "pinusmugo_mca": 1024, "pinusmugo_wind_co": 512,
         "pinusmugo_branch_ca": 2048, "pinusmugo_branch_no": 1024, "pinusmugo_branch_mca": 1024,
         "pinusmugo_branch_wind_co": 256, "pinusmugo_bark_co": 1024, "pinusmugo_bark_no": 1024,
         "pinusmugo_flat_far_ca": (1024, 512), "pinusmugo_full_far_ca": (1024, 512)}
SHEET_PX = SIZES["pinusmugo_ca"]
SHOOT_PX_M = 4300.0
GUTTER = 16  # pixels between two rectangles, and how far the colour goes beyond the alpha edge
SAMPLES = 96
# The mca is nearly white, darker inside the crown: white leaves the colour as it is.
MCA_MEAN = 0.90
# How bright the far pictures of each bush are, the upright ones and the one from above, chosen in the game so that the bush
# is as bright on both sides of the change of the level, from eye level and from a slope. The flat bush has more of its
# crown in the sun; the roof with the picture from above gets more light than the crown does.
FAR_MEAN = {"flat": (45.0 / 255.0, 30.0 / 255.0), "full": (35.0 / 255.0, 28.0 / 255.0)}
# The light of the game shades the far pictures once more, so their own light and dark is drawn together: 1 leaves it, 0
# makes them even.
FAR_CONTRAST = 0.6
GOLDEN = math.pi * (3.0 - math.sqrt(5.0))


# --- picture tools and checks: no Blender -------------------------------------------------------------------------

def cover(alpha):
    """The share of the pixels of an 8-bit alpha that are at least half opaque."""
    return float(np.mean(np.asarray(alpha) >= 128))


def mipmap(alpha, level):
    """The alpha averaged over blocks of 2 ** level pixels; a rest at the edges is dropped."""
    step = 2 ** level
    rows, columns = (n // step for n in alpha.shape)
    blocks = np.asarray(alpha, float)[:rows * step, :columns * step].reshape(rows, step, columns, step)
    return blocks.mean(axis=(1, 3))


def shoot_problems(alpha):
    """What is wrong with the alpha of one shoot's rectangle."""
    full, small = cover(alpha), cover(mipmap(alpha, 4))
    problems = []
    if not 0.35 <= full <= 0.70:
        problems.append(f"covers {100 * full:.0f} % of its rectangle, not 35 to 70 %")
    if small < 0.6 * full:
        problems.append(f"keeps {100 * small / full:.0f} % of its cover at mipmap 4, not 60 %")
    return problems


def candle_problems(alpha):
    """What is wrong with the outline of one branchlet: at least three tips have to stand apart."""
    solid = np.asarray(alpha) >= 128
    rows = len(solid)
    tops = np.where(solid.any(axis=0), rows - solid.argmax(axis=0), 0) / rows
    tops = [part.max() for part in np.array_split(tops, min(96, len(tops)))]
    tips, low, high, climbing = 0, 0.0, 0.0, True
    for top in [*tops, 0.0]:
        if climbing:
            high = max(high, top)
            if top < high - 0.08:
                tips, low, climbing = tips + 1, top, False
        else:
            low = min(low, top)
            if top > low + 0.08:
                high, climbing = top, True
    return [] if tips >= 3 else [f"has {tips} separate tips, not 3 or more"]


def tip_problems(alpha, px_m, half):
    """What is wrong with the end of the highest shoot of a rectangle: 16 mm below its tip it has to be nearly as wide as
    anywhere in its upper 60 mm, a round tuft and not a spear. `px_m`: pixels for one metre; `half`: how far to each side
    of the tip the shoot reaches at most, in metres, so that its neighbours do not count."""
    solid = np.asarray(alpha) >= 128
    rows, columns = np.nonzero(solid)
    top = rows.min()
    middle = int(np.median(columns[rows < top + 0.012 * px_m]))
    reach = round(half * px_m)

    def width(below):
        """Of the shoot between 4 mm above and below this place, without the last needles at both sides, in metres."""
        low = max(0.0, below - 0.004)
        here = solid[top + int(low * px_m):top + int((below + 0.004) * px_m), max(0, middle - reach):middle + reach]
        found = np.nonzero(here)[1]
        return (np.percentile(found, 97) - np.percentile(found, 3)) / px_m if len(found) else 0.0

    share = width(0.016) / max(width(0.001 * k) for k in range(4, 61, 4))
    return [] if share >= 0.70 else [f"has {100 * share:.0f} % of its width 16 mm below its tip, not 70 % or more"]


def cone_problems(alpha):
    """What is wrong with the alpha of one cone's rectangle. A cone is solid, so it fills most of it; and so do the
    pictures that close the crown behind the branchlets."""
    full = cover(alpha)
    return [] if full >= 0.5 else [f"covers {100 * full:.0f} % of its rectangle, not 50 % or more"]


def seam_problems(picture):
    """The edges of a tiling picture that differ more than any two neighbouring lines inside it."""
    picture = np.asarray(picture, float)
    problems = []
    for axis, name in ((1, "left and right"), (0, "top and bottom")):
        lines = np.moveaxis(picture, axis, 0)
        inside = np.abs(np.diff(lines, axis=0)).reshape(len(lines) - 1, -1).mean(axis=1).max()
        seam = np.abs(lines[0] - lines[-1]).mean()
        if seam > inside:
            problems.append(f"the {name} edges differ by {seam:.1f}, lines inside by {inside:.1f} at most")
    return problems


def _pixels(rect):
    """A rectangle of sheet.json as left, top, right, bottom in pixels."""
    u0, v0, u1, v1 = rect
    return tuple(round(SHEET_PX * c) for c in (u0, 1.0 - v1, u1, 1.0 - v0))


def _inside(box):
    return 0 <= box[0] < box[2] <= SHEET_PX and 0 <= box[1] < box[3] <= SHEET_PX


def _boxes(sheet, *kinds):
    """The rectangles in pixels, under the names that the problems use."""
    return {f"{kind} {k}": _pixels(r) for kind, group in kinds for k, r in sorted(sheet[group].items())}


def both_sides(size):
    """An entry of SIZES as width and height."""
    return size if isinstance(size, tuple) else (size, size)


def _alpha_problems(alpha, boxes, px_m):
    """What is wrong with the alpha of the whole sheet, `px_m` pixels for one metre. A rectangle that leaves the picture
    is not looked at."""
    problems, outside = [], alpha > 0
    for name, box in boxes.items():
        if not _inside(box):
            continue
        left, top, right, bottom = box
        outside[top:bottom, left:right] = False
        find = cone_problems if name.startswith("cone") or name in ("branch thicket", "branch mat") else shoot_problems
        wrong = find(alpha[top:bottom, left:right])
        if not wrong and find is shoot_problems:
            branch = name.startswith("branch")
            wrong = tip_problems(alpha[top:bottom, left:right], px_m, 0.033 if branch else 0.050)
            wrong += candle_problems(alpha[top:bottom, left:right]) if branch else []
        problems += [f"{name} {p}" for p in wrong]
    if outside.any():
        problems.append(f"{outside.sum()} pixels with alpha lie outside all rectangles")
    return problems


def _sheet_problems(boxes, expected):
    if set(boxes) != expected:
        return [f"sheet.json has {sorted(boxes)}, not {sorted(expected)}"]
    problems = [f"{name} leaves the picture: {box}" for name, box in boxes.items() if not _inside(box)]
    names = sorted(boxes)
    for i, first in enumerate(names):
        for second in names[i + 1:]:
            a, b = boxes[first], boxes[second]
            if max(b[0] - a[2], a[0] - b[2], b[1] - a[3], a[1] - b[3]) < GUTTER:
                problems.append(f"{first} and {second} are closer than {GUTTER} pixels")
    return problems


def check(folder):
    """The problems of an output folder, one line for each; none means that it passes."""
    folder = Path(folder)
    problems, pictures = [], {}
    for name, size in SIZES.items():
        path = folder / f"{name}.png"
        if not path.is_file():
            problems.append(f"{path.name} is missing")
            continue
        with Image.open(path) as picture:
            mode = "RGBA" if name.endswith("ca") else "RGB"
            width, height = both_sides(size)
            if picture.size != (width, height) or picture.mode != mode:
                problems.append(f"{path.name} is {picture.width} x {picture.height} {picture.mode}, "
                                f"not {width} x {height} {mode}")
                continue
            pictures[name] = np.asarray(picture)
    if not (folder / "sheet.json").is_file():
        return [*problems, "sheet.json is missing"]
    sheet = json.loads((folder / "sheet.json").read_text())
    for name, px_m, boxes, expected in (
            ("pinusmugo_ca", SHOOT_PX_M, _boxes(sheet, ("shoot", "shoots"), ("cone", "cones")),
             {f"shoot {k}" for k in range(6)} | {"cone violet", "cone brown"}),
            ("pinusmugo_branch_ca", BRANCH_PX_M, _boxes(sheet, ("branch", "branches")),
             {f"branch {k}" for k in (*range(BRANCHLETS), "thicket", "mat")})):
        problems += _sheet_problems(boxes, expected)
        if name in pictures:
            problems += _alpha_problems(pictures[name][..., 3], boxes, px_m)
    for bush, wanted in FAR_MEAN.items():
        name = f"pinusmugo_{bush}_far_ca"
        if name in pictures:
            # bush.FAR_RECTS: the picture from above has the right half
            for what, half, bright in zip(("upright", "from above"), np.split(pictures[name], 2, axis=1), wanted):
                solid = half[..., 3] >= 128
                mean = float(half[solid][:, :3].mean()) if solid.any() else 0.0
                if abs(mean - 255.0 * bright) > 3.0:
                    problems.append(f"{name}, {what}: the mean of the opaque part is {mean:.0f}, "
                                    f"not about {255.0 * bright:.0f}")
    for name in ("pinusmugo_bark_co", "pinusmugo_bark_no"):
        if name in pictures:
            problems += [f"{name}: {p}" for p in seam_problems(pictures[name])]
    return problems


def bleed(colour, alpha):
    """The colour of the opaque pixels carried GUTTER pixels outwards, and beyond that that of the nearer shapes.

    Otherwise the background would show around the needles in the mipmaps, and in the small ones the other end of the
    sheet: they average over more than the gutter.
    """
    known = alpha > 0.1
    out = np.where(known[..., None], colour, 0.0)
    for _ in range(GUTTER):
        total, count = np.zeros_like(out), np.zeros(known.shape)
        padded, there = np.pad(out, ((1, 1), (1, 1), (0, 0))), np.pad(known, 1)
        for down in (0, 1, 2):
            for right in (0, 1, 2):
                window = np.s_[down:down + known.shape[0], right:right + known.shape[1]]
                total += padded[window]
                count += there[window]
        new = ~known & (count > 0)
        out[new] = total[new] / count[new][:, None]
        known = known | new
    return np.where(known[..., None], out, _pyramid(out, known.astype(float)))


def _pyramid(colour, weight):
    """A pixel without weight takes the mean of the smallest block of 2, 4, 8 ... pixels around it that has some."""
    if not weight.any() or min(weight.shape) == 1:
        total = max(1e-12, weight.sum())
        return np.broadcast_to((colour * weight[..., None]).sum(axis=(0, 1)) / total, colour.shape)
    share = _half(weight)[..., 0]
    mean = _half(colour * weight[..., None]) / np.maximum(share, 1e-12)[..., None]
    known = share > 0.0
    coarse = np.where(known[..., None], mean, _pyramid(mean, known.astype(float)))
    return np.where(weight[..., None] > 0.0, colour, coarse.repeat(2, axis=0).repeat(2, axis=1))


def _to_srgb(linear):
    linear = np.clip(linear, 0.0, 1.0)
    return np.where(linear <= 0.0031308, 12.92 * linear, 1.055 * linear ** (1.0 / 2.4) - 0.055)


def _to_linear(srgb):
    srgb = np.asarray(srgb, float)
    return np.where(srgb <= 0.04045, srgb / 12.92, ((srgb + 0.055) / 1.055) ** 2.4)


def _rgb(red, green, blue):
    """A colour as a picture shows it, 0 to 255, in linear light."""
    return _to_linear(np.array((red, green, blue)) / 255.0)


def _half(picture):
    """Half the size, each pixel the mean of four."""
    rows, columns = picture.shape[0] // 2, picture.shape[1] // 2
    return picture.reshape(rows, 2, columns, 2, -1).mean(axis=(1, 3))


def _eight_bit(picture):
    return np.round(np.clip(picture, 0.0, 1.0) * 255.0).astype(np.uint8)


def _save(folder, name, picture):
    Image.fromarray(_eight_bit(picture)).save(Path(folder) / f"{name}.png", optimize=False, compress_level=9)


# --- meshes: numpy only, metres, X right, Z up, seen from the front, from -Y ---------------------------------------

class Shape(NamedTuple):
    points: np.ndarray  # n x 3
    quads: np.ndarray  # m x 4, counter-clockwise from outside
    colours: np.ndarray  # n x 3, linear


def _join(shapes):
    offsets = np.cumsum([0] + [len(s.points) for s in shapes])
    return Shape(np.concatenate([s.points for s in shapes]),
                 np.concatenate([s.quads + o for s, o in zip(shapes, offsets)]),
                 np.concatenate([s.colours for s in shapes]))


def _unit(vectors):
    return vectors / np.maximum(np.linalg.norm(vectors, axis=-1, keepdims=True), 1e-12)


def _smooth(low, high, value):
    t = np.clip((value - low) / (high - low), 0.0, 1.0)
    return t * t * (3.0 - 2.0 * t)


def _mix(a, b, t):
    return a + (b - a) * np.asarray(t)[..., None]


def _grain(points, cell, seed):
    """Smooth noise from 0 to 1 at points in space, one lump for each `cell`."""
    table = np.random.default_rng(seed).random((32, 32, 32))
    place = np.asarray(points) / cell + 1000.0
    low = np.floor(place).astype(int)
    t = _smooth(0.0, 1.0, place - low)
    total = 0.0
    for corner in np.ndindex(2, 2, 2):
        weight = np.prod(np.where(corner, t, 1.0 - t), axis=-1)
        total = total + weight * table[tuple(np.moveaxis((low + corner) % 32, -1, 0))]
    return total


def _loft(rings, colours):
    """A closed skin over rings of points, rings x around x 3, each counter-clockwise seen from the end."""
    colours = np.broadcast_to(colours, rings.shape)
    # both ends run together in one place
    rings = np.concatenate([np.broadcast_to(rings[:1].mean(axis=1, keepdims=True), rings[:1].shape), rings,
                            np.broadcast_to(rings[-1:].mean(axis=1, keepdims=True), rings[-1:].shape)])
    colours = np.concatenate([colours[:1], colours, colours[-1:]])
    count, around = rings.shape[:2]
    ring, k = np.meshgrid(np.arange(count - 1), np.arange(around), indexing="ij")
    after = (k + 1) % around
    quads = np.stack([ring * around + k, ring * around + after, (ring + 1) * around + after,
                      (ring + 1) * around + k], axis=-1).reshape(-1, 4)
    return Shape(rings.reshape(-1, 3), quads, colours.reshape(-1, 3))


class Spec(NamedTuple):
    """One shoot. Lengths in metres, colours linear, places from 0 at the base to 1 at the bud."""
    twig: float  # from the base to the bud
    bend: float  # how far the middle of the twig swings to the right
    pairs: int
    green: np.ndarray
    old: tuple  # the colours of old needles at the base, or none
    old_until: float
    bare: float  # the place of the lowest needles
    cones: tuple  # (kind, place, angle around the twig, tilt away from it)
    seed: int
    needle: tuple = (0.036, 0.045)  # the shortest and the longest needle
    pale: float = 0.0  # how much lighter the needles at the tip are, and darker those at the base


def _twig_line(spec, place):
    """Points of the twig: it swings to one side and comes back, so that the picture stays in the middle."""
    place = np.asarray(place, float)
    return np.stack([spec.bend * np.sin(math.pi * place) * (1.0 - 0.35 * place),
                     0.3 * spec.bend * np.sin(2.0 * place), place * spec.twig], axis=-1)


def _twig_frame(spec, place):
    along = _unit(_twig_line(spec, np.asarray(place) + 1e-3) - _twig_line(spec, np.asarray(place) - 1e-3))
    side = _unit(np.cross(along, (0.0, 1.0, 0.0)))
    return along, side, np.cross(along, side)


_NEEDLE_RINGS = 11
_NEEDLE_AROUND = 6
NEEDLE_WIDTH = 0.0015


def _needles(spec, random):
    """All needles of a shoot, two and two from one sheath, and the papery scales between the sheaths."""
    count = spec.pairs
    # closer together towards the tip
    place = spec.bare + (1.0 - spec.bare) * (np.linspace(0.0, 1.0, count) ** 0.66)
    place = np.clip(place + random.normal(0.0, 0.004, count), 0.0, 1.0)
    turn = np.arange(count) * GOLDEN + random.normal(0.0, 0.16, count)
    along, side, other = _twig_frame(spec, place)
    out = np.cos(turn)[:, None] * side + np.sin(turn)[:, None] * other
    around = np.cross(along, out)
    root = _twig_line(spec, place) + 0.0022 * out

    # measured on photos from the sheath to the point: 55 to 60 degrees along the twig, and around the bud 10 to 45, a round
    # tuft. The needle begins some 10 degrees wider
    tuft = _smooth(0.80, 0.97, place)
    open_angle = np.radians(66.0 - 3.0 * place - 23.0 * tuft)
    open_angle = open_angle + np.radians(np.clip(random.normal(0.0, 5.0 + 6.0 * tuft), -20.0, 12.0))
    length = random.uniform(*spec.needle, count) * (1.0 + 0.08 * tuft)
    age = np.zeros(count)
    if spec.old:
        age = np.clip((spec.old_until - place) / 0.14 + random.normal(0.0, 0.5, count), 0.0, 1.0)
    # some of the old ones are gone
    stays = (age < 0.4) | (random.random(count) < 0.78)
    # the bud shows between the needles in front of it
    stays &= ~((place > 0.93) & (out[:, 1] < -0.80))
    tone = random.normal(0.0, 1.0, count)
    pick = random.random(count)

    t = np.linspace(0.0, 1.0, _NEEDLE_RINGS)
    shapes = []
    for i in np.flatnonzero(stays):
        for twin in (-1.0, 1.0):
            # the needle turns towards the tip as it goes on
            closing = math.radians(random.normal(17.0, 5.0))
            theta = open_angle[i] - closing * t ** 0.8
            sway = twin * math.radians(random.normal(6.5, 2.0)) + math.radians(random.normal(0.0, 3.0)) * t
            step = (np.cos(theta)[:, None] * along[i] + np.sin(theta)[:, None] * out[i]
                    + np.tan(sway)[:, None] * around[i])
            step = _unit(step) * length[i] * random.uniform(0.95, 1.03) / (_NEEDLE_RINGS - 1)
            line = root[i] + twin * 0.0004 * around[i]
            line = line + np.concatenate([np.zeros((1, 3)), np.cumsum(step[:-1], axis=0)])
            tangent = _unit(step)
            wide = _unit(np.cross(tangent, _unit(out[i] + twin * 0.5 * around[i])))
            thick = np.cross(tangent, wide)
            radius = 0.5 * NEEDLE_WIDTH * np.interp(t, (0.0, 0.05, 0.12, 0.88, 0.96, 1.0),
                                                    (0.72, 0.85, 1.0, 1.0, 0.88, 0.40))
            angle = 2.0 * math.pi * np.arange(_NEEDLE_AROUND) / _NEEDLE_AROUND
            ring = (np.cos(angle)[None, :, None] * wide[:, None] + 0.62 * np.sin(angle)[None, :, None] * thick[:, None])
            rings = line[:, None] + radius[:, None, None] * ring

            shade = math.exp(0.17 * tone[i] + random.normal(0.0, 0.07)) * (1.0 + spec.pale * (2.0 * place[i] - 1.0))
            hue = _mix(spec.green, spec.green * (1.30, 1.08, 0.74), np.clip(0.3 + 0.32 * random.normal(), 0, 1))
            colour = np.tile(hue * shade, (_NEEDLE_RINGS, 1))
            colour = _mix(colour, colour * (1.25, 1.18, 0.95), 0.6 * _smooth(0.45, 0.0, t))  # paler near the sheath
            colour = _mix(colour, _rgb(136, 134, 62), 0.6 * _smooth(0.90, 1.0, t))  # the point is yellow
            if age[i] > 0.0:
                dead = spec.old[int(pick[i] * len(spec.old))] * shade
                # they turn from the tip
                colour = _mix(colour, dead, np.clip(age[i] * 1.7 - 0.7 * (1.0 - t), 0.0, 1.0))
            sheath = _mix(_rgb(88, 66, 48), _rgb(132, 116, 96), random.random())
            colour = _mix(colour, sheath, _smooth(0.10, 0.075, t))
            shapes.append(_loft(rings, colour[:, None]))
        shapes.append(_papery_scale(root[i], along[i], out[i], around[i], random))
    return shapes


def _papery_scale(root, along, out, around, random):
    """A small dry scale at the foot of a sheath; on the older twig they stay as a rough skin."""
    lean = math.radians(random.uniform(15.0, 55.0))
    up = math.cos(lean) * along + math.sin(lean) * out
    length, width = random.uniform(0.003, 0.006), random.uniform(0.0011, 0.0018)
    t = np.array((0.0, 0.45, 0.8, 1.0))
    centre = root - 0.0012 * out + up * (length * t)[:, None]
    half = width * np.array((0.9, 1.0, 0.6, 0.08))
    face = np.cross(up, around)
    angle = 2.0 * math.pi * np.arange(6) / 6
    rings = centre[:, None] + half[:, None, None] * (np.cos(angle)[None, :, None] * around
                                                    + 0.25 * np.sin(angle)[None, :, None] * face)
    pale = _mix(_rgb(112, 72, 46), _rgb(168, 148, 124), random.random() ** 1.6)
    colours = _mix(np.tile(_rgb(84, 54, 38), (4, 1)), pale, t)
    return _loft(rings, colours[:, None])


def _twig(spec, random):
    """The twig itself, with the cushions the needles sit on."""
    rings, around = 260, 28
    place = np.linspace(0.0, 1.0, rings)
    along, side, other = _twig_frame(spec, place)
    angle = 2.0 * math.pi * np.arange(around) / around
    direction = np.cos(angle)[None, :, None] * side[:, None] + np.sin(angle)[None, :, None] * other[:, None]
    # ridges that wind around it as the needles do
    ridge = np.abs(np.sin(2.5 * angle[None] + 260.0 * spec.twig * place[:, None] * 2.0)
                   * np.sin(4.0 * angle[None] - 210.0 * spec.twig * place[:, None] * 2.0))
    radius = (0.0033 - 0.0010 * place)[:, None] + 0.0007 * ridge + random.normal(0.0, 0.00012, (rings, around))
    points = _twig_line(spec, place)[:, None] + radius[..., None] * direction
    colours = _mix(_mix(_rgb(92, 86, 78), _rgb(112, 76, 50), _smooth(0.1, 0.7, place)[:, None]),
                   _rgb(138, 110, 84), 0.32 * ridge ** 1.5)
    return _loft(points, colours)


def _scaled_body(length, width, scales, seed, colours, relief, blunt, grid=(340, 420)):
    """An egg-shaped body covered with rhombic scales in spirals: a closed cone or a bud. Base at 0, tip up.

    `colours`: the groove, the scale, the umbo in the middle of the scale. Each scale is a low pyramid. `grid`: points
    from the base to the tip and around.
    """
    random = np.random.default_rng(seed)
    rows, around = grid
    t = np.linspace(0.0, 1.0, rows)
    profile = np.sin(math.pi * np.clip(t, 0.0, 1.0) ** blunt) ** 0.62 * (1.0 - 0.18 * t)
    profile = 0.5 * width * profile / profile.max()
    height = length * t
    area = np.concatenate([[0.0], np.cumsum(0.5 * (profile[1:] + profile[:-1]) * np.hypot(np.diff(profile),
                                                                                        np.diff(height)))])
    seat = np.interp((np.arange(scales) + 0.5) / scales * area[-1], area, t)
    seat_angle = np.arange(scales) * GOLDEN
    path = np.concatenate([[0.0], np.cumsum(np.hypot(np.diff(profile), np.diff(height)))])
    seat_path = np.interp(seat, t, path)
    angle = 2.0 * math.pi * np.arange(around) / around
    near, second = np.full((rows, around), 9.0), np.full((rows, around), 9.0)
    owner = np.zeros((rows, around), int)
    down_of = np.zeros((rows, around))
    for k in range(scales):
        away = (angle - seat_angle[k] + math.pi) % (2.0 * math.pi) - math.pi
        # in the middle between the radius here and at the seat, so that cells near the ends stay round
        across = away[None] * np.maximum(profile, 0.12 * width)[:, None]
        down = (path - seat_path[k])[:, None]
        distance = np.hypot(across, 1.12 * down)
        closer = distance < near
        second = np.where(closer, near, np.minimum(second, distance))
        near = np.where(closer, distance, near)
        owner = np.where(closer, k, owner)
        down_of = np.where(closer, down, down_of)
    size = math.sqrt(2.0 * math.pi * area[-1] / scales)
    edge = np.clip((second - near) / size, 0.0, 1.0)
    pyramid = _smooth(0.0, 0.16, edge) * 0.55 + 0.45 * np.clip(1.0 - near / (0.62 * size), 0.0, 1.0)
    umbo = _smooth(0.24, 0.10, near / size)
    keel = np.exp(-(down_of / (0.07 * size)) ** 2) * _smooth(0.05, 0.3, edge)
    # the upper edge of each scale stands out over the next
    lift = np.clip(0.5 + down_of / size, 0.0, 1.0) * _smooth(0.0, 0.1, edge)
    radius = profile[:, None] + relief * (pyramid + 0.16 * umbo + 0.14 * keel + 0.35 * lift
                                          - 1.0) * _smooth(0.0, 0.10, t)[:, None] * _smooth(1.0, 0.94, t)[:, None]
    radius = np.maximum(radius, 1e-5)
    groove, scale, middle = colours
    tone = np.exp(random.normal(0.0, 0.16, scales))[owner]
    worn = random.uniform(0.45, 1.0, scales)[owner]
    points = np.stack([radius * np.cos(angle), radius * np.sin(angle),
                       np.broadcast_to(height[:, None], radius.shape)], axis=-1)
    lumps, dust = _grain(points, 0.22 * size, seed), _grain(points, 0.07 * size, seed + 1)
    # the pale, weathered middle has a ragged edge
    pale = _smooth(0.46, 0.78, 1.0 - near / (0.62 * size) + 0.62 * (lumps - 0.5) + 0.35 * (dust - 0.5))
    colour = _mix(_mix(groove, scale, _smooth(0.02, 0.24, edge)) * tone[..., None], middle, worn * pale * 0.85)
    colour = colour * (0.72 + 0.32 * lumps + 0.24 * dust)[..., None]
    return _loft(points, colour)


def _open_cone(length, seed):
    """A ripe cone: woody scales in spirals that stand apart, thick at their ends, dark between them."""
    random = np.random.default_rng(seed)
    scales, around = 84, 40
    # what shows between the scales are the roots of the others
    core = _scaled_body(0.80 * length, 0.44 * length, 70, seed, (_rgb(50, 33, 24), _rgb(96, 65, 43),
                                                                 _rgb(116, 84, 58)), 0.0011, 0.80)
    shapes = [_placed(core, (0.0, 0.0, 0.02 * length), (0.0, 0.0, 1.0))]
    ring_angle = 2.0 * math.pi * np.arange(around) / around
    cos, sin = np.cos(ring_angle), np.sin(ring_angle)
    rhombic = 0.5 + 0.5 / (np.abs(cos) + np.abs(sin))
    v = np.linspace(0.0, 1.0, 22)
    # the end of a scale is a rhombic face, bulging a little: rings of this share of its edge
    faces = np.array((0.95, 0.88, 0.78, 0.66, 0.54, 0.42, 0.30, 0.22, 0.14, 0.06))
    up = np.array((0.0, 0.0, 1.0))
    for k in range(scales):
        place = (k + 0.5) / scales
        turn = k * GOLDEN + random.normal(0.0, 0.06)
        out = np.array((math.cos(turn), math.sin(turn), 0.0))
        side = np.array((-math.sin(turn), math.cos(turn), 0.0))
        lean = math.radians(100.0 - 62.0 * place - 34.0 * place ** 5 + random.normal(0.0, 5.0))  # away from the tip
        reach = length * (0.16 + 0.215 * math.sin(math.pi * (0.20 + 0.72 * place)) ** 0.8)
        reach *= random.uniform(0.92, 1.06)
        wide = length * 0.128 * random.uniform(0.86, 1.1) * (0.50 + 0.55 * math.sin(math.pi * (0.22 + 0.68 * place)))
        # the scale rises towards the tip of the cone along its length
        theta = lean - math.radians(24.0) * (v - 0.4)
        step = np.cos(theta)[:, None] * up + np.sin(theta)[:, None] * out
        line = (up * length * (0.05 + 0.68 * place) + 0.05 * length * (1.0 - place ** 3) * out
                + np.concatenate([np.zeros((1, 3)), np.cumsum(step[:-1], axis=0)]) * reach / (len(v) - 1))
        normal = np.cross(side, step)  # the upper side of the scale
        half = wide * np.interp(v, (0.0, 0.3, 0.7, 0.86, 1.0), (0.45, 0.70, 1.0, 1.0, 0.90))
        thick = length * np.interp(v, (0.0, 0.6, 0.80, 0.92, 1.0), (0.012, 0.014, 0.024, 0.040, 0.042))
        # its end looks outwards and a little down
        bulge = length * (0.045 * (1.0 - faces) + 0.007 * _smooth(0.26, 0.16, faces))
        line = np.concatenate([line, line[-1] + bulge[:, None] * step[-1]])
        normal = np.concatenate([normal, np.repeat(normal[-1:], len(faces), axis=0)])
        half, thick = (np.concatenate([w, w[-1] * faces]) for w in (half, thick))
        # drawn out to an edge at both sides, and the end nearly a rhombus
        rings = (line[:, None] + (half[:, None] * -cos * rhombic)[..., None] * side
                 + (thick[:, None] * sin * rhombic)[..., None] * normal[:, None])

        tone = math.exp(random.normal(0.0, 0.15))
        along = np.concatenate([v, 1.0 + 0.2 * (1.0 - faces)])[:, None]
        above = _smooth(-0.3, 0.3, sin)[None]
        inner = _mix(_rgb(52, 33, 23), _rgb(118, 80, 52), _smooth(0.25, 0.85, along) * (0.45 + 0.55 * above))
        middle = np.clip((along - 1.0) / 0.2, 0.0, 1.0)
        # the end: a raised line across it, darker above than below, and a small pale umbo with a dark ring
        end = _mix(_rgb(112, 78, 52), _rgb(148, 113, 80), np.where(sin > 0.0, 0.25, 0.9)[None])
        end = _mix(end, _rgb(160, 134, 106), 0.7 * np.exp(-(sin / 0.22) ** 2)[None])
        end = _mix(end, _rgb(72, 50, 37), 0.8 * _smooth(0.62, 0.70, middle) * _smooth(0.82, 0.76, middle))
        end = _mix(end, _rgb(164, 148, 128), 0.8 * _smooth(0.80, 0.86, middle))
        colour = _mix(inner, end, _smooth(0.99, 1.01, along))
        # the dark line around the end
        colour = _mix(colour, _rgb(46, 31, 24), 0.8 * _smooth(0.88, 0.96, along) * _smooth(1.030, 1.008, along))
        colour = np.broadcast_to(colour, rings.shape)
        lumps, dust = _grain(rings, 0.0011, seed + k), _grain(rings, 0.00035, seed + k + 1)
        colour = _mix(colour, _rgb(166, 152, 136), 0.75 * _smooth(0.52, 0.8, lumps) * _smooth(1.03, 1.08, along))
        shapes.append(_loft(rings, colour * (tone * (0.62 + 0.55 * lumps + 0.60 * dust))[..., None]))
    return _join(shapes)


CONE_LENGTH = 0.04


def _cone(kind):
    if kind == "violet":
        return _scaled_body(CONE_LENGTH, 0.0235, 92, 41, (_rgb(28, 18, 26), _rgb(74, 44, 60), _rgb(148, 126, 116)),
                            0.0019, 0.80)
    return _open_cone(CONE_LENGTH, 42)


def _placed(shape, at, up, turn=0.0, scale=1.0):
    """The shape turned so that its axis points along `up`, with its base at `at`."""
    up = _unit(np.asarray(up, float))
    helper = np.array((0.0, 1.0, 0.0)) if abs(up[1]) < 0.9 else np.array((1.0, 0.0, 0.0))
    x = _unit(np.cross(helper, up))
    y = np.cross(up, x)
    c, s = math.cos(turn), math.sin(turn)
    basis = np.stack([c * x + s * y, c * y - s * x, up])
    return shape._replace(points=np.asarray(at) + scale * shape.points @ basis)


GREEN = _rgb(60, 81, 42)
YELLOW, ORANGE, BROWN = _rgb(164, 124, 46), _rgb(148, 92, 40), _rgb(104, 68, 42)
SHOOTS = (
    Spec(0.208, 0.007, 290, GREEN, (), 0.0, 0.02, (), 11),
    Spec(0.190, -0.014, 275, GREEN * 0.90, (YELLOW, YELLOW, ORANGE), 0.26, 0.04, (), 12),
    Spec(0.170, 0.008, 232, GREEN * 1.04, (), 0.0, 0.03,
         (("violet", 0.60, -0.35, 62.0), ("violet", 0.55, 2.95, 66.0)), 13),
    Spec(0.140, -0.006, 196, GREEN * 0.94, (), 0.0, 0.03, (("brown", 0.34, -0.5, 74.0),), 14),
    Spec(0.120, 0.012, 185, GREEN * 0.97, (BROWN, ORANGE, YELLOW), 0.30, 0.05, (), 15),
    Spec(0.095, -0.004, 165, GREEN * 1.12, (), 0.0, 0.03, (), 16),
)


def _shoot(spec, bud_grid=(340, 420), buds=3):
    random = np.random.default_rng(spec.seed)
    shapes = [_twig(spec, random), *_needles(spec, random)]
    along, side, other = (v[0] for v in _twig_frame(spec, np.array([1.0])))
    tip = _twig_line(spec, 1.0) + 0.003 * along
    bud_colours = (_rgb(92, 50, 32), _rgb(158, 90, 54), _rgb(182, 124, 88))
    for number, (length, width) in enumerate(((0.0145, 0.0062), (0.009, 0.0042), (0.0085, 0.0040))[:buds]):
        bud = _scaled_body(length, width, 60, spec.seed + number, bud_colours, 0.0004, 0.70, bud_grid)
        turn = spec.seed + 2.4 * number
        lean = 0.0 if number == 0 else 0.55
        away = math.cos(turn) * side + 0.4 * math.sin(turn) * other
        shapes.append(_placed(bud, tip + 0.0022 * lean * away / 0.55 - 0.001 * along, along + lean * away))
    for kind, place, turn, tilt in spec.cones:
        along, side, other = (v[0] for v in _twig_frame(spec, np.array([place])))
        # turned a little to the viewer, so that the needles do not hide it
        away = _unit(math.cos(turn) * side + math.sin(turn) * other + np.array((0.0, -0.45, 0.0)))
        tilt = math.radians(tilt)
        at = _twig_line(spec, place) + 0.004 * away + np.array((0.0, -0.010, 0.0))
        shapes.append(_placed(_cone(kind), at, math.cos(tilt) * along + math.sin(tilt) * away, turn))
    return _join(shapes)


# --- branchlets: several shoots on one twig, because a bush has room for far fewer cards than it has shoots ---------

class Branch(NamedTuple):
    """A branchlet: a leader, and shoots that leave it to the sides and turn up. Metres."""
    seed: int
    height: float
    sides: tuple  # (right of the leader, height of its tip, towards the viewer)
    old: tuple = ()  # which of the sides have some dead needles at their base


# The tips stand apart, none beside another of the same height: single candles against the dark inside of the crown.
BRANCHES = (
    Branch(61, 0.420, ((-0.072, 0.350, 0.01), (0.082, 0.312, -0.01), (-0.142, 0.262, 0.0), (0.146, 0.205, 0.01),
                       (-0.034, 0.215, 0.05))),
    Branch(62, 0.405, ((0.070, 0.362, 0.0), (-0.088, 0.300, 0.01), (0.143, 0.292, -0.01), (-0.144, 0.190, 0.0),
                       (0.040, 0.205, 0.05)), (3,)),
    Branch(63, 0.420, ((-0.066, 0.318, 0.02), (0.074, 0.372, 0.0), (0.140, 0.240, 0.01), (-0.130, 0.232, -0.01),
                       (0.010, 0.190, 0.05))),
    Branch(64, 0.370, ((0.078, 0.292, 0.01), (-0.070, 0.322, 0.0), (-0.140, 0.268, 0.01), (0.142, 0.224, 0.0))),
    Branch(65, 0.350, ((-0.080, 0.262, 0.0), (0.068, 0.300, 0.01), (0.140, 0.276, 0.0), (-0.144, 0.196, 0.01),
                       (-0.030, 0.170, 0.05)), (4,)),
    Branch(66, 0.375, ((0.066, 0.268, 0.02), (-0.074, 0.334, 0.0), (0.134, 0.312, -0.01), (-0.138, 0.226, 0.0))),
    Branch(67, 0.270, ((-0.070, 0.226, 0.0), (0.074, 0.196, 0.01), (0.140, 0.160, 0.0), (-0.138, 0.164, 0.01))),
)
BRANCHLETS = len(BRANCHES)
INNER_SCALE = 0.62  # thicket and mat are only seen between the others: a coarser picture of a larger piece will do
CANDLE_NEEDLE = 0.027, 0.035  # shorter than on the single shoots: the shoots have to stay apart
CANDLE_PAIRS_M = 1500.0  # pairs of needles for each metre
DEAD = tuple(0.6 * c for c in (BROWN, ORANGE, BROWN))


def _curve(start, middle, end, count):
    """Points of a bend from start to end that leaves towards the middle and arrives from there."""
    t = np.linspace(0.0, 1.0, count)[:, None]
    return (1.0 - t) ** 2 * start + 2.0 * t * (1.0 - t) * middle + t * t * end


def _bent(shape, line):
    """An upright shape bent along a line: what lies at height z comes to the place z metres along the line."""
    step = np.linalg.norm(np.diff(line, axis=0), axis=1)
    far = np.concatenate([[0.0], np.cumsum(step)])
    along = _unit(np.gradient(line, far, axis=0))
    z = shape.points[:, 2]
    inside = np.clip(z, 0.0, far[-1])
    at = np.stack([np.interp(inside, far, line[:, k]) for k in range(3)], axis=-1)
    way = _unit(np.stack([np.interp(inside, far, along[:, k]) for k in range(3)], axis=-1))
    side = _unit(np.cross(np.array((0.0, 1.0, 0.0)), way))
    points = at + (z - inside)[:, None] * way + shape.points[:, :1] * side + shape.points[:, 1:2] * np.cross(way, side)
    return shape._replace(points=points)


def _bough(line, thick, thin, seed):
    """A bare twig along the points, rough with the feet of fallen needles."""
    random = np.random.default_rng(seed)
    around = 14
    along = _unit(np.gradient(line, axis=0))
    helper = np.array((0.0, 1.0, 0.0)) if abs(along[:, 1]).max() < 0.9 else np.array((1.0, 0.0, 0.0))
    side = _unit(np.cross(along, helper))
    other = np.cross(along, side)
    angle = 2.0 * math.pi * np.arange(around) / around
    direction = np.cos(angle)[None, :, None] * side[:, None] + np.sin(angle)[None, :, None] * other[:, None]
    radius = np.linspace(thick, thin, len(line))[:, None] * (1.0 + random.normal(0.0, 0.10, (len(line), around)))
    # at its foot the picture shows the same grey as the bark of the wood that it grows from
    colours = _mix(_rgb(72, 69, 65), _rgb(119, 116, 109), random.random((len(line), around)))
    return _loft(line[:, None] + radius[..., None] * direction, colours)


def _candle(line, bare, tone, seed, old=False, buds=3):
    """A shoot along a line with needles all around, dark at its base and pale at its tip."""
    length = float(np.linalg.norm(np.diff(line, axis=0), axis=1).sum())
    spec = Spec(length, 0.0, round(CANDLE_PAIRS_M * length * (1.0 - 0.6 * bare)), GREEN * tone,
                DEAD if old else (), bare + 0.14 if old else 0.0, bare, (), seed, CANDLE_NEEDLE, 0.42)
    return _bent(_shoot(spec, (60, 60), buds), line)


def _branchlet(branch):
    random = np.random.default_rng(branch.seed)
    overhang = 0.026  # the needles beyond the bud
    crook = random.uniform(-0.012, 0.012)
    axis = _curve(np.zeros(3), np.array((crook, 0.0, 0.5 * branch.height)),
                  np.array((0.3 * crook, 0.0, branch.height - overhang)), 80)
    shapes = [_bough(axis[:50], 0.0050, 0.0026, branch.seed), _candle(axis, 0.40, 1.0, 100 * branch.seed + 99)]
    # shorter and darker ones behind them close the lower half
    behind = [(x + random.uniform(-0.012, 0.012), random.uniform(0.50, 0.66) * branch.height, -0.05)
              for x in (-0.112, -0.040, 0.044, 0.108)]
    for number, (x, high, near) in enumerate((*branch.sides, *behind)):
        end = np.array((x, -near, high - overhang))
        # it leaves the leader at about 45 degrees and ends upright, leaning out a little
        low = max(0.012, end[2] - 0.10 - 0.95 * abs(x))
        front = number < len(branch.sides)
        start = axis[int(np.argmin(np.abs(axis[:, 2] - low)))]
        middle = np.array((0.86 * x, -0.9 * near, start[2] + 0.42 * (end[2] - start[2])))
        line = _curve(start, middle, end, 60)
        shapes += [_bough(line[:36], 0.0036, 0.0024, branch.seed + number),
                   _candle(line, 0.36 if front else 0.12, random.uniform(0.92, 1.10) * (1.0 if front else 0.45),
                           100 * branch.seed + number, number in branch.old, 3 if front else 0)]
    return _join(shapes)


def _thicket(seed, reach, height):
    """The inside of the crown from the side: shoots behind shoots, dark, with only their tips a little lighter."""
    random = np.random.default_rng(seed)
    shapes = []
    for row, (high, tone, count) in enumerate(((0.93, 0.95, 5), (0.72, 0.78, 6), (0.54, 0.58, 7), (0.36, 0.44, 7))):
        for k in range(count):
            x = reach * (2.0 * (k + 0.5 + 0.5 * (row % 2) - 0.25) / count - 1.0) + random.uniform(-0.02, 0.02)
            top = np.array((x, -0.06 * row, high * height * random.uniform(0.76, 1.08)))
            foot = np.array((0.75 * x, -0.06 * row, max(0.0, top[2] - 0.24)))
            line = _curve(foot, np.array((0.80 * x, -0.06 * row, foot[2] + 0.12)), top, 40)
            shapes.append(_candle(line, 0.0, tone * random.uniform(0.85, 1.15), seed * 100 + 10 * row + k, buds=0))
    shape = _join(shapes)
    return shape._replace(points=INNER_SCALE * shape.points)


def _mat(seed, reach, count):
    """A piece of the crown seen from above: the shoots point at the viewer, those at the edge lean outwards."""
    random = np.random.default_rng(seed)
    shapes = []
    for k in range(count):
        far = reach * math.sqrt((k + 0.5) / count) * random.uniform(0.9, 1.06)
        angle = k * GOLDEN + random.normal(0.0, 0.15)
        out = np.array((math.cos(angle), 0.0, math.sin(angle)))
        middle = np.array((0.0, 0.0, reach))
        near = random.uniform(-0.03, 0.03)
        line = _curve(middle + 0.45 * far * out + np.array((0.0, 0.13, 0.0)), middle + (far - 0.01) * out
                      + np.array((0.0, 0.08, 0.0)), middle + (far + 0.014) * out + np.array((0.0, near, 0.0)), 40)
        shapes += [_bough(line[:24], 0.0036, 0.0024, seed + k), _candle(line, 0.15, random.uniform(0.60, 0.80), 700 + k, buds=0)]
    shape = _join(shapes)
    return shape._replace(points=INNER_SCALE * shape.points)


def _branch_shapes():
    """The branchlets, the thicket and the mat, in the order of _BRANCH_BASES. Metres."""
    return [*(_branchlet(b) for b in BRANCHES), _thicket(53, 0.235, 0.42), _mat(54, 0.175, 44)]


# --- the sheets ---------------------------------------------------------------------------------------------------

# the second sheet: the foot of each branchlet, and the lowest point of the mat
BRANCH_PX_M = 1800.0
_BRANCH_BASES = (*((x, y) for y in (14, 806) for x in (344, 1024, 1704)), (344, 1514), (1024, 1514), (1704, 1562))

# where the base of each shoot stands, in pixels from the left and from the bottom; the cones with their scale
_BASES = ((232, 24), (708, 24), (1184, 24), (232, 1165), (708, 1068), (1184, 990))
_CONES = {"violet": (1742, 40, 20000.0), "brown": (1742, 960, 15800.0)}


def _sheet_shapes():
    """All shapes in the units of the picture: one unit for each pixel, the origin at the lower left."""
    shapes = [_placed(_shoot(spec), (x, 0.0, y), (0.0, 0.0, 1.0), scale=SHOOT_PX_M)
              for spec, (x, y) in zip(SHOOTS, _BASES)]
    cones = [_placed(_cone(kind), (x, 0.0, y), (0.0, 0.0, 1.0), scale=scale)
             for kind, (x, y, scale) in _CONES.items()]
    return shapes + cones


def _rectangle(alpha, x):
    """The smallest rectangle around all that is not fully clear, with x in its middle. An 8-bit alpha."""
    rows, columns = np.nonzero(alpha)
    half = int(max(x - columns.min(), columns.max() + 1 - x))
    top, bottom = int(rows.min()), int(rows.max()) + 1
    return [(x - half) / SHEET_PX, 1.0 - bottom / SHEET_PX, (x + half) / SHEET_PX, 1.0 - top / SHEET_PX]


# --- Blender ------------------------------------------------------------------------------------------------------

def _start_scene(size):
    import bpy

    bpy.ops.wm.read_factory_settings(use_empty=True)
    scene = bpy.context.scene
    scene.render.engine = "CYCLES"
    scene.cycles.device = "CPU"
    scene.cycles.samples = SAMPLES
    scene.cycles.use_adaptive_sampling = False
    scene.cycles.use_denoising = False
    scene.cycles.seed = 7
    scene.cycles.max_bounces = 0
    scene.cycles.pixel_filter_type = "BLACKMAN_HARRIS"
    scene.cycles.filter_width = 1.2
    scene.render.threads_mode = "FIXED"
    scene.render.threads = 4
    scene.render.film_transparent = True
    scene.render.resolution_x = scene.render.resolution_y = size
    scene.render.resolution_percentage = 100
    scene.render.image_settings.file_format = "OPEN_EXR"
    scene.render.image_settings.color_mode = "RGBA"
    scene.render.image_settings.color_depth = "32"
    camera = bpy.data.objects.new("camera", bpy.data.cameras.new("camera"))
    camera.data.type = "ORTHO"
    camera.data.ortho_scale = size
    camera.data.clip_end = 10000.0
    camera.location = (size / 2.0, -5000.0, size / 2.0)
    camera.rotation_euler = (math.pi / 2.0, 0.0, 0.0)
    scene.collection.objects.link(camera)
    scene.camera = camera
    return scene


def _add_mesh(scene, name, shape, material):
    import bpy

    mesh = bpy.data.meshes.new(name)
    mesh.from_pydata(shape.points.tolist(), [], shape.quads.tolist())
    colours = mesh.color_attributes.new("colour", "FLOAT_COLOR", "POINT")
    colours.data.foreach_set("color", np.column_stack([shape.colours, np.ones(len(shape.points))]).astype(
        np.float32).ravel())
    mesh.polygons.foreach_set("use_smooth", np.ones(len(mesh.polygons), bool))
    mesh.materials.append(material)
    mesh.update()
    scene.collection.objects.link(bpy.data.objects.new(name, mesh))


def _material(reach):
    """A material without light. Returns it with the sockets to show: colour, normal and occlusion."""
    import bpy

    material = bpy.data.materials.new("plant")
    material.use_nodes = True
    nodes, links = material.node_tree.nodes, material.node_tree.links
    nodes.clear()
    colour = nodes.new("ShaderNodeAttribute")
    colour.attribute_name = "colour"
    normal = nodes.new("ShaderNodeNewGeometry")
    shifted = nodes.new("ShaderNodeVectorMath")
    shifted.operation = "MULTIPLY_ADD"
    shifted.inputs[1].default_value = shifted.inputs[2].default_value = (0.5, 0.5, 0.5)
    links.new(normal.outputs["Normal"], shifted.inputs[0])
    occlusion = nodes.new("ShaderNodeAmbientOcclusion")
    occlusion.samples = 4
    occlusion.inputs["Distance"].default_value = reach
    emission = nodes.new("ShaderNodeEmission")
    output = nodes.new("ShaderNodeOutputMaterial")
    links.new(emission.outputs[0], output.inputs["Surface"])
    shown = {"colour": colour.outputs["Color"], "normal": shifted.outputs[0], "occlusion": occlusion.outputs["AO"]}
    return material, {k: lambda s=s: links.new(s, emission.inputs["Color"]) for k, s in shown.items()}


def _render(scene, folder, name):
    """The picture as numbers in linear light, rows from the top; colour not multiplied with the alpha."""
    import bpy

    path = Path(folder) / f"{name}.exr"
    scene.render.filepath = str(path)
    bpy.ops.render.render(write_still=True)
    image = bpy.data.images.load(str(path))
    image.colorspace_settings.name = "Non-Color"
    data = np.empty(len(image.pixels), np.float32)
    image.pixels.foreach_get(data)
    data = data.reshape(image.size[1], image.size[0], 4)[::-1].astype(float)
    bpy.data.images.remove(image)
    path.unlink()
    alpha = np.clip(data[..., 3], 0.0, 1.0)
    return data[..., :3] / np.maximum(alpha, 1e-3)[..., None], alpha


def _encode_normals(normals):
    """Normals of the picture (right, up, towards the viewer) as DirectX has them: green points down."""
    normals = _unit(normals)
    return np.stack([0.5 + 0.5 * normals[..., 0], 0.5 - 0.5 * normals[..., 1], 0.5 + 0.5 * normals[..., 2]], axis=-1)


def _height_normals(height, pixel):
    """The encoded normals of a height that joins at the edges; `pixel` is the size of one in the unit of the height."""
    right = (np.roll(height, -1, axis=1) - np.roll(height, 1, axis=1)) / (2.0 * pixel)
    up = (np.roll(height, 1, axis=0) - np.roll(height, -1, axis=0)) / (2.0 * pixel)
    return _encode_normals(np.stack([-right, -up, np.ones_like(right)], axis=-1))


def _shading(occlusion, depth):
    """The light that reaches each place, 0 to 1, for the mca: `depth` darkens the inside of the crown."""
    return np.clip(occlusion, 0.0, 1.0) ** 0.25 * depth


def _mca(shade, alpha):
    """Colour factor and occlusion in one: grey, stretched so that the opaque part has the mean MCA_MEAN."""
    known = alpha > 0.5
    dark = 1.0 - shade
    dark = np.clip(dark * (1.0 - MCA_MEAN) / max(1e-6, float(dark[known].mean())), 0.0, 0.75)
    return np.repeat((1.0 - dark)[..., None], 4, axis=2)


def _write_pictures(out, prefix, shapes, reach, depth_of):
    """Renders shapes in the units of the picture and writes colour, normals and mca. Returns the 8-bit alpha.

    `reach`: how far the occlusion looks, in pixels. `depth_of`: from the alpha, how light each place is that lies deep
    in the crown, as a picture of the same size."""
    scene = _start_scene(SHEET_PX)
    material, show = _material(reach)
    for number, shape in enumerate(shapes):
        _add_mesh(scene, f"plant{number}", shape, material)
    show["colour"]()
    colour, alpha = _render(scene, out, "colour")
    show["occlusion"]()
    occlusion = _render(scene, out, "occlusion")[0][..., 0]
    show["normal"]()
    world = 2.0 * _render(scene, out, "normal")[0] - 1.0

    # only a part of the occlusion goes into the colour; the material adds the rest from the mca
    colour = _to_srgb(bleed(colour * np.clip(occlusion, 0.0, 1.0)[..., None] ** 0.45, alpha))
    _save(out, f"{prefix}_ca", np.dstack([colour, alpha]))

    # flattened: at full strength needles this thin only make noise
    normals = np.stack([0.6 * world[..., 0], 0.6 * world[..., 2], np.maximum(-world[..., 1], 0.15)], axis=-1)
    normals = bleed(_unit(normals), alpha)
    while len(normals) > SIZES[f"{prefix}_no"]:
        normals = _half(normals)
    _save(out, f"{prefix}_no", _encode_normals(normals))

    opaque = _eight_bit(alpha)
    shade = bleed(_mca(_shading(occlusion, depth_of(opaque)), alpha), alpha)
    while len(shade) > SIZES[f"{prefix}_mca"]:
        shade = _half(shade)
    _save(out, f"{prefix}_mca", shade)
    return opaque


def _rectangles(opaque, shapes, middles):
    """The rectangle of each shape on the sheet, with the given place in its middle from left to right."""
    rects = []
    for x, shape in zip(middles, shapes):
        low = np.floor(shape.points.min(axis=0)).astype(int) - 3
        high = np.ceil(shape.points.max(axis=0)).astype(int) + 3
        alone = np.zeros_like(opaque)
        window = np.s_[max(0, SHEET_PX - high[2]):SHEET_PX - max(0, low[2]), max(0, low[0]):high[0]]
        alone[window] = opaque[window]
        rects.append(_rectangle(alone, x))
    return rects


def _rise(size, rects, reach=0.5 * GUTTER / SHEET_PX):
    """For each place of a picture how high it lies in its rectangle, 0 to 1, and -1 outside all of them."""
    middle = (np.arange(size) + 0.5) / size
    u, v = np.meshgrid(middle, 1.0 - middle)
    rise = np.full((size, size), -1.0)
    for u0, v0, u1, v1 in rects:
        inside = (u > u0 - reach) & (u < u1 + reach) & (v > v0 - reach) & (v < v1 + reach)
        rise[inside] = np.clip((v - v0) / (v1 - v0), 0.0, 1.0)[inside]
    return rise


def write_sheets(out):
    """Renders shoots, cones and branchlets and writes the pictures of both sheets and sheet.json."""
    shapes = _sheet_shapes()
    middles = [x for x, _ in _BASES] + [x for x, _, _ in _CONES.values()]
    opaque = _write_pictures(out, "pinusmugo", shapes, 0.022 * SHOOT_PX_M, lambda _: 1.0)
    rects = _rectangles(opaque, shapes, middles)
    count = len(_BASES)
    shoots, cones = {str(n): r for n, r in enumerate(rects[:count])}, dict(zip(_CONES, rects[count:]))

    shapes = [_placed(shape, (x, 0.0, y), (0.0, 0.0, 1.0), scale=BRANCH_PX_M)
              for shape, (x, y) in zip(_branch_shapes(), _BRANCH_BASES)]
    found = []

    def depth(alpha):
        found.extend(_rectangles(alpha, shapes, [x for x, _ in _BRANCH_BASES]))
        # a branchlet stands with its foot inside the crown; the mat lies in it as a whole
        light = 0.2 + 0.8 * _smooth(-0.1, 1.0, np.maximum(0.0, _rise(SHEET_PX, found[:-2])))
        light[_rise(SHEET_PX, found[-2:]) >= 0.0] = 0.7
        return light

    _write_pictures(out, "pinusmugo_branch", shapes, 0.05 * BRANCH_PX_M, depth)
    branches = {**{str(n): r for n, r in enumerate(found[:-2])}, "thicket": found[-2], "mat": found[-1]}
    sheet = {"shoot_sheet_m": SHEET_PX / SHOOT_PX_M, "shoots": shoots, "cones": cones,
             "branch_sheet_m": SHEET_PX / BRANCH_PX_M, "branches": branches}
    (Path(out) / "sheet.json").write_text(json.dumps(sheet, indent=1) + "\n")
    _save(out, "pinusmugo_wind_co", _wind("pinusmugo_wind_co", shoots.values(), cones.values(), 0.15))
    _save(out, "pinusmugo_branch_wind_co", _wind("pinusmugo_branch_wind_co", found[:-2], found[-2:], 0.6))


def _wind(name, rising, level, share):
    """How far the wind moves each place, in red: nothing at the base of a shoot or branchlet, most at its tip, and
    `share` everywhere in the `level` rectangles."""
    size = SIZES[name]
    red = np.maximum(0.0, _rise(size, rising)) ** 1.4
    red[_rise(size, level) >= 0.0] = share
    return np.dstack([red, np.zeros_like(red), np.zeros_like(red)])


# --- the far pictures: the finished bush as levels() makes it, rendered with the pictures above ---------------------

FAR_SAMPLES = 128
WOOD = 0.5  # the bark against the leaves, about as the two materials of the near levels have it


def _add_level(scene, folder, mesh, lookup):
    """A visual level as a Blender object, shaded with the normals of the model as in the game. Each face lies 1 mm in
    front of its plane: Cycles draws a card and its back black where they lie closer together."""
    import bpy

    points, faces, uvs, slots, names, normals = [], [], [], [], [], []
    for face in mesh.faces:
        corners = np.array([mesh.points[i] for i in face.points])
        normal = np.cross(corners[1] - corners[0], corners[2] - corners[0])
        faces.append(range(len(points), len(points) + len(corners)))
        points += (corners + 1e-3 * _unit(normal)).tolist()
        uvs += face.uvs
        normals += face.normals
        if face.texture not in names:
            names.append(face.texture)
        slots.append(names.index(face.texture))
    data = bpy.data.meshes.new("level")
    data.from_pydata(points, [], [list(f) for f in faces])
    layer = data.uv_layers.new(name="uv")
    layer.data.foreach_set("uv", np.array(uvs, np.float32).ravel())
    for name in names:
        data.materials.append(lookup(Path(folder) / (name.rsplit("\\", 1)[-1].replace(".paa", ".png"))))
    data.polygons.foreach_set("material_index", slots)
    data.polygons.foreach_set("use_smooth", [True] * len(faces))
    data.update()
    data.normals_split_custom_set(normals)
    thing = bpy.data.objects.new("level", data)
    scene.collection.objects.link(thing)
    return thing


def _leaf_material(path):
    """The picture on faces that show their front only, lit from both sides."""
    import bpy

    material = bpy.data.materials.new(path.stem)
    material.use_nodes = True
    nodes, links = material.node_tree.nodes, material.node_tree.links
    nodes.clear()
    picture = nodes.new("ShaderNodeTexImage")
    picture.image = bpy.data.images.load(str(path), check_existing=True)
    shown = nodes.new("ShaderNodeVectorMath")
    shown.operation = "SCALE"
    shown.inputs["Scale"].default_value = 1.0 if path.stem.endswith("_ca") else WOOD
    links.new(picture.outputs["Color"], shown.inputs[0])
    clear, output = nodes.new("ShaderNodeBsdfTransparent"), nodes.new("ShaderNodeOutputMaterial")
    front, behind, both = (nodes.new(f"ShaderNode{n}") for n in ("BsdfDiffuse", "BsdfTranslucent", "MixShader"))
    links.new(shown.outputs[0], front.inputs["Color"])
    links.new(shown.outputs[0], behind.inputs["Color"])
    both.inputs[0].default_value = 0.3
    links.new(front.outputs[0], both.inputs[1])
    links.new(behind.outputs[0], both.inputs[2])
    seen, place = nodes.new("ShaderNodeMath"), nodes.new("ShaderNodeNewGeometry")
    seen.operation = "SUBTRACT"
    if path.stem.endswith("_ca"):
        solid = nodes.new("ShaderNodeMath")
        solid.operation = "GREATER_THAN"
        solid.inputs[1].default_value = 0.5
        links.new(picture.outputs["Alpha"], solid.inputs[0])
        links.new(solid.outputs[0], seen.inputs[0])
    else:
        seen.inputs[0].default_value = 1.0
    seen.use_clamp = True
    # a card takes light from behind too, so its own back, 2 mm away, must not shade it
    ray, near, both_ways = nodes.new("ShaderNodeLightPath"), nodes.new("ShaderNodeMath"), nodes.new("ShaderNodeMath")
    light = nodes.new("ShaderNodeMath")
    near.operation, light.operation, both_ways.operation = "LESS_THAN", "SUBTRACT", "MULTIPLY_ADD"
    light.inputs[0].default_value = 1.0
    near.inputs[1].default_value = 0.004
    links.new(ray.outputs["Ray Length"], near.inputs[0])
    links.new(near.outputs[0], both_ways.inputs[0])
    links.new(ray.outputs["Is Camera Ray"], light.inputs[1])
    links.new(light.outputs[0], both_ways.inputs[1])
    links.new(place.outputs["Backfacing"], both_ways.inputs[2])
    links.new(both_ways.outputs[0], seen.inputs[1])
    mix = nodes.new("ShaderNodeMixShader")
    links.new(seen.outputs[0], mix.inputs[0])
    links.new(clear.outputs[0], mix.inputs[1])
    links.new(both.outputs[0], mix.inputs[2])
    links.new(mix.outputs[0], output.inputs["Surface"])
    return material


def far_light(picture, alpha, mean):
    """The picture with its light and dark drawn together by FAR_CONTRAST, its hues kept, and `mean` as the mean of the
    opaque part."""
    bright = np.maximum(picture.mean(axis=2, keepdims=True), 1.0 / 255.0)
    out = picture * bright ** (FAR_CONTRAST - 1.0)
    return out * mean / out[alpha > 0.5].mean()


def write_far(out):
    """The far picture of each bush: its cards of level 3, each with the bush as it is seen along the card's normal."""
    import bpy
    import mathutils

    # Blender does not read PYTHONPATH
    sys.path[:0] = [str(Path(__file__).resolve().parent), str(Path(__file__).resolve().parents[1])]
    import bush

    sheet = json.loads((Path(out) / "sheet.json").read_text())
    for shape in bush.SHAPES:
        name = f"pinusmugo_{shape.name}_far_ca"
        scene = _start_scene(64)
        scene.cycles.samples = FAR_SAMPLES
        scene.cycles.transparent_max_bounces = 64
        scene.cycles.max_bounces = scene.cycles.diffuse_bounces = 2
        world = bpy.data.worlds.new("sky")
        world.color = (1.0, 1.0, 1.0)
        scene.world = world
        # a soft light from above, so that the crown is light on top and dark below
        lamp = bpy.data.objects.new("sun", bpy.data.lights.new("sun", "SUN"))
        lamp.data.energy, lamp.data.angle = 3.0, math.radians(60.0)
        scene.collection.objects.link(lamp)
        _add_level(scene, out, bush.levels(shape, sheet)[0].mesh, _leaf_material)
        width, height = SIZES[name]
        colour, alpha = np.zeros((height, width, 3)), np.zeros((height, width))
        for corners, (u0, v0, u1, v1) in zip(bush.far_cards(shape), bush.FAR_RECTS):
            low, right, _, up = (np.array(c) for c in corners)
            columns = round(width * u0), round(width * u1)
            rows = round(height * (1.0 - v1)), round(height * (1.0 - v0))
            wide, high = np.linalg.norm(right - low), np.linalg.norm(up - low)
            x, y = (right - low) / wide, (up - low) / high
            turn = mathutils.Matrix(np.stack([x, y, np.cross(x, y)], axis=1).tolist())
            camera = scene.camera
            # a square around the card, squeezed to the pixels of its rectangle
            camera.matrix_world = mathutils.Matrix.Translation((low + 0.5 * wide * x + 0.5 * high * y
                                                                + 50.0 * np.cross(x, y)).tolist()) @ turn.to_4x4()
            camera.data.ortho_scale, camera.data.sensor_fit = float(wide), "HORIZONTAL"
            scene.render.resolution_x, scene.render.resolution_y = columns[1] - columns[0], rows[1] - rows[0]
            stretch = (high / (rows[1] - rows[0])) / (wide / (columns[1] - columns[0]))
            scene.render.pixel_aspect_x, scene.render.pixel_aspect_y = 1.0, float(stretch)
            if stretch < 1.0:
                scene.render.pixel_aspect_x, scene.render.pixel_aspect_y = float(1.0 / stretch), 1.0
            seen, solid = _render(scene, out, "far")
            place = np.s_[rows[0]:rows[1], columns[0]:columns[1]]
            colour[place], alpha[place] = seen, solid
        halves = zip(*(np.split(a, 2, axis=1) for a in (_to_srgb(bleed(colour, alpha)), alpha)), FAR_MEAN[shape.name])
        picture = np.concatenate([far_light(*half) for half in halves], axis=1)
        _save(out, name, np.dstack([picture, alpha]))


# --- bark: numpy only, so that it tiles exactly --------------------------------------------------------------------

BARK_M = 0.25  # what the bark picture shows in reality; the stem's axis is upright in it


def _periodic_noise(random, across, up, size):
    """Smooth noise from 0 to 1 on a grid of across x up cells that joins at the edges."""
    grid = random.random((up, across))
    def axis(cells):
        place = np.arange(size) * cells / size
        low = place.astype(int)
        return low, (low + 1) % cells, _smooth(0.0, 1.0, place - low)
    r0, r1, rt = axis(up)
    c0, c1, ct = axis(across)
    top = grid[np.ix_(r0, c0)] * (1.0 - ct) + grid[np.ix_(r0, c1)] * ct
    low = grid[np.ix_(r1, c0)] * (1.0 - ct) + grid[np.ix_(r1, c1)] * ct
    return top * (1.0 - rt[:, None]) + low * rt[:, None]


def _fractal(random, across, up, size, octaves):
    total = sum(0.5 ** o * _periodic_noise(random, across * 2 ** o, up * 2 ** o, size) for o in range(octaves))
    return total / sum(0.5 ** o for o in range(octaves))


def _flakes(random, across, up, x, y, reach):
    """Loose scales that lie over each other, one for each of across x up scattered points, on a picture that joins.

    Returns for each place the number of the uppermost scale, and where on it the place lies, from -1 to 1 across and
    up; the number is -1 where there is none. `reach` is half the size of a scale in cells.
    """
    middle = 0.5 + 0.9 * (random.random((up, across, 2)) - 0.5)
    size = reach * random.uniform(0.72, 1.12, (up, across, 2))
    order = random.permutation(across * up).reshape(up, across)
    column, row = x * across, y * up
    c, r = np.floor(column).astype(int), np.floor(row).astype(int)
    best = np.full(x.shape, -1)
    on_x, on_y, number = np.zeros(x.shape), np.zeros(x.shape), np.full(x.shape, -1)
    for j in (-1, 0, 1):
        for i in (-1, 0, 1):
            cc, rr = (c + i) % across, (r + j) % up
            ax = (column - (c + i + middle[rr, cc, 0])) / size[rr, cc, 0]
            ay = (row - (r + j + middle[rr, cc, 1])) / size[rr, cc, 1]
            # between an ellipse and a rectangle
            above = (np.abs(ax) ** 4 + np.abs(ay) ** 4 < 1.0) & (order[rr, cc] > best)
            best = np.where(above, order[rr, cc], best)
            on_x, on_y = np.where(above, ax, on_x), np.where(above, ay, on_y)
            number = np.where(above, rr * across + cc, number)
    return number, on_x, on_y


def _blur(picture, radius):
    """The mean of the neighbours, twice in each direction, on a picture that joins."""
    for axis in (0, 1, 0, 1):
        picture = sum(np.roll(picture, k, axis=axis) for k in range(-radius, radius + 1)) / (2 * radius + 1)
    return picture


def write_bark(out):
    """Ash-grey bark: small thin scales over each other, dark in the seams, with short scars lying across the stem."""
    size = SIZES["pinusmugo_bark_co"]
    random = np.random.default_rng(31)
    x, y = np.meshgrid(np.arange(size) / size, np.arange(size) / size)
    bend = [_fractal(random, 14, 14, size, 3) - 0.5 for _ in range(2)]
    ragged = [_fractal(random, 64, 48, size, 4) - 0.5 for _ in range(2)]
    grain = 0.55 * _fractal(random, 90, 55, size, 3) + 0.45 * _fractal(random, 256, 170, size, 2)
    broad = _fractal(random, 9, 7, size, 3) - 0.5
    # smooth in some places, scaly in others
    rough = _smooth(0.34, 0.62, _fractal(random, 11, 8, size, 3))

    # scales up to 10 mm long, and over them smaller ones from 3 mm in places; millimetres of height
    height, tone, fresh = np.zeros_like(x), np.zeros_like(x), np.zeros_like(x)
    for across, up, reach, lift in ((42, 24, 0.80, 0.55), (68, 44, 0.60, 0.40)):
        number, on_x, on_y = _flakes(random, across, up, (x + 0.022 * bend[0] + 0.017 * ragged[0]) % 1.0,
                                     (y + 0.022 * bend[1] + 0.022 * ragged[1]) % 1.0, reach)
        there = number >= 0
        count = across * up
        # each is loose on one side
        slope = 0.35 * (random.uniform(-1.0, 1.0, count)[number] * on_x
                        + random.uniform(-0.2, 1.0, count)[number] * on_y)
        height += there * lift * (0.45 + 0.55 * random.random(count)[number] + slope)
        tone += there * random.normal(0.0, 0.075, count)[number]
        fresh = np.maximum(fresh, there * (random.random(count)[number] < 0.10))

    # scars of old needles and pores: short dashes
    scars = np.zeros_like(x)
    middle = random.random((300, 2))
    long, thin = random.uniform(0.006, 0.016, 300), random.uniform(0.0012, 0.0022, 300)
    for (cx, cy), a, b in zip(middle, long, thin):
        # only the part of the picture around it
        columns = np.arange(int((cx - 1.3 * a) * size), int((cx + 1.3 * a) * size) + 1)
        rows = np.arange(int((cy - 4.0 * b) * size), int((cy + 4.0 * b) * size) + 1)
        across, down = np.meshgrid((columns / size - cx) / a, (rows / size - cy) / b)
        place = np.ix_(rows % size, columns % size)
        scars[place] = np.maximum(scars[place], np.exp(-across ** 4 * 2.0 - (down + 0.6 * across ** 2) ** 2))

    height = height * (0.45 + 0.55 * rough) + 0.22 * grain - 0.20 * scars
    # dark where the neighbours stand higher
    seam = np.clip((_blur(height, 3) - height) / 0.19, 0.0, 1.0)
    hollow = np.clip((_blur(height, 9) - height) / 0.45, 0.0, 1.0)

    colour = _mix(_rgb(124, 121, 116), _rgb(133, 130, 124), _smooth(-0.2, 0.2, broad)) * np.exp(tone)[..., None]
    colour = _mix(colour, _rgb(158, 154, 145), 0.5 * fresh)
    colour = _mix(colour, _rgb(68, 65, 62), 0.5 * hollow)
    colour = _mix(colour, _rgb(41, 38, 36), np.clip(0.9 * seam + 0.32 * scars, 0.0, 0.88))
    colour = colour * (0.55 + 0.9 * grain)[..., None]
    _save(out, "pinusmugo_bark_co", _to_srgb(colour))
    _save(out, "pinusmugo_bark_no", _height_normals(_blur(height, 1), 1000.0 * BARK_M / size))


def main(arguments):
    parser = argparse.ArgumentParser(prog="textures.py", description=__doc__.splitlines()[0])
    what = parser.add_mutually_exclusive_group(required=True)
    what.add_argument("--out", type=Path, metavar="DIR", help="render the pictures into DIR (inside Blender)")
    what.add_argument("--check", type=Path, metavar="DIR", help="check the pictures in DIR")
    options = parser.parse_args(arguments)
    if options.check:
        problems = check(options.check)
        for problem in problems:
            print(problem, file=sys.stderr)
        return 1 if problems else 0
    options.out.mkdir(parents=True, exist_ok=True)
    write_bark(options.out)
    write_sheets(options.out)
    write_far(options.out)
    return 0


if __name__ == "__main__":
    # Blender's own arguments end at "--"
    sys.exit(main(sys.argv[sys.argv.index("--") + 1:] if "--" in sys.argv else sys.argv[1:]))
