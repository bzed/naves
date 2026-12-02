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

    def test_keep_probe_without_a_probe_file_gives_no_offset_and_writes_nothing(self):
        with tempfile.TemporaryDirectory() as tmp:
            prof = os.path.join(tmp, "profile")
            os.mkdir(prof)
            folder = os.path.join(tmp, "probes")
            self.assertIsNone(drive.keep_probe(prof, folder, "01-x-eye"))
            self.assertFalse(os.path.exists(folder))


if __name__ == "__main__":
    unittest.main()
