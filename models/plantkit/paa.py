# SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
# SPDX-License-Identifier: CC0-1.0
"""Adds the colour tags of the game's textures to a PAA file: `dayzmake img2paa` writes only the mipmap
offsets (dayzmake#184).

    python3 -m plantkit.paa PICTURE.png TEXTURE.paa

The plant textures of the game carry the average colour, a white maximum colour and, if they are DXT5, the flag for
alpha. The game draws a texture in its average colour until it can read the mipmaps.
"""
import struct
import sys
from pathlib import Path

import numpy as np
from PIL import Image

_MAGIC = b"GGAT"
_AVERAGE, _MAXIMUM, _FLAG, _OFFSETS = b"CGVA", b"CXAM", b"GALF", b"SFFO"
_DXT5 = b"\x05\xff"


def with_tags(paa: bytes, picture) -> bytes:
    """The texture with the tags in front and its offsets moved. `picture`: its RGBA pixels, 8 bits each.

    The average colour counts each pixel by its alpha. Raises ValueError for a file without mipmap offsets, or with
    one that is not behind the header and inside the file.
    """
    tags, at = {}, 2
    while paa[at:at + 4] == _MAGIC:
        if len(paa) < at + 12:
            raise ValueError("a texture that ends inside a tag")
        size = struct.unpack_from("<I", paa, at + 8)[0]
        tags[paa[at + 4:at + 8]] = paa[at + 12:at + 12 + size]
        at += 12 + size
    if len(tags.get(_OFFSETS, b"")) != 64 or at > len(paa):
        raise ValueError("no texture with mipmap offsets")
    offsets = struct.unpack("<16I", tags[_OFFSETS])
    for offset in offsets:
        # behind the tags are 2 bytes, the size of the palette; an offset of 0 is not used
        if offset and not at + 2 <= offset < len(paa):
            raise ValueError(f"a mipmap offset outside the mipmaps: {offset}")

    pixels = np.asarray(picture, float).reshape(-1, 4)
    alpha = pixels[:, 3]
    red, green, blue = np.average(pixels[:, :3], axis=0, weights=alpha if alpha.any() else None)
    for name in (_AVERAGE, _MAXIMUM, _FLAG):
        tags.pop(name, None)
    first = {_AVERAGE: bytes(round(float(v)) for v in (blue, green, red, alpha.mean())), _MAXIMUM: b"\xff" * 4}
    if paa[:2] == _DXT5:
        first[_FLAG] = struct.pack("<I", 1)
    tags = first | tags

    moved = 2 + sum(12 + len(data) for data in tags.values()) - at
    tags[_OFFSETS] = struct.pack("<16I", *(o and o + moved for o in offsets))
    head = b"".join(_MAGIC + name + struct.pack("<I", len(data)) + data for name, data in tags.items())
    return paa[:2] + head + paa[at:]


if __name__ == "__main__":
    source, texture = map(Path, sys.argv[1:])
    with Image.open(source) as image:
        texture.write_bytes(with_tags(texture.read_bytes(), image.convert("RGBA")))
