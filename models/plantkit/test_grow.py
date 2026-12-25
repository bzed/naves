# SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
# SPDX-License-Identifier: CC0-1.0
"""Tests of the stems, shoot cards and collision hulls of grow.py. The hull tests need scipy."""
import collections
import itertools
import math
import random
import unittest

from plantkit.grow import Shoot, Stem, Twig, branching, cards, cone, fit, hull, pictures, stem_hull, strip, tube

# A stem that lies, turns up and ends upright, as a mountain pine branch does.
STEM = Stem(line=[(0.0, 0.0, -0.3), (0.0, 0.0, 0.1), (0.5, 0.1, 0.2), (1.0, 0.3, 0.3), (1.2, 0.4, 0.8)],
            radii=[0.06, 0.05, 0.04, 0.03, 0.0])
SHEET = {0: (0.0, 0.0, 0.25, 0.5), 3: (0.5, 0.5, 0.75, 1.0)}
CENTRE = (0.0, 0.0, 0.5)
SHOOTS = [Shoot(at=(0.8, 0.0, 0.6), direction=(1.0, 0.0, 1.0), length=0.2, kind=0),
          Shoot(at=(-0.5, 0.7, 0.5), direction=(0.0, 0.0, 2.0), length=0.15, kind=3),
          Shoot(at=(0.0, -0.9, 0.4), direction=(0.0, -1.0, 0.0), length=0.25, kind=0)]


def sub(a, b):
    return tuple(x - y for x, y in zip(a, b))


def dot(a, b):
    return sum(x * y for x, y in zip(a, b))


def cross(a, b):
    return (a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0])


def corners(mesh, face):
    return [mesh.points[i] for i in face.points]


def mean(points):
    return tuple(sum(c) / len(points) for c in zip(*points))


def winding_normal(mesh, face):
    p = corners(mesh, face)
    return cross(sub(p[1], p[0]), sub(p[2], p[0]))


def nearest_on_line(line, p):
    def on_segment(a, b):
        d = sub(b, a)
        t = max(0.0, min(1.0, dot(sub(p, a), d) / dot(d, d)))
        return tuple(x + t * y for x, y in zip(a, d))
    return min((on_segment(a, b) for a, b in zip(line, line[1:])), key=lambda q: math.dist(p, q))


class Tube(unittest.TestCase):
    def test_a_tube_faces_outward(self):
        mesh = tube(STEM, sides=5, uv_m=0.25)
        for face in mesh.faces:
            middle = mean(corners(mesh, face))
            out = sub(middle, nearest_on_line(STEM.line, middle))
            self.assertGreater(dot(winding_normal(mesh, face), out), 0.0)
            for normal, point in zip(face.normals, corners(mesh, face)):
                self.assertAlmostEqual(math.hypot(*normal), 1.0)
                self.assertGreaterEqual(dot(normal, sub(point, nearest_on_line(STEM.line, point))), -1e-9)

    def test_a_tube_is_open_below_and_closed_at_the_tip(self):
        mesh = tube(STEM, sides=5, uv_m=0.25)
        edges = collections.Counter(frozenset(e) for f in mesh.faces
                                    for e in zip(f.points, f.points[1:] + f.points[:1]))
        open_points = set().union(*(e for e, n in edges.items() if n == 1))
        self.assertEqual(len(open_points), 5)
        for i in open_points:
            self.assertAlmostEqual(math.dist(mesh.points[i], STEM.line[0]), STEM.radii[0])
        self.assertIn(STEM.line[-1], mesh.points)
        self.assertEqual(sorted(len(f.points) for f in mesh.faces), [3] * 5 + [4] * 15)

    def test_a_tube_stays_round_through_two_right_angle_bends(self):
        # a U in the plane of the first ring's start: the side carried on from ring to ring ends up along the stem
        line = [(0.0, 0.0, 0.0), (0.0, 0.0, 1.0), (0.0, 1.0, 1.0), (0.0, 1.0, 0.0)]
        sides, radius = 6, 0.1
        mesh = tube(Stem(line=line, radii=[radius] * 4), sides=sides, uv_m=0.25)
        for i, centre in enumerate(line[:-1]):
            ring = mesh.points[i * sides:(i + 1) * sides]
            for a, b in zip(ring, ring[1:] + ring[:1]):
                self.assertAlmostEqual(math.dist(a, centre), radius)
                self.assertAlmostEqual(math.dist(a, b), 2.0 * radius * math.sin(math.pi / sides))

    def test_too_few_sides_or_no_bark_length_is_an_error(self):
        for sides, uv_m in ((2, 0.25), (5, 0.0), (5, -1.0), (5, math.nan)):
            with self.subTest(sides=sides, uv_m=uv_m), self.assertRaises(ValueError):
                tube(STEM, sides=sides, uv_m=uv_m)

    def test_the_bark_runs_up_the_stem_in_metres(self):
        stem = Stem(line=[(0.0, 0.0, 0.0), (0.0, 0.0, 0.5), (0.0, 0.0, 1.0)], radii=[0.1, 0.1, 0.0])
        mesh = tube(stem, sides=4, uv_m=0.25)
        seen = {(round(mesh.points[i][2], 6), round(uv[1], 6)) for f in mesh.faces for i, uv in zip(f.points, f.uvs)}
        self.assertEqual(seen, {(0.0, 0.0), (0.5, 2.0), (1.0, 4.0)})
        # 0.63 m around at a tile of 0.25 m: the picture goes around a whole number of times, so the seam closes
        self.assertEqual(max(uv[0] for f in mesh.faces for uv in f.uvs), 3.0)


class Cards(unittest.TestCase):
    def test_a_card_normal_points_away_from_the_crown_centre(self):
        mesh = cards(SHOOTS, CENTRE, SHEET, width=0.1, both_sides=False)
        for face in mesh.faces:
            for normal, point in zip(face.normals, corners(mesh, face)):
                self.assertAlmostEqual(math.hypot(*normal), 1.0)
                self.assertGreater(dot(normal, sub(point, CENTRE)), 0.0)

    def test_a_share_of_the_cards_own_direction_is_mixed_into_its_normals(self):
        outward = cards(SHOOTS, CENTRE, SHEET, width=0.1, both_sides=True)
        own = cards(SHOOTS, CENTRE, SHEET, width=0.1, both_sides=True, own_share=1.0)
        mixed = cards(SHOOTS, CENTRE, SHEET, width=0.1, both_sides=True, own_share=0.25)
        self.assertEqual(mixed.points, outward.points)
        for i, (a, b, both) in enumerate(zip(outward.faces, own.faces, mixed.faces)):
            # the back has the normals of its front, not its own
            front = winding_normal(own, own.faces[i - i % 2])
            unit = tuple(c / math.hypot(*front) for c in front)
            for n, m, k in zip(a.normals, b.normals, both.normals):
                self.assertAlmostEqual(math.dist(m, unit), 0.0)
                expected = tuple(0.75 * x + 0.25 * y for x, y in zip(n, m))
                self.assertAlmostEqual(math.dist(k, tuple(c / math.hypot(*expected) for c in expected)), 0.0)
        with self.assertRaises(ValueError):
            cards(SHOOTS, CENTRE, SHEET, width=0.1, both_sides=True, own_share=1.1)

    def test_a_shoot_that_is_not_crossed_is_its_card_with_the_level_edges(self):
        crossed = cards(SHOOTS, CENTRE, SHEET, width=0.1, both_sides=True)
        single = cards(SHOOTS, CENTRE, SHEET, width=0.1, both_sides=True, crossed=False)
        self.assertEqual(len(single.faces), 2 * len(SHOOTS))
        for i, face in enumerate(single.faces):
            of_cross = crossed.faces[i // 2 * 4 + i % 2]
            self.assertEqual(corners(single, face), corners(crossed, of_cross))
            self.assertEqual((face.normals, face.uvs), (of_cross.normals, of_cross.uvs))

    def test_a_turned_shoot_has_its_cards_turned_around_its_axis(self):
        still = cards(SHOOTS[:1], CENTRE, SHEET, width=0.1, both_sides=False)
        for turn, cosine in ((0.6, math.cos(0.6)), (0.5 * math.pi, 0.0)):
            turned = cards([SHOOTS[0]._replace(turn=turn)], CENTRE, SHEET, width=0.1, both_sides=False)
            for before, after in zip(still.faces, turned.faces):
                p, q = corners(still, before), corners(turned, after)
                self.assertAlmostEqual(math.dist(mean(p[:2]), mean(q[:2])), 0.0)
                self.assertAlmostEqual(math.dist(mean(p[2:]), mean(q[2:])), 0.0)
                self.assertAlmostEqual(abs(dot(sub(p[1], p[0]), sub(q[1], q[0]))) / 0.01, cosine)

    def test_a_card_is_wound_as_its_normals_point(self):
        # shoots that grow away from the centre: it lies almost in the plane of both cards
        rng = random.Random(1)
        shoots = []
        for _ in range(300):
            way = tuple(rng.uniform(-1.0, 1.0) for _ in range(3))
            bent = tuple(w + rng.uniform(-0.2, 0.2) for w in way)
            shoots.append(Shoot(tuple(c + 0.5 * w for c, w in zip(CENTRE, way)), bent, 0.3, 0))
        mesh = cards(shoots, CENTRE, {0: (0.0, 0.0, 1.0, 1.0)}, width=0.2, both_sides=False)
        against = [f for f in mesh.faces
                   if dot(winding_normal(mesh, f), tuple(map(sum, zip(*f.normals)))) < -1e-9]
        self.assertEqual(len(against), 0)

    def test_rounding_does_not_choose_the_front_of_a_card(self):
        # the centre lies in the plane of the second card, so that no side of it looks away from the centre
        meshes = [cards([Shoot((0.5, side, 0.5), (1.0, 0.0, 1.0), 0.3, 0)], (0.0, 0.0, 0.0), {0: (0.0, 0.0, 1.0, 1.0)},
                        width=0.2, both_sides=False) for side in (-1e-15, 0.0, 1e-15)]
        for mesh in meshes:
            self.assertGreater(dot(winding_normal(mesh, mesh.faces[1]), winding_normal(meshes[1], meshes[1].faces[1])), 0.0)

    def test_a_shoot_is_two_crossed_cards_with_its_picture_upright(self):
        shoot = SHOOTS[1]
        mesh = cards([shoot], CENTRE, SHEET, width=0.1, both_sides=False)
        self.assertEqual(len(mesh.faces), 2)
        a, b = (winding_normal(mesh, f) for f in mesh.faces)
        self.assertAlmostEqual(dot(a, b), 0.0)
        for face in mesh.faces:
            self.assertEqual(face.uvs, ((0.5, 0.5), (0.75, 0.5), (0.75, 1.0), (0.5, 1.0)))
            p = corners(mesh, face)
            self.assertAlmostEqual(math.dist(mean(p[:2]), shoot.at), 0.0)
            self.assertAlmostEqual(math.dist(mean(p[2:]), (-0.5, 0.7, 0.65)), 0.0)
            self.assertAlmostEqual(math.dist(p[0], p[1]), 0.1)

    def test_both_sides_doubles_the_faces_and_turns_their_order(self):
        single = cards(SHOOTS, CENTRE, SHEET, width=0.1, both_sides=False)
        double = cards(SHOOTS, CENTRE, SHEET, width=0.1, both_sides=True)
        self.assertEqual(len(double.faces), 2 * len(single.faces))
        self.assertEqual(double.points, single.points)
        for front, back in zip(double.faces[::2], double.faces[1::2]):
            self.assertIn(front, single.faces)
            self.assertEqual(back.points, front.points[::-1])
            self.assertEqual(back.uvs, front.uvs[::-1])
            self.assertEqual(back.normals, front.normals[::-1])


def box_points(size):
    return [tuple(float(c * s) for c, s in zip(corner, size)) for corner in itertools.product((0, 1), repeat=3)]


class Hull(unittest.TestCase):
    def assert_closed_and_convex(self, mesh):
        directed = collections.Counter(e for f in mesh.faces for e in zip(f.points, f.points[1:] + f.points[:1]))
        for (a, b), n in directed.items():
            self.assertEqual((n, directed[(b, a)]), (1, 1))
        for face in mesh.faces:
            self.assertEqual(len(face.points), 3)
            normal = winding_normal(mesh, face)
            unit = tuple(c / math.hypot(*normal) for c in normal)
            for point in mesh.points:
                self.assertLessEqual(dot(unit, sub(point, mesh.points[face.points[0]])), 1e-6)
            for n in face.normals:
                self.assertAlmostEqual(math.dist(n, unit), 0.0)

    def test_a_hull_is_closed_and_convex(self):
        ball = [(math.cos(a) * math.sin(b), math.sin(a) * math.sin(b), 0.5 * math.cos(b))
                for a, b in itertools.product([i * 0.9 for i in range(7)], [0.3, 1.2, 2.1, 2.9])]
        mesh = hull(ball + [(0.0, 0.0, 0.0)], "component01", "coniferfoliage.rvmat")
        self.assert_closed_and_convex(mesh)
        self.assertNotIn((0.0, 0.0, 0.0), mesh.points)
        self.assertEqual({(f.part, f.material, f.texture) for f in mesh.faces},
                         {("component01", "coniferfoliage.rvmat", "")})

    def test_a_hull_has_no_needle(self):
        points = box_points((1.0, 2.0, 3.0))
        mesh = hull(points + [(0.3, -1e-7, 3.0), (0.0005, 0.0, 0.0)], "component02", "wood.rvmat")
        self.assert_closed_and_convex(mesh)
        self.assertEqual(sorted(mesh.points), sorted(points))
        self.assertEqual(len(mesh.faces), 12)

    def test_a_coordinate_that_is_not_finite_is_an_error(self):
        for bad in (math.nan, math.inf, -math.inf):
            with self.subTest(bad=bad), self.assertRaisesRegex(ValueError, "not finite"):
                hull(box_points((1.0, 1.0, 1.0)) + [(bad, 5.0, 5.0)], "component01", "wood.rvmat")

    def test_points_without_a_volume_are_an_error(self):
        with self.assertRaises(ValueError):
            hull([(0.0, 0.0, 0.0), (1.0, 0.0, 0.0), (0.0, 1.0, 0.0), (1.0, 1.0, 0.0)], "component01", "wood.rvmat")


class Branching(unittest.TestCase):
    STEM = Stem([(0.0, 0.0, -0.3), (0.0, 0.0, 0.0), (0.0, 0.0, 1.0), (0.0, 0.0, 1.5)], [0.04, 0.04, 0.03, 0.02])
    ENDS = [((0.5 + 0.1 * k, 0.05 * k, 0.9 + 0.1 * (k % 3)), (0.0, 0.0, 1.0), 0.005) for k in range(6)]

    def test_each_end_gets_a_twig_that_begins_on_other_wood(self):
        twigs = branching([self.STEM], self.ENDS, bend=9.0)
        self.assertEqual(sorted(twig.line[-1] for twig in twigs), sorted(end for end, *_ in self.ENDS))
        lines = [self.STEM.line, *(twig.line for twig in twigs)]
        for number, twig in enumerate(twigs):
            start = twig.line[0]
            # it lies on the straight line between two points of an earlier piece
            gaps = [math.dist(a, start) + math.dist(start, b) - math.dist(a, b)
                    for line in lines[:number + 1] for a, b in zip(line, line[1:])]
            self.assertLess(min(gaps), 1e-9)
            self.assertGreaterEqual(start[2], 0.0)

    def test_limbs_fork_and_are_thicker_the_more_they_carry(self):
        twigs = branching([self.STEM], self.ENDS, bend=9.0)
        on_the_stem = [twig for twig in twigs if twig.line[0][:2] == (0.0, 0.0)]
        self.assertLess(len(on_the_stem), len(twigs))
        self.assertEqual(sum(twig.carries for twig in on_the_stem), len(self.ENDS))
        for twig in twigs:
            self.assertLessEqual(twig.radii[0], 0.005 * twig.carries ** 0.45 + 1e-12)
            self.assertGreaterEqual(twig.radii[0], twig.radii[-1])
        self.assertGreater(max(twig.radii[0] for twig in twigs), 0.008)

    def test_a_twig_ends_as_thick_as_its_shoot_and_begins_no_thicker_than_the_wood_that_it_leaves(self):
        ends = [(at, way, 0.004 + 0.001 * k) for k, (at, way, _) in enumerate(self.ENDS)]
        for stem in (self.STEM, self.STEM._replace(radii=[0.008, 0.008, 0.007, 0.002])):
            twigs = branching([stem], ends, bend=0.3)
            thick = {at: radius for at, _, radius in ends}
            wood = [(stem.line, stem.radii)]
            for twig in twigs:
                self.assertAlmostEqual(twig.radii[-1], thick[twig.line[-1]])
                start = twig.line[0]
                there = [ra + (rb - ra) * math.dist(a, start) / math.dist(a, b) for line, radii in wood
                         for a, b, ra, rb in zip(line, line[1:], radii, radii[1:])
                         if math.dist(a, start) + math.dist(start, b) - math.dist(a, b) < 1e-9]
                self.assertLessEqual(twig.radii[0], max(there) + 1e-9)
                wood.append((twig.line, twig.radii))

    def test_long_twigs_are_bent_and_low_places_left_out(self):
        (twig,) = branching([self.STEM], [((1.0, 0.0, 0.3), (0.0, 0.0, 1.0), 0.005)], bend=0.5, lowest=0.2)
        self.assertEqual(len(twig.line), 3)
        self.assertGreaterEqual(twig.line[0][2], 0.2)

    def test_a_strip_faces_outward_and_is_as_wide_as_a_twig(self):
        twig = Twig([(0.5, 0.0, 0.5), (0.8, 0.0, 0.8), (1.0, 0.0, 1.2)], [0.01, 0.008, 0.005], 1)
        for faces, wide in ((1, 0.02), (2, 0.02 * math.sin(math.radians(60.0))), (3, 0.02 * math.sin(math.radians(60.0)))):
            mesh = strip(twig, faces, 0.25)
            self.assertEqual(sum(len(f.points) - 2 for f in mesh.faces), 4 * faces)
            ring = mesh.points[:faces + 1]
            self.assertAlmostEqual(max(math.dist(a, b) for a in ring for b in ring), wide)
            for face in mesh.faces:
                a, b, _, d = (mesh.points[i] for i in face.points)
                u, v = ([q - p for p, q in zip(a, other)] for other in (b, d))
                normal = u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]
                for corner in face.normals:
                    self.assertGreaterEqual(sum(n * c for n, c in zip(normal, corner)), -1e-9)
        with self.assertRaises(ValueError):
            strip(twig, 4, 0.25)


class OtherShapes(unittest.TestCase):
    def test_a_cone_grows_along_its_way_and_faces_outward(self):
        mesh = cone((1.0, 2.0, 3.0), (0.0, 0.0, 1.0), (0.2, 0.1, 0.4, 0.9), 0.05)
        self.assertEqual(sum(len(f.points) - 2 for f in mesh.faces), 15)  # open at its foot
        self.assertAlmostEqual(min(p[2] for p in mesh.points), 3.005)
        self.assertAlmostEqual(max(p[2] for p in mesh.points), 3.05)
        for face in mesh.faces:
            a, b, c = (mesh.points[i] for i in face.points[:3])
            u, v = ([q - p for p, q in zip(a, other)] for other in (b, c))
            normal = u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]
            outward = [p - q for p, q in zip([sum(c) / 3.0 for c in zip(a, b, c)], (1.0, 2.0, 3.025))]
            self.assertGreater(sum(n * o for n, o in zip(normal, outward)), 0.0)
            for u_, v_ in face.uvs:
                self.assertTrue(0.2 <= u_ <= 0.4 and 0.1 <= v_ <= 0.9)

    def test_a_fitted_bush_has_the_wanted_box_and_keeps_its_foot(self):
        crown = cards([Shoot((0.1, 0.05, 0.0), (0.0, 0.0, 1.0), 1.0, 0)], CENTRE, SHEET, width=2.6, both_sides=False)
        fitted = fit(crown, 3.0, 2.0)
        low, high = ([f(c) for c in zip(*(fitted.crown(p) for p in crown.points))] for f in (min, max))
        for value, wanted in zip(low + high, (-1.5, -1.5, 0.0, 1.5, 1.5, 2.0)):
            self.assertAlmostEqual(value, wanted)
        self.assertEqual(fitted.stem((0.0, 0.0, -0.3)), (0.0, 0.0, -0.3))
        far = fitted.stem((0.9, 0.2, 0.5))
        self.assertEqual(far[2], 0.5)  # its height stays
        for value, wanted in zip(far[:2], fitted.crown((0.9, 0.2, 0.5))):
            self.assertAlmostEqual(value, wanted)

    def test_a_picture_is_seen_from_both_sides(self):
        quad = ((0.0, 0.0, 0.0), (1.0, 0.0, 0.0), (1.0, 0.0, 2.0), (0.0, 0.0, 2.0))
        mesh = pictures([quad, quad], [(0.0, 0.0, 0.5, 1.0), (0.5, 0.0, 1.0, 1.0)])
        self.assertEqual(len(mesh.points), 8)
        front, back = mesh.faces[2:]
        self.assertEqual((front.points, back.points), ((4, 5, 6, 7), (7, 6, 5, 4)))
        self.assertEqual((front.normals[0], back.normals[0]), ((0.0, -1.0, 0.0), (0.0, 1.0, 0.0)))
        self.assertEqual(dict(zip(front.points, front.uvs)), dict(zip(back.points, back.uvs)))
        self.assertEqual(front.uvs[0], (0.5, 0.0))

    def test_a_stem_box_goes_around_its_line(self):
        mesh = stem_hull((0.0, 0.0, 0.0), (0.0, 1.0, 1.0), 0.05, "component02", "wood")
        self.assertEqual(sum(len(f.points) - 2 for f in mesh.faces), 12)
        self.assertEqual({(f.part, f.material) for f in mesh.faces}, {("component02", "wood")})
        for axis, (low, high) in enumerate(zip(*[[f(c) for c in zip(*mesh.points)] for f in (min, max)])):
            self.assertAlmostEqual(high - low, (0.1, 1.0 + 0.1 * math.sqrt(0.5), 1.0 + 0.1 * math.sqrt(0.5))[axis])


if __name__ == "__main__":
    unittest.main()
