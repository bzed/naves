# SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
# SPDX-License-Identifier: CC0-1.0
"""The textures of Pinus mugo: shoots, cones and bark, all from numbers, none from a photo.

    blender --background --factory-startup --python-exit-code 1 --python models/pinus_mugo/textures.py -- --out DIR
    python3 models/pinus_mugo/textures.py --check DIR

`--out` models the shoots and cones as meshes, renders them with Cycles and writes the pictures and `sheet.json`.
`--check` needs no Blender. Both need numpy and PIL, in Blender's own Python too (Debian's Blender uses the system's).

All shoots have the same scale in the picture, SHOOT_PX_M pixels for one metre, and stand on the middle of the lower
edge of their rectangle; a cone fills its own, base down. The pictures hold colour without directed light, only with a
soft occlusion.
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
         "pinusmugo_bark_co": 1024, "pinusmugo_bark_no": 1024}
SHEET_PX = SIZES["pinusmugo_ca"]
SHOOT_PX_M = 4300.0
GUTTER = 16  # pixels between two rectangles, and how far the colour goes beyond the alpha edge
SAMPLES = 96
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


def _sheet_problems(sheet):
    boxes = {f"shoot {k}": _pixels(r) for k, r in sheet["shoots"].items()}
    boxes |= {f"cone {k}": _pixels(r) for k, r in sheet["cones"].items()}
    expected = {f"shoot {k}" for k in range(6)} | {"cone violet", "cone brown"}
    if set(boxes) != expected:
        return [f"sheet.json has {sorted(boxes)}, not {sorted(expected)}"]
    problems = [f"{name} leaves the picture: {box}" for name, box in boxes.items()
                if not (0 <= box[0] < box[2] <= SHEET_PX and 0 <= box[1] < box[3] <= SHEET_PX)]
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
            if picture.size != (size, size) or picture.mode != mode:
                problems.append(f"{path.name} is {picture.width} x {picture.height} {picture.mode}, "
                                f"not {size} x {size} {mode}")
                continue
            pictures[name] = np.asarray(picture)
    if not (folder / "sheet.json").is_file():
        return [*problems, "sheet.json is missing"]
    sheet = json.loads((folder / "sheet.json").read_text())
    problems += _sheet_problems(sheet)
    if "pinusmugo_ca" in pictures:
        alpha = pictures["pinusmugo_ca"][..., 3]
        for number, rect in sorted(sheet["shoots"].items()):
            left, top, right, bottom = _pixels(rect)
            problems += [f"shoot {number} {p}" for p in shoot_problems(alpha[top:bottom, left:right])]
    for name in ("pinusmugo_bark_co", "pinusmugo_bark_no"):
        if name in pictures:
            problems += [f"{name}: {p}" for p in seam_problems(pictures[name])]
    return problems


def bleed(colour, alpha):
    """The colour of the opaque pixels carried GUTTER pixels outwards, and their mean beyond that.

    Otherwise the background would show as a seam around the needles in the mipmaps.
    """
    known = alpha > 0.1
    out = np.where(known[..., None], colour, 0.0)
    mean = out.sum(axis=(0, 1)) / max(1, known.sum())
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
    out[~known] = mean
    return out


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


def _save(folder, name, picture):
    data = np.round(np.clip(picture, 0.0, 1.0) * 255.0).astype(np.uint8)
    Image.fromarray(data).save(Path(folder) / f"{name}.png", optimize=False, compress_level=9)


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
    place = spec.bare + (1.0 - spec.bare) * (np.linspace(0.0, 1.0, count) ** 0.78)
    place = np.clip(place + random.normal(0.0, 0.004, count), 0.0, 1.0)
    turn = np.arange(count) * GOLDEN + random.normal(0.0, 0.16, count)
    along, side, other = _twig_frame(spec, place)
    out = np.cos(turn)[:, None] * side + np.sin(turn)[:, None] * other
    around = np.cross(along, out)
    root = _twig_line(spec, place) + 0.0022 * out

    # wide open below, closing to a tuft around the bud
    open_angle = np.radians(66.0 - 14.0 * place - 34.0 * _smooth(0.80, 1.0, place))
    open_angle = open_angle + np.radians(np.clip(random.normal(0.0, 5.0, count), -9.0, 9.0))
    length = random.uniform(0.040, 0.050, count) * (1.0 - 0.10 * _smooth(0.93, 1.0, place))
    age = np.zeros(count)
    if spec.old:
        age = np.clip((spec.old_until - place) / 0.14 + random.normal(0.0, 0.5, count), 0.0, 1.0)
    # some of the old ones are gone
    stays = (age < 0.4) | (random.random(count) < 0.78)
    # the bud shows between the needles in front of it
    stays &= ~((place > 0.90) & (out[:, 1] < -0.35))
    tone = random.normal(0.0, 1.0, count)
    pick = random.random(count)

    t = np.linspace(0.0, 1.0, _NEEDLE_RINGS)
    shapes = []
    for i in np.flatnonzero(stays):
        for twin in (-1.0, 1.0):
            # the needle turns towards the tip as it goes on
            closing = math.radians(random.normal(34.0, 7.0))
            theta = open_angle[i] + 0.10 - closing * t ** 0.8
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

            shade = math.exp(0.17 * tone[i] + random.normal(0.0, 0.07))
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
    colours = _mix(_mix(_rgb(76, 64, 54), _rgb(112, 76, 50), _smooth(0.1, 0.7, place)[:, None]),
                   _rgb(138, 110, 84), 0.32 * ridge ** 1.5)
    return _loft(points, colours)


def _scaled_body(length, width, scales, seed, colours, relief, blunt):
    """An egg-shaped body covered with rhombic scales in spirals: a closed cone or a bud. Base at 0, tip up.

    `colours`: the groove, the scale, the umbo in the middle of the scale. Each scale is a low pyramid.
    """
    random = np.random.default_rng(seed)
    rows, around = 340, 420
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
    core_t = np.linspace(0.0, 1.0, 24)
    angle = 2.0 * math.pi * np.arange(16) / 16
    core_r = 0.21 * length * np.sin(math.pi * np.clip(0.12 + 0.86 * core_t, 0, 1)) ** 0.6
    core = np.stack([core_r[:, None] * np.cos(angle), core_r[:, None] * np.sin(angle),
                     np.repeat(length * (0.03 + 0.74 * core_t)[:, None], 16, axis=1)], axis=-1)
    shapes = [_loft(core, _rgb(36, 24, 18))]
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
    Spec(0.190, -0.014, 250, GREEN * 0.90, (YELLOW, YELLOW, ORANGE), 0.26, 0.04, (), 12),
    Spec(0.170, 0.008, 232, GREEN * 1.04, (), 0.0, 0.03,
         (("violet", 0.60, -0.35, 62.0), ("violet", 0.55, 2.95, 66.0)), 13),
    Spec(0.140, -0.006, 196, GREEN * 0.94, (), 0.0, 0.03, (("brown", 0.34, -0.5, 74.0),), 14),
    Spec(0.120, 0.012, 185, GREEN * 0.97, (BROWN, ORANGE, YELLOW), 0.30, 0.05, (), 15),
    Spec(0.095, -0.004, 165, GREEN * 1.12, (), 0.0, 0.03, (), 16),
)


def _shoot(spec):
    random = np.random.default_rng(spec.seed)
    shapes = [_twig(spec, random), *_needles(spec, random)]
    along, side, other = (v[0] for v in _twig_frame(spec, np.array([1.0])))
    tip = _twig_line(spec, 1.0) + 0.003 * along
    bud_colours = (_rgb(92, 50, 32), _rgb(158, 90, 54), _rgb(182, 124, 88))
    for number, (length, width) in enumerate(((0.0145, 0.0062), (0.009, 0.0042), (0.0085, 0.0040))):
        bud = _scaled_body(length, width, 60, spec.seed + number, bud_colours, 0.0004, 0.70)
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


# --- the sheet ----------------------------------------------------------------------------------------------------

# where the base of each shoot stands, in pixels from the left and from the bottom; the cones with their scale
_BASES = ((234, 24), (718, 24), (1202, 24), (234, 1165), (718, 1068), (1202, 990))
_CONES = {"violet": (1742, 40, 20000.0), "brown": (1742, 960, 15800.0)}


def _sheet_shapes():
    """All shapes in the units of the picture: one unit for each pixel, the origin at the lower left."""
    shapes = [_placed(_shoot(spec), (x, 0.0, y), (0.0, 0.0, 1.0), scale=SHOOT_PX_M)
              for spec, (x, y) in zip(SHOOTS, _BASES)]
    cones = [_placed(_cone(kind), (x, 0.0, y), (0.0, 0.0, 1.0), scale=scale)
             for kind, (x, y, scale) in _CONES.items()]
    return shapes + cones


def _rectangle(alpha, x, base):
    """The smallest rectangle around what stands at x, with x in its middle and `base` as its lower edge."""
    bottom = SHEET_PX - base
    rows, columns = np.nonzero(alpha[:bottom] > 0.02)
    half = int(max(x - columns.min(), columns.max() + 1 - x))
    top = int(rows.min())
    return [(x - half) / SHEET_PX, base / SHEET_PX, (x + half) / SHEET_PX, 1.0 - top / SHEET_PX]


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


def write_sheet(out):
    """Renders the shoots and cones and writes their four pictures and sheet.json."""
    scene = _start_scene(SHEET_PX)
    material, show = _material(reach=0.022 * SHOOT_PX_M)
    objects = _sheet_shapes()
    for number, shape in enumerate(objects):
        _add_mesh(scene, f"plant{number}", shape, material)
    show["colour"]()
    colour, alpha = _render(scene, out, "colour")
    show["occlusion"]()
    occlusion = _render(scene, out, "occlusion")[0][..., 0]
    show["normal"]()
    world = 2.0 * _render(scene, out, "normal")[0] - 1.0

    # only a part of the occlusion goes into the colour; the material can add the rest from the mca
    colour = _to_srgb(bleed(colour * np.clip(occlusion, 0.0, 1.0)[..., None] ** 0.45, alpha))
    _save(out, "pinusmugo_ca", np.dstack([colour, alpha]))

    # flattened: at full strength needles this thin only make noise
    normals = np.stack([0.6 * world[..., 0], 0.6 * world[..., 2], np.maximum(-world[..., 1], 0.15)], axis=-1)
    _save(out, "pinusmugo_no", _encode_normals(bleed(_unit(normals), alpha)))

    shade = _half(bleed(np.clip(occlusion, 0.0, 1.0)[..., None], alpha))
    _save(out, "pinusmugo_mca", np.dstack([np.full((*shade.shape[:2], 3), 128.0 / 255.0), 0.35 + 0.65 * shade]))

    owner = [(f"{n}", x, y) for n, (x, y) in enumerate(_BASES)] + [(k, x, y) for k, (x, y, _) in _CONES.items()]
    rects = {}
    for (name, x, base), shape in zip(owner, objects):
        low = np.floor(shape.points.min(axis=0)).astype(int) - 3
        high = np.ceil(shape.points.max(axis=0)).astype(int) + 3
        alone = np.zeros_like(alpha)
        window = np.s_[max(0, SHEET_PX - high[2]):SHEET_PX - max(0, low[2]), max(0, low[0]):high[0]]
        alone[window] = alpha[window]
        if name in _CONES:  # the lowest scales hang below the foot of a cone
            base = SHEET_PX - 1 - int(np.nonzero(alone > 0.02)[0].max())
        rects[name] = _rectangle(alone, x, base)
    sheet = {"shoots": {k: r for k, r in rects.items() if k not in _CONES}, "cones": {k: rects[k] for k in _CONES}}
    (Path(out) / "sheet.json").write_text(json.dumps(sheet, indent=1) + "\n")
    _save(out, "pinusmugo_wind_co", _wind(sheet))


def _wind(sheet):
    """How far the wind moves each place, in red: nothing at the base of a shoot, most at its tip."""
    size = SIZES["pinusmugo_wind_co"]
    middle = (np.arange(size) + 0.5) / size
    u, v = np.meshgrid(middle, 1.0 - middle)
    red = np.zeros((size, size))
    reach = 0.5 * GUTTER / SHEET_PX
    for u0, v0, u1, v1 in sheet["shoots"].values():
        inside = (u > u0 - reach) & (u < u1 + reach) & (v > v0 - reach) & (v < v1 + reach)
        red[inside] = (0.85 * np.clip((v - v0) / (v1 - v0), 0.0, 1.0) ** 1.4)[inside]
    return np.dstack([red, np.zeros_like(red), np.zeros_like(red)])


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


def _cells(random, across, up, x, y, jitter=0.8):
    """For each place its nearest and second nearest of across x up scattered points, on a picture that joins.

    Returns both distances, the vector to the nearest point and its number. Units: one cell.
    """
    offset = 0.5 + jitter * (random.random((up, across, 2)) - 0.5)
    column, row = x * across, y * up
    c, r = np.floor(column).astype(int), np.floor(row).astype(int)
    near, second = np.full(x.shape, 9.0), np.full(x.shape, 9.0)
    dx, dy, number = np.zeros(x.shape), np.zeros(x.shape), np.zeros(x.shape, int)
    for j in (-1, 0, 1):
        for i in (-1, 0, 1):
            cc, rr = (c + i) % across, (r + j) % up
            ax = column - (c + i + offset[rr, cc, 0])
            ay = row - (r + j + offset[rr, cc, 1])
            distance = np.hypot(ax, ay)
            closer = distance < near
            second = np.where(closer, near, np.minimum(second, distance))
            near = np.where(closer, distance, near)
            dx, dy = np.where(closer, ax, dx), np.where(closer, ay, dy)
            number = np.where(closer, rr * across + cc, number)
    return near, second, dx, dy, number


def write_bark(out):
    """Ash-grey bark: thin loose scales with broken dark cracks, and between them smooth parts with cross-wise scars."""
    size = SIZES["pinusmugo_bark_co"]
    random = np.random.default_rng(31)
    x, y = np.meshgrid(np.arange(size) / size, np.arange(size) / size)
    coarse = [_fractal(random, 6, 6, size, 3) - 0.5 for _ in range(2)]
    ragged = [_fractal(random, 34, 34, size, 4) - 0.5 for _ in range(2)]
    fine = 0.6 * _fractal(random, 64, 40, size, 4) + 0.4 * _fractal(random, 210, 150, size, 2)
    broad = _fractal(random, 4, 3, size, 4)
    old = _smooth(0.28, 0.58, _fractal(random, 7, 6, size, 4))

    height, crack = np.zeros_like(x), np.zeros_like(x)
    tint = np.zeros_like(x)
    # thin layers of scales over each other, a little longer than wide
    for across, up, strength in ((21, 14, 0.85), (41, 27, 0.6)):
        bent_x = (x + 0.08 * coarse[0] + 0.030 * ragged[0]) % 1.0
        bent_y = (y + 0.08 * coarse[1] + 0.034 * ragged[1]) % 1.0
        near, second, _, dy, number = _cells(random, across, up, bent_x, bent_y, 1.0)
        level = random.random(across * up)[number]
        # a crack opens here and is closed there
        broken = _smooth(0.36, 0.60, _fractal(random, across, up, size, 3))
        gap = (1.0 - _smooth(0.0, 0.06 + 0.15 * broken, second - near)) * broken
        crack = np.maximum(crack, strength * gap)
        height += strength * (0.8 * level + 0.7 * np.clip(0.5 + dy, 0.0, 1.0))
        tint += strength * (level - 0.5)
    crack = crack * (0.22 + 0.78 * old)
    height, tint = height * old, tint * old

    # the scars of old needles: short, lying across the stem, bent
    scars = np.zeros_like(x)
    for across, up, width, strength in ((15, 38, 0.46, 1.0), (24, 58, 0.36, 0.75)):
        _, _, sx, sy, which = _cells(random, across, up, (x + 0.02 * ragged[1]) % 1.0,
                                     (y + 0.022 * ragged[0] + 0.02 * coarse[0]) % 1.0, 0.95)
        size_of = random.uniform(0.1, 1.0, across * up)[which]
        scars += strength * size_of * np.exp(-(sx / (width * (0.5 + 0.5 * size_of))) ** 4
                                             - ((sy + 0.5 * sx ** 2) / 0.17) ** 2)
    scars = np.clip(scars, 0.0, 1.0) * (1.0 - 0.7 * old)
    height = (0.9 * height + 1.0 * scars + 1.2 * fine + 0.8 * broad - 1.9 * crack) * 0.001

    colour = _mix(_rgb(106, 98, 90), _rgb(130, 121, 110), _smooth(0.25, 0.75, broad))
    colour = _mix(colour, _rgb(106, 87, 73), np.clip(0.42 * old * _smooth(0.45, 0.65, _fractal(random, 9, 7, size, 4))
                                                    + 0.55 * tint, 0.0, 1.0))
    colour = _mix(colour, _rgb(158, 150, 138), 0.45 * scars)
    under = np.clip(np.roll(scars, 6, axis=0) - scars, 0.0, 1.0)
    colour = _mix(colour, _rgb(58, 50, 44), 0.75 * under)
    colour = _mix(colour, _rgb(40, 33, 28), 0.88 * crack)
    # grey-green dust of lichen in a few places
    lichen = _smooth(0.60, 0.72, _fractal(random, 8, 8, size, 5)) * (1.0 - crack)
    colour = _mix(colour, _rgb(136, 140, 122), 0.28 * lichen)
    colour = colour * (0.17 + 1.36 * fine)[..., None]
    _save(out, "pinusmugo_bark_co", _to_srgb(colour))

    step = 2.0 * BARK_M / size
    right = (np.roll(height, -1, axis=1) - np.roll(height, 1, axis=1)) / step
    up = (np.roll(height, 1, axis=0) - np.roll(height, -1, axis=0)) / step
    _save(out, "pinusmugo_bark_no", _encode_normals(np.stack([-0.7 * right, -0.7 * up, np.ones_like(right)], axis=-1)))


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
    write_sheet(options.out)
    return 0


if __name__ == "__main__":
    # Blender's own arguments end at "--"
    sys.exit(main(sys.argv[sys.argv.index("--") + 1:] if "--" in sys.argv else sys.argv[1:]))
