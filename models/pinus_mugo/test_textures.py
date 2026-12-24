# SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
# SPDX-License-Identifier: CC0-1.0
"""The checks of `textures.py --check` on made-up pictures. No Blender."""
import json
import tempfile
import unittest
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
    def test_colour_goes_sixteen_pixels_beyond_the_edge_and_alpha_stays(self):
        colour = np.zeros((64, 64, 3))
        alpha = np.zeros((64, 64))
        colour[30:34, 30:34] = (0.2, 0.6, 0.1)
        alpha[30:34, 30:34] = 1.0
        bled = textures.bleed(colour, alpha)
        np.testing.assert_allclose(bled[32, 14:50], np.tile((0.2, 0.6, 0.1), (36, 1)))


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
        self.sheet = {"shoots": shoots, "cones": cones}
        for name, pixels in textures.SIZES.items():
            Image.new("RGBA" if name.endswith("ca") else "RGB", (pixels, pixels), 90).save(self.out / f"{name}.png")
        Image.merge("RGBA", [*Image.new("RGB", (size, size)).split(), Image.fromarray(alpha)]).save(
            self.out / "pinusmugo_ca.png")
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
