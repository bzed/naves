<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>

SPDX-License-Identifier: AGPL-3.0-or-later
-->

# Rail and water objects: the models of the game, measured

What the models of the rail and water archives hold, measured with the ignored test
`crates/naves-export/tests/catalog_rail_water_real.rs` (`cargo test -p naves-export --test
catalog_rail_water_real -- --ignored --nocapture`; it reads the archives in process with `dayzmake-core` and prints
every model's bounding box, LODs, memory points, proxies and, for the small LODs, vertices). It answers the `[verify]`
points of `docs/superpowers/specs/2026-11-28-rail-and-water-design.md` that the models can answer. Model names and
numbers we measured are given; no geometry is copied.

**Source.** The DayZ **Server** install, `addons/structures_rail.pbo` (prefix `DZ\structures\rail`),
`addons/structures_rail_bliss.pbo` (`DZ\structures_bliss\rail`), `addons/water.pbo` (`DZ\water`) and
`addons/water_bliss.pbo` (`DZ\water_bliss`). The client install of this machine has no `addons` folder, so the server
install is the source (as for the road catalog). Version 56 ODOL, all models read without error.

**Axes and units.** Model space, metres: x across, y up, **z along the track or river**. The piece's origin is in the
middle of its bounding box (not at an end). All lengths below are model metres; "length" means the extent along z.

## 1. Memory points

**Track pieces carry `map1` and `map2`, not `lb`/`pb`/`le`/`pe`.** They are the two ends of the centre line; the
turnouts also carry `map3`. No rail model has `lb`, `pb`, `le` or `pe`. So the road catalog's `MissingPoint` rule
(`lb pb le pe`) cannot be used as it is: the rail catalog reads `map1`/`map2`/`map3`.

- **Order is not fixed.** `map1` is at +z in `Rail_TrackE_25/L*/R*/TurnOut*`, `Rail_Track_25/Down/Up/L25_10/R25_10/
  SP/TurnOut*`, but at -z in `Rail_TrackE_2/4/8/40`, `Rail_Track_Passing_*` and `Rail_TrackSmall_*` (turnouts of the
  small set: +z). Straights are symmetric, so it does not matter for them; for curves and grades take the hand and the
  direction from the name and the roadway (section 3), not from the order of the points.
- **The points are on the centre line within 0.07 m** (x of 0.049 / 0.067 on `TrackE_2/4/8/40`, 0 on `TrackE_25`),
  and 0.00 to 0.01 m inside the bounding box length for straights, so they give the length (section 2).
- **The height `y` of the points is not usable, not even within one piece.** Measured: `-0.075` at both ends of
  `TrackE_25` and of `TrackE_L/R25_5`, `L/R25_10`, `L/R30_20`; `0.205` on `TrackE_2/4/8/40`; `0.481` on
  `Rail_Track_25`; `0.476` on `Passing`; `0.069` on `TrackSmall`; **`TrackE_TurnOutL`: map1/map2 -0.890, map3
  +0.386; `TrackE_TurnOutR`: map1/map2 -0.756, map3 +0.520; `Track_TurnOutL/R`: all +0.148; plain `Track_L25_10`
  and `R25_10`: map1 -0.713, map2 -0.075** (a 0.64 m step inside one piece whose deck is flat, 0.48..0.67 at both
  ends); `Up`/`Down`: -0.037 and -0.675. **The rail catalog and the fit must use only x and z of the points and take
  heights from the Roadway LOD (section 3, "Up and Down", gives rail-top heights) or from the fit.** Whether track
  drapes is a game question (spec 5.4).
- **Models with no `map1`/`map2`** (no end points, only bounding box and name): `Rail_Bridge_15_3tracks`,
  `Rail_Station_Big`, `Rail_Station_Small`, `Rail_Warehouse_Small`, `Rail_ConcreteRamp`, `Rail_Crossing_Barrier`,
  `Rail_Crossing_Block_10`, `Rail_Crossing_Block_25`, `Rail_Crossing_Block_Small`, `Rail_LineBreak_Concrete`,
  `Rail_LineBreak_Iron`, `Rail_Platform_Start`, `Rail_Platform_Segment`, `Rail_Platform_Cross`, `Rail_PoleF`,
  `Rail_PoleT`, `Rail_PoleTT1`, `Rail_PoleTT2`, `Rail_Signals`, `Rail_TrackSmall_Switch` (only `lever_axis`).
  `Rail_LineBreak_Small` has `map1`/`map2`.
- The barrier has the points `axis_zavora` (barrier arm axis, two points) and `bily pozicni blik` (a light).

## 2. Straight pieces

Length is `map1`..`map2` along z (the bounding box length differs by up to 0.3 m for `TrackE_40`, whose points are
at -19.699 and 19.988: 39.69 m, bounding box 40.0).

| Set | Pieces (m, from the points) |
|---|---|
| `Rail_TrackE_*` | `_2` 1.99 (box 2.00), `_4` 3.99 (box 4.00), `_8` 7.99 (box 8.00), `_25` 25.00, `_40` 39.69 (box 40.00) |
| `Rail_Track_*` | `_25` 24.98 (box 25.00), `Passing_10` 10.00, `Passing_25` 25.00, `SP` 7.93 (box 8.00) |
| `Rail_TrackSmall_*` | `_3m` 3.00 (box 3.01), `_10m` 10.00, `_20m` 20.00 |

**`E` versus plain:** the `E` set is the complete set of straights (2, 4, 8, 25, 40 m) and has the three curves
and the turnouts, but **no `Up`/`Down` grades, no `Passing`, no `SP`**; the plain `Rail_Track_*` set has 25 m only
as a straight but has `Up_25/40`, `Down_25/40`, `Passing_10/25`, `SP`, `L25_10`/`R25_10`, `LB*`/`LE*` and turnouts.
`Rail_TrackE_8_nolc` and `Rail_Track_Passing_25_nolc` exist as the only `nolc` names.
Widths: the bounding box is 9.494 m wide (x ±4.747) on every standard-gauge straight (it includes the bed); the
small set is 2.106 m wide (x ±1.053).

### `_lc` and `_nolc`

Measured difference between a piece and its `_lc` twin (`TrackE_25` / `TrackE_25_lc`, all others alike): the `_lc`
model has **one more LOD, resolution 2·10¹⁵ (the Land Contact LOD of Object Builder's numbering), holding two
vertices on the centre line** (`TrackE_25_lc`: z -12.49 and +12.50, y 0.205), and the geometry LOD carries the
property `placement = slopelandcontact`. Everything else (bounding box within 0.001 m, memory points, roadway LOD,
mass) is the same. The plain model has neither. So **`_lc` = "has a land-contact line, placement `slopelandcontact`",
`nolc` = explicitly without; a name without suffix has it or not as the table says.** The models that have the
LC LOD without the suffix: `TrackE_2`, `TrackE_4`, `TrackE_8`, all `Rail_TrackSmall_*`, `Rail_Crossing_Block_Small`,
`Rail_LineBreak_Small`. `Rail_Track_Passing_25` without suffix equals `_nolc` (no LC LOD). What the engine does with
the property (whether the piece is pitched to the ground along that line) **cannot be told from the files**; it is
to be seen on the first build.

## 3. Curves, turnouts, grades

### Curve radii

`map1` and `map2` of a curve have the **same x and mirrored z** (the origin is half way between chord and arc), so
they give the **chord** `c`. The turn angle is read **independently from the Roadway LOD**: the end edge of the
deck is not square to the chord but turned by half the angle. The least-squares line through the flat deck vertices
at an end gives the turn at that end, `θ/2`:

| Piece | chord `c` from the points | end edge turn `θ/2` (measured) | `θ` | `R = c / (2·sin(θ/2))` | arc `R·θ` |
|---|---|---|---|---|---|
| `TrackE_L25_10`, `R25_10` | 24.968 m | 5.00° (both ends, L and R) | 10° | **143.2 m** | 25.00 m |
| `TrackE_L25_5` | 24.977 m | 2.50° | 5° | **286.3 m** | 24.98 m |
| `TrackE_R25_5` | 24.977 m (map1/map2 at x +0.338) | -2.50° | 5° | 286.3 m | 24.98 m |
| `TrackE_L30_20`, `R30_20` | 19.974 m | 5.00° | 10° | **114.6 m** | 20.00 m |
| `Track_L25_10`, `R25_10` | 24.968 m | ≈4.9° (a coarser fit) | 10° | 143.2 m | 25.00 m |

The sagitta check agrees: the end points sit `s/2` off the origin line, `s = R·(1 - cos(θ/2))`: predicted 0.273 /
0.136 / 0.218 m, measured 0.270 / 0.138 / 0.228 m. **`L30_20` is a 10° curve of 20 m, radius 114.6 m, not 20°
over 30 m (85.9 m as the design assumed): the two numbers of the name are not "length, angle".** The names `L25_10`
and `L25_5` match "length 25 m, turn 10° / 5°". **`R25_5` is not a mirror of `L25_5`:** its points are at x +0.338 (the mirror of `L25_5`'s -0.138 would be
+0.138) and its Roadway LOD extent is x -3.469..3.745 against `L25_5`'s -4.546..4.669 (a mirror would be
-4.669..4.546); `R25_10`, `R30_20` do mirror their `L`. **The fit must use each piece's own points, never a mirror
of the other hand.** Hand: `L` bends towards **-x** when travelling towards +z (end
tangent turned by 5° to -x, measured from the sign of the edge slope), `R` towards +x.

Small set (`Rail_TrackSmall_*`), end points give a chord at the angle `atan(dx/dz)` from the axis, which is `θ/2`
**if `map1` is tangent to z (an assumption, not measured from the roadway; it agrees with the chord tilts below
within 0.2°)**:

| Piece | chord | `θ` (name) | chord direction check | `R` | arc |
|---|---|---|---|---|---|
| `_7deg` | 9.993 m | 7° | 3.72° (θ/2 = 3.5°) | 81.8 m | 10.0 m |
| `_15deg` | 9.982 m | 15° | 7.63° (7.5°) | 38.2 m | 10.0 m |
| `_30deg` | 9.886 m | 30° | 15.00° (15°) | 19.1 m | 10.0 m |

Which side the small curves turn: `map1` at -z, `map2` at +x, so they turn to +x as shipped; mirroring (a negative
x scale or a 180° yaw with swapped ends) for the other side **is not determinable from the models** (there is no
`L`/`R` pair); whether a mirrored placement is accepted is to be tried in game.

### Skew pieces

`Rail_Track_LB_RE`, `LB1_RE`, `LE_RB`, `LE1_RB` (each with `_lc`) have ends that are **not on the z axis**; chords
from `map1` to `map2`:

| Piece | `map1` (x, z) | `map2` (x, z) | chord | off-axis |
|---|---|---|---|---|
| `LB_RE` | 2.963, -7.824 | -1.601, 7.887 | 16.36 m | 16.2° |
| `LB1_RE` | -2.234, 8.265 | 3.804, -6.171 | 15.65 m | 22.7° |
| `LE_RB` | 2.029, 3.654 | -1.615, -7.912 | 12.13 m | 17.5° |
| `LE1_RB` | 3.764, 6.185 | -2.352, -8.265 | 15.69 m | 22.9° |

What they are for (a crossover or a diamond, with what the letters stand for) is **not determinable from the
models**. The design has no use for them.

### Turnouts

Three points: `map1`, `map2` (the two ends of the through route) and `map3` (the end of the branch). The branch leaves
at `map2`'s end and ends at `map3`.

| Piece | `map1` (x, z) | `map2` (x, z) | `map3` (x, z) | through length | branch end: sideways, back |
|---|---|---|---|---|---|
| `TrackE_TurnOutL` | 1.628, 11.997 | 1.628, -13.003 | -1.828, 11.593 | 25.00 m | 3.456 m to -x, 0.404 m short |
| `TrackE_TurnOutR` | -1.628, 11.999 | -1.628, -13.001 | -5.084, 11.595 (see below) | 25.00 m | stored: 3.456 m to -x; by the roadway: 3.456 m to +x |
| `Track_TurnOutL` | 0.360, 12.334 | 0.361, -12.650 | -3.086, 11.960 | 24.98 m | 3.446 m to -x, 0.374 m short |
| `Track_TurnOutR` | -0.364, 12.340 | -0.363, -12.659 | 3.095, 11.973 | 25.00 m | 3.459 m to +x, 0.367 m short |
| `TrackSmall_TurnOutL` | 0.605, 3.248 | 0.605, -3.252 | -0.674, 1.522 | 6.50 m | 1.279 m to -x, 1.726 m short |
| `TrackSmall_TurnOutR` | -0.567, 3.248 | -0.567, -3.252 | 0.713, 1.523 | 6.50 m | 1.280 m to +x, 1.725 m short |

**`Rail_TrackE_TurnOutR` has a wrong `map3`.** Its through line is at x = -1.628 and its Roadway LOD reaches
x +5.82 (the mirror of `TurnOutL`'s -5.82 .. +5.81); a branch ending at the stored x = -5.084 (3.456 m to -x of the
through line) would push the deck to about -9. Its memory LOD extent (-6.375 .. +3.119) is the mirror of
`TurnOutL`'s (-3.119 .. +6.375), which also puts the branch at +x. So the branch of `R` leaves to **+x**, and its
true end is the mirror of `L`'s: x = +1.828 (z 11.595). `Track_` and `TrackSmall_` pairs are consistent mirrors.
**A turnout task takes the hand from the name and mirrors `L`; it does not read `map3` of `TrackE_TurnOutR`.**

The numbers a later fit needs: the through route is `map2` to `map1` (25.00 m, E and plain sets; 6.50 m, small);
the branch end is 3.456 m sideways and 0.404 m short of the through end (E), 1.279 m / 1.726 m (small); the chord
from the branch's start (`map2`) to `map3` is 24.6 m long at **8.0°** off the axis (3.456 / 24.6) for E, 4.77 m at
**15.0°** (1.279 / 4.774) for small. The tangent at the branch end is **not known** from the models.

`Rail_TrackSmall_TurnOutL/R` also carry the points `rail_inside_axis` and `rail_outside_axis` (switch blade axes;
two points each) and `Rail_TrackSmall_Switch` the point `lever_axis`.

### `Up` and `Down`

Grade pieces: `Rail_Track_Up_25`, `Up_40`, `Down_25`, `Down_40` (each with `_lc`); only in the plain set.
**The memory points are not usable for the grade** (`Up_*`: map1 -0.675 / map2 -0.037; `Down_*`: map1 -0.037 / map2 -0.675, so the points do not even agree with the deck's direction): the Roadway LOD is the source. Its 30 vertices all lie in the two end sections (z = ±12.5 or ±20), none between
them, so **the deck is a single constant-grade ramp, no vertical transition**. Rail-top heights (the inner rail
points, |x| < 1) at the ends:

| Piece | end at -z | end at +z | rise | grade |
|---|---|---|---|---|
| `Up_25` | 0.567 .. 0.707 | 1.120 .. 1.259 | 0.553 m over 25 m | **2.21 %** |
| `Up_40` | 0.567 .. 0.707 | 1.120 .. 1.259 | 0.553 m over 40 m | **1.38 %** |
| `Down_25` | 1.120 .. 1.259 | 0.567 .. 0.707 | -0.553 m over 25 m | **-2.21 %** |
| `Down_40` | 1.120 .. 1.259 | 0.567 .. 0.707 | -0.553 m over 40 m | **-1.38 %** |

So `Up` rises towards +z and `Down` falls towards +z. For comparison, the same measure on the flat pieces: `Rail_Track_25`
0.529 .. 0.669, `TrackE_25` and `TrackE_8` 0.806 .. 0.945. The low end of `Up`/`Down` joins the plain set with a
0.038 m step; the high end is 0.59 m above the plain set and 0.31 m above the `E` set, and the low end is 0.24 m
below the `E` set: **the grade pieces do not join the `E` set at one height** (the `E` deck is 0.277 m above the
plain deck). The plan's "grade per piece ≤ 0.5 %" cannot be met by these four: the smallest is 1.38 %.

### `Rail_Track_Passing_10`, `_25`, `Rail_Track_SP`

`Passing_10` (10 m) and `Passing_25` (25 m) have **only `map1`/`map2` (on the centre line, z ±5 and ±12.5)** and the
same width as a straight: from the models alone they are straights that differ from `Track_25` in the roadway
and geometry, and **their use as a passing loop cannot be determined from the models**. `SP` is 7.93 m long, same
width, one centre line; **the design's "SP = crossing of two rails" is not supported by the model** (no second
axis, no `map3`). There is no diamond-crossing piece in the archives. A rail-over-rail crossing therefore needs
a bridge (`Rail_Bridge_*`), not a crossing piece.

## 4. Bridges

All five rail bridges have a Roadway LOD and all of them except `Rail_Bridge_15_3tracks` have `map1`/`map2`.

| Model | box (x, z) | `map1` | `map2` | span (end to end) | notes |
|---|---|---|---|---|---|
| `Rail_Bridge_15` | 9.23 × 14.48 | 0.032, -7.563, -7.238 | 0.032, -7.563, 7.210 | 14.45 m | straight |
| `Rail_Bridge_15_Curve` | 9.23 × 14.65 | 0.328, -7.563, -7.075 | 0.034, -7.563, 7.275 | 14.35 m | the ends are 0.29 m apart across; the turn angle is not measured |
| `Rail_Bridge_15_End` | 8.69 × 15.09 | 0.009, -7.563, -6.921 | 0.009, -7.563, 7.478 | 14.40 m | asymmetric about the origin (ramp end) |
| `Rail_Bridge_15_3tracks` | 19.53 × 14.44 | none | none | 14.4 (box) | three tracks wide, no end points |
| `Rail_Bridge_40` | 11.58 × 49.67 | 0.002, 3.343, 19.986 | 0.002, 3.343, -22.104 | 42.09 m | the roadway also holds lower plates at z ±24.8 |

- **Deck height.** For the `15` family the points are at `y = -7.563`, the **bottom of the bounding box** (the
  base of the piers, ±7.577), and the Roadway LOD (the deck) is at `y = 6.25 .. 6.55`: the deck is **13.8 to 14.1 m
  above the points** (`Rail_Bridge_15`: 6.246 to 6.549). For `Rail_Bridge_40` the points are at `y = 3.343` and the
  Roadway deck at `y = 4.015` (0.67 m above them), with a second roadway level at `y = 8.17` (the truss).
  Whether the points are the ground contact and the piers stand on the terrain, or the whole model is hung at the
  points, is **not determinable from the files**; to be seen on the first build.
- All bridges are in `structures_rail.pbo` (there are no bridges in the bliss archive).
- The bridge ends are `map1`/`map2` on the centre line; bridge-to-track joints use them like track ends.

## 5. Crossing, line break, platform, signal, barrier, pole, station models (names for classification)

None of these carries `map1`/`map2` (except `Rail_LineBreak_Small`): they are placed by position and yaw. Axis z along
the track.

| Class | Models | Size (x × z, height) |
|---|---|---|
| Level crossing block | `Rail_Crossing_Block_10`, `Rail_Crossing_Block_25` | the visual LOD is **one box**, 3.28 m wide (x ±1.64), y ±1.058, z -4.378..4.679 (10) and -7.405..7.157 (25); the Roadway LOD is the same box; no rails or sleepers. The 9.49 m width exists only in 4 unnamed memory corners (x ±4.747, z ±5.0 / ±12.5) and the bounding box |
| | `Rail_Crossing_Block_Small` (bliss) | 4.08 × 3.95; has the LC LOD and `slopelandcontact` |
| Barrier | `Rail_Crossing_Barrier` | 1.39 × 1.00, 6.17 high; no roadway LOD |
| Line break (end of line) | `Rail_LineBreak_Concrete`, `Rail_LineBreak_Iron`, `Rail_LineBreak_Small` | 9.49 × 7.19, 9.49 × 8.70, 2.11 × 3.01 |
| Platform | `Rail_Platform_Start`, `Rail_Platform_Segment`, `Rail_Platform_Cross` | 3.77 × 6.16, 3.77 × 6.57, 3.77 × 11.12; height ±0.569 (1.14 m); the walkable top at `y = 0.569` |
| Signal | `Rail_Signals` | 1.00 × 1.40, 8.0 high; no roadway |
| Poles | `Rail_PoleF`, `Rail_PoleT`, `Rail_PoleTT1`, `Rail_PoleTT2` | 2.43, 6.19, 26.93, 26.93 across; 9 to 12 m high; no roadway |
| Buildings | `Rail_Station_Big`, `Rail_Station_Small`, `Rail_Warehouse_Small` | 28.1 × 15.8, 18.1 × 9.9, 18.4 × 8.5 |
| Other | `Rail_ConcreteRamp` | 16.8 × 48.0 (a ramp, 2.75 high) |

- A crossing block is **not a track piece**: it is a plain box 3.28 m wide, 2.12 m high, shorter than its name (9.06 m
  and 14.56 m long), with the top at y = 1.058, just above the rail tops of the `E` pieces (about 0.95). It most
  likely is a **drivable overlay laid on top of a straight** (road surface across the rails), **not a replacement**
  for it; to be confirmed in game. It has no end points; place by position and yaw over the straight.
- Platforms: the segment's walkable top is 5.39 m long (z -2.688..2.704) inside a 6.57 m box; `Start` has a ramp
  descending from `z = 0.378` to the end and a flat top of 2.7 m; **the pitch at which segments are laid end to
  end (box, top or something else) cannot be determined from the models**; it needs the game.
- The platform and the signal are single objects; nothing in them says on which side of the track they stand (they
  are asymmetric: a platform has its edge at x ±1.887, and the 9.49 m wide bed is at the other model). The side is
  chosen by the pose.

## 6. Water

### Rivers, streams (`water.pbo`, `Streams\`)

`river_24_{6,12,24}`, `river_24_24_{L10,R10,L30,R30}`, `stream_14_{6,12,24}`, `stream_14_24_{L10,R10,L30,R30,L45,R45}`,
`stream_14_16_{L45,R45,L90,R90}`. LODs: visual (`0`), memory (`1e15`, **one** point), roadway (`3e15`). **No
end points:** the only memory point is `sound_waterstream_1` (a sound position). The fit uses the bounding box
(the fallback in the design):

| Piece | width (x) | length (z) | notes |
|---|---|---|---|
| `river_24_6`, `_12`, `_24` | 24.00 | 6.03, 12.01, 24.00 | the visual is **3 faces: a flat top at `y = +0.07` and a 3 m skirt down to `y = -0.07` at each end** (`river_24_12`: top z ±3.007, skirt to ±6.007) |
| `river_24_24_L10`, `R10` | 24.3 | 13.22 | curved; entry edge square at z = -3.612 with a 3 m skirt; end points not given |
| `river_24_24_L30`, `R30` | 26.25 | 27.31 | likewise |
| `stream_14_6`, `_12`, `_24` | 14.00 | 6.03, 12.01, 24.00 | |
| `stream_14_24_{L,R}{10,30,45}` | 14.3, 18.4, 22.0 | 14.0, 27.3, 30.6 | |
| `stream_14_16_{L,R}{45,90}` | 18.4 | 21.1, 18.4 | |

For the curves the second number of the name is **not** the chord (`river_24_24_L10` is 13.2 m along z);
the exit end and its angle are not in the memory LOD. **A curved water piece cannot be chained by end points**
from the models as read here: its exit end needs the deck edge from the visual or roadway vertices (as done for the
rail curves in section 3), which this spike did not do for water. The visual materials: `water_river.rvmat`,
`water_stream.rvmat` (both in `dz\water\streams\data\`).

### Streambeds (`Streambed\`)

The ground is in the **file name**, not in a folder per ground: `water.pbo` holds
`Streambed\streambed_<ground>_<shape>.p3d`, with the ground `sand`, `moss` or `leaf`. The shapes of `sand` are
`long_curve_left`, `long_curve_right`, `long_snake`, `long_straight`, `short_arrow`, `short_slanted`,
`short_slanted_inv`, `short_straight`; `moss` and `leaf` have the same eight, and `long_curve_left`,
`long_curve_right` and `long_straight` of those two also as `_2` (`streambed_moss_long_straight_2`), which is the same
piece and adds no shape. That is 30 beds. Boxes: long straight and snake 14 × 24 m, short straight 14 × 12 m,
`long_curve_left/right` 21.1 / 21.5 × 26.9 / 27.3 m, short arrow 6.0 × 11.9 m, short slanted 6.7 × 11.9 m. The beds
have **no end points**: memory points are `sound_waterstream_1`/`_2` only (and `boundingbox_offset` on
`short_slanted`). The ends come from the bounding box (14 m wide straight pieces: centre line at x ≈ 0, ends at
z = ±12 or ±6). The stone groups are beside them, `Streambed\misc\stones_<ground>_{bar,bar_curve,group_N}.p3d`:

| Stone group | box x × y × z (m) | what it is |
|---|---|---|
| `_bar` | 10.61 × 0.81 × 5.87 | flat slab |
| `_bar_curve` | 9.55 × 0.81 × 8.22 | flat slab |
| `_group_1` | 3.87 × 0.71 × 4.37 | low boulders |
| `_group_2` | 3.32 × 1.96 × 3.58 | boulders |
| `_group_3` | 4.05 × 2.10 × 4.81 | boulders |

The groups have the placement `slopelandcontact`, the slabs have not: **the game tilts a group to the slope itself, on top
of the tilt in the world file** (seen in the game: groups written with the tilt of their slope stood about twice as steep,
their upper stones in the air). A group is therefore written level, a slab with its tilt. The world file places the middle of the
box, which lies over the author's zero (the ground line) by 0.01 m (`_group_1`), -0.05 m (`_group_2`), -0.35 m (`_group_3`)
and -0.10 m (the slabs).

**The `_water` proxies.** There is **one proxy per shape**, eight in all, under `Streambed\Proxy\`:
`streambed_<shape>_water.p3d` (`streambed_long_straight_water`, …). Their names carry **no ground** — the moss, leaf
and sand beds of one shape share the one sheet — and `streambed_<ground>_<shape>_water` is **not** in the archive. The
bed that carries it puts it in its own visual LOD. The proxy is a flat slab
of **three faces with the material `dz\water\streams\data\water_streambed.rvmat`** (a water material, like
`water_river.rvmat` and `water_stream.rvmat`): in `streambed_long_straight_water` it spans z -9.98..10.00 at
`y = 0.28..0.34` (the bed's box is 24 m long; the bed puts the proxy at `y = 0.46`). So the proxy **is a water
surface of the streambed's width and about 20 m**, shorter than the piece. In game it **is** water, for the eye and for
the engine's water query (section 9.5). All eight proxies have only a visual LOD. The `short_slanted` pair: proxy x offset 0.63.

### Lakes and ponds (`water.pbo`, `Ponds\`; bliss: `ponds\`, `river\`)

- `lake_50x50`: **52 × 52 m** plane (x, z ±26), visual with 514 vertices / 256 faces (a 16 × 16 grid), flat at
  `y = 0` (zero thickness), material `dz\water\ponds\data\water_lake.rvmat`, geometry, memory (4 corner
  points, unnamed) and roadway LODs. No named memory points. `pond_50x50` (same size) and `pond_severogd_novo_down`
  (85.7 × 134.8) are also planes.
- Chernarus-style ponds: `pond_big_N_N` (66), `pond_big_N_N_moss` (54), `pond_small_N` (26), `pond_small_N_moss` (20),
  `pond_big_LY_N` (11, 50 × 50): bounding boxes of 10.4 to 105.2 × 14.0 to 80.6 m (big) and 57.2 to 60.2 × 57.2 to
  63.1 m (small); their memory points are leftover selection names (`\dz\structures\pond\pond_big_37_01.001`),
  not ends.
- Bliss (Livonia): `enoch_50x50`, `_clear`, `_moss` (50 × 50 m; **a different size from the Chernarus plane**),
  `enoch_{sitnicke,grabinskie,wolisko,jantar}_N` (178 models, 50 × 50 m each), `enoch_male_N` (4, 19 to 37 × 28 to
  40 m), `river\enoch_river_N` (**804** model pieces, 0.19 to 92 × 0.14 to 61 m, one per bend or section of the
  Livonia river; no named memory points).
- **Can planes be scaled and rotated, and do overlaps render?** Yes, all three, measured in game (section 9.6). The
  plane is flat, 52 × 52 m, 16 × 16 faces.

## 7. Summary of what is not determinable

1. What `_lc` does in the engine (the files only say: an extra land-contact line and `placement = slopelandcontact`).
2. The branch tangent of the turnouts (and that `TrackE_TurnOutR` has a wrong `map3`, section 3).
3. Joint heights between pieces and sets (the `y` of the points is not one reference).
4. The bridge ground contact (point at the pier bottom for the `15` set).
5. The platform segment pitch, the use of `Passing`, `SP`, `LB*`/`LE*`.
   Náves does not use `Rail_Track_Passing_*`: a passing loop is two turnouts and ordinary fitted track between them; the
   Passing pieces are left for the game check (Task 12).
6. Exit points and angles of the curved river and stream pieces. (The curved streambeds are in
   section 9.7; the streambed proxy and the scaling of water planes were answered in game, section 9.)
7. Which small-set curve direction a mirrored placement would give.

## 8. Heights of the track models, and how deep Náves sinks them (ruling R38)

Measured with the same ignored test (visual LOD extents, y up, origin in the middle of the bounding box). The game check of
2026-12-12 showed the pieces standing on the ground like a model on a table: too wide and not part of the landscape.

| Model | visible y range | what is there |
|---|---|---|
| `Rail_TrackE_25`, `_8`, `_2`, `_4`, `_40` | -0.353 .. 0.989 | ballast: flat top and sleepers at 0.806 (|x| < 0.95), flanks falling to -0.353 at x +-4.19 (1.16 m over 3.24 m); rail heads at 0.945 (roadway LOD), 0.989 (visual) |
| `Rail_TrackE_L25_10` (curves) | -0.343 .. 0.999 | the same profile |
| `Rail_TrackSmall_3m`, `_10m`, `_20m` | 0.064 .. 0.167 | sleepers and rails only, no ballast; the bounding box (y +-0.167, x +-1.053) is wider than the visible part (x +-0.59) |
| `Rail_Crossing_Block_10`, `_25` | -1.058 .. 1.058 | a box 3.28 m wide, 2.116 m high, centred on the origin |
| `Rail_Crossing_Block_Small` | -0.270 .. 0.270 | a crowned slab |
| `Rail_Platform_Segment` | -0.565 .. 0.565 | top 0.569 |

Náves holds the ground of the bed at the height of the rail's profile and places the models **`RAIL_SINK_M` = 0.50 m** (standard
set) or **`RAIL_SINK_SMALL_M` = 0.08 m** (small set) below it. With 0.50 m the ground stands at 0.50 m of the model: the sleepers
and rails (0.445 m) show, 0.31 m of ballast shoulder is left, the lower three quarters of the flank are buried, and the ballast
is 3.6 m wide at the ground instead of 6.4 m. The small set's sleepers (0.068 .. 0.1 m) sit at the ground; the rail heads stay
0.087 m above it. Platforms, signals, barriers and line breaks stand on the same profile and sink the same depth, so they keep
their height against the rails. Bridges are not sunk, but they are placed with their rail top (`RAIL_TOP_Y` = 0.945 m on the track pieces) where the track's rail heads stand, 0.445 m above the profile (`RAIL_HEAD_ABOVE_PROFILE_M`), so that track and bridge meet without a step; the structure hangs `RAIL_BRIDGE_HANG_M` (0.555 m) below the profile in the clearance rows. `Rail_Crossing_Block_10` and `_25` (and the small block) stand like the track, at the rail's profile less the
sink of their set, so their top (1.058 m, small 0.27 m) is 0.11 m above the rail heads. The **road** is held at that top
(`crossing_rise_m`: 0.558 m above the rail's profile, 0.19 m for the small set) so that it is drivable, and the bed is raised the same
amount over the width of the road. The joint height solve ties the road that far above the rail; the grid height solve has one ground,
so there the road and the rail meet at one height and the track is let down under the block by the same amount instead.
The bed is 5.0 m wide (9.5 m for two tracks): the 3.6 m of ballast and a shoulder of 0.7 m on each side (ruling R49).

## 9. Water pieces in the game (the spike of Task 1 of the water plan, 2026-12-20)

How it was measured, and what each answer rests on. Every item is marked **measured in game** (a DayZ 1.30 server and
the client, headless), **read from the engine's placements** (the engine's own report of Chernarus' objects, not the
WRP file) or **not determined**.

**Method.** A throw-away mod (not in the repository) gives the models classes (`HouseNoDestruct` with `model =` the
water model's path; only the streambeds and `pond_50x50` have classes in the install, the river, stream and lake
models have none) and a server script spawns them with `CreateObjectEx`, `SetOrientation` and `SetTransform` on a
flat, perfectly level stretch of Chernarus (140.0 m, around x 12100, z 12700), at a height above the ground chosen per
piece. There is no trench: a piece standing `d` m above the level ground is the same as a water surface `d` m over
a bed. The depth is the engine's own: `HumanCommandSwim.WaterLevelCheck(player, position)` returns the total water
depth at a point and the depth at the character; it was sampled on grids of 2 m by 4 m around each piece and read
for the player after teleports onto chosen points (`IsSwimming()`, `GetCurrentWaterLevel()`,
`DayZPlayerUtils.CheckWaterLevel`), on the server and in the client, which agreed within 0.07 m. Photographs: noon, clear
weather, a static camera, eye level and from above (not kept in the repository; the numbers in "photograph 11" and so
on are the spike's file numbers). The engine counts the spawned pieces as water without being told
anything else: the query reports depth over a spawned `river_24_24`, `stream_14_24`, `lake_50x50`, `pond_50x50` and
over a streambed's `_water` proxy.

### 9.1 What Chernarus does (read from the engine's placements)

The engine's object list of Chernarus (the whole map, scanned in 400 m tiles by a server script; 660 `river_24_*`,
460 `stream_14_*`, 27 `lake_50x50`, 294 `pond_50x50`, 1 682 streambed pieces, 572 stone groups; the counts agree with
the 2026-11-28 reading of the WRP in spec 4.2). The three axis lengths of every object's matrix, from the 3 by 3 part
of `GetTransform`:

| Model | Objects | Scale per axis | Non-uniform | Tilt p50 / p90 / max |
|---|---|---|---|---|
| `river_24_*` | 660 | 1.00 to 1.03 | **none** | 0.9 to 1.9 / 2.9 to 7.1 / 8.3 degrees (by model) |
| `stream_14_*` | 460 | 0.63 to 1.16 (`stream_14_16_L90` up to 1.58) | **none** | 0.2 to 5.3 / 4.2 to 9.4 / 39 degrees (by model) |
| streambed pieces | 1 682 | 0.51 to 1.55 | **none** | |
| `lake_50x50` | 27 | 1.00 | none | 0 / 0 / 0.5 degrees |
| `pond_50x50` | 294 | 0.59 to 1.00 | none | 0 / 0 / 6 degrees |
| `stones_*` | 572 | 0.56 to 1.38 | the `_group_` ones: up to 36 % between the axes | |

So **Chernarus scales every water piece uniformly** (all three axes, x, y and z the same). Across-only scaling is not
used by the game's own map. The lowest scale of a stream in Chernarus is 0.63 (a `stream_14_24_L45`; 0.63 of 14 m is
8.8 m). Pieces are tilted with the river (river p50 about 1 degree, up to 8; stream up to 15 degrees in steep reaches, one
`stream_14_6` at 39).

### 9.2 The vertical reference: where the water is against the model origin

**Measured in game.** The water level of the engine's query, minus the piece's origin height, over flat ground, mean
over the samples that are clearly in the water (depth over 0.3 m); the spread between points is 0.02 to 0.08 m and
the level also moves by about 0.1 m in time (a wave term), so these are means to +-0.05 m:

| Piece | water level above the origin | model's top (section 6) |
|---|---|---|
| `river_24_24` | +0.17 m | +0.07 m |
| `stream_14_24` | +0.09 m | |
| `lake_50x50`, `pond_50x50` | +0.10 m | 0 |
| streambed `_water` proxy (any ground) | +0.34 m | proxy at +0.28 .. +0.34, the bed puts it at +0.46 |

So the water surface is **0.1 to 0.2 m above the origin of the model**, not at it: put the origin of a river or lake
piece 0.1 m under the level the water is to have, and the streambeds 0.34 m under it. Uniform scaling did not change this
(0.63, 0.5 and 0.4 gave +0.12, +0.18 and +0.12 m, all inside the spread). Pitching the piece tilts the water level
with it: at 6 degrees the depth along a `river_24_24` grew 0.105 m per metre (tan 6 degrees = 0.105), at 1.5
degrees a 24 m piece rose 0.63 m. A positive pitch (`SetOrientation` yaw, pitch, roll) raises the +z end. The water is
only where the piece is: the query shows no water outside its footprint (the river's 24 m by 24 m, the stream's 14 m by
24 m; a one-sample border of 2 to 4 m is the grid).

### 9.3 Swim depth, wading (measured in game)

A player teleported onto the bed of a piece, at depth `d` (total water depth at the feet, the character's depth is 0.05 m
less):

| `d` | state | note |
|---|---|---|
| up to 0.4 m | `EWaterLevels` 0 (low: ankles, calves) | |
| 0.55 to 0.95 m | 1 (crouch: knees to thighs) | the step lies between 0.44 and 0.55 m |
| 1.0 to 1.48 m | 2 (erect: waist to chest) | the step lies between 0.99 and 1.02 m |
| **1.50 m and more** | **swimming** (`IsSwimming()`, `GetCurrentWaterLevel()` caps at 1.5) | |

The swim threshold is **1.5 m of water depth**, the same for river, stream, and lake (river: 1.48 m walks, 1.50 m
swims; lake: 1.40 m walks, 1.53 m swims; stream: 1.33 m walks, 1.63 m swims). With the wave term (+-0.1 m) a lake at
1.38 to 1.47 m swam once, so the practical limit is 1.5 m with +-0.1 m. There was **no hysteresis**: a player who swam
a moment before and was put at 1.25, 1.22, 0.9, 0.8 and 0.55 m depth stood and walked at once. **The player wades in the
stream** like in the river: a stream deeper than 1.5 m is swum in as well, there is no separate rule for it. A
stream the player must be able to cross on foot is therefore at most about 1.2 m deep (1.0 m: waist-deep). If the
channel figures of the corridor model are water depths, the river's 2.0 m swims and the stream's 0.6 m and the creek's
0.4 m wade.

### 9.4 Scaling of the stream (measured in game)

- **Uniformly** (`SetTransform` with the three axes scaled alike, or `SetScale`): 0.63, 0.5, 0.4, 0.3, 0.2 spawn,
  render and carry water, the water as wide and as long as the scaled piece (0.63: 8.8 by 15.1 m; 0.5: 7 by 12 m; 0.4:
  5.6 by 9.6 m; 0.2: 2.8 by 4.8 m). The length shrinks with the width, so a stream piece scaled to a narrow creek is a
  short piece too. This is what Chernarus does.
- **Across only** (the x axis of the matrix scaled, y and z kept): the engine takes it, but **only a local matrix is
  honoured**. An object made on the server and sent to the clients arrives with one number (`GetScale()` reports the
  root mean square of the three axes: 0.894 for an across scale of 0.63), so the client draws it 0.894 times as wide
  *and as long* (12.5 by 21.5 m, measured in the photograph); the server's own water query was as narrow as the matrix
  says (u +-4, +-2 and +-2 m on a 2 m grid for 0.63, 0.5 and 0.4), so the client's picture did not agree with it. An
  object made *on the client* with the same matrix drew the right shape and gave the right water: 0.63, 0.5, 0.4, 0.3
  and 0.2 gave water of 8.8, 7, 5.6, 4.2 and 2.8 m (nominal; the query on a 1 m grid found +-4, +-3, +-2, +-2 and
  +-1 m), full length, clean rectangles in the photographs, 1.1 to 1.25 m deep at an origin 0.8 m over the ground. **The lowest scale that works is not limited by the model: 0.2 (2.8 m) across worked and
  looked right**, and Chernarus uses no less than 0.63 (8.8 m). The vanilla map's WRP carries a full matrix per object,
  as the local test did; whether a non-uniform WRP matrix is honoured in the world is **not determined** (the spike made
  no WRP). Plan Task 6 therefore either keeps scaling uniform (shortens the piece with the width, as Chernarus does) or
  needs a WRP test before it relies on an across-only scale.
- A stream at 0.2 or 0.3 (a creek of 2.8 to 4.2 m) still gets a wading depth, so below the 14 m of the model the
  stream/streambed choice of the plan is a matter of look and length, not of function.

### 9.5 What the `_water` streambed shows (measured in game)

A streambed piece (sand, moss, leaf; `long_straight` tried) shows a **sheet of shallow water over the bed** (a dark
bed with stones piled at both ends and bright water glints over it; photographs 07 and 16), and the engine's water
query counts it: depth 0.30 to 0.46 m at 0.34 m over the bed's origin, over a patch of about 12 m by 16 to 20 m, less
than the piece's box, with an across scale of 0.5 narrowed to the same extent (u +-2). It is wading depth
(level 0, ankles to calves). With the bed's origin 0.3 m under the ground the proxy lies 0.04 m over it: the picture
still showed the dark bed with some glints, and the query found at most 0.14 m of water (in hollows). The sand, moss
and leaf beds gave the same water level (+0.34, +0.35, +0.34 m) and looked alike, the moss one a little darker. The
beds are slabs standing on the ground, not hollows: a bed placed in a carved channel needs the channel as deep as the
water it is to hold.

### 9.6 Lake planes (measured in game)

- **Rotation:** a `lake_50x50` at 30 degrees yaw renders as the turned square, and its water covers the turned square
  (257 of 882 grid points). A plane may be turned as is wished.
- **Scale:** at a uniform 0.5 it is 26 by 26 m (water on 98 grid points, u +-13) and renders like the large one,
  with the same level offset. A plane scales uniformly (across-only was not tried on a plane).
- **Overlap:** two planes at the same level overlapping by 10 m render as one seamless surface (photograph 12) and the
  query gives one level over the overlap (142.5 to 142.6 m on both sides and over the overlap, no doubled depth, no
  seam). Two planes 1 m apart in level overlapping by 10 m: the water level over the overlap is the **higher** plane's, the lower
  one's water ends under it, and the picture shows a step edge (photograph 11). So adjacent planes at one level join
  without a seam, and a lake made of tiles needs the tiles at one level or accepts the step.
- `pond_50x50` behaved as `lake_50x50` (level +0.10 m, 52 m wide).
- **Shore:** the ground under a plane's edge is faded into the water with a soft line wherever it lies under the
  surface (photographs 12 and 13): no extra shore models were needed to look right.

### 9.7 How Chernarus lays its streambeds (read from the placements and in the game, 2026-12-25)

Figures over the 1 496 `streambed_*` pieces and 572 stone groups of `chernarusplus` that were matched with the terrain; the ground
figures are for `long_straight`. Percentiles unless it says otherwise.

| What | Figure |
|---|---|
| scale (uniform) p1 / 10 / 50 / 90 / 99 | 0.64 / 0.76 / 1.0 / 1.08 / 1.26 |
| pitch, without its sign, p50 / 75 / 90 / 99 / most | 1.9 / 4.8 / 7.9 / 16.5 / 23.7 degrees |
| sideways lean p50 / 75 / 90 / 99 / most | 0 / 0.2 / 0.6 / 3.2 / 7.0 degrees |
| ground over the piece's origin, median, on the line | -0.12 m |
| the same 2, 4, 7 and 10 m to the sides | +0.5, +1.3, +2.3 and +2.9 m |
| width of the water at the middle p10 / 50 / 90 | 2.1 / 3.0 / 3.9 m |
| overlap of a straight with the next straight p10 / 50 / 90 | 1.9 / 2.7 / 3.7 m |
| turn between them p50 / 75 / 90 | 1.3 / 10.5 / 41.9 degrees |
| height difference where they meet p50 / 90 | 0.12 / 0.31 m |
| ends with no next piece | 8 % |
| corners of a slab in the air | 0.3 % |
| ground | leaf 642, sand 458, moss 396 |

- **The stream is a V in the ground**, about 0.5 m of rise in the first 2 m to each side and 2.3 m at the slab's edge. Only the middle
  3 m of the 14 m slab are seen, the rest lies in the banks. Stones are piled where two pieces meet.
- **The tilt is in the world file.** A streambed has no `slopelandcontact`; the file's pitch is that of the ground (ground of 3 to 8 degrees: 4.9
  against 4.8, 8 to 15 degrees: 10.0 against 10.0), so the game adds none of its own.
- **There is no example for steep ground**: nothing over 24 degrees. (The 40 degrees given elsewhere for a p90 are wrong.) In
  Náves's own maps streambeds of up to 60 degrees (now up to 66), tilted sideways too, were looked at in the game: they lie in the slope like a
  mountain stream.
- **The model:** the box centre, which the world file places, is 0.46 m (long) and 0.42 m (short) below the author's zero. The slab's flat top lies
  0.2 m over the centre, its water 0.34 m. The last 2 m at each end bend down by about 0.6 m, and the water is flat over about 20 m of the long
  piece; 8 m for the short one. The stones lie within 2.5 m of the middle.
- **The shapes beside the straight ones** (the vertices of the models, read with dayzmake 2026-12-25; metres in the model's
  own axes, z along the stream):

| Shape | What it is |
|---|---|
| `short_arrow` | straight and symmetric, 6.0 m wide and 11.85 m long, its corners cut off; the same profile along as `short_straight` (8 m flat, 2 m bent down at each end), the box centre 0.45 m below the author's zero, water 6.0 x 11.12 m |
| `long_curve_left` | enters at (0, -12), turns by about 45 degrees and leaves with its middle at about (9.1, 10), 14 m wide all along; `_right` is taken to be its mirror image (not measured) |
| `long_snake` | a straight 14 x 24 m slab, only its stones wind |
| `short_slanted` | 6.7 m wide, its stones and water shift to one side by about 2.6 m; `_inv` is taken to shift to the other (not measured) |

  A curve turns by one angle only and is as wide as the straight slab. Náves uses the arrow and leaves the curves out: the turns
  between its straight pieces are smaller than those of Chernarus (p75 and p90 10 and 22 degrees against 10.5 and 41.9).

### 9.8 What is left open

- Whether a non-uniform WRP matrix (across-only scale) is honoured in a world: **not determined**, no WRP spike was made.
- The exit points and angles of the curved `river_*` and `stream_*` pieces (item 6 of section 7): **not determined**, this
  spike only used straight pieces. The curved streambeds are in section 9.7.
- The visible water surface against the query's level: the 0.1 to 0.2 m above the origin is the query's value; the
  distance of the rendered surface from it was not measured separately.
- Stream and river flow (the visual shows ripples, nothing flows): not in the plan's questions.

