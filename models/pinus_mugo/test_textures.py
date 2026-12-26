# SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
# SPDX-License-Identifier: CC0-1.0
"""The checks of `textures.py --check` on made-up pictures. No Blender."""
import json
import tempfile
import unittest
import warnings
from pathlib import Path

import numpy as np
from PIL import Image

from pinus_mugo import textures


def stripes(on, period, size=320):
    """Upright stripes, `on` of every `period` pixels opaque."""
    return np.tile(np.where(np.arange(size) % period < on, 255, 0).astype(np.uint8), (size, 1))


def waves(size=128):
    """A picture that tiles in both directions."""
    t = 2.0 * np.pi * np.arange(size) / size
    grey = 128.0 + 50.0 * np.sin(3.0 * t)[None, :] + 50.0 * np.cos(2.0 * t)[:, None]
    return np.repeat(grey[..., None], 3, axis=2)


class Cover(unittest.TestCase):
    def test_is_the_share_of_pixels_that_are_at_least_half_opaque(self):
        self.assertAlmostEqual(textures.cover(stripes(4, 10)), 0.4)
        self.assertEqual(textures.cover(np.full((8, 8), 127, np.uint8)), 0.0)

    def test_dense_stripes_live_through_the_mipmaps_and_lone_ones_vanish(self):
        self.assertEqual(textures.cover(textures.mipmap(stripes(7, 10), 4)), 1.0)
        self.assertEqual(textures.cover(textures.mipmap(stripes(4, 16), 4)), 0.0)

    def test_a_shoot_that_passes(self):
        self.assertEqual(textures.shoot_problems(stripes(96, 160)), [])

    def test_a_bare_a_solid_and_a_vanishing_shoot_fail(self):
        self.assertIn("covers 30 %", textures.shoot_problems(stripes(48, 160))[0])
        self.assertIn("covers 80 %", textures.shoot_problems(stripes(128, 160))[0])
        self.assertIn("mipmap 4", textures.shoot_problems(stripes(4, 10))[0])


class Seam(unittest.TestCase):
    def test_a_tiling_picture_passes(self):
        self.assertEqual(textures.seam_problems(waves()), [])

    def test_a_seam_is_found_in_each_direction(self):
        picture = waves()
        self.assertIn("left and right", textures.seam_problems(picture[:, :100])[0])
        self.assertIn("top and bottom", textures.seam_problems(picture[:100])[0])


class Bleed(unittest.TestCase):
    def test_colour_goes_sixteen_pixels_beyond_the_edge(self):
        colour, alpha = np.zeros((64, 64, 3)), np.zeros((64, 64))
        colour[:, 20:22], colour[:, 22:24] = (0.2, 0.6, 0.1), (0.4, 0.2, 0.3)
        alpha[:, 20:24] = 1.0
        given = colour.copy(), alpha.copy()
        bled = textures.bleed(colour, alpha)
        np.testing.assert_allclose(bled[32, 4:22], np.tile((0.2, 0.6, 0.1), (18, 1)))
        np.testing.assert_allclose(bled[32, 22:40], np.tile((0.4, 0.2, 0.3), (18, 1)))
        np.testing.assert_array_equal(colour, given[0])
        np.testing.assert_array_equal(alpha, given[1])

    def test_further_out_the_nearer_field_counts_and_not_the_mean_of_the_sheet(self):
        colour, alpha = np.zeros((256, 256, 3)), np.zeros((256, 256))
        green, brown = np.array((0.2, 0.6, 0.1)), np.array((0.4, 0.2, 0.1))
        colour[96:160, :32], colour[96:160, 224:] = green, brown
        alpha[96:160, :32] = alpha[96:160, 224:] = 1.0
        bled = textures.bleed(colour, alpha)
        for row, column in ((128, 60), (60, 10), (190, 50)):
            np.testing.assert_allclose(bled[row, column], green, atol=0.02)
            np.testing.assert_allclose(bled[row, 255 - column], brown, atol=0.02)
        # nothing dark or strange anywhere
        self.assertTrue((bled.min(axis=(0, 1)) >= np.minimum(green, brown) - 1e-9).all())
        self.assertTrue((bled.max(axis=(0, 1)) <= np.maximum(green, brown) + 1e-9).all())

    def test_a_picture_without_anything_on_it_stays_black(self):
        self.assertEqual(np.abs(textures.bleed(np.ones((8, 16, 3)), np.zeros((8, 16)))).max(), 0.0)


class Mca(unittest.TestCase):
    def test_the_opaque_part_has_the_mean_of_the_game_and_is_darker_inside(self):
        rise = np.tile(np.linspace(1.0, 0.0, 64)[:, None], (1, 64))
        alpha = np.zeros((64, 64))
        alpha[:, 16:48] = 1.0
        mca = textures._mca(0.4 + 0.6 * rise, alpha)
        self.assertEqual(mca.shape, (64, 64, 4))
        self.assertAlmostEqual(mca[:, 16:48].mean(), textures.MCA_MEAN, places=3)
        self.assertGreater(mca[0, 32, 0], mca[63, 32, 0] + 0.15)
        np.testing.assert_array_equal(mca[..., 0], mca[..., 3])


class Wind(unittest.TestCase):
    def test_a_shoot_moves_most_at_its_tip_and_not_at_its_foot(self):
        red = textures._wind("pinusmugo_wind_co", [(0.25, 0.25, 0.5, 0.75)], [(0.75, 0.25, 0.9, 0.5)], 0.15)[..., 0]
        size = len(red)
        column = red[:, int(0.375 * size)]
        self.assertAlmostEqual(column[int(0.7495 * size) - 1], 0.0, places=2)
        self.assertGreater(column[int(0.2505 * size) + 1], 0.95)
        self.assertEqual(column[int(0.1 * size)], 0.0)
        self.assertAlmostEqual(red[int(0.6 * size), int(0.8 * size)], 0.15)


class Candles(unittest.TestCase):
    """A branchlet is several shoots with air between their tips, not one closed fan."""

    def picture(self, tips):
        alpha = np.zeros((600, 480), np.uint8)
        for middle, top in tips:
            alpha[top:500, middle - 35:middle + 35] = 255
        return alpha

    def test_single_candles_pass_and_a_fan_fails(self):
        self.assertEqual(textures.candle_problems(self.picture(((60, 200), (150, 90), (240, 20), (330, 120), (420, 230)))), [])
        fan = np.zeros((600, 480), np.uint8)
        for x in range(480):
            fan[int(20 + 0.002 * (x - 240) ** 2):500, x] = 255
        self.assertEqual(len(textures.candle_problems(fan)), 1)
        self.assertEqual(len(textures.candle_problems(self.picture(((240, 20),)))), 1)

    def test_there_are_at_least_six_different_branchlets(self):
        self.assertGreaterEqual(textures.BRANCHLETS, 6)
        self.assertEqual(len({b.seed for b in textures.BRANCHES}), textures.BRANCHLETS)


class Tips(unittest.TestCase):
    """A shoot ends in a round tuft around its bud, not in a point."""

    def shoot(self, half_width):
        """A shoot 150 mm long, one pixel for each mm, that is `half_width(mm below the tip)` wide to each side."""
        alpha = np.zeros((160, 120), np.uint8)
        for row in range(150):
            half = round(half_width(row))
            alpha[10 + row, 60 - half:60 + half + 1] = 255
        return alpha

    def test_a_round_tuft_passes_and_a_spear_fails(self):
        self.assertEqual(textures.tip_problems(self.shoot(lambda d: 28.0 * min(1.0, (d / 16.0) ** 0.5)), 1000.0, 0.05), [])
        wrong = textures.tip_problems(self.shoot(lambda d: 28.0 * min(1.0, 0.25 + 0.75 * d / 60.0)), 1000.0, 0.05)
        self.assertEqual(len(wrong), 1)
        self.assertIn("16 mm below its tip", wrong[0])

    def test_the_lower_shoots_beside_the_leader_do_not_count(self):
        alpha = np.zeros((160, 300), np.uint8)
        alpha[10:, 125:176] = 255
        alpha[60:, :] = 255
        self.assertEqual(textures.tip_problems(alpha, 1000.0, 0.033), [])


class Bend(unittest.TestCase):
    def test_a_shoot_follows_its_line_and_keeps_its_thickness(self):
        z = np.linspace(0.0, 1.0, 50)
        shape = textures.Shape(np.stack([np.full(50, 0.1), np.zeros(50), z], axis=-1), np.zeros((0, 4), int),
                               np.zeros((50, 3)))
        turn = np.linspace(0.0, 0.5 * np.pi, 200)
        line = np.stack([2.0 * (1.0 - np.cos(turn)) / np.pi, 0.0 * turn, 2.0 * np.sin(turn) / np.pi], axis=-1)
        bent = textures._bent(shape, line).points
        away = np.linalg.norm(bent[:, None] - line[None], axis=2).min(axis=1)
        np.testing.assert_allclose(away, 0.1, atol=0.004)
        np.testing.assert_allclose(np.linalg.norm(bent[0] - line[0]), 0.1, atol=0.004)
        np.testing.assert_allclose(np.linalg.norm(bent[-1] - line[-1]), 0.1, atol=0.004)


class Normals(unittest.TestCase):
    """Green points down, as DirectX has it."""

    def test_a_bump_is_darker_in_green_on_its_upper_side(self):
        right, down = np.meshgrid(np.linspace(-0.7, 0.7, 41), np.linspace(-0.7, 0.7, 41))
        bump = np.stack([right, -down, np.sqrt(1.0 - 0.99 * (right ** 2 + down ** 2))], axis=-1)
        picture = textures._encode_normals(bump)
        self.assertLess(picture[5, 20, 1], 0.3)
        self.assertGreater(picture[35, 20, 1], 0.7)
        self.assertLess(picture[20, 5, 0], 0.3)
        self.assertGreater(picture[20, 35, 0], 0.7)
        np.testing.assert_allclose(picture[20, 20], (0.5, 0.5, 1.0))

    def test_the_same_from_a_height(self):
        across, down = np.meshgrid(np.arange(64) - 32, np.arange(64) - 32)
        picture = textures._height_normals(8.0 * np.exp(-(across ** 2 + down ** 2) / 200.0), 1.0)
        self.assertLess(picture[22, 32, 1], 0.45)
        self.assertGreater(picture[42, 32, 1], 0.55)
        self.assertLess(picture[32, 22, 0], 0.45)
        self.assertGreater(picture[32, 42, 0], 0.55)


class Bark(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        with tempfile.TemporaryDirectory() as folder:
            textures.write_bark(folder)
            cls.pictures = {name: np.asarray(Image.open(Path(folder) / f"{name}.png")).astype(float)
                            for name in ("pinusmugo_bark_co", "pinusmugo_bark_no")}

    def test_it_tiles(self):
        for name, picture in self.pictures.items():
            with self.subTest(name=name):
                self.assertEqual(textures.seam_problems(picture), [])

    def test_it_is_grey_and_no_part_of_it_stands_out(self):
        colour = self.pictures["pinusmugo_bark_co"]
        mean = colour.mean(axis=(0, 1))
        self.assertLess(mean.max() - mean.min(), 0.1 * mean.max())
        # squares of 3 cm, as they are seen from afar
        parts = textures.mipmap(colour.mean(axis=2), 7)
        self.assertLess(np.abs(parts / parts.mean() - 1.0).max(), 0.12)


class Rectangle(unittest.TestCase):
    def test_it_holds_every_pixel_and_has_the_base_in_its_middle(self):
        alpha = np.zeros((textures.SHEET_PX, textures.SHEET_PX), np.uint8)
        alpha[1000:1501, 400:500] = 255
        alpha[1504, 480] = 1  # a faint one below
        left, top, right, bottom = textures._pixels(textures._rectangle(alpha, 420))
        self.assertEqual((left, top, right, bottom), (340, 1000, 500, 1505))


class Folder(unittest.TestCase):
    """`check` on a whole output folder."""

    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.out = Path(folder.name)
        size = textures.SIZES["pinusmugo_ca"]
        alpha = np.zeros((size, size), np.uint8)
        shoots, cones = {}, {}
        for number in range(8):
            left, top = 16 + 400 * (number % 4), 16 + 1000 * (number // 4)
            alpha[top:top + 320, left:left + 320] = stripes(96, 160)
            rect = [left / size, 1 - (top + 320) / size, (left + 320) / size, 1 - top / size]
            if number < 6:
                shoots[str(number)] = rect
            else:
                cones[("violet", "brown")[number - 6]] = rect
        branch_alpha, branches = np.zeros((size, size), np.uint8), {}
        for number, name in enumerate((*map(str, range(textures.BRANCHLETS)), "thicket", "mat")):
            left, top = 16 + 670 * (number % 3), 16 + 670 * (number // 3)
            branch_alpha[top:top + 640, left:left + 640] = np.tile(stripes(96, 160), (2, 2))
            branches[name] = [left / size, 1 - (top + 640) / size, (left + 640) / size, 1 - top / size]
        self.sheet = {"shoot_sheet_m": 0.5, "shoots": shoots, "cones": cones, "branch_sheet_m": 1.0,
                      "branches": branches}
        for name, pixels in textures.SIZES.items():
            mode, colour = ("RGBA", (90, 90, 90, 255)) if name.endswith("ca") else ("RGB", 90)
            Image.new(mode, textures.both_sides(pixels), colour).save(self.out / f"{name}.png")
        for bush, means in textures.FAR_MEAN.items():
            picture = Image.new("RGBA", (1024, 512))
            for left, mean in zip((0, 512), means):
                picture.paste((*[round(255.0 * mean)] * 3, 255), (left, 0, left + 512, 512))
            picture.save(self.out / f"pinusmugo_{bush}_far_ca.png")
        for name, channel in (("pinusmugo_ca", alpha), ("pinusmugo_branch_ca", branch_alpha)):
            Image.merge("RGBA", [*Image.new("RGB", (size, size)).split(), Image.fromarray(channel)]).save(
                self.out / f"{name}.png")
        self.write_sheet()

    def write_sheet(self):
        (self.out / "sheet.json").write_text(json.dumps(self.sheet))

    def test_a_good_folder_passes(self):
        self.assertEqual(textures.check(self.out), [])

    def test_the_rectangle_counts_from_the_bottom_of_the_picture(self):
        u0, v0, u1, v1 = self.sheet["shoots"]["0"]
        self.sheet["shoots"]["0"] = [u0, 1 - v1, u1, 1 - v0]
        self.write_sheet()
        self.assertTrue(any("shoot 0" in p for p in textures.check(self.out)))

    def test_rectangles_too_close_to_each_other_fail(self):
        self.sheet["cones"]["violet"][0] = self.sheet["shoots"]["5"][2] + 8 / 2048
        self.write_sheet()
        self.assertTrue(any("closer than 16" in p for p in textures.check(self.out)))

    def change_alpha(self, change):
        path = self.out / "pinusmugo_ca.png"
        picture = np.array(Image.open(path))
        change(picture[..., 3])
        Image.fromarray(picture).save(path)

    def test_alpha_outside_all_rectangles_fails(self):
        def change(alpha):
            alpha[336:338, 20:30] = 9  # just below shoot 0

        self.change_alpha(change)
        self.assertEqual(textures.check(self.out), ["20 pixels with alpha lie outside all rectangles"])

    def test_an_empty_cone_fails(self):
        def change(alpha):
            left, top, right, bottom = textures._pixels(self.sheet["cones"]["brown"])
            alpha[top:bottom, left:right] = 0

        self.change_alpha(change)
        self.assertEqual(textures.check(self.out), ["cone brown covers 0 % of its rectangle, not 50 % or more"])

    def test_a_branchlet_that_is_cut_off_or_nearly_empty_fails(self):
        self.sheet["branches"]["mat"][2] = 1.01
        self.write_sheet()
        self.assertTrue(any("branch mat leaves the picture" in p for p in textures.check(self.out)))
        self.sheet["branches"]["mat"][2] = self.sheet["branches"]["mat"][0] + 640 / textures.SHEET_PX
        path = self.out / "pinusmugo_branch_ca.png"
        picture = np.array(Image.open(path))
        picture[16:656, 100:656, 3] = 0
        Image.fromarray(picture).save(path)
        self.write_sheet()
        problems = textures.check(self.out)
        self.assertTrue(any(p.startswith("branch 0 covers") for p in problems), problems)
        self.assertEqual(len(problems), 1, problems)

    def test_a_far_picture_that_is_too_bright_fails(self):
        Image.new("RGBA", (1024, 512), (64, 75, 45, 255)).save(self.out / "pinusmugo_flat_far_ca.png")
        self.assertEqual(textures.check(self.out), [
            "pinusmugo_flat_far_ca, upright: the mean of the opaque part is 61, not about 45",
            "pinusmugo_flat_far_ca, from above: the mean of the opaque part is 61, not about 30"])

    def test_the_far_light_keeps_hues_and_order_and_draws_the_contrast_together(self):
        picture = np.array([[[0.1, 0.2, 0.05], [0.3, 0.6, 0.15], [0.9, 0.9, 0.9]]])
        alpha = np.array([[1.0, 1.0, 0.0]])
        out = textures.far_light(picture, alpha, 0.2)
        self.assertAlmostEqual(out[0, :2].mean(), 0.2)
        dark, light = out[0, 0], out[0, 1]
        np.testing.assert_allclose(light / dark, 3.0 ** textures.FAR_CONTRAST)
        np.testing.assert_allclose(dark / dark[0], [1.0, 2.0, 0.5])
        # a black pixel stays black
        self.assertEqual(textures.far_light(np.zeros((1, 2, 3)) + [[[0.0], [0.5]]], np.ones((1, 2)), 0.2)[0, 0].max(), 0.0)

    def test_a_rectangle_outside_the_picture_is_named_once(self):
        size = textures.SHEET_PX
        self.sheet["shoots"]["0"] = [1.1, 0.1, 1.3, 0.3]
        self.write_sheet()
        self.change_alpha(lambda alpha: alpha[:340, :340].fill(0))
        with warnings.catch_warnings():
            warnings.simplefilter("error")
            problems = textures.check(self.out)
        self.assertEqual(len(problems), 1, problems)
        self.assertIn(f"shoot 0 leaves the picture: ({round(1.1 * size)}", problems[0])

    def test_a_missing_and_a_wrongly_sized_picture_fail(self):
        (self.out / "pinusmugo_no.png").unlink()
        Image.new("RGB", (64, 64)).save(self.out / "pinusmugo_bark_co.png")
        problems = textures.check(self.out)
        self.assertTrue(any("pinusmugo_no.png" in p for p in problems), problems)
        self.assertTrue(any("pinusmugo_bark_co.png is 64 x 64" in p for p in problems), problems)

    def test_a_missing_sheet_fails(self):
        (self.out / "sheet.json").unlink()
        self.assertEqual(textures.check(self.out), ["sheet.json is missing"])


if __name__ == "__main__":
    unittest.main()
