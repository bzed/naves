# SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
# SPDX-License-Identifier: CC0-1.0
"""Tests of the JSON that mlod.py writes for `dayzmake model import`."""
import json
import math
import unittest

from plantkit.mlod import Face, Lod, Mesh, to_json, triangles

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
        self.assertEqual(tags(lod, "selection"), [{"name": "component01", "points": [[0, 1], [2, 1], [3, 1]],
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


if __name__ == "__main__":
    unittest.main()
