# SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Tests of the index and the contact sheets of drive.py, with a fake montage on PATH."""
import os
import stat
import tempfile
import unittest

import drive


def site(i, category="slight-angle"):
    return {"id": i, "category": category, "x": 1.5, "z": 2.5, "yaw_deg": 90.0,
            "numbers": {"b": 2.0, "a": 1.0}, "note": "a | b"}


def rows(n):
    return [(site(i), [f"{i:02d}-x-eye.png", f"{i:02d}-x-top.png"]) for i in range(1, n + 1)]


class IndexAndSheets(unittest.TestCase):
    def test_the_index_has_one_row_per_site_with_sorted_numbers_and_its_shots(self):
        lines = drive.index_text(rows(2)).splitlines()
        table = [l for l in lines if l.startswith("| ") and not l.startswith("| id")]
        self.assertEqual(len(table), 2)
        self.assertIn("a=1.0; b=2.0", table[0])
        self.assertIn("a / b", table[0])  # a pipe in a note would break the table
        self.assertIn("shots/01-x-eye.png<br>shots/01-x-top.png", table[0])

    def test_the_same_rows_give_the_same_index(self):
        self.assertEqual(drive.index_text(rows(3)), drive.index_text(rows(3)))

    def test_six_sites_make_a_sheet_in_site_order(self):
        groups = drive.sheet_groups(rows(13))
        self.assertEqual([len(g) for g in groups], [12, 12, 2])
        self.assertEqual(groups[0][0], "01-x-eye.png")
        self.assertEqual(groups[2], ["13-x-eye.png", "13-x-top.png"])
        self.assertEqual(drive.sheet_groups([]), [])

    def test_sheets_calls_montage_once_per_group_and_names_the_files(self):
        with tempfile.TemporaryDirectory() as tmp:
            fake = os.path.join(tmp, "bin")
            os.mkdir(fake)
            script = os.path.join(fake, "montage")
            with open(script, "w") as f:
                f.write('#!/bin/sh\nfor a; do last="$a"; done\n: > "$last"\n')
            os.chmod(script, os.stat(script).st_mode | stat.S_IXUSR)
            old = os.environ["PATH"]
            os.environ["PATH"] = fake + os.pathsep + old
            try:
                drive.sheets(tmp, os.path.join(tmp, "shots"), rows(7))
            finally:
                os.environ["PATH"] = old
            self.assertEqual(sorted(n for n in os.listdir(tmp) if n.startswith("sheet")),
                             ["sheet1.png", "sheet2.png"])


class EyePitch(unittest.TestCase):
    def test_a_site_without_a_pitch_takes_the_fixed_one(self):
        self.assertAlmostEqual(drive.eye_pitch(site(1)), -2.0)

    def test_a_site_with_its_own_pitch_takes_it(self):
        self.assertAlmostEqual(drive.eye_pitch(dict(site(1), pitch_deg=-12.5)), -12.5)
        self.assertAlmostEqual(drive.eye_pitch(dict(site(2), pitch_deg=0)), 0.0)

    def test_a_pitch_that_is_not_a_number_is_refused_and_the_error_names_the_site(self):
        for bad in ("high", "5", None, [1]):
            with self.subTest(bad=bad), self.assertRaises(ValueError) as caught:
                drive.eye_pitch(dict(site(4), pitch_deg=bad))
            self.assertIn("site 4", str(caught.exception))


class CameraProbe(unittest.TestCase):
    def test_a_camera_that_went_where_it_was_asked_has_no_offset(self):
        text = ("304822 asked 1524.3 448.59 7319.0 122.1 -2.0\r\n"
                "cam 1524.3 448.59 7319.0 ori 122.1 -2.0 0.0\r\n"
                "objects 0\r\n")
        self.assertAlmostEqual(drive.camera_offset(text), 0.0)

    def test_the_offset_is_the_distance_between_asked_and_reported(self):
        text = ("1 asked 0.0 100.0 0.0 0.0 -2.0\r\n"
                "cam 3.0 104.0 0.0 ori 0.0 -2.0 0.0\r\n")
        self.assertAlmostEqual(drive.camera_offset(text), 5.0)

    def test_a_probe_without_both_lines_gives_no_offset(self):
        self.assertIsNone(drive.camera_offset(""))
        self.assertIsNone(drive.camera_offset("1 asked 0.0 100.0 0.0 0.0 -2.0\r\n"))
        self.assertIsNone(drive.camera_offset("cam 1.0 2.0 3.0 ori 0.0 0.0 0.0\r\n"))

    def test_keep_probe_copies_the_file_and_reports_the_offset(self):
        with tempfile.TemporaryDirectory() as tmp:
            prof = os.path.join(tmp, "profile")
            os.mkdir(prof)
            with open(os.path.join(prof, "nc_client.txt"), "w") as f:
                f.write("1 asked 0.0 100.0 0.0 0.0 -2.0\ncam 0.0 100.0 0.0 ori 0.0 -2.0 0.0\n")
            folder = os.path.join(tmp, "probes")
            self.assertAlmostEqual(drive.keep_probe(prof, folder, "01-x-eye"), 0.0)
            self.assertEqual(os.listdir(folder), ["01-x-eye.txt"])

    def test_a_probe_with_no_camera_has_neither_offset_nor_view(self):
        text = ("7 asked 1524.3 448.59 7319.0 122.1 -2.0\r\n"
                "cam none\r\n"
                "player 1524.3 448.59 7319.0\r\n"
                "objects 0\r\n")
        self.assertIsNone(drive.camera_offset(text))
        self.assertIsNone(drive.camera_view(text))

    def test_keep_probe_without_a_probe_file_gives_no_offset_and_writes_nothing(self):
        with tempfile.TemporaryDirectory() as tmp:
            prof = os.path.join(tmp, "profile")
            os.mkdir(prof)
            folder = os.path.join(tmp, "probes")
            self.assertIsNone(drive.keep_probe(prof, folder, "01-x-eye"))
            self.assertFalse(os.path.exists(folder))


class CameraView(unittest.TestCase):
    def test_the_view_line_gives_the_near_plane_and_the_fov(self):
        text = ("304822 asked 1524.3 448.59 7319.0 122.1 -2.0\r\n"
                "cam 1524.3 448.59 7319.0 ori 122.1 -2.0 0.0\r\n"
                "view near 0.1 fov 70.0\r\n"
                "objects 0\r\n")
        self.assertEqual(drive.camera_view(text), {"near": 0.1, "fov": 70.0})

    def test_a_probe_without_the_view_line_gives_nothing(self):
        self.assertIsNone(drive.camera_view(""))
        self.assertIsNone(drive.camera_view("1 asked 0.0 100.0 0.0 0.0 -2.0\r\n"
                                            "cam 0.0 100.0 0.0 ori 0.0 -2.0 0.0\r\nobjects 0\r\n"))

    def test_a_view_line_whose_numbers_are_not_numbers_gives_nothing(self):
        self.assertIsNone(drive.camera_view("view near abc fov 70.0\r\n"))
        self.assertIsNone(drive.camera_view("view near 0.1 fov \r\n"))
        self.assertIsNone(drive.camera_view("view near 0.1\r\n"))
        self.assertIsNone(drive.camera_view("view 0.1 70.0\r\n"))
        self.assertIsNone(drive.camera_view("view near_before 0.5 near 0.1 fov 70.0\r\n"))


class PlayerPosition(unittest.TestCase):
    def test_the_player_line_gives_the_position_this_client_sees(self):
        text = ("1 asked 0.0 100.0 0.0 0.0 -2.0\r\ncam 0.0 100.0 0.0 ori 0.0 -2.0 0.0\r\n"
                "player 1524.3 448.59 7319.0\r\nobjects 0\r\n")
        self.assertEqual(drive.player_position(text), (1524.3, 448.59, 7319.0))

    def test_no_player_gives_nothing(self):
        self.assertIsNone(drive.player_position("1 asked 0.0 100.0 0.0 0.0 -2.0\r\nplayer none\r\n"))

    def test_a_probe_without_the_player_line_gives_nothing(self):
        self.assertIsNone(drive.player_position(""))
        self.assertIsNone(drive.player_position("cam 0.0 100.0 0.0 ori 0.0 -2.0 0.0\r\n"))

    def test_a_player_line_whose_numbers_are_not_numbers_gives_nothing(self):
        self.assertIsNone(drive.player_position("player abc 1.0 2.0\r\n"))
        self.assertIsNone(drive.player_position("player 1.0 2.0\r\n"))
        self.assertIsNone(drive.player_position("player 1.0 2.0 3.0 4.0\r\n"))


class ShotSize(unittest.TestCase):
    def test_without_a_size_the_game_window_is_1280_by_720(self):
        self.assertEqual(drive.shot_size({}), (1280, 720))
        self.assertEqual(drive.shot_size({"SHOT_SIZE": ""}), (1280, 720))
        self.assertEqual(drive.shot_size({"SHOT_SIZE": " "}), (1280, 720))

    def test_the_size_comes_from_the_environment_in_pixels(self):
        self.assertEqual(drive.shot_size({"SHOT_SIZE": "3840x2160"}), (3840, 2160))
        self.assertEqual(drive.shot_size({"SHOT_SIZE": " 1280 x 720 "}), (1280, 720))

    def test_a_size_that_is_not_width_by_height_is_refused_and_the_error_names_the_variable(self):
        for bad in ("3840", "3840x", "x2160", "3840x2160x3", "wide x high", "0x720", "3840x-1"):
            with self.subTest(bad=bad), self.assertRaises(ValueError) as caught:
                drive.shot_size({"SHOT_SIZE": bad})
            self.assertIn("SHOT_SIZE", str(caught.exception))


class GrimArgs(unittest.TestCase):
    def test_the_shot_is_the_whole_window_and_needs_no_scaling_at_1280_px(self):
        self.assertEqual(drive.grim_args({}), ["-g", "0,0 1280x720"])

    def test_a_larger_window_is_scaled_down_to_1280_px_wide(self):
        self.assertEqual(drive.grim_args({"SHOT_SIZE": "3840x2160"}),
                         ["-g", "0,0 3840x2160", "-s", "0.3333"])
        self.assertEqual(drive.grim_args({"SHOT_SIZE": "1920x1080"}),
                         ["-g", "0,0 1920x1080", "-s", "0.6667"])
        self.assertEqual(drive.grim_args({"SHOT_SIZE": "2560x1440"}),
                         ["-g", "0,0 2560x1440", "-s", "0.5"])

    def test_a_crop_takes_the_region_and_its_scaling_from_its_own_width(self):
        self.assertEqual(drive.grim_args({"SHOT_CROP": "3,29 1274x688", "SHOT_SIZE": "3840x2160"}),
                         ["-g", "3,29 1274x688"])
        self.assertEqual(drive.grim_args({"SHOT_CROP": "0,0 2560x1440"}),
                         ["-g", "0,0 2560x1440", "-s", "0.5"])

    def test_a_crop_that_is_not_a_region_is_refused_and_the_error_names_the_variable(self):
        for bad in ("whatever", "0,0"):
            with self.subTest(bad=bad), self.assertRaises(ValueError) as caught:
                drive.grim_args({"SHOT_CROP": bad})
            self.assertIn("SHOT_CROP", str(caught.exception))


class AckTimeout(unittest.TestCase):
    def test_without_the_variable_the_first_acknowledgement_waits_240_s(self):
        # a cold or a dry map's world class still loads its sound sets long after 40 s
        self.assertEqual(drive.ack_timeout({}), 240)
        self.assertEqual(drive.ack_timeout({"NAVES_ACK_TIMEOUT": ""}), 240)
        self.assertEqual(drive.ack_timeout({"NAVES_ACK_TIMEOUT": " "}), 240)

    def test_the_variable_sets_the_first_acknowledgements_timeout(self):
        self.assertEqual(drive.ack_timeout({"NAVES_ACK_TIMEOUT": "600"}), 600)
        self.assertEqual(drive.ack_timeout({"NAVES_ACK_TIMEOUT": " 30 "}), 30)

    def test_a_timeout_that_is_not_a_positive_whole_number_is_refused(self):
        for bad in ("soon", "0", "-5", "1.5"):
            with self.subTest(bad=bad), self.assertRaises(ValueError) as caught:
                drive.ack_timeout({"NAVES_ACK_TIMEOUT": bad})
            self.assertIn("NAVES_ACK_TIMEOUT", str(caught.exception))

    def test_a_later_acknowledgement_keeps_the_short_timeout(self):
        self.assertEqual(drive.ACK_TIMEOUT_S, 40)

    def test_an_acknowledgement_that_is_there_is_read_at_once(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = os.path.join(tmp, "nc_ack.txt")
            with open(path, "w") as f:
                f.write("12 1 3.0 4.0 1.7 90.0 -2.0 1.0\n")
            self.assertTrue(drive.wait_ack(path, 12).startswith("12 "))
            # a number that is not there yet gives nothing, without waiting when the timeout is zero
            self.assertIsNone(drive.wait_ack(path, 13, timeout=0))


if __name__ == "__main__":
    unittest.main()
