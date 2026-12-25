# SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
# SPDX-License-Identifier: CC0-1.0
"""The levels of the two Pinus mugo bushes, with a made-up sheet. No Blender."""
import base64
import collections
import hashlib
import json
import math
import pathlib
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
        "0": [0.0186, 0.0063, 0.3174, 0.3813],
        "1": [0.3516, 0.0063, 0.6484, 0.3706],
        "2": [0.688, 0.0063, 0.9761, 0.3853],
        "3": [0.022, 0.3931, 0.314, 0.7241],
        "4": [0.3516, 0.3926, 0.6484, 0.7075],
        "5": [0.689, 0.3931, 0.9751, 0.7305],
        "6": [0.0229, 0.7388, 0.313, 0.9839],
        "thicket": [0.3608, 0.7388, 0.6392, 0.9673],
        "mat": [0.7212, 0.749, 0.9429, 0.9639],
    },
}
# Where pinusmugo_branch_ca is opaque: 128 x 128 squares from the top left corner, one bit for each, set where half of it or
# more is. OPAQUE_OF is the SHA-256 of the texture; models/opaque_mask.py prints both anew when the pictures change.
OPAQUE_OF = "884179d027fbe1bbab3a6532853a26bbf5c2317e0821301596321c47179b67a2"
OPAQUE = numpy.unpackbits(numpy.frombuffer(zlib.decompress(base64.b85decode(
    "c-ocJL5|}@6b9h39NL?aiygy)t~me_St21YH(<j72F(SsjD}2XXhiSG4aOHhnk8aG+zL`QNWQ_uC@r##N10YT>WUx#U*&eX2aQB~Vfj;4JtuyD"
    "l~NDA9=+rEzYem{J)ZDpydU3ArHe589FNlx${jsyYs{gm@aN}BO$65T{_K~jQmIt*K&it54n!_d&Y-F+UbZR}Y2ln+!$D__m9(N`Jx76b^U`v@"
    "ReB~#jLL8%(kNZ7<P^?(i%ffC{)SaxS0BFio?E(x4{#!LQMgxFbk$p=z)P>ND&Zo`ulOVImRr}Hgu7vBwZaHpb=FJEkANzMi<B-Ve2HYe@lCb+"
    ")6Rwt-H3PQ`cpgOK5$JMxJBRB>fzV0Z}J`A$-{^@&0FAJJ$|o4`YAm)x~5}q{*`*7zP{_mstS4F)aWAXZ1g$3zyxap*wA`$f$>RD56o=F@g){m"
    "`&||5e3q$DFBh2_+h=s1sYsXb)UGRyfMEK0xh&Mg?%<MMmP?GkkV>D6oS@5PS$z1_!8?XmvtpFIkmBfUtPk))kgtzK3@qN$@HbhRYzk-5TG}Z>"
    "u}ZSEvlVCM9KMl#3%^DvXWlznL?yFpQQ=<xrsoJ<>AkjaYLzKBq5><6Ch*=|BPv#w^t^#La4Thv&?OC{O;2_0LmBPp^c1m5U3704s^l+IF@%h^"
    "^G}J(W7Xx^{Mov^p+9ND{reA$t%N2dbaaVOD^^x!j;4ignZz$?J;$QpimgsKDf+$7m&=FG*Wj3^C%ygk<bmhe(_?;*_2Xmx_uJ*s=lS&LX6Vm5"
    "I=k-+=dnNU;Drlx(|dj2(dO2sGd|sL?;PHakDc=<Qzzj&j<$H=_=a0Q*O}7c_5ykK#s<>S_J^W7Z}WtfGw=AD6@4ZV=T|D;3j4bg95&ONLd6?N"
    "dERU_Q}N>vBi^QXoXE)tmLc-7GQ}5(#3Q|z);Y<NTxK;rWqzD<+NSh8OIDpF%n`uO2Wh0sdkIH!*gK=h7RKWn=a!yVNZPKmq4DVVi)Bbtdfoa%"
    "7$KDcp^e(0cZOs}Ht_lPw%V%R2(>j0?efn<-<n#bdpM9CQX5&MJh50A$OaBAQVyeODVrEv;?dX@L;ea)3*Nd#e=sSp7?N+%MD>iDLVw2Af6B*?"
    "-BJH5{Rt<1;PTk~pZ#(F`WLgj<!J")), numpy.uint8)).reshape(128, 128).astype(bool)
LIMITS = {1.0: 2000, 2.0: 1000, 3.0: 450, 4.0: 12, 1e13: 60, 1e15: 0, 6e15: 30, 7e15: 60}
VISUAL = 1.0, 2.0, 3.0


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


def tubes(mesh):
    """The stems and boughs of a level: for each its points, from the foot to the tip, and how many sides it has."""
    found = []
    for face in filter(is_wood, mesh.faces):
        # the points of a tube follow each other, and its faces too, those around the tip last
        if not found or found[-1][2] and len(face.points) == 4 or min(face.points) > max(found[-1][0]):
            found.append([set(), 0, False])
        tube = found[-1]
        tube[0].update(face.points)
        tube[1] += len(face.points) == 3
        tube[2] = tube[2] or len(face.points) == 3
    return [([mesh.points[i] for i in sorted(points)], sides) for points, sides, _ in found]


def from_line(point, a, b):
    """How far a point is from the straight line between two others."""
    t = numpy.dot(point - a, b - a) / numpy.dot(b - a, b - a)
    return float(numpy.linalg.norm(point - a - min(1.0, max(0.0, t)) * (b - a)))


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
            self.assertEqual(len(cone_faces(lods[1.0].mesh)), 15 * shape.cones)
            with_cones = [SHEET["shoots"][k][0] for k in ("2", "3")]
            for resolution, some in ((2.0, True), (3.0, False)):
                mesh = lods[resolution].mesh
                self.assertEqual(cone_faces(mesh), [])
                shoots = [f for f in mesh.faces if f.texture.endswith("pinusmugo_ca.paa")]
                self.assertEqual(bool(shoots), some)
                for face in shoots:
                    self.assertIn(min(u for u, _ in face.uvs), with_cones)

    def test_every_card_has_a_back_with_the_same_normals(self):
        for _, lods in self.each():
            for resolution in VISUAL:
                mesh = lods[resolution].mesh
                found = collections.defaultdict(list)
                for face in mesh.faces:
                    if not is_wood(face) and len(face.points) == 4 and face not in cone_faces(mesh):
                        found[frozenset(face.points)].append(face)
                self.assertGreater(len(found), 50)
                for front, back in found.values():
                    self.assertEqual(dict(zip(front.points, front.normals)), dict(zip(back.points, back.normals)))
                    turn = front.points[::-1]
                    self.assertIn(back.points, [turn[k:] + turn[:k] for k in range(4)])

    def test_the_far_pictures_show_both_sides_and_stay_apart(self):
        for shape, lods in self.each():
            mesh = lods[4.0].mesh
            self.assertEqual(lods[4.0].selections["lod4"], (list(range(len(mesh.points))), list(range(len(mesh.faces)))))
            for front, back in zip(mesh.faces[::2], mesh.faces[1::2]):
                self.assertEqual(front.points, back.points[::-1])
                self.assertEqual(front.uvs, back.uvs[::-1])
                self.assertEqual(front.normals[0], tuple(-c for c in back.normals[0]))
            half = 0.5 * shape.width
            self.assertEqual(box(used(mesh))[:2], [(-half, half)] * 2)
            self.assertEqual(len(mesh.faces), 2 * len(far_cards(shape)))
        for i, a in enumerate(FAR_RECTS):
            for b in FAR_RECTS[i + 1:]:
                self.assertGreater(max(b[0] - a[2], a[0] - b[2], b[1] - a[3], a[1] - b[3]), 0.0)

    def test_the_far_level_does_not_shade_itself(self):
        """The lying picture, which fills the view from a slope, throws no straight shadow across the crown on the upright
        ones, wherever the sun stands: only the lowest sixth, stems and the edge of the crown, may lie below it. The sixth
        guards the present look, in which the picture lies where the crown begins; it is not a requirement."""
        for shape, lods in self.each():
            pictures = [[lods[4.0].mesh.points[i] for i in f.points] for f in lods[4.0].mesh.faces[::2]]
            upright = [c for c in pictures if tilt(c) > 80.0]
            lying = [c for c in pictures if tilt(c) <= 80.0]
            self.assertEqual((len(upright), len(lying)), (2, 1))
            for a, b, _, d in upright:
                for across_, up in ((u / 8.0, v / 12.0 + 1.0 / 6.0) for u in range(9) for v in range(11)):
                    place = tuple(p + across_ * (q - p) + up * (r - p) for p, q, r in zip(a, b, d))
                    for turn in range(0, 360, 30):
                        for high in (20, 45, 70):
                            flat = math.cos(math.radians(high))
                            sun = (flat * math.cos(math.radians(turn)), flat * math.sin(math.radians(turn)),
                                   math.sin(math.radians(high)))
                            self.assertFalse([c for c in lying if meets(c, place, sun)], (shape.name, place))

    def test_the_branchlets_stand_up_even_at_the_skirt(self):
        for shape, lods in self.each():
            for resolution in VISUAL:
                mesh = lods[resolution].mesh
                leans, turns = [], []
                for face in mesh.faces[::2]:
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

    def test_no_mat_sticks_out_between_the_tips(self):
        """The edge of a mat against the sky is a dark slanted line."""
        for shape, lods in self.each():
            for resolution in VISUAL:
                mesh = lods[resolution].mesh
                quads = [(f, [mesh.points[i] for i in f.points]) for f in mesh.faces[::2]]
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

    def test_the_low_branchlets_hang_on_stems_that_are_drawn(self):
        """Levels 0 and 1 have boughs from the stems to the low branchlets at the edge, which else stand there like
        seedlings. Level 2 has none: there one does not see their feet any more, and the triangles go into the branchlets."""
        for shape, lods in self.each():
            for resolution, has_boughs in ((1.0, True), (2.0, True), (3.0, False)):
                mesh = lods[resolution].mesh
                stems, others = [], []
                for points, sides in tubes(mesh):
                    rings = [numpy.mean(points[k:k + sides], axis=0) for k in range(0, len(points) - 1, sides)]
                    (stems if min(p[2] for p in points) < -0.2 else others).append([*rings, numpy.array(points[-1])])
                self.assertGreaterEqual(len(stems), 2)
                self.assertEqual(bool(others), has_boughs, (shape.name, resolution))
                for line in others:
                    away = min(from_line(line[0], a, b) for stem in stems for a, b in zip(stem, stem[1:]))
                    self.assertLess(away, 0.05, (shape.name, resolution, line[0]))
                if not has_boughs:
                    continue
                low = 0
                for face in mesh.faces[::2]:
                    if is_branch(face):
                        a, b, *_ = (mesh.points[i] for i in face.points)
                        foot = tuple(0.5 * (x + y) for x, y in zip(a, b))
                        if foot[2] < 0.15 and math.hypot(foot[0], foot[1]) > 0.3 * shape.width:
                            low += 1
                            away = min(math.dist(foot, line[-1]) for line in others)
                            self.assertLess(away, 0.06, (shape.name, resolution, foot))
                self.assertGreater(low, 5)

    def test_the_farther_levels_have_fewer_and_larger_branchlets(self):
        """Two thirds at 1.22 times the size and one third at 1.73 times, so that the bush does not change when the level
        does."""
        for shape, lods in self.each():
            areas = []
            for resolution in VISUAL:
                mesh = lods[resolution].mesh
                quads = [[mesh.points[i] for i in f.points] for f in mesh.faces[::2] if is_branch(f)]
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
            for k in range(0, len(faces), 15):
                points = {mesh.points[i] for f in faces[k:k + 15] for i in f.points}
                middles.append(tuple(sum(c) / len(points) for c in zip(*points)))
            near = [sum(math.dist(a, b) < 0.16 for b in middles) for a in middles]
            self.assertGreaterEqual(min(near), 2)
            self.assertLessEqual(max(near), 3)
            cards = [[mesh.points[i] for i in f.points] for f in mesh.faces[::2] if is_branch(f)]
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
