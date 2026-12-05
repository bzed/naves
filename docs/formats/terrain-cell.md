<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>

SPDX-License-Identifier: AGPL-3.0-or-later
-->

# How the game reads a terrain cell

Measured with DayZ Server 1.30 on 2026-12-05, on the Berchtesgaden example (build of 2026-11-18, terrain size
2048, 4 m cells), with `tools/terrain-cell/` (a script prepended to the server's copy of the mission's `init.c`;
no game files are read or changed). Nothing here comes from disassembling a program.

## The cell rule: two triangles, split from north-west to south-east

The vertex in column `i` and row `j` of the heightmap (row 0 is the south row) lies at the game position
`x = i · cell`, `z = j · cell` (`z` is north). Inside a cell with the local coordinates `u = x / cell − i` and
`v = z / cell − j` (both 0 to 1) the game's `SurfaceY` is a plane on each of two triangles, split by the diagonal
from the north-west corner `(0, 1)` to the south-east corner `(1, 0)`:

- `u + v ≤ 1` (south-west triangle): `h = h00 + (h10 − h00) · u + (h01 − h00) · v`;
- `u + v > 1` (north-east triangle): `h = h11 + (h01 − h11) · (1 − u) + (h10 − h11) · (1 − v)`.

Here `h00` is the vertex `(i, j)`, `h10` is `(i + 1, j)`, `h01` is `(i, j + 1)` and `h11` is `(i + 1, j + 1)`.

The measurement: 441 cells on a regular sweep of the map, nine points inside each. In the 104 cells whose corners
are not on one plane (`|h00 + h11 − h10 − h01| ≥ 0.2 m`) the three candidate rules give:

| rule | largest difference to `SurfaceY` | median |
|---|---|---|
| bilinear | 0.958 m | 0.020 m |
| triangles split south-west to north-east | 1.915 m | 0.038 m |
| **triangles split north-west to south-east** | **0.0002 m** | 0.0000 m |

The remaining 0.2 mm are the float precision of the heights.

## Road pieces follow the grid along their whole length

For 439 road objects (`dz\structures\roads\parts\…` and the concrete panels) the surface a car drives on
(`SurfaceRoadY3D` from 3 m above the terrain, downwards) was read every 0.5 m along each object's axis, 12 m each
way from its centre, and compared with `SurfaceY` at the same point.

- On 426 objects it equals the terrain within 0.1 mm at every point, also where the terrain bends at a cell
  edge inside the piece (for example along a `grav_60 10` piece the slope changes several times within 24 m,
  between 1.3 % and 30 %, each time where the line crosses a cell edge or diagonal). The road parts have no surface of their own: a car drives on the terrain.
- The 13 others are within 2 cm, except next to the concrete panels of two bridge sites, which are rigid
  objects with a surface of their own (up to 1.6 m above the terrain there).

So for the height solve: **a road piece does not bridge a crest or a dip; what a car drives on is the terrain
under the road, read with the cell rule above.** Grade and lean rules must be taken on the terrain, at every cell
the road crosses, not only at the pieces' joints.

Not measured: whether the visible road mesh is bent the same way (the client was not started). The physics surface
is what decides whether a road can be driven; the game check of the grid solve (plan Task 9) photographs the
roads anyway.

## Repeating the measurement

```sh
timeout 240 tools/terrain-cell/run-server.sh examples/berchtesgaden/build /var/tmp/terrain-cell
grep -ho "'N[A-Z]* .*'" /var/tmp/terrain-cell/server/profiles/script_*.log | tr -d "'" >/var/tmp/terrain-cell/data.txt
python3 -I tools/terrain-cell/analyse.py /var/tmp/terrain-cell/data.txt
```

The server runs under a 8 GB memory cap, on free ports, with `BattlEye = 0` and the build's key; it prints the
lines within a minute of starting and is stopped by the `timeout`.
