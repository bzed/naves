# SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
# SPDX-License-Identifier: CC0-1.0
import struct
import unittest

import numpy as np

from plantkit.paa import with_tags

DXT1, DXT5 = 0xFF01, 0xFF05


def bare_paa(kind=DXT5):
    """A texture as `dayzmake img2paa` writes it: only the offsets, here of two mipmaps."""
    head = 2 + 12 + 64 + 2
    offsets = struct.pack("<16I", head, head + 10, *[0] * 14)
    return struct.pack("<H", kind) + b"GGATSFFO" + struct.pack("<I", 64) + offsets + b"\0\0" + b"mipmap one" + b"two"


def tags_of(paa):
    tags, at = {}, 2
    while paa[at:at + 4] == b"GGAT":
        size = struct.unpack_from("<I", paa, at + 8)[0]
        tags[paa[at + 4:at + 8]] = paa[at + 12:at + 12 + size]
        at += 12 + size
    return tags


PICTURE = np.array([[[10, 20, 30, 255], [200, 200, 200, 0]]], np.uint8)


class WithTags(unittest.TestCase):
    def test_the_tags_of_the_game_come_first(self):
        self.assertEqual(list(tags_of(with_tags(bare_paa(), PICTURE))), [b"CGVA", b"CXAM", b"GALF", b"SFFO"])

    def test_the_average_is_blue_green_red_alpha_and_counts_only_what_is_seen(self):
        self.assertEqual(tags_of(with_tags(bare_paa(), PICTURE))[b"CGVA"], bytes([30, 20, 10, 128]))

    def test_only_a_texture_with_alpha_gets_the_flag(self):
        self.assertEqual(tags_of(with_tags(bare_paa(DXT5), PICTURE))[b"GALF"], b"\1\0\0\0")
        self.assertNotIn(b"GALF", tags_of(with_tags(bare_paa(DXT1), PICTURE)))

    def test_the_offsets_still_point_at_the_mipmaps(self):
        paa = with_tags(bare_paa(), PICTURE)
        first, second, *rest = struct.unpack("<16I", tags_of(paa)[b"SFFO"])
        self.assertEqual((paa[first:first + 10], paa[second:]), (b"mipmap one", b"two"))
        self.assertEqual(rest, [0] * 14)

    def test_tagging_twice_changes_nothing(self):
        once = with_tags(bare_paa(), PICTURE)
        self.assertEqual(with_tags(once, PICTURE), once)

    def test_an_offset_outside_the_mipmaps_is_an_error(self):
        good = bare_paa()
        for offset in (1, 79, len(good), 0xFFFFFFFF):
            with self.subTest(offset), self.assertRaises(ValueError):
                with_tags(good[:18] + struct.pack("<I", offset) + good[22:], PICTURE)

    def test_a_file_that_is_no_texture_is_an_error(self):
        for bad in (b"", b"\x89PNG", bare_paa()[:40], struct.pack("<H", DXT5) + b"\0\0"):
            with self.assertRaises(ValueError):
                with_tags(bad, PICTURE)


if __name__ == "__main__":
    unittest.main()
