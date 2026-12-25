# SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
# SPDX-License-Identifier: CC0-1.0
"""The levels of the two Pinus mugo bushes, with a made-up sheet. No Blender."""
import collections
import json
import math
import unittest

from pinus_mugo.bush import FAR_RECTS, FULL, SHAPES, far_cards, levels, stem_lines
from plantkit.mlod import to_json, triangles

# shoots about 25 cm x 9 cm, branchlets about 40 cm x 32 cm
SHEET = {
    "shoot_sheet_m": 0.5,
    "shoots": {str(k): [0.2 * (k % 3), 0.5 * (k // 3), 0.2 * (k % 3) + 0.18, 0.5 * (k // 3) + 0.48] for k in range(6)},
    "cones": {"violet": [0.7, 0.02, 0.95, 0.40], "brown": [0.7, 0.5, 0.95, 0.8]},
    "branch_sheet_m": 1.2,
    "branches": {**{str(k): [0.01 + 0.33 * (k % 3), 0.01 + 0.34 * (k // 3), 0.29 + 0.33 * (k % 3), 0.33 + 0.34 * (k // 3)]
                    for k in range(7)}, "thicket": [0.34, 0.69, 0.62, 0.97], "mat": [0.67, 0.69, 0.95, 0.97]},
}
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
        ones, wherever the sun stands: only the lowest sixth, stems and the edge of the crown, may lie below it."""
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
                            self.assertLess(math.dist(corners[0], corners[1]), 0.25 * shape.width)
                            self.assertLess(max(c[2] for c in corners), 0.93 * shape.height)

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
