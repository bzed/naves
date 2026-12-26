# SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
# SPDX-License-Identifier: CC0-1.0
"""Prints OPAQUE_OF and OPAQUE for plantkit/test_pinus_mugo.py after the pictures of the branches changed.

    python3 models/opaque_mask.py PICTURES     # the folder pictures/ of `models/build.sh pinus_mugo --keep`

The rectangles in SHEET of that test have to be those of sheet.json in the same folder.
"""
import base64
import hashlib
import sys
import textwrap
import zlib
from pathlib import Path

import numpy
from PIL import Image

NAME = "pinusmugo_branch_ca"
solid = numpy.asarray(Image.open(Path(sys.argv[1]) / f"{NAME}.png"))[..., 3] >= 128
step = len(solid) // 128
bits = numpy.packbits(solid.reshape(128, step, 128, step).mean(axis=(1, 3)) >= 0.5)
texture = Path(__file__).parent / f"pinus_mugo/built/{NAME}.paa"
print(f'OPAQUE_OF = "{hashlib.sha256(texture.read_bytes()).hexdigest()}"')
print("OPAQUE = numpy.unpackbits(numpy.frombuffer(zlib.decompress(base64.b85decode(")
print(textwrap.indent("\n".join(f'"{line}"' for line in textwrap.wrap(
    base64.b85encode(zlib.compress(bits.tobytes(), 9)).decode(), 110, break_on_hyphens=False)), "    ") + ")), numpy.uint8)"
      ").reshape(128, 128).astype(bool)")
