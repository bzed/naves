# SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
# SPDX-License-Identifier: CC0-1.0
"""Tests of the JSON that mlod.py writes for `dayzmake model import`."""
import json
import math
import os
import pathlib
import subprocess
import sys
import unittest

from plantkit.grow import hull
from plantkit.mlod import Face, Lod, Mesh, dressed, join, to_json, triangles

UP = (0.0, 0.0, 1.0)


def face(points, uvs=None, part=None, normals=None):
    n = len(points)
    return Face(points=tuple(points), normals=normals or (UP,) * n, uvs=uvs or ((0.0, 0.0),) * n,
                texture="t.paa", material="m.rvmat", part=part)


def one_triangle(uvs=None):
    return Mesh(points=[(0.0, 0.0, 0.0), (1.0, 0.0, 0.0), (0.0, 1.0, 0.0)], faces=[face((0, 1, 2), uvs)])


def two_triangles(part=None):
    """Two triangles along the diagonal of a square, each with its own copy of the two shared points."""
    return Mesh(points=[(0.0, 0.0, 0.0), (1.0, 0.0, 0.0), (1.0, 1.0, 0.0),
                        (0.0, 0.0, 0.0), (1.0, 1.0, 0.000001), (0.0, 1.0, 0.0)],
                faces=[face((0, 1, 2)), face((3, 4, 5), part=part)])


def box(x):
    return [(x + i, j, k) for i in (0.0, 1.0) for j in (0.0, 1.0) for k in (0.0, 1.0)]


def joined(a, b):
    """One mesh of two: the faces of `b` point behind the points of `a`."""
    for f in b.faces:
        f.points = tuple(i + len(a.points) for i in f.points)
    return Mesh(a.points + b.points, a.faces + b.faces)


# Run in a process of its own: a model with everything that could follow the order of a set or the locale.
CHILD = """
import locale
try:
    locale.setlocale(locale.LC_ALL, "")
except locale.Error:
    pass  # not installed here: the run still differs in its hash seed
from plantkit.mlod import Face, Lod, Mesh, to_json
def face(points, part):
    return Face(points, ((0.0, 0.0, 1.0),) * 3, ((0.25, 0.5),) * 3, "t.paa", "m.rvmat", part)
mesh = Mesh([(0.0, 0.0, 0.0), (1.5, 0.0, 0.0), (0.0, 1.5, 0.0)],
            [face((0, 1, 2), name) for name in ("component02", "component01", None, "component03")])
names = ("map", "class", "style", "dammage")
print(to_json([Lod(1e13, mesh, {n: "x" for n in names}, {n: ([0, 2], [1]) for n in names})]), end="")
"""


def tags(lod, kind):
    return [t[kind] for t in lod["tags"] if kind in t]


def export(*lods):
    return json.loads(to_json(list(lods)))


class Json(unittest.TestCase):
    def test_the_json_has_the_shape_of_the_spec(self):
        data = export(Lod(1.0, one_triangle(), properties={"autocenter": "0"}))
        self.assertEqual(set(data), {"format", "format_version", "version", "lods"})
        self.assertEqual((data["format"], data["format_version"], data["version"]), ("dayzmake-mlod", 1, 257))
        (lod,) = data["lods"]
        self.assertEqual(set(lod), {"resolution", "name", "version", "flags", "points", "normals", "faces", "tags"})
        self.assertEqual((lod["resolution"], lod["name"], lod["version"], lod["flags"]),
                         (1.0, "Resolution 1", [28, 256], 0))
        self.assertEqual(lod["points"], [[0.0, 0.0, 0.0, 0], [1.0, 0.0, 0.0, 0], [0.0, 1.0, 0.0, 0]])
        self.assertEqual(lod["normals"], [[0.0, 0.0, 1.0]])
        self.assertEqual(lod["faces"], [{"corners": [[0, 0, 0.0, 1.0], [1, 0, 0.0, 1.0], [2, 0, 0.0, 1.0]],
                                         "flags": 0, "texture": "t.paa", "material": "m.rvmat", "spare": None}])
        self.assertEqual(lod["tags"], [{"property": ["autocenter", "0"]},
                                       {"uv_set": {"id": 0, "uvs": [[0.0, 1.0]] * 3}}])

    def test_the_special_lods_have_their_names(self):
        data = export(*(Lod(r, one_triangle()) for r in (2.0, 1e13, 1e15, 6e15, 7e15)))
        self.assertEqual([lod["name"] for lod in data["lods"]],
                         ["Resolution 2", "Geometry", "Memory", "View Geometry", "Fire Geometry"])

    def test_v_is_flipped(self):
        lod = export(Lod(1.0, one_triangle(((0.25, 0.0), (0.5, 0.75), (1.0, 1.0)))))["lods"][0]
        flipped = [[0.25, 1.0], [0.5, 0.25], [1.0, 0.0]]
        self.assertEqual([c[2:] for c in lod["faces"][0]["corners"]], flipped)
        self.assertEqual(tags(lod, "uv_set")[0]["uvs"], flipped)

    def test_equal_points_are_merged(self):
        lod = export(Lod(1.0, two_triangles()))["lods"][0]
        self.assertEqual(len(lod["points"]), 4)
        self.assertEqual([[c[0] for c in f["corners"]] for f in lod["faces"]], [[0, 1, 2], [0, 2, 3]])

    def test_equal_normals_are_merged_and_have_length_one(self):
        mesh = one_triangle()
        mesh.faces[0].normals = ((1.0, 1.0, 0.0), (1.00001, 1.0, -0.0), (0.0, 0.0, 2.0))
        lod = export(Lod(1.0, mesh))["lods"][0]
        self.assertEqual([c[1] for c in lod["faces"][0]["corners"]], [0, 0, 1])
        self.assertEqual(len(lod["normals"]), 2)
        for n in lod["normals"]:
            self.assertAlmostEqual(math.hypot(*n), 1.0)

    def test_a_part_becomes_a_selection_of_points_and_faces(self):
        lod = export(Lod(1e13, two_triangles(part="component01")))["lods"][0]
        # the face without a part keeps its own two points of the shared edge
        self.assertEqual(len(lod["points"]), 6)
        self.assertEqual(tags(lod, "selection"), [{"name": "component01", "points": [[3, 1], [4, 1], [5, 1]],
                                                   "faces": [[1, 1]]}])

    def test_a_selection_follows_its_points_when_they_are_merged(self):
        lod = export(Lod(1.0, two_triangles(), selections={"lod4": ([3, 4, 5], [1])}))["lods"][0]
        self.assertEqual(tags(lod, "selection"), [{"name": "lod4", "points": [[0, 1], [2, 1], [3, 1]],
                                                   "faces": [[1, 1]]}])

    def test_a_memory_lod_has_points_and_no_faces(self):
        mesh = Mesh(points=[(0.0, 0.0, 1.5)], faces=[])
        lod = export(Lod(1e15, mesh, selections={"ce_center": ([0], [])}))["lods"][0]
        self.assertEqual(lod["points"], [[0.0, 0.0, 1.5, 0]])
        self.assertEqual(tags(lod, "selection"), [{"name": "ce_center", "points": [[0, 1]], "faces": []}])

    def test_the_same_input_gives_the_same_text(self):
        def lod(order):
            return Lod(1e13, two_triangles(part="component01"),
                       properties={k: "x" for k in order}, selections={k: ([0], [0]) for k in order})
        self.assertEqual(to_json([lod(("map", "class", "style"))]), to_json([lod(("style", "class", "map"))]))

    def test_another_process_and_locale_give_the_same_text(self):
        models = str(pathlib.Path(__file__).resolve().parent.parent)
        texts = set()
        for seed, name in (("1", "C"), ("2", "de_DE.UTF-8"), ("3", "C.UTF-8"), ("4", "C")):
            env = {**os.environ, "PYTHONPATH": models, "PYTHONHASHSEED": seed, "LC_ALL": name,
                   "PYTHONDONTWRITEBYTECODE": "1"}
            run = subprocess.run([sys.executable, "-c", CHILD], env=env, capture_output=True, text=True, check=True,
                                 timeout=60)
            texts.add(run.stdout)
        self.assertEqual(len(texts), 1)
        self.assertIn("component03", texts.pop())

    def test_two_touching_parts_share_no_point(self):
        mesh = joined(hull(box(0.0), "component01", "wood.rvmat"), hull(box(1.0), "component02", "wood.rvmat"))
        lod = export(Lod(1e13, mesh))["lods"][0]
        self.assertEqual(len(lod["points"]), 16)
        first, second = ({i for i, _ in s["points"]} for s in tags(lod, "selection"))
        self.assertEqual((len(first), len(second), first & second), (8, 8, set()))

    def test_a_selected_point_of_two_parts_is_selected_in_both(self):
        mesh = two_triangles(part="component02")
        mesh.faces[0].part = "component01"
        mesh.faces[1].points = (0, 4, 5)
        lod = export(Lod(1e13, mesh, selections={"seam": ([0], [])}))["lods"][0]
        seam = tags(lod, "selection")[-1]
        self.assertEqual(seam["name"], "seam")
        self.assertEqual([lod["points"][i][:3] for i, _ in seam["points"]], [[0.0, 0.0, 0.0]] * 2)

    def test_a_selection_outside_the_mesh_is_an_error(self):
        for selected in (([-1], []), ([3], []), ([], [-1]), ([], [1])):
            with self.subTest(selected=selected), self.assertRaises(ValueError):
                to_json([Lod(1.0, one_triangle(), selections={"lod4": selected})])

    def test_uvs_are_rounded(self):
        lod = export(Lod(1.0, one_triangle(((0.1234564, 0.9), (1.0 / 3.0, 0.0), (-0.0000001, 1.0)))))["lods"][0]
        self.assertEqual([c[2:] for c in lod["faces"][0]["corners"]],
                         [[0.123456, 0.1], [0.333333, 1.0], [0.0, 0.0]])
        self.assertNotIn("-0.0,", to_json([Lod(1.0, one_triangle(((-0.0000001, 1.0),) * 3))]))

    def test_a_quad_counts_as_two_triangles(self):
        mesh = Mesh(points=[(0.0, 0.0, 0.0), (1.0, 0.0, 0.0), (1.0, 1.0, 0.0), (0.0, 1.0, 0.0)],
                    faces=[face((0, 1, 2, 3)), face((0, 1, 2))])
        self.assertEqual(triangles(mesh), 3)

    def test_a_value_that_is_not_finite_is_an_error(self):
        bad_point = one_triangle()
        bad_point.points[1] = (math.nan, 0.0, 0.0)
        bad_normal = one_triangle()
        bad_normal.faces[0].normals = (UP, UP, (0.0, math.inf, 0.0))
        for mesh in (bad_point, bad_normal, one_triangle(((0.0, 0.0), (0.0, math.nan), (0.0, 0.0)))):
            with self.subTest(mesh=mesh), self.assertRaises(ValueError):
                to_json([Lod(1.0, mesh)])

    def test_a_face_that_cannot_be_written_is_an_error(self):
        short = one_triangle()
        short.faces[0].normals = (UP, UP)
        flat = one_triangle()
        flat.points[1] = (0.000001, 0.0, 0.0)
        no_normal = one_triangle()
        no_normal.faces[0].normals = (UP, UP, (0.0, 0.0, 0.0))
        for mesh in (short, flat, no_normal):
            with self.subTest(mesh=mesh), self.assertRaises(ValueError):
                to_json([Lod(1.0, mesh)])


class Meshes(unittest.TestCase):
    def test_joined_meshes_keep_their_points_and_a_dressed_one_its_shape(self):
        one = Mesh([(0.0, 0.0, 0.0), (1.0, 0.0, 0.0), (0.0, 1.0, 0.0)],
                   [Face((0, 1, 2), ((0.0, 0.0, 1.0),) * 3, ((0.0, 0.0),) * 3, "", "")])
        both = join(one, Mesh([], []), dressed(one, "a.paa", "b.rvmat"))
        self.assertEqual(both.points, one.points * 2)
        self.assertEqual([f.points for f in both.faces], [(0, 1, 2), (3, 4, 5)])
        self.assertEqual([(f.texture, f.material) for f in both.faces], [("", ""), ("a.paa", "b.rvmat")])
        self.assertEqual(one.faces[0].texture, "")


if __name__ == "__main__":
    unittest.main()
