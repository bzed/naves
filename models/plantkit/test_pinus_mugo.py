# SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
# SPDX-License-Identifier: CC0-1.0
"""The levels of the two Pinus mugo bushes, with a made-up sheet. No Blender."""
import base64
import collections
import hashlib
import json
import math
import pathlib
import re
import unittest
import zlib

import numpy

from pinus_mugo.bush import FAR_RECTS, FULL, SHAPES, far_cards, levels, stem_lines
from plantkit.mlod import to_json, triangles

# made-up shoots of about 25 cm x 9 cm; the branches are where the real sheet.json has them
SHEET = {
    "shoot_sheet_m": 0.5,
    "shoots": {str(k): [0.2 * (k % 3), 0.5 * (k // 3), 0.2 * (k % 3) + 0.18, 0.5 * (k // 3) + 0.48] for k in range(6)},
    "cones": {"violet": [0.7, 0.02, 0.95, 0.40], "brown": [0.7, 0.5, 0.95, 0.8]},
    "branch_sheet_m": 1.1378,
    "branches": {
        "0": [0.0146, 0.0063, 0.3213, 0.3804],
        "1": [0.3481, 0.0063, 0.6519, 0.3691],
        "2": [0.6821, 0.0063, 0.9819, 0.3843],
        "3": [0.0181, 0.3931, 0.3179, 0.7222],
        "4": [0.3457, 0.3926, 0.6543, 0.707],
        "5": [0.686, 0.3931, 0.978, 0.73],
        "6": [0.019, 0.7388, 0.3169, 0.9868],
        "thicket": [0.3569, 0.7388, 0.6431, 0.9702],
        "mat": [0.7178, 0.7471, 0.9463, 0.9658],
    },
}
# Where pinusmugo_branch_ca is opaque: 128 x 128 squares from the top left corner, one bit for each, set where half of it or
# more is. OPAQUE_OF is the SHA-256 of the texture; models/opaque_mask.py prints both anew when the pictures change.
OPAQUE_OF = "9d7e6b301d6724473a945b7ee817ec49128b2ccd973491c342f070d8902535d3"
OPAQUE = numpy.unpackbits(numpy.frombuffer(zlib.decompress(base64.b85decode(
    "c-ocKF^}U!7zW_aGI!o$wNrzRos*zMT1pyju7e*ybq&Sw1GbEWFSc|irMpygK$??i_yH7%Sftoyk^celYEPs=#8I@0qd5L}-?5V%t3$9UEI;`^"
    "Pm-B;CL(uzy>rW_w`@hiH1xOk4^AK8_M~%=h3O}_ZO%oagFkLcl<6XT8H+sA&a$1n?29B?z@wc5)jwz>qLc3%300NG1Iaavdh@1*4vpF)x@LbZ"
    "HdkvfG90N^Vscdrk7_aAGu2<{hIPC-YcNWp-}&+3)z*9LT}rgPfgO!&A<^arUCw_s)l9;jeSd*3af46UxnvWrmO}^pe7c}<Yc6UIicvcMib*mY"
    "*|g4%FrWO<t!;*>3OK0oL)%okMQDAzU(fr~CxzVob;Qf@!M$#M|IHOIhL<pVn|;6Gw~XjA=HtHZUDdSz6~4c$0!&rgKk;?%7v5;7Vxb2qr!L#o"
    "heJ5Jn50tIL1E2kDBc<BOPKX&kmG@vj)n-FX&o;MW2TtzD5v|+v@nA?J<SK%(WA~5i;xeq-f5!Q!D-K|;fZ=r4LsHqZW<(OWYaZPC5^5-f0-sj"
    "`buj>Qb&n+hYKxPpVBMuMT0u>=3s%Zny^s^=WtNzq((hq)Gy##Csm*cJ)0paaEYXitDTc!h0r-ff5j;EADL3{af~)XDanZ~koN@9-7;kE7%_8g"
    "lzr%4V1X<{Dow)Zz3O)%mA<22!{Lf{4o%@}yeVHdTw2Ga{EA8ZluI2s=Jy-g@e=&B%P&q8UeEXEQQ-aX*7@}C|AhFx!|nO4^Q_wYjl9}B`0?I;"
    "dsV%iqiZ(w;M2A~@d3vGr|wXvZQDP4o7c3v$LE>vp0|xs34Fcv2phzNb8pUn=jVmQ8*kSd`SwQzlDPAxkQ1W`{CsX&+aDDDXBU5A)#EizqNOH0"
    "nRBLKE00?{{mo_{IyIGDsD2JlZ5EGpSeb=3J?6!w$w)^P_Cyo6c4HltaIKy5)|CcR1Xx;cb*<5O?`XSSaDQmOvv$THb9Du_%9Vz5f7H*BT9hW-"
    "FEj=z5dDF7#gHZ${8@c)D%zMj@P{&nQn)tQA1mg4vqg&Cw-)<j<MY4f|IMFpviA93BE``q_KU0Vq%==4zu{$qS^GI>sGlMg0r!J>@H>6RMSaES"
    "Uoz_EjH&*D`{RScn@j%@Z{KBS_#^#3o9?Ci{QcMd_~+|y@tN3+")), numpy.uint8)).reshape(128, 128).astype(bool)
LIMITS = {1.0: 2000, 2.0: 1000, 3.0: 450, 4.0: 12, 1e13: 60, 1e15: 0, 6e15: 30, 7e15: 60}
VISUAL = 1.0, 2.0, 3.0


MATERIALS = pathlib.Path(__file__).resolve().parents[1] / "pinus_mugo"


def material(name):
    """The lists of numbers in a material."""
    found = re.findall(r"^(\w+)\[\] = \{(.*)\};", (MATERIALS / f"{name}.rvmat").read_text(), re.M)
    return {key: tuple(float(n) for n in numbers.split(",")) for key, numbers in found}


def used(mesh, keep=lambda face: True):
    """The points of the faces that `keep` picks."""
    return [mesh.points[i] for face in mesh.faces if keep(face) for i in face.points]


def is_wood(face):
    return "bark" in face.texture


def is_branch(face, *kinds):
    """Whether the face shows one of these pictures of the second sheet, or any branchlet."""
    if not face.texture.endswith("branch_ca.paa"):
        return False
    u, v = (sum(c) / len(face.uvs) for c in zip(*face.uvs))
    return any(r[0] < u < r[2] and r[1] < v < r[3] for k, r in SHEET["branches"].items() if k in kinds or
               not kinds and k.isdigit())


def fronts(mesh):
    """The flat pictures of a level, without the backs that most of them have."""
    found = {}
    for face in mesh.faces:
        if len(face.points) == 4 and not is_wood(face):
            found.setdefault(frozenset(face.points), face)
    return list(found.values())


def numbered(mesh, faces):
    """For each of the faces the number of the piece that it belongs to: faces that share a point are one piece."""
    owner = {}

    def root(i):
        while owner.setdefault(i, i) != i:
            i = owner[i]
        return i

    for face in faces:
        for other in face.points[1:]:
            owner[root(other)] = root(face.points[0])
    return [root(face.points[0]) for face in faces]


def wood_pieces(mesh):
    """The bark of a level as separate pieces, each an array of triangles."""
    faces = [f for f in mesh.faces if is_wood(f)]
    found = collections.defaultdict(list)
    for piece, face in zip(numbered(mesh, faces), faces):
        for k in range(1, len(face.points) - 1):
            found[piece].append([mesh.points[i] for i in (face.points[0], face.points[k], face.points[k + 1])])
    return [numpy.array(triangles_) for triangles_ in found.values()]


def twig_ends(mesh):
    """The two ends of each twig of a level, each as an array of the points of that ring. A twig is open at both, so its
    first and last ring are the edges of its faces across it that belong to one face only."""
    owner, faces = collections.Counter(), [f for f in mesh.faces if is_wood(f) and len(f.points) == 4]
    for face in faces:
        for edge in (face.points[:2], face.points[2:]):
            owner[frozenset(edge)] += 1
    found = collections.defaultdict(list)
    for piece, face in zip(numbered(mesh, faces), faces):
        for up, edge in enumerate((face.points[:2], face.points[2:])):
            if owner[frozenset(edge)] == 1:
                found[piece, up] += [mesh.points[i] for i in edge]
    pieces = collections.defaultdict(list)
    for (piece, _), points in found.items():
        pieces[piece].append(numpy.array(points))
    return list(pieces.values())


def places_on(triangles_, step=0.02):
    """Places on the triangles, `step` metres apart or less."""
    found = []
    for corners in triangles_:
        # from the corner opposite the shortest edge
        lengths = [numpy.linalg.norm(corners[(k + 1) % 3] - corners[(k + 2) % 3]) for k in range(3)]
        first = int(numpy.argmin(lengths))
        a, b, c = (corners[(first + k) % 3] for k in range(3))
        rows, across_ = max(1, math.ceil(max(lengths) / step)), max(1, math.ceil(min(lengths) / step))
        down = (numpy.arange(rows + 1) / rows)[:, None, None]
        side = (numpy.arange(across_ + 1) / across_)[None, :, None]
        found.append((a + down * ((1.0 - side) * (b - a) + side * (c - a))).reshape(-1, 3))
    return numpy.concatenate(found)


def growing(mesh, gap=0.015):
    """Places on the wood that can be followed to a stem in the ground: pieces that touch, or nearly, belong together."""
    pieces = [places_on(piece) for piece in wood_pieces(mesh)]
    held = [piece for piece in pieces if piece[:, 2].min() < -0.2]
    loose = [piece for piece in pieces if piece[:, 2].min() >= -0.2]
    number = 0
    while number < len(held):
        near = [numpy.linalg.norm(piece[:, None] - held[number][None], axis=2).min() < gap for piece in loose]
        held += [piece for piece, touches in zip(loose, near) if touches]
        loose = [piece for piece, touches in zip(loose, near) if not touches]
        number += 1
    return numpy.concatenate(held), loose


def feet(mesh, picture):
    """The middle of the lower edge of each upright card with a picture that `picture` picks."""
    found = [numpy.mean([mesh.points[i] for i in f.points[:2]], axis=0) for f in fronts(mesh) if picture(f)]
    return list({tuple(numpy.round(p, 6)): p for p in found}.values())


def minus(a, b):
    return tuple(x - y for x, y in zip(a, b))


def dot(a, b):
    return sum(x * y for x, y in zip(a, b))


def across(a, b):
    return a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]


def meets(corners, start, way):
    """How far along `way` the line from `start` goes through the rectangle, or None."""
    a, b, _, d = corners
    right, up = minus(b, a), minus(d, a)
    normal = across(right, up)
    if abs(dot(normal, way)) < 1e-9:
        return None
    t = dot(normal, minus(a, start)) / dot(normal, way)
    there = minus(tuple(p + t * w for p, w in zip(start, way)), a)
    inside = 0.0 <= dot(there, right) <= dot(right, right) and 0.0 <= dot(there, up) <= dot(up, up)
    return t if t > 1e-6 and inside else None


def tilt(corners):
    """Degrees between a rectangle and the ground: 0 lies, 90 stands."""
    normal = across(minus(corners[1], corners[0]), minus(corners[3], corners[0]))
    return math.degrees(math.acos(min(1.0, abs(normal[2]) / math.hypot(*normal))))


def seen_through(mesh, turn, high, opaque=OPAQUE, step=0.03):
    """The share of parallel lines from the direction (`turn` around, `high` above the ground, in degrees) that reach the
    ground without meeting an opaque part of a card from the branch sheet. Lines near the edge do not count: only those
    within 85 % of the way from the middle of the bush, as seen from there, to its outline."""
    turn, high = math.radians(turn), math.radians(high)
    right = numpy.array((-math.sin(turn), math.cos(turn), 0.0))
    way = numpy.array((math.cos(high) * math.cos(turn), math.cos(high) * math.sin(turn), math.sin(high)))
    up = numpy.cross(way, right)
    count = round(2.4 / step)
    places = step * numpy.arange(-count, count + 1)
    hidden = numpy.zeros((len(places), len(places)), bool)
    for face in mesh.faces:
        if not is_branch(face, *SHEET["branches"]):
            continue
        # half of the cards' faces are the back of another one
        a, b, _, d = (numpy.array(mesh.points[i]) for i in face.points)
        u, v = (numpy.array((edge @ right, edge @ up)) for edge in (b - a, d - a))
        area = u[0] * v[1] - u[1] * v[0]
        if area < 1e-6:  # seen from its back, or its edge
            continue
        x, y = places[None, :] - a @ right, places[:, None] - a @ up
        s, t = (x * v[1] - y * v[0]) / area, (y * u[0] - x * u[1]) / area
        inside = (s >= 0.0) & (s < 1.0) & (t >= 0.0) & (t < 1.0)
        first, second, last = (numpy.array(face.uvs[k]) for k in (0, 1, 3))
        uv = first + s[inside][:, None] * (second - first) + t[inside][:, None] * (last - first)
        size = len(opaque)
        column, row = (numpy.clip((c * size).astype(int), 0, size - 1) for c in (uv[:, 0], 1.0 - uv[:, 1]))
        hidden[inside] |= opaque[row, column]
    rows, columns = numpy.nonzero(hidden)
    middle = [0.5 * (places[k.min()] + places[k.max()]) for k in (columns, rows)]
    x, y = places[None, :] - middle[0], places[:, None] - middle[1]
    out = numpy.hypot(x, y)
    sector = ((numpy.arctan2(y, x) / (2.0 * math.pi) % 1.0) * 24.0).astype(int) % 24
    ring = (out / (2.0 * step)).astype(int)
    cells, covered = (numpy.bincount((24 * ring + sector)[some], minlength=24 * (ring.max() + 1)).reshape(-1, 24)
                      for some in (numpy.ones_like(hidden), hidden))
    # single needles beyond the edge are not the outline: it is where a third is covered for the last time
    reach = numpy.array([2.0 * step * (1 + max(numpy.nonzero(3 * covered[:, k] >= numpy.maximum(1, cells[:, k]))[0]))
                         for k in range(24)])
    within = out < 0.85 * reach[sector]
    return float((within & ~hidden).sum() / within.sum())


def seen(mesh, turn, away, eye=1.7, step=0.03, opaque=OPAQUE):
    """What a man sees of the cards of the branch sheet, `away` metres from the middle of the bush. Lines go from his eyes to
    the places of an upright plane through the middle, which they reach at 1. Returns these places, across and up, and for
    each how far along its line the first card is (infinite for none) and the number of that card's face (-1 for none)."""
    turn = math.radians(turn)
    front = numpy.array((math.cos(turn), math.sin(turn), 0.0))
    right, up = numpy.array((-front[1], front[0], 0.0)), numpy.array((0.0, 0.0, 1.0))
    start = away * front + eye * up
    # the ground in front of the bush lies behind the lower part of the plane
    x, z = step * numpy.arange(-65, 66), step * numpy.arange(-45, 90)
    ways = x[None, :, None] * right + z[:, None, None] * up - start
    first, which = numpy.full(ways.shape[:2], numpy.inf), numpy.full(ways.shape[:2], -1)
    for number, face in enumerate(mesh.faces):
        if not is_branch(face, *SHEET["branches"]):
            continue
        a, b, _, d = (numpy.array(mesh.points[i]) for i in face.points)
        u, v = b - a, d - a
        normal = numpy.cross(u, v)
        if normal @ (start - a) <= 1e-9:  # seen from its back
            continue
        slope = ways @ normal
        far = numpy.full(slope.shape, numpy.inf)
        numpy.divide((a - start) @ normal, slope, out=far, where=slope < -1e-9)
        there = start + numpy.where(numpy.isfinite(far), far, 0.0)[..., None] * ways - a
        s, t = there @ u / (u @ u), there @ v / (v @ v)
        inside = (far < first) & (s >= 0.0) & (s < 1.0) & (t >= 0.0) & (t < 1.0)
        low, wide, high = (numpy.array(face.uvs[k]) for k in (0, 1, 3))
        uv = low + s[inside][:, None] * (wide - low) + t[inside][:, None] * (high - low)
        column, row = (numpy.clip((c * len(opaque)).astype(int), 0, len(opaque) - 1) for c in (uv[:, 0], 1.0 - uv[:, 1]))
        shown = opaque[row, column]
        first[inside] = numpy.where(shown, far[inside], first[inside])
        which[inside] = numpy.where(shown, number, which[inside])
    return x, z, first, which


def looked_into(mesh, turn, away, step=0.03, window=(4, 20)):
    """How open the crown is to a man's eyes: the largest share of a flat window, 12 cm high and 60 cm wide, through which he
    looks past the middle of the bush. There he sees the dark inside, or stems."""
    x, z, first, _ = seen(mesh, turn, away, step=step)
    # beside the bush is not inside it
    hit = numpy.isfinite(first)
    between = numpy.logical_or.accumulate(hit, axis=1) & numpy.logical_or.accumulate(hit[:, ::-1], axis=1)[:, ::-1]
    sums = numpy.pad(((first > 1.0) & between).cumsum(0).cumsum(1), ((1, 0), (1, 0)))
    high, wide = window
    share = (sums[high:, wide:] - sums[:-high, wide:] - sums[high:, :-wide] + sums[:-high, :-wide]) / (high * wide)
    side, above = x[:share.shape[1]] + 0.5 * step * wide, z[:share.shape[0]] + 0.5 * step * high
    return float(share[(above > 0.4) & (above < 1.8)][:, abs(side) < 1.0].max())


def hanging(mesh, turn, away, eye=1.7, step=0.03):
    """How much a man sees, below everything else, of the cards that no wood leads to, in square metres on the plane of
    `seen`: of the mats, which hang in the air there, and of the thickets whose edge is towards him, green lines on the
    ground. A thicket that he sees from its front is a dense part of the skirt."""
    _, _, _, which = seen(mesh, turn, away, eye, step)
    man = numpy.array((away * math.cos(math.radians(turn)), away * math.sin(math.radians(turn)), eye))

    def is_loose(face):
        if not is_branch(face, "thicket"):
            return is_branch(face, "mat")
        a, b, _, d = (numpy.array(mesh.points[i]) for i in face.points)
        normal, way = numpy.cross(b - a, d - a), man - 0.5 * (b + d)
        return abs(normal @ way) < 0.35 * numpy.linalg.norm(normal) * numpy.linalg.norm(way)

    loose = numpy.array([is_loose(f) for f in mesh.faces] + [False])[which]
    others = (which >= 0) & ~loose
    return float((loose & ~numpy.logical_or.accumulate(others, axis=0)).sum()) * step * step


def box(points):
    return [(min(c), max(c)) for c in zip(*points)]


def cone_faces(mesh):
    """The faces whose picture is that of a cone."""
    def inside(uv, rect):
        return rect[0] <= uv[0] <= rect[2] and rect[1] <= uv[1] <= rect[3]
    return [f for f in mesh.faces if f.texture.endswith("pinusmugo_ca.paa")
            and any(all(inside(uv, rect) for uv in f.uvs) for rect in SHEET["cones"].values())]


class Bush(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.bushes = {shape.name: (shape, {lod.resolution: lod for lod in levels(shape, SHEET)}) for shape in SHAPES}

    def each(self):
        return self.bushes.values()

    def test_each_level_is_within_its_limit(self):
        for _, lods in self.each():
            self.assertEqual(list(lods), list(LIMITS))
            for resolution, limit in LIMITS.items():
                self.assertLessEqual(triangles(lods[resolution].mesh), limit, resolution)

    def test_the_size_is_as_designed(self):
        for shape, lods in self.each():
            height, width = {"flat": (1.0, 3.0), "full": (2.5, 3.5)}[shape.name]
            (left, right), (front, back), (_, top) = box(used(lods[1.0].mesh))
            self.assertAlmostEqual(top, height, delta=0.1 * height)
            for low, high in ((left, right), (front, back)):
                self.assertAlmostEqual(high - low, width, delta=0.1 * width)
                self.assertAlmostEqual(low + high, 0.0, delta=0.02)  # the stem is in the middle

    def test_only_stems_go_below_the_ground(self):
        for _, lods in self.each():
            for resolution in (*VISUAL, 4.0):
                mesh = lods[resolution].mesh
                self.assertGreaterEqual(min(p[2] for p in used(mesh, lambda f: not is_wood(f))), 0.0)
                if resolution != 4.0:
                    self.assertAlmostEqual(min(p[2] for p in used(mesh, is_wood)), -0.3, delta=0.02)

    def test_the_levels_have_the_same_outline(self):
        for _, lods in self.each():
            first = box(used(lods[1.0].mesh))
            for resolution in (2.0, 3.0):
                for (a, b), (c, d) in zip(first, box(used(lods[resolution].mesh))):
                    self.assertAlmostEqual(a, c, delta=0.08 * (b - a))
                    self.assertAlmostEqual(b, d, delta=0.08 * (b - a))

    def test_the_stems_creep_or_rise(self):
        for shape, _ in self.each():
            lines = stem_lines(shape)
            low, high = {"flat": (6, 8), "full": (5, 7)}[shape.name]
            self.assertTrue(low <= len(lines) <= high)
            for line in lines:
                parts = [(math.dist(a, b), max(a[2], b[2])) for a, b in zip(line[1:], line[2:])]
                on_ground = sum(length for length, top in parts if top < 0.1) / sum(length for length, _ in parts)
                if shape.name == "flat":
                    self.assertTrue(0.6 <= on_ground <= 0.8, on_ground)
                    self.assertGreater(line[-1][2], 0.25)
                else:
                    out = math.dist(line[1][:2], line[3][:2])
                    lean = math.degrees(math.atan2(out, line[3][2]))
                    self.assertTrue(25.0 <= lean <= 50.0, lean)
                    rise = line[-1][2] - line[-2][2]
                    self.assertGreater(rise, math.dist(line[-1][:2], line[-2][:2]))

    def test_cones_are_solid_in_level_0_only(self):
        for shape, lods in self.each():
            self.assertEqual(shape.cones, {"flat": 8, "full": 16}[shape.name])
            self.assertEqual(len(cone_faces(lods[1.0].mesh)), 10 * shape.cones)
            with_cones = [SHEET["shoots"][k][0] for k in ("2", "3")]
            for resolution, some in ((2.0, True), (3.0, False)):
                mesh = lods[resolution].mesh
                self.assertEqual(cone_faces(mesh), [])
                shoots = [f for f in mesh.faces if f.texture.endswith("pinusmugo_ca.paa")]
                self.assertEqual(bool(shoots), some)
                for face in shoots:
                    self.assertIn(min(u for u, _ in face.uvs), with_cones)

    def test_every_card_but_the_mats_has_a_back_with_the_same_normals(self):
        """The game does not draw a face from behind. A mat needs no back: its front looks up and outwards. One
        sees it from behind only from near the ground, looking up under the skirt: there it is not drawn, and the bush is a
        little more open."""
        for shape, lods in self.each():
            for resolution in VISUAL:
                mesh = lods[resolution].mesh
                solid = {id(f) for f in cone_faces(mesh)}
                found = collections.defaultdict(list)
                for face in mesh.faces:
                    if not is_wood(face) and id(face) not in solid:
                        found[frozenset(face.points)].append(face)
                self.assertGreater(len(found), 50)
                for sides in found.values():
                    if is_branch(sides[0], "mat"):
                        self.assertEqual(len(sides), 1)
                        a, b, _, d = (mesh.points[i] for i in sides[0].points)
                        self.assertGreater(across(minus(b, a), minus(d, a))[2], 0.0, (shape.name, resolution))
                        continue
                    front, back = sides
                    self.assertEqual(dict(zip(front.points, front.normals)), dict(zip(back.points, back.normals)))
                    turn = front.points[::-1]
                    self.assertIn(back.points, [turn[k:] + turn[:k] for k in range(4)])

    def test_the_far_pictures_show_both_sides_and_stay_apart(self):
        for shape, lods in self.each():
            mesh = lods[4.0].mesh
            self.assertEqual(lods[4.0].selections["lod4"], (list(range(len(mesh.points))), list(range(len(mesh.faces)))))
            upright = [f for f in mesh.faces if len(f.points) == 4]
            self.assertEqual(len(upright), 2 * len(far_cards(shape)[:2]))
            for front, back in zip(upright[::2], upright[1::2]):
                self.assertEqual(front.points, back.points[::-1])
                self.assertEqual(front.uvs, back.uvs[::-1])
                # one direction all over a side: the game leaves out what has its normal across the view
                self.assertEqual({*front.normals}, {tuple(-c for c in n) for n in back.normals})
                self.assertEqual(len({*front.normals}), 1)
            half = 0.5 * shape.width
            self.assertEqual(box(used(mesh))[:2], [(-half, half)] * 2)
        for i, a in enumerate(FAR_RECTS):
            for b in FAR_RECTS[i + 1:]:
                self.assertGreater(max(b[0] - a[2], a[0] - b[2], b[1] - a[3], a[1] - b[3]), 0.0)

    def test_the_far_level_has_a_roof_against_the_view_from_a_slope(self):
        """The picture from above lies over the upright ones as a roof: closed from edge to edge, high in the middle, and
        with normals that point up, so that the game leaves it out at eye level."""
        for shape, lods in self.each():
            mesh, half = lods[4.0].mesh, 0.5 * shape.width
            roof = [f for f in mesh.faces if len(f.points) == 3]
            self.assertEqual(len(roof), 4)
            self.assertEqual({n for f in roof for n in f.normals}, {(0.0, 0.0, 1.0)})
            area = 0.0
            for face in roof:
                a, b, c = (mesh.points[i] for i in face.points)
                turned = across(minus(b, a), minus(c, a))
                self.assertGreater(turned[2], 0.0)
                area += 0.5 * turned[2]
                for (x, y, _), (u, v) in zip((a, b, c), face.uvs):
                    u0, v0, u1, v1 = FAR_RECTS[2]
                    self.assertAlmostEqual(u, u0 + (u1 - u0) * (x + half) / shape.width)
                    self.assertAlmostEqual(v, v0 + (v1 - v0) * (y + half) / shape.width)
            self.assertAlmostEqual(area, shape.width ** 2)
            heights = sorted({mesh.points[i][2] for f in roof for i in f.points})
            self.assertEqual(len(heights), 2)
            self.assertAlmostEqual(heights[0], shape.skirt * shape.height)
            self.assertTrue(0.6 < heights[1] / shape.height < 0.85, heights)

    def test_the_branchlets_stand_up_even_at_the_skirt(self):
        for shape, lods in self.each():
            for resolution in VISUAL:
                mesh = lods[resolution].mesh
                leans, turns = [], []
                for face in fronts(mesh):
                    if is_branch(face):
                        a, b, _, d = (mesh.points[i] for i in face.points)
                        up = minus(d, a)
                        leans.append(math.degrees(math.acos(up[2] / math.hypot(*up))))
                        turns.append(math.degrees(math.atan2(b[1] - a[1], b[0] - a[0])) % 180.0)
                self.assertGreater(len(leans), 50)
                self.assertLess(max(leans), 35.0, (shape.name, resolution))
                self.assertGreater(max(leans) - min(leans), 15.0)
                # they look into all directions
                for low in range(0, 180, 30):
                    self.assertGreater(sum(low <= t < low + 30 for t in turns), 0.08 * len(turns))

    def test_the_materials_of_the_levels_react_alike_to_light_and_wind(self):
        """Else the bush changes its colour where the level changes, or shoots leave their stems in the wind."""
        near, sheet, far, trunk = (material(name) for name in ("leaves", "branches", "far", "trunk"))
        for name in ("ambient", "diffuse", "emmisive"):
            self.assertEqual(near[name], sheet[name], name)
            self.assertEqual(near[name], far[name], name)
        self.assertEqual(near["forcedDiffuse"], sheet["forcedDiffuse"])
        for of_near, of_far in zip(near["forcedDiffuse"][:3], far["forcedDiffuse"]):
            self.assertTrue(1.0 <= of_far / of_near <= 1.15, (of_near, of_far))
        self.assertEqual(near["treeColorization"], sheet["treeColorization"])
        self.assertEqual(near["treeColorization"][:2], far["treeColorization"][:2])
        # it lights the edges of the pictures: with the number of the near levels the far one has a dark rim
        self.assertGreater(far["treeColorization"][2], near["treeColorization"][2])
        self.assertEqual(near["plantWind"], sheet["plantWind"])
        # with 0 in the first two the game moves nothing, not even by the wind mask
        self.assertGreater(min(near["plantWind"][:2]), 0.0)
        self.assertEqual(len({m["plantWind"][:2] for m in (near, sheet, far, trunk)}), 1)
        # white is what leaves the colour as it is; a half makes the picture several times darker
        self.assertIn("color(1,1,1,1,MC)", (MATERIALS / "far.rvmat").read_text())

    def test_all_branchlets_of_the_sheet_are_used(self):
        for _, lods in self.each():
            for resolution in VISUAL:
                faces = lods[resolution].mesh.faces
                for kind in SHEET["branches"]:
                    self.assertTrue(any(is_branch(f, kind) for f in faces), (resolution, kind))

    def test_no_card_lies_like_a_shelf(self):
        """A lying card shows its edge from the side and throws a straight shadow."""
        for shape, lods in self.each():
            for resolution in VISUAL:
                mesh = lods[resolution].mesh
                for face in mesh.faces:
                    if is_branch(face, *SHEET["branches"]):
                        corners = [mesh.points[i] for i in face.points]
                        self.assertGreater(tilt(corners), 25.0, (shape.name, resolution))
                        if is_branch(face, "mat"):
                            # this width guards the present look: larger mats looked like slabs
                            self.assertLess(math.dist(corners[0], corners[1]), 0.25 * shape.width)
                            self.assertLess(max(c[2] for c in corners), 0.93 * shape.height)

    def test_the_mask_is_that_of_the_shipped_picture(self):
        texture = pathlib.Path(__file__).parent.parent / "pinus_mugo/built/pinusmugo_branch_ca.paa"
        self.assertEqual(hashlib.sha256(texture.read_bytes()).hexdigest(), OPAQUE_OF,
                         "the pictures changed: check SHEET against sheet.json and run models/opaque_mask.py")

    def test_the_crown_is_closed_from_above_and_from_a_slope(self):
        for shape, lods in self.each():
            for resolution in VISUAL:
                mesh = lods[resolution].mesh
                with self.subTest(shape.name, level=resolution):
                    # nothing asks for just these numbers: they keep the crown as closed as it was approved. Level 2 has
                    # triangles for no more; it is seen from 100 m on
                    limit = 0.08 if resolution == 3.0 else 0.03
                    self.assertLess(seen_through(mesh, 0, 90), limit)
                    slopes = [seen_through(mesh, turn, 45) for turn in range(0, 360, 15)]
                    self.assertLess(max(slopes), limit)

    def test_no_dark_band_shows_at_eye_height(self):
        """From 3 m before its edge one must not see a wide dark gap in the full-grown bush, through which one looks past its
        middle. Small dark places between the shoots are natural: they are narrower than this window of 60 x 12 cm.

        The limit is set from pictures: a bush with an evident band had 0.94, and two without any at most 0.64."""
        shape, lods = self.bushes["full"]
        for resolution in (1.0, 2.0):
            for turn in range(0, 360, 5):
                with self.subTest(level=resolution, turn=turn):
                    self.assertLess(looked_into(lods[resolution].mesh, turn, 0.5 * shape.width + 3.0), 0.72)

    def test_nothing_without_wood_hangs_below_the_branchlets(self):
        """From 3 m before the edge no mat floats below everything else, and no mat or thicket is a green line on the ground.
        What is left are tips of rosettes and shoots between two branchlets. The limits are set from pictures: a bush with
        such mats and lines had 0.47 square metres in level 0 and 0.61 in level 1."""
        for shape, lods in self.each():
            for resolution, limit in ((1.0, 0.10), (2.0, 0.16)):
                for turn in range(0, 360, 5):
                    with self.subTest(shape.name, level=resolution, turn=turn):
                        self.assertLess(hanging(lods[resolution].mesh, turn, 0.5 * shape.width + 3.0), limit)

    def test_no_card_at_the_ground_points_its_edge_outwards(self):
        """Nothing hides it there: from in front it is a thin green line on the ground. The farther
        levels are too far away for that."""
        for shape, lods in self.each():
            mesh = lods[1.0].mesh
            quads = [[mesh.points[i] for i in f.points] for f in fronts(mesh) if is_branch(f)]
            rim = [0.0] * 12
            for x, y, _ in (p for c in quads for p in c):
                k = int(math.atan2(y, x) / (2.0 * math.pi) % 1.0 * 12) % 12
                rim[k] = max(rim[k], math.hypot(x, y))
            for c in quads:
                foot = [0.5 * (a + b) for a, b in zip(c[0], c[1])]
                k = int(math.atan2(foot[1], foot[0]) / (2.0 * math.pi) % 1.0 * 12) % 12
                if foot[2] > 0.10 or math.hypot(*foot[:2]) < 0.75 * rim[k]:
                    continue
                edge = minus(c[1], c[0])
                outwards = abs(edge[0] * foot[0] + edge[1] * foot[1]) / math.hypot(*edge[:2]) / math.hypot(*foot[:2])
                self.assertGreater(math.degrees(math.acos(min(1.0, outwards))), 20.0, (shape.name, foot))

    def test_no_mat_sticks_out_between_the_tips(self):
        """The edge of a mat against the sky is a dark slanted line."""
        for shape, lods in self.each():
            for resolution in VISUAL:
                mesh = lods[resolution].mesh
                quads = [(f, [mesh.points[i] for i in f.points]) for f in fronts(mesh)]
                tips = [(tuple(0.5 * (a + b) for a, b in zip(c[2], c[3])), 0.30 + 0.5 * math.dist(c[2], c[3]))
                        for f, c in quads if is_branch(f)]
                reach = [0.0] * 12
                for x, y, _ in used(mesh, is_branch):
                    k = int(math.atan2(y, x) / (2.0 * math.pi) % 1.0 * 12) % 12
                    reach[k] = max(reach[k], math.hypot(x, y))
                for face, corners in quads:
                    if is_branch(face, "mat"):
                        middle = [sum(c) / 4.0 for c in zip(*corners)]
                        for corner in corners:
                            # the picture is round: its corners are clear
                            corner = [m + 0.76 * (c - m) for m, c in zip(middle, corner)]
                            k = int(math.atan2(corner[1], corner[0]) / (2.0 * math.pi) % 1.0 * 12) % 12
                            self.assertLess(math.hypot(*corner[:2]), reach[k], (shape.name, resolution, corner))
                            near = [tip[2] for tip, reach in tips if math.dist(tip[:2], corner[:2]) < reach
                                    # one further in does not hide it: the crown is higher there
                                    and math.hypot(*tip[:2]) > math.hypot(*corner[:2]) - 0.12]
                            self.assertGreater(max(near, default=0.0), corner[2] + 0.02, (shape.name, resolution, corner))

    def test_every_branchlet_can_be_followed_to_the_root(self):
        """Each branchlet, and each shoot with cones, begins at the end of a twig, and the twig hangs on limbs and stems down
        to the ground. Else it floats. Level 2 has stems only: at 100 m a twig is far thinner than a pixel, and the
        triangles go into the branchlets.

        This is about where wood is, not whether it is drawn: most twigs have no face towards the stem, and those of level 1
        are bands with one face. From outside, a few of the ends that one could see are drawn from behind only, so not at
        all: about 1 of 24 in level 0. In level 1 it is a quarter, but there a twig is thinner than a pixel."""
        shoots = [rect for rect in SHEET["shoots"].values()]

        def is_cone_shoot(face):
            return face.texture.endswith("pinusmugo_ca.paa") and [*face.uvs[0], *face.uvs[2]] in shoots

        for shape, lods in self.each():
            for resolution in (1.0, 2.0):
                mesh = lods[resolution].mesh
                wood, loose = growing(mesh)
                for picture in (is_branch, is_cone_shoot):
                    with self.subTest(shape.name, level=resolution, picture=picture.__name__):
                        away = [numpy.linalg.norm(wood - foot, axis=1).min() for foot in feet(mesh, picture)]
                        self.assertGreater(len(away), 2)
                        floating = sum(d > 0.02 for d in away)
                        self.assertEqual(floating, 0, f"of {len(away)} float, the farthest {max(away):.2f} m from any wood")
                self.assertEqual(len(loose), 0, (shape.name, resolution))
            self.assertEqual({len(piece) for piece in wood_pieces(lods[3.0].mesh)}, {9}, shape.name)

    def test_a_twig_is_as_thick_as_the_picture_that_it_ends_in(self):
        """The twig in the pictures is 10 mm thick, and more or less in a branchlet that is larger or smaller than on the
        sheet. The end of the wood is as thick, or one sees a step there."""
        for shape, lods in self.each():
            for resolution in (1.0, 2.0):
                mesh = lods[resolution].mesh
                # a twig is one piece of wood, and the last ring of it is the end
                rings = [ring for piece in twig_ends(mesh) for ring in piece]
                middles = numpy.array([ring.mean(axis=0) for ring in rings])
                for face in fronts(mesh):
                    if not is_branch(face):
                        continue
                    a, b = (numpy.array(mesh.points[i]) for i in face.points[:2])
                    ring = rings[int(numpy.linalg.norm(middles - 0.5 * (a + b), axis=1).argmin())]
                    wide = max(numpy.linalg.norm(ring - p, axis=1).max() for p in ring)
                    size = numpy.linalg.norm(b - a) / (abs(face.uvs[1][0] - face.uvs[0][0]) * SHEET["branch_sheet_m"])
                    with self.subTest(shape.name, level=resolution, foot=0.5 * (a + b)):
                        self.assertGreater(wide, 0.8 * 0.010 * size)
                        self.assertLess(wide, 1.3 * 0.010 * size)

    def test_the_wood_rises_and_forks(self):
        """Limbs that carry several branchlets, not a spoke for each."""
        for shape, lods in self.each():
            pieces = [places_on(piece) for piece in wood_pieces(lods[1.0].mesh)]
            stems = [piece for piece in pieces if piece[:, 2].min() < -0.2]
            twigs = [piece for piece in pieces if piece[:, 2].min() >= -0.2]
            on_stems = sum(min(numpy.linalg.norm(stem[:, None] - twig[None], axis=2).min() for stem in stems) < 0.01
                           for twig in twigs)
            self.assertLess(on_stems, 0.6 * len(twigs), shape.name)
            self.assertGreater(min(twig[:, 2].min() for twig in twigs), -0.02, shape.name)

    def test_the_farther_levels_have_fewer_and_larger_branchlets(self):
        """Two thirds at 1.22 times the size and one third at 1.73 times, so that the bush does not change when the level
        does."""
        for shape, lods in self.each():
            areas = []
            for resolution in VISUAL:
                mesh = lods[resolution].mesh
                quads = [[mesh.points[i] for i in f.points] for f in fronts(mesh) if is_branch(f)]
                areas.append([math.dist(c[0], c[1]) * math.dist(c[1], c[2]) for c in quads])
            count, area = len(areas[0]), sum(areas[0])
            for cards, share, size in ((areas[1], 0.60, 1.22), (areas[2], 0.30, 1.73)):
                with self.subTest(shape.name, size=size):
                    self.assertGreaterEqual(len(cards), share * count)
                    self.assertAlmostEqual(sum(cards), area, delta=0.10 * area)
                    self.assertAlmostEqual(math.sqrt(sum(cards) / len(cards) / (area / count)), size, delta=0.05 * size)

    def test_cones_hang_in_groups_at_the_outside_of_the_crown(self):
        for shape, lods in self.each():
            mesh = lods[1.0].mesh
            faces = cone_faces(mesh)
            middles = []
            for k in range(0, len(faces), 10):
                points = {mesh.points[i] for f in faces[k:k + 10] for i in f.points}
                middles.append(tuple(sum(c) / len(points) for c in zip(*points)))
            near = [sum(math.dist(a, b) < 0.16 for b in middles) for a in middles]
            self.assertGreaterEqual(min(near), 2)
            self.assertLessEqual(max(near), 3)
            cards = [[mesh.points[i] for i in f.points] for f in fronts(mesh) if is_branch(f)]
            for at in middles:
                flat = math.hypot(at[0], at[1])
                out = (at[0] / flat, at[1] / flat, 0.5)
                before = [c for c in cards if meets(c, at, out)]
                self.assertLessEqual(len(before), 1, (shape.name, at))

    def test_the_flat_bush_is_no_disc_from_above(self):
        shape, lods = self.bushes["flat"]
        reach = [0.0] * 24
        for x, y, _ in used(lods[1.0].mesh, is_branch):
            k = int((math.atan2(y, x) % (2.0 * math.pi)) / (2.0 * math.pi) * 24) % 24
            reach[k] = max(reach[k], math.hypot(x, y))
        self.assertLess(min(reach), 0.68 * max(reach))
        turns = [reach[k] > reach[k - 1] and reach[k] >= reach[(k + 1) % 24] for k in range(24)]
        self.assertGreaterEqual(sum(turns), 3)  # lobes

    def test_the_collision_parts_are_convex_and_named(self):
        for _, lods in self.each():
            for resolution, count in ((1e13, 3), (6e15, 1), (7e15, 3)):
                mesh = lods[resolution].mesh
                parts = collections.defaultdict(list)
                for face in mesh.faces:
                    parts[face.part].append(face)
                self.assertEqual(sorted(parts), [f"component0{k + 1}" for k in range(count)])
                for part, faces in parts.items():
                    points = [mesh.points[i] for f in faces for i in f.points]
                    for face in faces:
                        at = mesh.points[face.points[0]]
                        for p in points:
                            self.assertLessEqual(sum(n * (a - b) for n, a, b in zip(face.normals[0], p, at)), 1e-6)
                    material = {f.material.rsplit("\\", 1)[-1] for f in faces}
                    wanted = "" if resolution != 7e15 else "foliage.rvmat" if part == "component01" else "wood.rvmat"
                    self.assertEqual(material, {wanted})

    def test_the_same_seed_gives_the_same_bush(self):
        texts = {}
        for shape, _ in self.each():
            texts[shape.name] = to_json(levels(shape, SHEET))
            self.assertEqual(to_json(levels(shape, json.loads(json.dumps(SHEET)))), texts[shape.name])
        self.assertNotEqual(to_json(levels(FULL._replace(seed=FULL.seed + 1), SHEET)), texts["full"])

    def test_the_properties_are_those_of_a_soft_bush(self):
        quiet = {"lodnoshadow": "1"}
        for _, lods in self.each():
            self.assertEqual({r: lod.properties for r, lod in lods.items() if lod.properties}, {
                1.0: quiet, 2.0: quiet, 3.0: quiet, 1e15: quiet,
                1e13: {"canocclude": "0", "dammage": "tree", "map": "bush", "class": "bushsoft", "frequent": "1",
                       "style": "plant", "drawimportance": "0.1"}})
            self.assertEqual(sorted(lods[1e15].selections), ["action", "sound_treesmallevergreen"])


if __name__ == "__main__":
    unittest.main()
