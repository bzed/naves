# SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
# SPDX-License-Identifier: CC0-1.0
"""The levels of the two Pinus mugo bushes, with a made-up sheet. No Blender."""
import collections
import json
import math
import unittest

from pinus_mugo.bush import FAR_RECTS, FULL, SHAPES, far_cards, levels, stem_lines
from plantkit.mlod import to_json, triangles

# shoots about 25 cm x 9 cm, branchlets about 47 cm x 38 cm
SHEET = {
    "shoot_sheet_m": 0.5,
    "shoots": {str(k): [0.2 * (k % 3), 0.5 * (k // 3), 0.2 * (k % 3) + 0.18, 0.5 * (k // 3) + 0.48] for k in range(6)},
    "cones": {"violet": [0.7, 0.02, 0.95, 0.40], "brown": [0.7, 0.5, 0.95, 0.8]},
    "branch_sheet_m": 1.0,
    "branches": {"0": [0.05, 0.01, 0.43, 0.48], "1": [0.55, 0.01, 0.93, 0.48], "2": [0.05, 0.52, 0.43, 0.90],
                 "mat": [0.52, 0.52, 0.98, 0.98]},
}
LIMITS = {1.0: 2000, 2.0: 1000, 3.0: 450, 4.0: 12, 1e13: 60, 1e15: 0, 6e15: 30, 7e15: 60}
VISUAL = 1.0, 2.0, 3.0


def used(mesh, keep=lambda face: True):
    """The points of the faces that `keep` picks."""
    return [mesh.points[i] for face in mesh.faces if keep(face) for i in face.points]


def is_wood(face):
    return "bark" in face.texture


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
            self.assertEqual(triangles(lods[4.0].mesh), 12)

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
            for resolution, count in ((2.0, 4 * shape.cones), (3.0, 0)):
                mesh = lods[resolution].mesh
                self.assertEqual(cone_faces(mesh), [])
                shoots = [f for f in mesh.faces if f.texture.endswith("pinusmugo_ca.paa")]
                self.assertEqual(len(shoots), count)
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
            self.assertEqual(lods[4.0].selections["lod4"], (list(range(12)), list(range(6))))
            for front, back in zip(mesh.faces[::2], mesh.faces[1::2]):
                self.assertEqual(front.points, back.points[::-1])
                self.assertEqual(front.uvs, back.uvs[::-1])
                self.assertEqual(front.normals[0], tuple(-c for c in back.normals[0]))
            half = 0.5 * shape.width
            self.assertEqual(box(used(mesh))[:2], [(-half, half)] * 2)
            self.assertEqual(len(far_cards(shape)), 3)
        for i, a in enumerate(FAR_RECTS):
            for b in FAR_RECTS[i + 1:]:
                self.assertGreater(max(b[0] - a[2], a[0] - b[2], b[1] - a[3], a[1] - b[3]), 0.0)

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
