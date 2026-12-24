<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>

SPDX-License-Identifier: AGPL-3.0-or-later
-->

# Railways: measured and checked in the game

The rail stage of `docs/superpowers/plans/2026-12-05-naves-railways.md` (spec
`docs/superpowers/specs/2026-11-28-rail-and-water-design.md`, sections 5.x) is built. **It is on since this commit**
(`naves_core::rail::RAIL_ENABLED = true`, the maintainer's decision of 2026-12-13, spec 5.9), so a build lays railways;
this note was written while the stage was off, and its figures stand as measured. It records what was measured on the
Berchtesgaden example, what the game check showed, the design rulings a later reader needs, and what was open before the
switch was turned on; the manual names the items of section 5 that stayed open as known limits
(`docs/manual/src/troubleshooting.md`, "Railways").

All figures are for the example at `terrain_size` 2048 (horizontal and height scale 1:2), rail stage on, measured
with `cargo run --release -p naves-export --example road-analysis 2048` and `NAVES_RAIL=on`, `NAVES_RAIL_ONLY=1`,
`NAVES_HEIGHT_SOLVE=joints|grid` (runs `b12d9`, the branch after ruling R65, Task 12d).

## 1. Rail off: road-only builds are unchanged

The rail stage must not change a build while it is off (spec 5.9). Checked in two ways:

- `crates/naves-export/tests/generate.rs` `with_rail_off_the_build_is_unchanged`: a fixture with and one without a
  railway, both built with the stage off, give the same heightmap, surfaces, features, findings, warnings and every
  file of `build/` byte for byte (`report.json` without its `osm` inventory).
- A build of the example on `main` (124a764e) and on the branch at 1e38e2cc (with the fix of the final review's C1, see below; the four later fix commits
  were read as not changing rail-off output, not re-run),
  rail off, joints solve, 2048: byte-identical dumps of every object (id, model, position, yaw, scale, height), every
  feature, finding, warning, piece check, bridge fit and span, and identical heightmap and surface grids (22753 objects,
  7894 findings). Wall time 916 s on main, 806 s on the branch. **The grid solve was not compared** this way (it is
  opt-in).

The final review found one difference before that: `highway=unclassified` (needed for the barrier rule) had been made
an attribute that cuts stretches, so a tertiary road that goes on as an unclassified one became two stretches, also
with rail off. It is now kept per segment; a stretch is unclassified only when all of it is
(`a_tertiary_road_going_on_as_an_unclassified_one_is_one_stretch`).

Intended rail-off changes (in the CHANGELOG): the catalog reads the two rail archives (the cache is rebuilt once;
a missing or damaged rail archive is a warning only of a build with the stage on); `structures_industrial.pbo` is
unpacked for `binarize` when a culvert pipe is placed (that was a latent bug on main); the grid solve prints one more
progress line; the project file and MCP accept `[rail] max_grade`; MCP's rule filter knows the rail rule ids.

## 2. Measured (b12d9, rail on)

OpenStreetMap in the window: 2.839 km standard-gauge track (+ 0.017 km on bridges), 0.085 km narrow gauge (0.025 km
on a bridge), 2.531 km abandoned trackbed.

| | joints | grid |
|---|---|---|
| track km / trackbed km | 2.938 / 2.482 | 2.938 / 2.482 |
| track pieces (per km) | 277 (94.3) | 277 |
| pieces left out (R63/R65) | 11 | 11 |
| max grade / max grade change | 0.0400 / 0.0050 | 0.0423 / 0.0334 |
| bed cut / fill m³ | 16 780 / 16 524 | 9 077 / 33 311 |
| level crossings (with block) / separated | 3 (3) / 3 | 3 (1) / 3 |
| rail bridges | 2 | 2 |
| signals / platforms / buffer stops / turnouts | 30 / 2 / 2 / 0 | same |
| widened curves (max move) | 6 (9.23 m) | same |
| moved for clearance to roads | 7.75 m; 41 short runs before, 42 after | same |
| `rail_gap` / `rail_kink` | 10 / 2 | 10 / 2 |
| `rail_piece_on_road` / `road_rail_conflict` | 14 / 53 | 14 / 45 |
| `rail_switch_plain` / `rail_bridge_not_built` / `rail_in_water` | 7 / 2 / 1 | 7 / 2 / 1 |
| `rail_level_crossing_step` | 0 | 2 |
| `road_not_drivable` (rail off: joints 179, grid 230) | 185 | 288 |
| objects | 23 080 | 23 076 |
| wall time (rail off: about 840 s) | 1225 s | 1263 s |

Fit rules chosen: standard set straights 39.69, 25.00, 7.99, 3.99, 1.99 m (the catalog's measured lengths), narrow set
20, 10, 3 m; no overlap, lateral tolerance 1.0 m, end closure 0.02 m (0.5 m slack only at mid-line ends whose next
stretch is plain track, R20/R28). Arcs used: standard L/R 25 m at 5 and 10 degrees, L/R 30_20 (20 m, 10 degrees);
narrow 7, 15 and 30 degrees on 10 m.

R65 kept 24 pieces (369 m of the main line 1343869452) that lie on a road surface over a longer run, and reports them
(`rail_piece_on_road`, "kept"); 11 pieces in short runs or at dead ends are left out.

## 3. Checked in the game

Two game checks with `tools/ingame-check` (headless client against a local server, rail stage switched on only in the
working tree of the build): Task 12 Step 2 (drape against pitch) and the re-check after Task 12d.

- **Grades:** track does not drape: flat pieces on the 4 % grade made 0.3 to 0.8 m stairs. Pieces are now pitched
  along their own grade (`PITCH_PIECES = true`, R37), including pieces the fit lays turned round; the re-check shows
  continuous track without steps.
- **Bed:** pieces sink `RAIL_SINK_M` into a 5.0 m (double 9.5 m) bed (R38, R49): ballast partly buried, sleepers show,
  still slightly broad on straights.
- **Distance to roads:** partly met. Where the line could move there is grass or a slope between bed and road; where it
  could not, the ballast flank touches the asphalt (the reported `road_rail_conflict` runs).
- **Platforms:** the two placed platforms stand flat beside their track with nothing overlapping; the two reported sites
  correctly have none.
- **Level crossings:** crossing A is right (block flush with the road, barriers on both sides, road level over the
  rails). Crossing B: the block sits at the end of a road bridge (OSM bridge 788287708 ends 2.0 m from the block, R62),
  with a truss over the track end and an untextured ground wedge. Crossing C (narrow gauge): pieces lay on the road and
  one slab stood on edge, now left out (R63/R65).
- **Bridge ends:** no step; ballast and bed continue under the end piece.
- **Abandoned trackbed:** a gravel path that crosses roads with no block or barrier.
- **Defects still seen:** the yard end with its buffer stop partly sunk into a road junction (since moved back off the
  road, R64/R65, not seen in the game again), the two tracks of the station loop overlapping near the plain switch
  (R32), jagged ballast edges in sunk curves, two 8.2 degree kinks.

## 4. Rulings a later reader needs

Process rulings (order of work, dispatch, review) are left out. Spec numbers refer to the rail and water design.

| Ruling | Decision |
|---|---|
| R2 | Rail rows in both height solves, the joint profile and the grid solve. |
| R3 | With rail off no rail-derived feature (also not the trackbed path) reaches the build. |
| R4 | The road fit golden was made from main's code before the fit changed. |
| R6 | The constant-grade Up/Down pieces are not used; grade is carried by pitched straights. |
| R7 | The rail stage places track itself (no plan task did); heights from the profile since Task 6. |
| R8 | Straights under 0.5 m or not finite are ignored by the fit. |
| R9 | Rail stretches chain forward over degree-2 joins (start = previous end pose); drift stays within the tolerance. |
| R10 | One joint height solve for roads and rails together, rails after the roads in the index space. |
| R11 | `PITCH_PIECES` switch; heights of pieces from the profile. |
| R13 | A crossing inside a road junction piece is level and tied, without block or span; only a road bridge separates. |
| R14 | `rail_level_crossing_step`: a level tie broken by more than 0.1 m; no block there. |
| R15 | Platform length 60 m when OSM has none, not scaled. |
| R16 | No Passing pieces; a passing loop is two turnouts and plain track. |
| R18 | Rail curves tighter than the set allows are widened outward before the fit (earthwork follows). |
| R20, R28 | 0.5 m end slack only where the next stretch is plain track or a switch port; else 0.02 m. |
| R21 | Widening aims at 0.97 x the tightest arc radius. |
| R22 | Inward widening as a fallback when no outward candidate fits. |
| R23 | A trackbed keeps the rail profile only within 10 m of the ground; beyond, it is interrupted like a missing bridge. |
| R24 | No extra 20 m trackbed cut at road crossings. |
| R25 | Trackbeds rank below all roads and ask no rail clearance. |
| R26, R27 | Widening candidates that add road crossings are rejected, unless all do: then the false crossings are dropped and reported as "runs beside". |
| R29, R31, R34 | Turnout legs: lead-in up to the capped length with 2 m (1 m + offset after an off-line pose, decaying), the rest 1 m, measured against the OSM line. |
| R30 | No closure needed at a map-edge cut. |
| R32 | At 1:2 the halved yard spacing fits no full-size turnout: 0 turnouts, `rail_switch_plain` reported. Open. |
| R33 | A bridge model overshooting along its line is no deviation; the next stretch starts at the bridge end pose. |
| R33(b), R35 | Grid rows for rail bridge pieces: measured worse twice, not landed. Open. |
| R37 | Pieces pitched along their own grade, joints within 1 cm. |
| R38, R45, R49 | Pieces sunk into the bed; rail top 0.945 m above the profile less the sink; bed 5.0 / 9.5 m. |
| R39, R47, R52 | Clearance from track centre to road edge at least the bed half width + 1.5 m: move the rail and shape earthwork; a finding only if both together cannot. |
| R41 | No block or barriers on an abandoned trackbed. |
| R42, R44, R50, R58 | Crossing blocks placed like the track with their drivable top at the road; the road tied to the block top (or to the rail heads inside a junction piece) in both solves. |
| R43, R48, R54 | Platforms need room beside their track over their whole length: earthwork, move the neighbouring track, else a finding; never an overlapping platform. |
| R46, R51, R53, R61 | Push rules for clearance: placed vehicle roads only, zones by crossing angle, push kept only if the summed shortfall drops and the fit gets no new gaps, kinks or earthwork. |
| R56 | A 10 m lead at plain switches (station loops can move for platforms). |
| R57 | Grid: ties checked on the humped strips; the joint after a bridge end held. |
| R59 | Crossing zone length capped by the crossing angle. |
| R60 | A kink may grow up to 2 degrees if a gap shrinks by more than 0.1 m. |
| R62 | A road bridge never ends within a block's reach of a track; an OSM level crossing wins over an added bridge, an OSM bridge over a level crossing. |
| R63, R64, R65 | No rail piece on a road surface outside a level crossing: a piece counts as on the road when its centre line is inside the surface over 4 m (or a quarter of it); never left out near a crossing, a bridge end or where its profile is more than 1 m off the road; short runs (up to 3 pieces) and dead ends are left out, longer runs kept and reported; buffer stops and track ends pulled off roads. |

## 5. Open before `RAIL_ENABLED` is turned on

1. **Road yielding to an active line** (maintainer): 369 m of the main line keep ballast on a road (R65) because the
   road never moves. Needs a design change.
2. **Narrow-gauge fallback** (maintainer): spec 5.2 lets a narrow-gauge line the small set cannot follow take the
   standard pieces; at crossing C that looked wrong and is now left out (R63).
3. **No turnouts at 1:2** (R32): yard widening or building at 1:1.
4. **Grid 0.13 m crossing steps** at A and B (`rail_level_crossing_step` 2, grid only); the bisect shows they predate
   R65.
5. **R62 at crossing B:** OSM bridge 788287708 ends 2.0 m from the crossing block; the bridge cannot end 6 m clear.
6. **R33(b)/R35, grid rows for rail bridge pieces:** the attempt (each rail bridge piece as a level grid span of 1 m deck
   thickness between its joints, its own strip exempt; `rail_bridge_spans` in `generate.rs`, about 35 lines) raised
   `rail_grade` from 0 to 2 (6.8 % and 273.6 % at a bridge end) and the grid max grade from 0.04 to 2.74; not
   committed. In the grid solve, bridge decks follow the bridge fit only.
7. **Grid `road_not_drivable` gap:** 288 grid rail on, 185 joints rail on, 230 grid rail off. The grid figure is not
   from the final terrain; it needs the sites within 50 m of a bed compared with the rest.
8. **Two short platforms** (left out, reported by `road_rail_conflict`).
9. **The more-than-1-m keep-check of R65 runs on the joint profiles only**; a grid build inherits its decision.
10. **Speed:** the exact fit builds a table of up to 3 000 001 `u32` (12 MB) for each call of `fit_line_with`, and a
    stretch is fitted many times. Placing takes about 1135 s with rails against about 840 s for a whole build without.
    Cache the table per set.
11. **`generate.rs` size:** 8900 lines, about 4500 of them rail build logic (`RailTrack`); `road-analysis.rs` 9400.
    Move the rail part to its own module.
12. **Fuzzing:** `fuzz/fuzz_targets/rail_input.rs` covers the OSM rail input (ways, points, platforms, features) and the
    exact fit with rail rules on the synthetic catalog. It is slow (122 runs in 10 s, the fit table above), so a
    longer run is needed before the switch; the widening, clearance and placing steps are not fuzzed.
13. **Flaky GUI test** `view_go_refuses_what_is_far_outside_the_map`: flaky on main too (1 of 6 runs), not caused by
    the branch.
14. Also open from the tasks (rail on only): an active track in water is only reported (waits for the water plan,
    spec 5.7); the "side by side" test is an overlap test; Task 9 notes N1 to N4 and the branch height tie of Task 11.

## After the overlay ends

The corridor plan (`docs/superpowers/plans/2026-12-13-rail-road-corridor.md`) starts from `c00`, measured after PR #59 (overlay ends trimmed under the crossing road, end caps entered at `le`/`pe`, turning loops collapsed, overlay joints dependent on the ground). Runs `c00-joints` and `c00-grid` ran `road-analysis 2048` with `NAVES_RAIL=on` and `NAVES_HEIGHT_SOLVE=joints|grid` (without `NAVES_RAIL_ONLY=1`); road counts changed with PR #59, and with them the rail clearance rows and grid heights that read the roads. Note: the corridor plan's road-rule targets are "not worse than `c00`", while its corridor targets (0 m short of the 6 m rail-road clearance, 0 `road_rail_conflict`, 0 track on a road) stay absolute.

| | `b12d9` joints | `c00` joints | `b12d9` grid | `c00` grid |
|---|---|---|---|---|
| road stretches (closed / open) | 2734 (2671 / 63) | 2725 (2658 / 67) | 2734 (2671 / 63) | 2725 (2658 / 67) |
| road pieces | 22 647 | 22 645 | 22 647 | 22 645 |
| `road_loop_collapsed` | — | 8 | — | 8 |
| `overlay_end_shows` | — | 454 | — | 454 |
| `road_misses_terrain` | 4422 | 3845 | 11 592 | 11 609 |
| `road_not_drivable` (m) | 185 (4490.0 m) | 158 (3853.0 m) | 288 (2281.9 m) | 281 (2317.7 m) |
| `road_grade` / `bank_too_steep` | 14 / 0 | 18 / 0 | 300 / 10 | 295 / 11 |
| track km / trackbed km | 2.938 / 2.482 | 2.938 / 2.482 | 2.938 / 2.482 | 2.938 / 2.482 |
| track pieces (per km) | 277 (94.3) | 277 (94.3) | 277 (94.3) | 277 (94.3) |
| pieces left out (R63/R65) | 11 | 11 | 11 | 11 |
| rail max grade / max grade change | 0.0400 / 0.0050 | 0.0400 / 0.0050 | 0.0423 / 0.0334 | 0.0663 / 0.0480 |
| bed cut / fill m³ | 16 780 / 16 524 | 17 295 / 16 630 | 9 077 / 33 311 | 7 903 / 40 433 |
| level crossings (with block) / separated | 3 (3) / 3 | 3 (3) / 3 | 3 (1) / 3 | 3 (2) / 3 |
| `rail_gap` / `rail_kink` | 10 / 2 | 10 / 2 | 10 / 2 | 10 / 2 |
| `rail_piece_on_road` / `road_rail_conflict` | 14 / 53 | 14 / 52 | 14 / 45 | 14 / 47 |
| `rail_level_crossing_step` / `rail_grade` | 0 / 0 | 0 / 0 | 2 / 0 | 1 / 1 |
| objects | 23 080 | 23 078 | 23 076 | 23 077 |
| build wall time (`BUILD`, `rail_measure`) | 1225.2 s | 1230.7 s | 1263.0 s | 1341.1 s |

What changed between `b12d9` and `c00`:

- PR #59 collapsed 8 road loops (`2734 -> 2725` stretches), emitted 454 `overlay_end_shows` findings, reduced `road_misses_terrain` on joints (`4422 -> 3845`), and reduced `road_not_drivable` count on both solves (`185 -> 158` on joints, `288 -> 281` on grid).
- On `c00` joints, rail counts and findings match `b12d9` except one fewer `road_rail_conflict` (`53 -> 52`) and slightly changed bed volumes (`16 780 / 16 524 -> 17 295 / 16 630 m³`).
- On `c00` grid, the crossing at `(5716.4, 7101.9)` gained its crossing block (`3 (1)` -> `3 (2)`, `rail_level_crossing_step` `2 -> 1`), `road_rail_conflict` rose by 2 (`45 -> 47`), bed fill rose (`33 311 -> 40 433 m³`), and piece `1343869453:6728832182-12434324001/0` at `(5598.8, 7132.9)` hit a `6.6 %` grade (`rail_grade 1`, `max_grade` `0.0423 -> 0.0663`).

## Corridor: before

Task 7 of the corridor plan adds the measurement of the room between members (spec 4.2, 5.2, 5.5) to `road-analysis`; it
changes nothing of the build. The baseline is run `c07c-joints` (`road-analysis 2048`, `NAVES_RAIL=on`,
`NAVES_HEIGHT_SOLVE=joints`, `NAVES_THREADS=4`, its own fit cache; `c07-joints` was before fix round 1 and `c07b-joints`
before fix round 2): with the `TIME`/`TIMING`, `BUILD … wall`, `FITMEMO`, `HEIGHTSOLVE`, `COST` and `CORRIDOR` lines filtered
out, a `diff` against `c00-joints` prints nothing — a build without the corridor step is byte-for-byte what it was.

The measurement walks every member in samples every 4 m and reports a **run** where one line is closer to another than the
room the two need: both half widths, both margins and the width of the ground between them (the larger of the two figures the
pair gives, the slope capped at `SLOPE_ROOM_MAX_M` 6 m). Two places are no neighbourhood and are skipped: a **crossing** (the
R59/R61 zone, as long as its angle needs) and a **meet**, an end two members share (the same node id, or the same place to the
centimetre) — the arms of a junction are held by their node (spec 5.4), so a junction is no run. A meet zone follows the arms
of the junction outwards from the node and ends where each arm has the room the pair needs there, slope included; where the
arms are still closer than their room that far out it stops at 120 m (`MEET_REACH_MAX_M`: a fork at 5° reaches a 9 m room after
about 103 m), and an arm that runs beside the other past that point is a run. Two stretches of **track** are no corridor pair
at all, neither a run nor a neighbourhood: the rail stage owns the spacing of track (its turnouts; a double track is one
member, spec 4.1), so station tracks drawn as separate ways would not ask for a full bed and its ditch between them. A run
against an obstacle is named `members.len() + its index`; waterways drawn as areas are no members and are not measured yet
(only the build can name them). The railways are measured on the **lines of OpenStreetMap** that `RAIL clearance_before` is
measured on too, not on the widened lines a build fits, and before the rail stage's push away from the roads.

A run is measured along one of its two members, so the example puts the railways first, then the roads, then the water: a pair
with a track gives **metres of track** and a road beside a waterway metres of road, which is what spec 9 counts. The `at`,
`gap` and `short` of a `CORRIDOR before` line are on the member named first.

| `c07c-joints` | |
|---|---|
| members | 2 725 road stretches, the railways of the copy (30 stretches appear in the runs), and the water under bridges and dips |
| runs (`CORRIDOR before` lines) | 1 952: 1 001 road–road, 136 road–rail, 659 road–water, 112 water–water, 0 rail–rail, 44 rail–water |
| `CORRIDOR short_m`, metres of line short: road_rail / road_water / rail_water | 4 273 / 19 046 / 2 666 m |
| `CORRIDOR short_m2`, shortfall × length: road_rail / road_water / rail_water | 24 231.0 / 127 012.1 / 17 522.6 m² |
| `CORRIDOR crossings` road_rail / road_water / rail_water | 27 / 78 / 6 |
| `RAIL clearance_after`, same run | 42 runs, 1 843 m of track, 196.7 m of shortfall, 12 970 m² of shortfall × length |
| `RAIL clearance_before`, same run | 41 runs, 1 879 m, 192.8 m, 12 694 m² |

The worst road–rail run is track `1343869452:1494536537-12434324001` beside road `46911144:253896900-12434324043`: 12.9 m
of its room short at (6038, 7041) over 417 m of track, the track's edge 3.4 m inside the road's (`gap` −3.4). The 136
road–rail runs lie along 28 railway stretches and 84 road stretches.

**Metres against metres.** The corridor's `road_rail` is 4 273 m of **track** short of its room, `RAIL clearance_after` 1 843 m
of track short of its 6 m edge clearance in 42 runs (1 879 m before the rail stage's push, on the same lines). The corridor's
figure is the larger one, and the reason is the slope term: the corridor adds the ground's rise between the two on top of the
full room and caps it at 6 m, where `railclear` folds the bed's half and its 1.5 m ditch into the same clearance, so a rise
there adds only `|dz| / slope − 1 m` and the clearance may grow to 15 m (`CLEARANCE_REACH_M`). At its worst sample, 130 of
the 136 runs (4 053 m of track) carry a slope term, 1.61 m on average, and five of them reach the 6 m cap (502 m of track).
The push of the rail stage, which `clearance_after` includes and the corridor does not, works the other way. `c07-joints`,
before fix round 1, had 3 334 runs: 1 223 of them were the arms of junctions and switches. A meet was a circle around the node
in `c07b-joints` (2 111 runs); it now follows the arms outwards (`c07c-joints`, 1 952 runs), which leaves out 159 more: 39
pairs of two railway stretches (none now at all: the rail stage owns the spacing of track), 80 road–road and 40 water–water
pairs whose arms stay within their room further out than the room at the node itself.

The 61 runs left between members that share a node are road–road. By the Task 7 review's count, about 27 of them (and
up to 229 short road–road runs of 16 m or less in all) are a **second contact** of the two lines, not side-by-side room:
an end of one member lies on the other line away from its ends, or two ends at different nodes a few metres apart in a
junction cluster (e.g. `158289375:21623837-21623839` against its `/island2` piece at (5001, 6637), gap −8.3 m). The meet
rule needs an end of both members and does not see them; they are the same class as a tributary joining a river
mid-reach, and are left for the solve (Task 8) to treat. The two long runs look like real geometry:
`23631338:256004144-3729788377/rest1` beside `263005052:256004144-2377846086/rest3`, 72 m at (5497, 4976), and one of
48 m.

## Corridor step in the build (Task 11)

Run `c11fix2` (`road-analysis 2048`, `NAVES_RAIL=on`, `NAVES_HEIGHT_SOLVE=joints`, `NAVES_THREADS=4`): the corridor step of the
build (rails held, roads and water making room, spec 5.3) measured `road_rail` 4 227 m of track short before and 3 813 m after
(`road_water` 19 045 -> 14 899 m, `rail_water` 2 674 -> 2 674 m); 637 roads moved, no rail, no channel. The step takes 4.7 s of
the 84 s of the build. The analysis's own fit and placement run on the build's inputs (way edits, rails, water under bridges), and
its `CORRIDOR` block equals the build's `BUILD CORRIDOR` block line for line.

**Why 3 813 m of track stay short** (a probe in the solve, removed again: for each road–rail run left after the step, the road
sample nearest to the run's worst sample, tested in this order; the whole run is put into the class of that sample, so the metres
are of runs, not of samples):

| class of the road at the worst sample | runs | metres of track |
|---|---:|---:|
| held, a bridge (its ends and approaches) | 55 | 1 334 |
| held, a crossing (road–rail level crossing or crossing of the kinds) | 12 | 385 |
| held, a lot's street | 1 | 80 |
| held, tunnel / `naves:keep` / roundabout / map edge | 0 | 0 |
| sample not free, no hold (a node it shares with a held member fixes its arms, and the sample lies in the rigid part next to it) | 8 | 328 |
| inside a rigid stretch that moves with a node | 26 | 355 |
| group whose solve failed | 0 | 0 |
| moved as far as `max_move_m` (20 m) allows | 0 | 0 |
| moved, slack remains (the bend, slope or neighbour rows bind) | 40 | 1 331 |
| other (free, not moved, no cause found) | 0 | 0 |
| **all** | **142** | **3 813** |

The held classes are 1 799 m (47 %), the node classes 683 m (18 %), the moves that stop short 1 331 m (35 %). No road reaches its
20 m cap and no group fails, so the room is not lacking and the step is not out of reach: what is missing is the rule for the
held bridges (a road beside a bridge deck's approach cannot move for 55 runs) and for the room that the bend and slope rows leave.

The ten worst runs left (by the shortage at their worst sample; the place is on the track):

| at (x, y) | track m | short m | class | track stretch | road stretch |
|---|---:|---:|---|---|---|
| (6035, 7039) | 417.1 | 11.87 | moved, slack remains | 1343869452:1494536537-12434324001 | 46911144:253896900-12434324043 |
| (6175, 7048) | 11.9 | 11.24 | held, crossing | 1332632988:12328841633-12328841640 | 203753034:282908959-282908977 |
| (6104, 6633) | 166.3 | 11.16 | held, bridge | 1332632987:12328841623-12328841640 | 28885429:317470797-317500125 |
| (5603, 5180) | 129.4 | 11.00 | held, crossing | 1332632990:12328841625-12328841688 | 374744307:21628181-12446022234 |
| (6048, 6446) | 92.6 | 10.93 | held, crossing | 1332632990:12328841625-12328841688 | 29130255:21628089-317500116 |
| (5606, 5243) | 35.3 | 10.88 | sample not free, no hold | 1332632990:12328841625-12328841688 | 374744307:320135815-12446022239 |
| (5599, 5215) | 80.1 | 10.88 | held, a lot's street | 1332632990:12328841625-12328841688 | 374744307:12446022234-12446022239 |
| (5717, 5817) | 47.8 | 10.82 | held, crossing | 1332632990:12328841625-12328841688 | 32001230:254043243-1385245578 |
| (6175, 7048) | 15.3 | 10.80 | held, bridge | 1332632988:12328841633-12328841640 | 150368330:282908959-1494536543 |
| (6175, 7048) | 15.0 | 10.80 | held, bridge | 1332632989:12328841633-12328841637 | 25935913:253897044-2234941148 |

## Corridor: after

The corridor step of the plan (rails held first, then freed as a whole, roads and channels making the room; spec 5.3) is
in the build, and Task 16 measured it on the example. Every figure is at `terrain_size` 2048. The current state is run
`c16b3d-r3` (HEAD `bdd84d71`, `road-analysis 2048`, `NAVES_RAIL=on`, `NAVES_HEIGHT_SOLVE=joints`, `NAVES_THREADS=4`).
The baselines are `c00-joints` (after PR #59), `c00b-joints` (c00 plus main's drift) and `c00c-joints` (c00 plus PR #62 and
PR #68). **`c00c` is the road baseline**: it carries the same road code as the branch. `c16b3b-off` is the branch with the
corridor step switched off (`NAVES_CORRIDOR=off`) and rails on. The corridor targets are absolute (zero); the road rules are
"not worse than `c00c` + max(2, 2 %)", `road_not_drivable` not above `c00c`.

**The zeros of the plan are not reached.** Step 3 says to stop for the maintainer with the list in that case. The list is the
last part of this section ("For the maintainer").

### The table against c00, c00b, c00c and the step-off run

| row | c00 | c00b | c00c | c16b3b-off | c16b3d-r3 | limit (c00c + max(2, 2 %)) | met |
|---|---:|---:|---:|---:|---:|---|---|
| road_not_drivable | 158 | 169 | 169 | 168 | 173 | 169 | **no** |
| join_without_junction | 56 | 56 | 55 | 55 | 62 | 57 | **no** |
| road_gap | 67 | 65 | 61 | 61 | 63 | 63 | yes |
| road_grade | 18 | 20 | 21 | 25 | 22 | 23 | yes |
| bridge_buried | 7 | 7 | 7 | 7 | 5 | 9 | yes |
| earthworks_capped | 68 | 81 | 81 | 81 | 78 | 83 | yes |
| road_in_water | 6 | 6 | 6 | 6 | 6 | 8 | yes |
| road_misses_terrain | 3845 | 3914 | 3926 | 3862 | 3886 | 4005 | yes |
| road_conflict | 1431 | 1445 | 1449 | 1412 | 1410 | 1478 | yes |
| overlay_end_shows | 454 | 251 | 236 | 236 | 236 | 241 | yes |
| road_loop_collapsed | 8 | 8 | 8 | 8 | 8 | 10 | yes |
| road_kink | 10 | 10 | 10 | 10 | 11 | 12 | yes |
| path_too_steep | 173 | 172 | 171 | 173 | 169 | 175 | yes |
| bridge_deck_far_from_ground | 0 | 0 | 0 | 1 | 1 | (Task 16B3c finding) | finding |
| road_rail_conflict | 52 | 54 | 54 | 54 | 24 | see Step 3 | |
| corridor_exception | 0 | 0 | 0 | 0 | 46 | see Step 3 | |
| corridor_road_dropped | 0 | 0 | 0 | 0 | 11 | see Step 3 | |
| corridor_earthwork_large | 0 | 0 | 0 | 0 | 19 | see Step 3 | |
| rail_gap | 10 | 10 | 10 | 9 | 9 | see Step 3 | |
| rail_kink | 2 | 2 | 2 | 2 | 2 | see Step 3 | |
| rail_clearance | 0 | 0 | 0 | 1 | 1 | see Step 3 | |
| rail_level_crossing_step | 0 | 0 | 0 | 0 | 1 | see Step 3 | |
| rail_piece_on_road | 14 | 14 | 14 | 17 | 4 | see Step 3 | |
| rail_in_water | 1 | 1 | 1 | 1 | 1 | see Step 3 | |
| rail_bridge_not_built | 2 | 2 | 2 | 2 | 2 | see Step 3 | |
| rail_switch_plain | 7 | 7 | 7 | 7 | 7 | see Step 3 | |

The other rows are the same in `c00c` and `r3`: `bridge_approach_made` 4, `bridge_blocks_road` 1, `bridge_culverted` 34,
`bridge_end_at_junction` 6, `bridge_levelled` 6, `junction_angle_overlaid` 271, `rail_bridge_not_built` 2,
`rail_in_water` 1, `rail_kink` 2, `rail_switch_plain` 7, `road_bypass_dropped` 23, `road_bypass_kept` 4,
`road_duplicate_dropped` 9, `road_in_lot_dropped` 98, `road_island_collapsed` 61, `road_island_kept` 8,
`road_join_not_squared` 394, `road_join_squared` 57, `road_junctions_merged` 61, `road_junctions_not_merged` 38,
`road_over_water` 1, `road_roundabout_collapsed` 5, `road_sidepath_dropped` 95, `road_stub_dropped` 46,
`tunnel_omitted` 19, and the five `lot_*` rows (191 / 120 / 43 / 4 / 1).

Two rows are over their limit: `road_not_drivable` 173 (limit 169) and `join_without_junction` 62 (limit 57). All other
road rules are within it. Compared with the step-off run, `road_grade` is better (22 against 25), and so is
`road_conflict` (1 410 against 1 412). `road_misses_terrain` is 24 worse than the step-off run (3 886 against 3 862), within the limit.

| Step 3 row | target | `c16b3d-r3` | met |
|---|---|---|---|
| track short of its room, `RAIL clearance_after`, in all | (0) | 1 461 m of track in 31 runs (`c00`: 1 843 m in 42) | – |
| ... without the runs that are `corridor_exception`s | 0 m | **20 m in 4 runs** | **no** |
| `road_rail_conflict` | 0 | **24** (`c00c`: 54) | **no** |
| `rail_piece_on_road`, in all (`SUMMARY`) | – | 10 runs, 30 pieces, 12 of them left out, 409 m (`c00`: 14 findings) | – |
| ... without exceptions | 0 / 0 m | **4 findings, 14 m** (`SUMMARY`; the build reports 4 `rail_piece_on_road` findings) | **no** |
| `rail_gap` / `rail_kink` | ≤ 10 / ≤ 2 | 9 / 2 | yes |
| track | ≥ 2.938 km | 2 937.50 m (`c00`: 2.938 km) | yes by the ruling of Task 16B3d (the 0.14 m is line length) |
| `road_not_drivable` | ≤ `c00c` (169) | 173 | **no** |
| `join_without_junction` | ≤ 57 | 62 | **no** |
| other road rules | ≤ `c00c` + max(2, 2 %) | all within | yes |
| components of the road network | equal | 101 = 101 | yes |
| pieces of track left out on a road | not more than `c00` | **12** of 30 pieces on roads (`SUMMARY … left_out 12`); `c00`: **11** (the 14 findings, `c00-joints.out` lines 207 to 220, leave out 1+1+1+1+3+1+1+2 pieces; line 215 is the buffer stop of line 214's piece) | **no, one more** |
| member crossings, the example's `CORRIDOR crossings` line (`c16b3d-r3.out:10922`, `c16b3b-off.out:6271`) road_rail / road_water / rail_water | equal | 36 / 78 / 6 (step off: 29 / 79 / 6; the `c00` runs do not print the line, so the step-off run is the comparison) | **no: road_rail +7, road_water −1** (resolved by part B6: 26 against 29 with the step off, the 3 less are crossings of dropped road, see point 14, resolved) |
| level crossings | equal | 3, with block 2 (`c00`: with block 3), separated 3 | one block less: the 0.48 m of `rail_level_crossing_step` |
| `corridor_exception` / `corridor_road_dropped` | each named | 46 / 11 (before B6); 64 / 12 with the trackbeds as members (`c18-b6r1`): 47 / 12 as before plus 17 `corridor_exception` of cause `Trackbed` (a road short of a trackbed's room, each naming the trackbed) | the extra exception is the road 333104024 between track 320086968 and water 23457630#0 (held by the water, not the trackbed); the extra drop is 29130255:317500116-7566897213 (44 m beside water 23457752) |
| furthest sideways move | ≤ 20 m | 20.0 m | yes |

About the member crossings, from one source: the example's own `CORRIDOR crossings` and `CORRIDOR CROSSING` lines (the `BUILD CORRIDOR …` lines are the
build's copy of the same and count 39 changes, the example's section 29: `changed 29 held 29 reverted 0 end_on 9 true 20`, `c16b3d-r3.out:10892`).
**The +7 road–rail crossings are real, and all of them are crossings with abandoned trackbeds.** (The first reading of this row, in fix rounds 1 and 2,
was that the +7 was an artefact of counting against drawn lines. Fix round 3 measured it and that reading is withdrawn.)
The example counts the build's final, moved roads against the railway lines as OpenStreetMap draws them. The build marks an abandoned trackbed as a
path and lays it on its drawn line, and `members` skips paths, so the round-2 count against the placed track (13) left the trackbeds out and was not comparable.
`road-analysis` now prints the count for the track and for the trackbeds apart, on the same road graph, with the trackbeds taken from the features
as the build takes them (`CORRIDOR crossings_drawn`; for a trackbed the drawn line is the placed line). Runs `c16-cross6-on.out` and `c16-cross6-off.out`
(joints, rails on, the step on and off):

| road × rail crossings | step off | step on | change |
|---|---:|---:|---:|
| against the track (drawn line) | 5 | 5 | 0 |
| against the abandoned trackbeds (placed = drawn) | 24 | 31 | **+7** |
| together | 29 | 36 | +7 (the `CORRIDOR crossings` line) |
| against the track as the build placed it (step on only) | – | 13 | the step-off build gives 13 on the road graph of the unmoved features (`RAIL crossings_placed_unmoved_roads`, a different graph basis: not a proof of equality) |
| rail_water, track / trackbed | 2 / 4 | 2 / 4 (placed: 3 / 4) | 0 |

**What these crossings are.** The build lays an abandoned trackbed as a gravel path on the old line: a `path` stretch, "a path on the old
line" that "asks no more clearance than a road" (`roadnet.rs:93–95`), and a chain of road pieces with no model that take part in the
height solve as a path and shape the bed (`trackbed_chain`, `generate.rs:4981`). So a trackbed is part of the built road network. But the
corridor step's member list skips every path (`corridor_stage.rs:1113`). The step therefore moves roads without seeing the trackbed. All
four roads below were short of a river before the step (the `BUILD CORRIDOR before` lines name water 23457752 or 23457630; road 333104024
also track 320086968). The old line runs in the same valley. At road 28885429 a road and a path now weave across each other 11 times with no junction. This is a
gap in what the step covers, not a measuring effect.

The changed pairs, with the places of their crossings (`c16-cross7-on.out`, the same run as `c16-cross6-on.out` with the places printed;
the step-off places are those of the same stretch on the unmoved roads, `RAIL crossing_placed_unmoved_roads`, whose counts for these
stretches equal the step-off run's):
- road 28885429:317470797-317500125 with trackbed 1332632987: 5 to 11, **+6**. The road moved 11.5 m. Step off it crosses at (6123.0, 6747.6),
  (6128.4, 6817.0), (6136.0, 6853.8), (6138.4, 6863.2) and (6153.5, 6900.4). Step on it crosses at those five and at six more: (6118.3, 6677.4),
  (6122.5, 6735.9), (6130.2, 6828.8), (6133.4, 6843.5), (6141.7, 6874.8), (6149.0, 6890.6). That is 11 crossings over about 230 m.
- road 333104024:21623863-664186692 with trackbed 1332632989: 0 to 2, **+2**, at (6207.6, 7092.2) and (6222.7, 7113.4). The road moved 8.6 m.
- road 29130255 with trackbed 1332632990: two different stretches. **−1** on stretch 21628089-317500116, which crossed at (6048.2, 6447.0): the
  step dropped that stretch (`DROPPED road 29130255:21628089-317500116 … length 70 m`, at (6061.4, 6480.9)). **+2** on the next stretch,
  317500116-7566897213, which moved 14.1 m and now crosses at (6041.4, 6427.4) and (6025.5, 6389.8).
- road 374744307:21628181-12446022234 with the same trackbed 1332632990: 2 to 0, **−2**. It crossed at (5602.2, 5180.5) and (5652.8, 5134.6).
  The step dropped 56 m of the stretch (from 32 m to 88 m, at (5618.5, 5155.0)) and moved the rest up to 12.4 m. The −2 comes with that drop;
  whether both crossings lay on the dropped part is not printed.

Net +7. Crossings with the track itself did not change (5 to 5). So the row "member crossings equal" is unmet by 7 real crossings of moved
roads with trackbed paths. For the maintainer (point 14): make trackbeds members of the step, or accept these crossings.

**5 drawn against 13 placed track crossings.** In the same step-on run the roads cross the drawn track 5 times and the placed track 13 times.
The pair lines explain the 8 (`c16-cross7-on.out`, `CORRIDOR crossing_drawn track` and `crossing_placed track`):
- +4: the widened curve of track 1343869452 passes over road 46911144 at (6027.0, 7026.1), (6013.4, 7007.8), (5881.9, 6959.3) and (5838.4, 6978.6).
  The drawn line does not cross that road. This is the track kept on road 46911144 (verdict D, point 11).
- +3: at the T2 residual (5716.9, 7102.0) the ends of roads 1343869457, 257338874 and 73987756 (their shared node 664189429) lie on the placed
  track. Each end counts as a contact. The pass of road 1343869457 is in both counts, at (5713.0, 7100.9) drawn and (5716.4, 7101.9) placed.
- +1: the end of road 1248745625 lies on the widened curve of track 157901080 at (5266.1, 7188.1) (E46, point 15).

The other four pairs are the same in both counts. The unmoved roads give the same 13 pairs, within 1 m of the same places, against the placed
track (`RAIL crossing_placed_unmoved_roads track`). So the 8 come from the fitted track line, not from the moves of the roads.

**Times.** `c00`, `c00b` and `c00c` were run before the fit cache and the threads: 2 206 s, 1 741 s and 1 938 s in all, one
thread, so their build wall (1 240 s, 1 008 s, 1 120 s) is not comparable with the branch. On the branch, with the warm cache,
the step off takes 87.5 s of build (111 s for the run); the step on takes 152.4 s (352 s for the run on a loaded machine;
264 to 281 s on the warm runs of Step 2). The corridor stage itself takes 99.0 s. maxrss 0.9 GiB.

### Step 2: tuning

The road limit stays 20 m, as the maintainer ruled; the 12 m and 28 m runs were not made. Four runs, with the other
constant at its value: `RAIL_WEIGHT` 8 and 32 (the value is 16), `SECOND_PASS_M2` 10 and 40 (it is 20).

| run | weight | threshold m² | `clearance_after`, all | without exceptions (`SUMMARY`) | `road_rail_conflict` | `rail_piece_on_road` (`SUMMARY`), all / without | track m | `rail_gap` / `rail_kink` | build wall | run |
|---|---:|---:|---|---|---:|---|---:|---|---:|---:|
| r3 | 16 | 20 | 1 461 m / 31 | 20 m / 4 | 24 | 409 m / 14 m | 2 937.50 | 9 / 2 | 152.4 s | 352.0 s (loaded) |
| `c16t-w8` | 8 | 20 | 1 461 m / 31 | 20 m / 4 | 24 | 409 m / 14 m | 2 937.51 | 9 / 2 | 157.5 s | 382.6 s (cold cache) |
| `c16t-w32` | 32 | 20 | 1 461 m / 31 | 20 m / 4 | 24 | 409 m / 14 m | 2 937.47 | 9 / 2 | 92.8 s | 264.1 s |
| `c16t-s10` | 16 | 10 | 1 461 m / 31 | 20 m / 4 | 24 | 409 m / 14 m | 2 937.50 | 9 / 2 | 96.1 s | 280.6 s |
| `c16t-s40` | 16 | 40 | 1 461 m / 31 | 20 m / 4 | 24 | 409 m / 14 m | 2 937.50 | 9 / 2 | 93.8 s | 279.7 s |

Every road rule and every finding is identical in the five runs. The weight moves only the sub-metre digits of the track
(2 937.47 to 2 937.51 m). The threshold decides nothing on this map: 54 of the 55 groups of the second pass have no
railway, and the one that has (group "Kept", 16 members) is far above 40 m² (6 295 and 331). Both constants are inert here, so
neither is changed (16.0 and 20.0). The two "without exceptions" columns are the build's exact `SUMMARY` figures, printed in every run (20 m in 4 runs; 409 m on
roads in all, 14 m without exceptions). The example's `worst` list prints only the first 40 of the findings.

### Step 4: the grid solve

One run, `c16-grid` (`NAVES_HEIGHT_SOLVE=grid`, otherwise the same), against `c00-grid` (after PR #59). The grid solve is a
different height solve: its road rules are counted differently (`road_grade` counts places where the vertical radius is
exceeded), so only the same solve is compared. `c00-grid` has no `SITE` lines (an older `road-analysis`), so the sites of the baseline are
**not available**. To get sites anyway, a second grid run was made with the corridor step off on the same HEAD (`c16-gridoff`,
`NAVES_CORRIDOR=off`, rails on, box quiet): it shows what the step adds to the grid solve. `c00-grid` to `c16-gridoff` is main's drift (PR #62, PR #68)
plus rails; `c16-gridoff` to `c16-grid` is the step.

| row | `c00-grid` | `c16-gridoff` | `c16-grid` | limit (`c00-grid` + max(2, 2 %)) | met | joints (r3 against `c00c`) |
|---|---:|---:|---:|---|---|---|
| road_not_drivable | 281 | 293 | 300 | 281 | **no** | 173 against 169: also over |
| join_without_junction | 56 | 55 | 62 | 58 | **no** | 62 against 57: also over |
| road_grade | 295 | 320 | 331 | 301 | **no** | 22 against 21: within |
| bridge_end_step | 36 | 34 | 40 | 38 | **no** | none in joints |
| bridge_clearance | 6 | 8 | 8 | 8 | yes (at the limit) | none in joints |
| road_gap | 67 | 61 | 63 | 69 | yes | 63 |
| road_kink | 10 | 10 | 11 | 12 | yes | |
| road_in_water | 6 | 6 | 6 | 8 | yes | |
| road_misses_terrain | 11 609 | 11 786 | 11 656 | 11 842 | yes | |
| bank_too_steep | 11 | 14 | 13 | 13 | yes (at the limit) | |
| path_too_steep | 109 | 108 | 110 | 112 | yes | |
| overlay_end_shows | 454 | | 236 | 464 | yes | |
| road_loop_collapsed | 8 | | 8 | 10 | yes | |
| road_rail_conflict | 47 | 83 | 49 (40 listed) | | – | 24 |
| rail_piece_on_road | 14 | | 4 | | | 4 |
| rail_gap / rail_kink | 10 / 2 | 9 / 2 | 9 / 2 | | yes | 9 / 2 |
| rail_grade / rail_grade_change | 1 / 0 | 2 / 2 | 2 / 2 | | **no** | 0 / 0 |
| track | 2.938 km | | 2 937.50 m | | yes (as joints) | |
| `RAIL clearance_after` | 1 843 m / 42 | 1 690 m / 37 | 1 461 m / 31 | | | the same as joints |
| corridor_exception / corridor_road_dropped | 0 / 0 | 0 / 0 | 46 / 11 | | | the same as joints |
| components | 101 | | 101 | | yes | |
| build wall | 1 341 s (one thread, no fit cache) | 185 s | 279 s (stage.corridor 106 s) | | | |
| run | 2 356 s, 7.6 GiB | 274 s | 542 s, 7.6 GiB (cold cache) | | | |

The corridor step's figures (`clearance_after`, exceptions, drops, `SUMMARY`) are the same as in joints (`corridor_earthwork_large` is 20 in grid
against 19 in joints); the corridor step runs before the height solve. What the grid solve adds is height work.

**Grid-only regressions** (worse in grid than in `c00-grid` where joints is not worse than its baseline). Listed, not fixed:

1. **`road_grade` 295 to 331** (+36, limit 301; step off 320, so the step adds 11). In joints it is 22 against 21. The grid solve's own
   count goes from 261 (`c00-grid`) to 270 (step off) to 280 places (`GRIDSOLVE rule road_grade`). The sites are those of `c16-grid`'s 331
   `SITE road_grade` lines, 111 of them on roads the corridor step moved (`BUILD CORRIDOR moved road`, matched by the way's id part;
   a count by the whole stretch id gives 100) and 220 not. Against the step-off run (sites within 6 m of one another counted
   as the same): 82 new sites, 71 gone, of the new ones 52 on moved roads. Examples on moved roads (x, y, the road stretch the site names, its sideways move in m): (943.1, 6083.6) 299272439:253954796-253954820 10.2;
   (1435.3, 6276.3) 43869298 12.1; (2649.7, 6048.2) 181008977:557144465-2611724033 8.0; (3431.2, 5841.6) 298359268 side piece 10.8;
   (3479.8, 5835.7) 298359268 18.0; (3738.7, 6032.3) 169999496 18.5; (3995.0, 6250.7) 169999496 side piece 17.7 (its main stretch 18.5);
   (4296.1, 6458.4) 259455267 16.1; (5580.5, 5285.0) 130510846 8.9; (5627.7, 7048.4) 4078401 16.1; (5733.1, 7095.1) and (5801.0, 7021.7)
   257338874 5.4; (6127.6, 7045.4) 39624162 11.4; (6631.6, 7374.4) 39626220 4.1; (6668.5, 8010.3) 23461814 3.1.
   The sites are small shifts of the grid solve (churn), most on roads that moved 4 to 18 m.
2. **`rail_grade` 1 to 2 and `rail_grade_change` 0 to 2** (0 / 0 in joints; 2 / 2 in the step-off run, so not the step). New: piece
   `157901078:253890925-1701333851/0` at (5112.3, 7906.1) has a grade of 21.1 %. Worse: piece `1343869453:6728832182-12434324001/0` at
   (5598.8, 7132.9), 6.6 % in `c00-grid`, 9.6 % now (the rail bridge's approach). The two `rail_grade_change` places are on stretch `157901080` at
   (5200.0, 7314.4) and (5212.6, 7270.2), each 0.1 % over the vertical radius.
3. **`bridge_end_step` 36 to 40** (limit 38; step off 34, so the step adds 6) and **`bridge_clearance` 6 to 8** (at the limit; step off 8, so not the
   step). The sites are the solve's `GRIDSOLVE worst` lines (the build's rows have no `SITE` lines). `bridge_end_step`, with the amount in m:
   `c00-grid` (6431, 7298) 3.966, (6170, 7039) 1.359, (6190, 7056) 1.065; step off (1557, 6249) 4.348, (6431, 7298) 4.010, (1534, 6241) 3.301,
   (6170, 7039) 1.303, (3325, 5834) 1.046, (6190, 7056) 0.989; `c16-grid` (6431, 7298) 3.552, (3325, 5834) 1.667, (6170, 7039) 1.296,
   (6190, 7056) 0.990, (1534, 6243) 0.676. The step makes (3325, 5834) worse (1.046 to 1.667) and (1534, 6243) much better (3.301 to 0.676). Solve count
   `bridge_end_step` 4 to 9 (step off 10), `bridge_clearance` 3 to 4, the new `bridge_clearance` site (3332, 5840) 0.791 m is in the step-off run too.
4. **`road_not_drivable` 281 to 300** (step off 293; solve rows 124 to 131, step off 133). Over its limit in joints as well, but the grid is further over
   (+19 against +4). Of the 43 sites new against the step-off run, 22 are on moved roads, for example (1429.4, 6275.4) 43869298 12.1 m; (5598.9, 7174.2) 73987756:875456908 2.6 m and
   (5699.6, 7115.4) 73987756 (its main stretch 12.0 m); (6210.6, 7099.0) and (6228.3, 7121.9) 333104024 8.6 m; (6870.4, 7700.1) 331358138 20.0 m; (8135.5, 7748.6) 322563190 13.2 m.
5. **`road_rail_conflict` 49** (24 in joints; `c00-grid` 47; step off 83). The step reduces it by 34 against the step-off run; in joints by 28 against `c00`.
   Of the 40 listed, 22 say "The grid height solve could not bring the two lines here together" (height ties), 10 are roads that cannot be kept beside the track's bed,
   4 are along road 46911144. They are the heights of the roads beside the rail where the grid solve does not keep its ties.

### Step 5: fuzzing

The target `rail_input` ran only the rail input and the fit of every line; it did not run the corridor solve, which Task 16's
file list requires. It runs `corridor::solve` now (commit `f2536fe2`): every line of track of the case (at most four per
case) is posed as a rail member with a 6 m road 3 m to its north and a second road of 40 m going on from the first road's end, in both passes
(`Params::FIRST`, `Params::SECOND`). The two roads share a node of one kind of member, which is the only kind of node the solve poses (a node a road shares with a
railway is held); the node is in the case since fix round 2 (the 10 minute run below was made before it; a 180 s run and a 60 s run after the changes did 9 776 and 2 065 runs, no crash).
The seed test of `make test` runs the same code.

Ten minutes (`cargo +nightly fuzz run rail_input -- -max_total_time=600 -jobs=1`, 4 cores, 24 GiB): **12 155 runs, no crash, no
panic, no out-of-memory**, `cov` 9 056, 304 inputs in the corpus (20 runs per second, 670 MiB). Nothing is a new test.
The run found three **slow inputs** (3.5 KB each, 61 s, 69 s and more than 120 s when run alone; the earlier slow unit
`d69a…` takes 35 s). Two of them were also run with the solve switched off: they take 35 s and 58 s, so the corridor solve
takes 26 s and 11 s of the 61 s and 69 s, and `fit_line_with` (the beam search of the exact fit) the rest. The over-120 s input was
not measured without the solve. Neither has a work budget, and `corridor::solve` has no bound on its time either. An input of
3.5 KB that needs minutes is an unbounded work path on untrusted OpenStreetMap data; it also holds the target at about 20 runs a second.
This is a **known defect**, not a decision: the fix (a budget of steps or candidates in the beam search and the solve that ends in an error
or a finding, and `-timeout=` in `make fuzz`) is a separate part, **B5**, and is not made here. The three inputs are kept in
`/var/tmp/naves-railways-runs/c16-fuzz-slow/`: `slow-unit-a5774d75…` 61 s, `slow-unit-c6270ffd…` 69 s, `slow-unit-ce3d3929…` more than 120 s.
No seed was added to `fuzz/corpus/rail_input/`: the seeds that found new coverage are 179 files of up to 1 KB, and the seed
test has a fixed expected result per name (hash names fall to `Some((0, 0))` and would fail); the seeds `valid` and `hairpin` already have lines of
track and run the solve, so the new path is pinned by them.

### Every corridor_exception

The build reports 46 `corridor_exception` findings. The example prints one `EXCEPTION` line for each run of the placed
track that an exception explains: 45 lines (E1 to E45). The 46th (E46) has no run to print, because it is not one of the 31
`clearance_after` runs, but it is the one finding in the build's own list (`c16b3d-r3.out:2455`) with no `EXCEPTION` line.
The places and lengths are of the piece of the run that the
exception holds; "short" is the shortfall of the run in metres. The verdict letters are explained below the table.

| id | railway stretch | road | at (x, y) | length m | short m | cause | held by | verdict |
|---|---|---|---|---:|---:|---|---|---|
| E1 | 1343869452:1494536537-12434324001 | 257338874:664189429-2628993776 | (5799.3, 7002.6) | 10 | 9.6 | BetweenTwo | 157901085#0 | C |
| E2 | 1343869452:1494536537-12434324001 | 257338874:664189429-2628993776 | (5790.7, 7007.7) | 10 | 9.6 | BetweenTwo | 46911144:253896900-12434324043 | H |
| E3 | 1343869452:1494536537-12434324001 | 257338874:664189429-2628993776 | (5761.3, 7034.5) | 70 | 9.6 | BetweenTwo | 157901085#0 | C |
| E4 | 1343869452:1494536537-12434324001 | 257338874:664189429-2628993776 | (5740.0, 7070.5) | 14 | 9.6 | BetweenTwo | 46911144:253896900-12434324043 | H |
| E5 | 1343869452:1494536537-12434324001 | 257338874:664189429-2628993776 | (5731.6, 7084.1) | 18 | 9.6 | BetweenTwo | 157901073#0 | C |
| E6 | 1343869452:1494536537-12434324001 | 257338874:664189429-2628993776 | (5721.5, 7096.6) | 14 | 9.6 | Bridge | 240795460:253896556-2484891251 | B |
| E7 | 1343869452:1494536537-12434324001 | 257338874:664189429-2628993776 | (5713.0, 7105.0) | 10 | 9.6 | Crossing | 1343869457:253896556-664189429 | A |
| E8 | 1343869452:1494536537-12434324001 | 286830435:254072737-294005550 | (5695.9, 7118.1) | 5 | 2.6 | Bridge | 240795460:253896556-2484891251 | B |
| E9 | 1343869452:1494536537-12434324001 | 286830435:254072737-294005550 | (5688.2, 7122.6) | 13 | 2.6 | BetweenTwo | 73987756:664189429-6728841186 | H |
| E10 | 1343869452:1494536537-12434324001 | 46911144:253896900-12434324043 | (5900.0, 6956.3) | 375 | 13.9 | BetweenTwo (track on the road: 234 m) | 157901085#0 | D |
| E11 | 1343869452:1494536537-12434324001 | 46911144:253896900-12434324043 | (5742.2, 7066.3) | 24 | 13.9 | Bridge (track on the road: 67 m) | 240795464:21623850-253896900 | D |
| E12 | 1343869452:1494536537-12434324001 | 716032830:6728832175-6728841186 | (5617.4, 7136.5) | 22 | 6.9 | Bridge | 1343869453:6728832182-12434324001 | B |
| E13 | 1343869452:1494536537-12434324001 | 73987756:664189429-6728841186 | (5720.1, 7098.1) | 10 | 10.4 | Crossing | 1343869457:253896556-664189429 | A |
| E14 | 1343869452:1494536537-12434324001 | 73987756:664189429-6728841186 | (5710.4, 7107.3) | 17 | 10.4 | Bridge | 240795460:253896556-2484891251 | B |
| E15 | 1343869452:1494536537-12434324001 | 73987756:664189429-6728841186 | (5674.8, 7128.8) | 67 | 10.4 | BetweenTwo | 157901073#0 | C |
| E16 | 1343869452:1494536537-12434324001 | 73987756:664189429-6728841186 | (5635.7, 7137.0) | 13 | 10.4 | BetweenTwo | 157901073#0 | C |
| E17 | 1343869452:1494536537-12434324001 | 73987756:664189429-6728841186 | (5622.7, 7136.9) | 13 | 10.4 | Bridge | 1343869453:6728832182-12434324001 | B |
| E18 | 1343869452:1494536537-12434324001 | 73987756:875456908-6728841186 | (5622.4, 7136.9) | 12 | 2.1 | Bridge | 1343869453:6728832182-12434324001 | B |
| E19 | 1343869452:1494536537-12434324001 | 73987756:875456908-6728841186 | (5613.4, 7136.0) | 6 | 2.1 | Bridge | 1343869453:6728832182-12434324001 | B |
| E20 | 136213589:1494536537-1494536574 | 46911144:253896900-12434324043 | (6064.5, 7055.1) | 29 | 6.5 | BetweenTwo | 157901085#0 | C |
| E21 | 1470038553:2879058476-13481887912 | 331358138:254038542-254039741 | (6879.2, 7707.1) | 3 | 4.8 | AtLimit | 331358138:254038542-254039741 | E |
| E22 | 157901080:253890925-6728832182 | 1248745625:8957238000-8957238004 | (5240.5, 7222.2) | 42 | 5.3 | Crossing | 1248745625:8957238000-8957238004 | A |
| E23 | 157901080:253890925-6728832182 | 157901072:1701333839-2619216003 | (5098.0, 7677.6) | 32 | 7.2 | Bridge (track on the road: 20 m) | 157901070:1701333839-1701333841 | B |
| E24 | 157901080:253890925-6728832182 | 157901072:1701333839-2619216003 | (5092.9, 7656.2) | 12 | 7.2 | BetweenTwo | 384731099#0 | C |
| E25 | 157901080:253890925-6728832182 | 716032830:6728832175-6728841186 | (5506.1, 7116.0) | 2 | 0.1 | BetweenTwo | 157901073#0 | C |
| E26 | 157901080:253890925-6728832182 | 716032830:6728832175-6728841186 | (5547.7, 7116.0) | 70 | 8.2 | BetweenTwo | 157901073#0 | C |
| E27 | 157901080:253890925-6728832182 | 716032830:6728832175-6728841186 | (5589.4, 7129.7) | 19 | 8.2 | Bridge | 1343869453:6728832182-12434324001 | B |
| E28 | 320086967:-1311076216833-1701333851 | 96036709:-393366360065-1112716203 | (5085.4, 8157.5) | 22 | 4.3 | BetweenTwo | 157901073#0 | C |
| E29 | 320086967:-1311076216833-1701333851 | 96036829:875456812-1112716203 | (5090.6, 8134.1) | 54 | 11.2 | BetweenTwo | 157901073#0 | C |
| E30 | 320086967:-1311076216833-1701333851 | 96036829:875456812-1112716203 | (5093.4, 8042.4) | 131 | 11.2 | WouldSplitNetwork (track on the road: 40 m) | 320086967:-1311076216833-1701333851 | F |
| E31 | 320086967:-1311076216833-1701333851 | 96036829:875456812-1112716203 | (5088.2, 7954.9) | 47 | 11.2 | BetweenTwo | 397386863#0 | C |
| E32 | 320086967:-1311076216833-1701333851 | 96036829:875456812-1112716203 | (5102.5, 7920.1) | 28 | 11.2 | Bridge | 157901078:253890925-1701333851 | B |
| E33 | 320086968:1494536537-1494536722 | 150541150:476903484-664186692 | (6233.3, 7136.5) | 5 | 3.4 | RailFitBreaks | 320086968:1494536537-1494536722 | G |
| E34 | 320086968:1494536537-1494536722 | 150541150:476903484-664186692 | (6244.7, 7151.3) | 33 | 3.4 | BetweenTwo | 23457630#0 | C |
| E35 | 320086968:1494536537-1494536722 | 46911144:253896900-12434324043 | (6065.9, 7054.9) | 31 | 6.5 | BetweenTwo | 157901085#0 | C |
| E36 | 370770944:1494536722-1494536726 | 150541150:476903484-664186692 | (6258.0, 7171.7) | 19 | 3.9 | BetweenTwo | 23457630#0 | C |
| E37 | 370770944:1494536722-1494536726 | 150541150:476903484-664186692 | (6264.5, 7182.0) | 5 | 3.9 | BetweenTwo | 1551384490:476903484-1634398721 | H |
| E38 | 370770944:1494536722-1494536726 | 1551384490:476903484-1634398721 | (6264.5, 7182.0) | 5 | 5.6 | BetweenTwo | 150541150:476903484-664186692 | H |
| E39 | 370770944:1494536722-1494536726 | 418711030:317438509-476903484 | (6264.5, 7182.0) | 5 | 1.9 | BetweenTwo | 1551384490:476903484-1634398721 | H |
| E40 | 370770944:1494536722-1494536726 | 51586616:660458345-1634398721 | (6264.5, 7182.0) | 5 | 5.6 | BetweenTwo | 150541150:476903484-664186692 | H |
| E41 | 424978206:13481887908-13481887912 | 331358138:254038542-254039741 | (6876.0, 7702.7) | 10 | 7.1 | BetweenTwo (track on the road: 3 m) | 23457473#0 | C |
| E42 | 424978206:13481887912-13481887942 | 331358138:254038542-254039741 | (6881.4, 7713.1) | 17 | 8.9 | BetweenTwo (track on the road: 12 m) | 23457473#0 | C |
| E43 | 698715449:1494536620-1494536720 | 51747277:660458349-6819582168 | (6130.5, 7080.1) | 9 | 0.7 | RailFitBreaks | 698715449:1494536620-1494536720 | G |
| E44 | 698715450:1494536720-12434324081 | 1551384490:476903484-1634398721 | (6260.4, 7183.5) | 2 | 2.4 | BetweenTwo | 51586616:660458345-1634398721 | H |
| E45 | 698715451:1494536574-1494536722 | 150541150:476903484-664186692 | (6245.6, 7154.4) | 27 | 3.4 | BetweenTwo | 23457630#0 | C |
| E46 | 157901080:253890925-6728832182 | 1248745625:8957238000-8957238004 | (5266.2, 7188.6) | – | – | Crossing (a widened curve over a road end, no run) | 1248745625:8957238000-8957238004 | I |

**Verdicts** (one sentence on whether the cause is right):

- **A (3, `Crossing`):** right. A level crossing holds the road at the track's height and the road ends on the track there, so it cannot give way.
- **B (10, `Bridge`):** right. A bridge deck is held (bridges are not moved or scaled) and the road runs along its approach or under it.
- **C (18, `BetweenTwo`, held by a waterway reach `…#0`):** right under today's rules, but only for now. The road lies between the track and a river or stream, and water is not moved until the water plan; the rail is held in the first pass and freed whole only in the second, which has no gain on this map. These are the largest group and the ones the water plan can resolve.
- **D (2, `BetweenTwo` and `Bridge`, road 46911144):** **doubtful.** 301 m of track stand on road 46911144 here (234 m in 14 pieces in the 375 m run, 67 m in 4 pieces). The cause holds in the data (the river 157901085 and the bridge 240795464 hold the road), but "kept track on a road" is what the plan wants at zero. For the maintainer. It is not the step's doing: `c00` already kept the track on this road (18 pieces on 46911144, `c00-joints.out` lines 209 to 212); the step removed the 6 pieces of the run on road 73987756 there.
- **I (1, E46, `Crossing`, no run):** right in the data. Road 1248745625 is a dead end in OpenStreetMap, and its end lies on the widened curve of railway 157901080 at (5266.1, 7188.1): one end contact, no pass-through (`CORRIDOR crossing_placed track … (5266.1, 7188.1) end`, `c16-cross7-on.out`). The drawn line of the railway does not touch the road. The contact is there on the unmoved roads too (`RAIL crossing_placed_unmoved_roads`), so it comes from the widening of the curve, not from the step's road moves. A trial solve of the second round would have made the track cross the road twice (`CORRIDOR CROSSING Second round … before 1 after 2 true held`); the crossing round held the arms, and that state was not kept. This is the ledger's class C. The fix is in the data: a level crossing in OpenStreetMap, or the road ended short of the track in the editor. For the maintainer (point 15).
- **E (1, `AtLimit`):** right. Road 331358138 has moved the full 20 m and is still 4.8 m short.
- **F (1, `WouldSplitNetwork`):** right. Taking the road out of the way would split the road network. 40 m of track are left out there.
- **G (2, `RailFitBreaks`):** weak. The cause is the rail fit's, not a hold: the fitted track breaks inside the room of the road (3.4 m and 0.7 m short, 5 m and 9 m long). It is a fit limit, not geometry.
- **H (8, `BetweenTwo`, held by a road):** right. The road lies between the track and another road that is itself held. E2 and E4 (road 257338874 beside road 46911144): road 46911144 is held by the river 157901085 and the bridge 240795464 (the road of verdict D). E9 (road 286830435 beside 73987756): 73987756 is held at the rail bridge 1343869453 and the crossing 1343869457. E37 to E40 and E44: the three-arm junction 660458345 next to two tracks, where roads 150541150, 1551384490 and 51586616 hold each other by their node.

### Every dropped road

The 11 roads were dropped in the bed of a waterway (the reach in the column "beside"): each is a droppable road (a track or
a service road) that lay in a river or stream bed and could not be moved out of it. The components of the road network stay 101. Metres are the part cut out (the whole
stretch where "from 0 m"). Together they are 1 708 m.

| road | kind (OpenStreetMap) | beside | at | length | verdict |
|---|---|---|---|---:|---|
| 1080626518:428124290-1581928001 | track, grade 4 | 1307316109#0 | (6970.7, 7298.2) | 88 m (12 to 100 m) | right: a rough track, a short piece in a creek bed |
| 1263041037:1259473270-11734945391 | track, grade 2, ground | 283887819#1 | (8152.8, 7636.6) | 107 m (the stretch) | right: a ground track end, nothing hangs on it |
| 176437750:1869688605-2484891172 | track, grade 1, gravel, bicycle and foot | 157874804#0 | (4514.0, 6441.7) | **576 m (the stretch)** | **doubtful:** the longest drop; before the step its edge lay 9.4 m inside the reach's room over 575 m (13.7 m short, moved 13.8 m; no figure after is printed). Check the channel width given to reach 157874804 before judging; a gravel track for bicycles and walkers |
| 176437750:1869688605-2484891172/side0 | the same road, a side piece | 157874804#0 | (4983.9, 6589.1) | 76 m (12 to 88 m) | doubtful, the same track |
| 211718393:253952321-253952333 | track, grade 2, fine gravel, named Schapbachweg | 669475177#0 | (4156.6, 5052.6) | 68 m (the stretch) | right: a short named track, beside a stream |
| 241310717:670401208-13898880266 | track, private, named Schablweg | 233434383#0 | (6467.2, 7911.6) | 177 m (4 to 181 m) | right: private, forestry |
| 241796487:2493863740-2493870974 | track, grade 3 | 23457752#0 | (5855.6, 6159.5) | **352 m (4 to 356 m)** | **doubtful:** a long forest track along the river 23457752; before the step it lay 8.4 m inside the reach's room (11.8 m short over 185 m), so the channel width of 23457752 is the first thing to check |
| 29130255:21628089-317500116 | service, a footway named Königsseer Fußweg | 23457752#0 | (6061.4, 6480.9) | 70 m (the stretch) | right: a footway, the river takes its place |
| 374744307:21628181-12446022234 | service, gravel | 23457752#0 | (5618.5, 5155.0) | 56 m (32 to 88 m) | right: a short service road |
| 387748738:9240132942-9240132942 | service | 1475354479#0 | (6745.7, 8081.8) | 102 m (the stretch) | right: a service road in a stream bed |
| 43869300:1380536703-1914252000 | track, grade 2, width 2 | 157901086#0 | (2017.9, 6090.1) | 36 m (the stretch) | right: a short track |

### The ten worst remaining runs

By shortfall times length (`short_m2`). The runs are ranked by the worst shortfall of a run times its length.

| # | at (x, y) | track m | short m | track stretch | road stretch | cause |
|---:|---|---:|---:|---|---|---|
| 1 | (5835, 6981) | 398 | 13.9 | 1343869452:1494536537-12434324001 | 46911144:253896900-12434324043 | `BetweenTwo` (river 157901085), the track stands on the road, see D |
| 2 | (5084, 7991) | 260 | 11.2 | 320086967:-1311076216833-1701333851 | 96036829:875456812-1112716203 | `BetweenTwo`, `Bridge`, `WouldSplitNetwork` |
| 3 | (5716, 7102) | 146 | 9.6 | 1343869452:1494536537-12434324001 | 257338874:664189429-2628993776 | a held bridge, a crossing, rivers (E1 to E7) |
| 4 | (5716, 7102) | 114 | 10.4 | 1343869452:1494536537-12434324001 | 73987756:664189429-6728841186 | a crossing and the rail bridge 1343869453 (E13 to E17) |
| 5 | (5578, 7125) | 88 | 8.2 | 157901080:253890925-6728832182 | 716032830:6728832175-6728841186 | `BetweenTwo` (the stream 157901073#0), `Bridge` |
| 6 | (5100, 7684) | 44 | 7.2 | 157901080:253890925-6728832182 | 157901072:1701333839-2619216003 | `Bridge` 157901070 (20 m of track left out on the road) |
| 7 | (5242, 7221) | 42 | 5.3 | 157901080:253890925-6728832182 | 1248745625:8957238000-8957238004 | `Crossing` |
| 8 | (6052, 7049) | 31 | 6.5 | 320086968:1494536537-1494536722 | 46911144:253896900-12434324043 | `BetweenTwo` (river 157901085) |
| 9 | (6052, 7049) | 29 | 6.5 | 136213589:1494536537-1494536574 | 46911144:253896900-12434324043 | `BetweenTwo` (river 157901085) |
| 10 | (5608, 7135) | 22 | 6.9 | 1343869452:1494536537-12434324001 | 716032830:6728832175-6728841186 | `Bridge` 1343869453 |

The 4 runs without exceptions (the first four of the maintainer's list) are smaller: 4 m, 6 m, 4 m and 6 m long.

### For the maintainer

The zeros of Step 3 are not reached, so the plan says to stop. Each open point with its evidence:

**1. The runs and conflicts without an exception.**
- Short runs without an exception (4 runs, 20 m):
  - (6131, 7080), 4 m: track 136213591 beside road 51747277, 8.3 m from the road's edge, 0.1 m short of the 6.0 m clearance.
  - (7051, 7653) and (7051, 7654), 6 m and 4 m: track 1474804339 on road 1299230196, the edge −2.2 m, 8.2 m short (the
    track stands on the road, 2 pieces, 6 m left out) and 2.5 m short on its other part.
  - (6259, 7182), 6 m: track 698715450 and road 51586616, the junction 660458345 next to two tracks, 3.9 m short.
- `road_rail_conflict` 24, all listed in the build output: 5 height steps at the rail bridge 1343869453 ((5495.9, 7108.2) to
  (5625.7, 7145.3), point 7), 2 at the T2 residual (5716.9, 7102.0) (point 3), 1 far K site (5164, 7812) (point 4), 3 platform
  findings (point 5), 4 widened-curve findings of 1343869452 across road 46911144 ((5838.4, 6978.6), (5881.9, 6959.3),
  (6013.4, 7007.8), (6027.0, 7026.1); every candidate curve crosses that road and the road beside the track squeezes), 4 findings
  of the short runs above ((6131.2, 7079.5), (6259.1, 7181.7), (7050.6, 7653.8), (7051.1, 7652.6)), and 5 height ties at (5740.0, 7072.0), (6112.0, 7064.0),
  (6128.0, 7080.0), (6250.4, 7178.3) and (6884.0, 7744.0) where a road cannot be kept beside the bed of the railway.
- Track on a road without an exception (4 findings, 14 m): 2 m kept on road 46911144 (the rest of the 67 m run is explained),
  2 m at (6885.5, 7721.5) (1470038558 on 331358138), 4 m of the 12 m at (6885.6, 7722.4) (424978206 on 331358138), 6 m
  at (7052.1, 7652.0) (1474804339 on 1299230196). The three left out pieces do not stand on the road (they are left out);
  by the strict "0 m of track on a road" the kept 2 m and the 4 m are the track that stands on a road.

**2. `road_not_drivable` 173 against 169 and `join_without_junction` 62 against 57.** Both come from the no-pin state chosen
in Task 16B3d (the pin of a junction's straight, commit 048b0e95, lowered `join_without_junction` to 57 but put `road_gap` at 66,
so it was taken out again). Every new
`road_not_drivable` site is traced: 10 re-placed pieces next to the straights of junctions, 4 height joints that moved
0.27 to 1.4 m, 1 at the cross-fall limit. The 6 extra joins are connected (no
stub, no gap): the moved road bends within the 6.25 m straight, so the piece is refused and an overlay is made. The measured trade
of the straightness-row patch (`/var/tmp/naves-railways-runs/c16b3d-r5-straight-row-port.patch`):

| variant | `road_not_drivable` | `join_without_junction` | `road_gap` | `road_rail_conflict` | corridor time |
|---|---:|---:|---:|---:|---:|
| shipped (`r3`, no pin) | 173 | 62 | 63 | 24 | 99 s |
| the row, round 4 | 166 | 58 | 65 | 22 | 109 s |
| the row with the port-reach bound (round 5, patch above) | 165 | 58 | 65 | – | – |

It meets `road_not_drivable` but not the join row, and costs 2 gaps (a gap is not connected; a join without a piece is). The
maintainer decides: patch (165 / 58 / 65) or the shipped (173 / 62 / 63).

**3. The T2 residual at (5716.9, 7102.0) and `rail_level_crossing_step` 0.48 m.** Two ties at the junction plane of the
level crossing: 0.18 m on road 73987756 and 0.12 m on road 257338874. The soft cost does not close them, and one junction
plane holds two ties of opposite sign. The crossing of the road 1343869457 and the track at (5716.4, 7101.9) stands 0.48 m
apart (road 277.53 m, rail 277.45 m), so no crossing block is laid (3 crossings, 2 with a block; `c00` had 3). The track never
follows the road's height (maintainer rule), so only the road gives way, and the solve cannot make it.

**4. The far K site (5164, 7812).** Road 169138468 cannot be kept where the bed of railway stretch 157901080 holds the
ground (two roads want heights 0.7 m apart). Narrowing the rail's claim is tuning and was not done. One conflict.

**5. The platforms.** Three `road_rail_conflict` findings at (6177.6, 7097.7), (6177.6, 7098.1) and (6178.4, 7096.7): the platform
of stretch 698715449 is not placed, 2.1 m and 1.4 m short of the clearance, because the roads beside it could not be moved
far enough. Two runs of the tracks around it, 63 m at (6151, 7088) and 8 m at (6154, 7082) (71 m; earlier runs said 83 m), are in
neither the exceptions nor the 20 m of "without exceptions": the platform's own stretch holds them. The ruling of Task 16A/B1 was to turn the platform's runs into `Platform` exceptions, and the build's `Cause::Platform` exists, but
it did not take on this example (the report of B1 said so: B1-4 had no effect on the example): the platform is not placed, its three findings
stay `road_rail_conflict`, and the 71 m of runs are counted nowhere. The decision needed: make the roads around the station give way
far enough to place the platform, or accept the platform as not placed and count its runs as exceptions.

**6. Bridge 1008887764.** A panel bridge (4 panels, 10.6 m) over a 10 m river at (8144.8, 7705.2): the deck ends 3.9 m above the
falling bank; the finding prints 3.2 m as the most it can stand there (the plan's notes say 3.6 m). No bridge model fits the whole
bridge (`bridge_wood2` would leave the road by 6.2 m, `bridge_wood_25` has no room). Likely real; a look at the map is needed.

**7. The ties near rail bridge 1343869453.** The earlier measure (Task 16B3b) found seven ties of 0.12 to 1.79 m at (5567 to 5633, 7117 to
7149): the road 716032830 and the side arm 73987756:875456908 are held 4.5 m under the deck of the rail bridge, and the track never
follows the road. In `r3` the conflict list holds five height steps along those roads, from (5495.9, 7108.2) to (5625.7, 7145.3): (5495.9, 7108.2) 0.11 m,
(5576.6, 7120.9) 1.11 m, (5618.9, 7146.0) 2.09 m, (5622.0, 7145.7) 1.04 m, (5625.7, 7145.3) 1.11 m. A true data conflict.

**8. The `rail_clearance` site (5603.1, 7134.1).** The bridge 1343869453 clears the line below by 3.2 m against the 4.5 m
the rule wants. The side arm 73987756:875456908 lies 1.5 m from the approach embankment and shares a junction 22 m from the
crossing with the road that must pass 4.5 m under the deck. Dropping every arm's ties at the node only moves the conflict into
the ground (review of Task 16B1).

**9. The crossing-round sensitivity (node 1112717582) and the flip of 1343869452's corridor choice.** Node 1112717582 stays in
`r3` and moves 14.8 m with the straightness row: the crossing rounds hold arms whole without the row and in windows with it,
so a small change of the first solve flips them. The same instability is behind the flip of the corridor choice of
railway 1343869452 (a change of one fit gave an uncaused 20 m on-road run and 0.87 m of the track shortfall, Task 16B3d
round 1). It is fit and crossing instability, deferred; a follow-up task.

**10. `road_grade` judged against the step-off run.** The limit of `road_grade` is read against `c16b3b-off` (25), not `c00c` (21),
because `c00c` has no rails in its height solve and the rails-on height solve moves road_grade on its own (the step off, rails
on: 25). On that, the step is 3 sites better (22). Against `c00c` it is 22 against 21, within its limit (23) either way.

Three points the plan did not list, with their evidence:

**11. Track on road 46911144 (D).** 301 m of track stand on a road beside river 157901085 (E10, E11: 234 m + 67 m). Both have an
exception (`BetweenTwo` and `Bridge`), so they are not counted. See the verdict D.

**12. The longest dropped roads.** 576 m of a grade 1 gravel track (176437750) and 352 m of a grade 3 track (241796487) are dropped;
the other nine are 36 to 177 m. The components stay 101; whether a gravel track for bicycles is dispensable is the maintainer's.

**13. The slow fuzz inputs (a known defect, B5).** `fit_line_with` and `corridor::solve` have no work budget: 3.5 KB inputs take 61 s, 69 s and more
than 120 s (the solve takes 26 s and 11 s of the first two). The fix is the separate part B5 (see Step 5). Not decided here.

**14. Member crossings and pieces left out.** Two Step 3 rows are unmet and were not in the list of the brief: pieces of track left out on
roads, 12 against 11 in `c00`; and member crossings (`CORRIDOR crossings`), road_rail 36 against 29 with the step off. The +7 is real and is entirely road × abandoned
trackbed. A trackbed is built as a gravel path (road pieces with no model, in the height solve), but the corridor step skips paths
(`corridor_stage.rs:1113`), so it moves roads without seeing the trackbed. The four roads were short of a river before the step; the old line
runs in the same valley. Road 28885429 now crosses trackbed 1332632987 11 times instead of 5 between (6118.3, 6677.4) and (6153.5, 6900.4): a road
and a path woven across each other with no junction. Road 333104024 crosses trackbed 1332632989 twice, at (6207.6, 7092.2) and
(6222.7, 7113.4) (0 before). Road 29130255 loses 1 at (6048.2, 6447.0) on a stretch the step dropped and gains 2 at (6041.4, 6427.4) and
(6025.5, 6389.8) on the next stretch, which moved 14.1 m. Road 374744307 loses 2 at (5602.2, 5180.5) and (5652.8, 5134.6) with a 56 m drop.
Crossings with the track are unchanged (5 and 5). This is a gap in what the step covers. The maintainer chooses: make trackbeds members
of the step (so that a moved road keeps its room from them or joins them), or accept these crossings.

**14, resolved (Task 16 part B6, 2026-12-20).** The maintainer decided on 2026-12-19: make the trackbeds members. An abandoned trackbed is now a held
member of the step (offset 0 over its whole length, never moved, never dropped) with the width of the painted path (3 m) and a road's
verge, so it asks for the room of a path as a neighbour and the room rows keep a road on its side of it (spec 5.2). Run `c18-b6.out`
(release build of the B6 commit, joints, rails on) against `c17-merge69.out` (before B6) and `c18-step-off.out` (the same code, `NAVES_CORRIDOR=off`):

| road x trackbed crossings (`CORRIDOR crossings_drawn road_trackbed`) | step off | step on |
|---|---:|---:|
| before B6 (`c17-merge69`) | 24 | 31 |
| with B6 (`c18-b6`) | 24 | **21** |

The step now makes no crossing with a trackbed: every pair has the step-off count (28885429 with 1332632987: 5 and 5, no weaving) except the
three crossings that lie on the parts of two roads the step cut out of the bed of water 23457752 (the drop of 29130255:21628089-317500116 takes 1 at
(6048.2, 6447.0), the drop of 374744307:21628181-12446022234 takes 2 at (5602.2, 5180.5) and (5652.8, 5134.6)), as before B6. So 24 - 3 = 21: equal to the step-off count
less the crossings of dropped road. `CORRIDOR crossings` road_rail is 26 (step off 29). The track's `track_m` is 2937.50, as before.

**14, fix round 1 (2026-12-20).** The trackbed asks room of roads only (a track, a waterway or another trackbed asks it none and gets none), and a road
still short of its room is a `corridor_exception` held by the trackbed (`Cause::Trackbed`). Run `c18-b6r1.out`: road x trackbed crossings 21 (step off 24; the 3 are
crossings of dropped road), `corridor_exception` 64 (47 + 17 of the trackbed), `corridor_road_dropped` 12, `track_m` 2937.50. The second pass's shortfall
`m2_before` of the one group is 93245 m2 (before B6: 88662; the first B6 run: 99880, with rail and water rows to the trackbeds). It is not back to 88662:
the 17 road x trackbed runs left after the step make 2596 m2 by short x length, and the rest is the roads that stay on their side of the trackbeds. Open sites
of this part: road_not_drivable at (6121.6, 6671.2) on road 28885429, 15 % over 58 m (it was 8 % over 35 m at (6117.7, 6652.1): the road no longer takes the 11 m
weave across trackbed 1332632987 and keeps its steep drawn line); `junction_angle_overlaid` 271 to 272 is unexplained (the example prints no site lines for it). Side
effects seen in the run, not judged: `RAIL platforms` 1 to 2 (the platform of 698715451 at (6178, 7097) is placed now) and `RAIL heights 698715451` 26 to 37 pieces.

**14, fix round 2 (2026-12-20).** A trackbed that is a bridge in OpenStreetMap is no member (no path is built on it, `rail_bridge_not_built`; its crossings stay held), so
road 28885465 at (6096, 6613) is no longer held off the gap and gets no false finding (1332632986 and 1332632988 have no run left). `Cause::Trackbed` is the last cause, so a
road's own cause (`naves:keep=yes`, a bridge, a crossing) names its part first. Run `c18-b6r2.out`: road x trackbed crossings 21 (step off 24), `corridor_exception` **70**
(64 before; the 16 road x trackbed runs left, one fewer than before, are cut into more findings because the run is split at the edges of the causes that now come first;
the output prints only the 40 worst, so the split is not listed finding by finding), `corridor_road_dropped` 12, `track_m` 2937.50, second-pass shortfall 93224 m2, corridor stage 87.2 s
(95.8 s in `c18-b6r1`, 91.6 s before B6). No other SUMMARY or RULE line changed against `c18-b6r1`. Known limit (spec 5.2): the parts of a trackbed that the build cuts out later
(`Rails::interrupted`: in water, large cut or fill) are not known when the step runs, so a road is held off them like off the rest of the line (example: 1332632990 at (6088.7, 6603.8)).

**14, fix round 3 (2026-12-20).** A trackbed that is a bridge in OpenStreetMap holds no 25 m approach in the step (`HoldSources::for_step`; the height solves keep theirs), so
the findings at (6105.7, 6629.4) (road 28885429) and (6082.4, 6589.3) (road 28885466) no longer say "a bridge is built there" about the unbuilt bridge of 1332632986. Run
`c18-b6r3.out` against `c18-b6r2.out`: every SUMMARY and RULE line is identical (`corridor_exception` 70, crossings road x trackbed 21, `corridor_road_dropped` 12, `track_m` 2937.50,
second-pass shortfall 93224 m2); only the stage time differs, 90.8 s (87.2 s in `c18-b6r2`, 95.8 s in `c18-b6r1`, 91.6 s before B6: noise). The two parts stay findings, now with the
cause `Trackbed`; the example prints only the 40 worst, so the two sites are not visible in the output and the change is shown by the unit test only.
**This claim was wrong** (re-review 3): the skip tested `Stretch::path` on the step's input rails, where `split_rails` never sets it, so it never applied in a build and the two
sites still named the bridge; the unit test set `path` by hand. Fixed in round 4 below.
Deferred minors: findings per run (up to 6 for one road x trackbed run), the wording "a level crossing is held there" for a road x trackbed crossing, and the water reason on a trackbed finding.

**14, fix round 4 (2026-12-20).** The trackbed bridges are now read from the fitted stretches (`trackbed_bridges`, with the `is_trackbed` test `members` uses) and passed to `hold_members`, so the
step's 25 m approach is left out for them in a real build; `HoldSources::of` (the height solves) is unchanged and the crossing holds stay on the drawn lines. `CorridorReport::holds` carries the
members' holds so that a build test can assert on them: `corridor_trackbed::an_abandoned_bridge_leads_nothing_up_to_it_in_the_step` (an abandoned way with `bridge=yes` after another, a road across
the first 5 m before its end; red on 41a48d99: trackbed `231` held 25 m, cause Bridge, by `232`; green). Run `c18-b6r4.out` (with the 40-line limit of the EXCEPTION print raised in a build
that is not committed) against `c18-b6r3.out`: every SUMMARY and RULE line is identical (`corridor_exception` 70, `corridor_road_dropped` 12, second-pass shortfall as before); stage time 91.5 s (90.8 s).
The two sites no longer name 1332632986: (6082.4, 6589.3) road 28885466 and (6105.7, 6629.4) road 28885429 now say the bridge is `28885465:317500125-317500126`, a road bridge that is built
(`OSMBRIDGEFIT bridge_wood2` at (6096, 6613)); the rail bridge 1332632986 stays only in `rail_bridge_not_built`. The counts do not move: the two parts stay findings, with another cause.

**15. Class C, the 46th exception (E46).** The widened curve of railway 157901080 ends up under the dead end of road
1248745625: the road's end lies on the track at (5266.1, 7188.1), one end contact with no level crossing in the data.
The drawn line does not touch the road, and the step's road moves do not cause it (the same contact is there on the
unmoved roads). A trial of the second round that crossed the road twice was held back by the crossing round. See
verdict I.

**16. The 7 height conflicts that "cannot come to the track's height".** The plan's Step 3 says each such conflict is a defect to
fix, not a stop. Seven remain in `r3` (5 at the rail bridge 1343869453, 2 at the T2 residual) and stand by rulings (the track
never follows the road's height; the bridge deck is held 4.5 m above the road). They stand against the text of the plan by ruling.

**17. Findings added by Task 16B3c.** `bridge_deck_far_from_ground` (not Task 14's): the deck end is higher above the original ground than the road's earthwork
allowance for the side slope there (for a panel grid: what hangs below the panel plus the fill limit plus the clearance it keeps over what is under it).
It has 1 finding here (bridge 1008887764). `bridge_clearance_implausible`: a clearance under a bridge above what it should be plus the 30 m
earthwork allowance of unknown ground (`Clearance::plausible_max_m`); 0 findings here. Both report and change nothing.

**Rulings in this section.**
- Ruling: no corpus seeds added — why: the seed test fixes an expected result per seed name, and 179 hash-named files would need a generalised test; `valid` and `hairpin` already run the solve — cost if wrong: the next fuzz run starts without these 304 inputs (it finds them again in minutes).
- Ruling: the fix of the slow fuzz inputs (a work budget) is part B5, not made here — why: it is a code change to the exact fit and the solve, and the coordinator separated it — cost if wrong: `make fuzz` stays slow and can hide real crashes until B5 lands.

## Corridor: with water

Task 20 measured the corridor step with the water stage on. The water stage stays off by default. All figures are for the
example at `terrain_size` 2048, joints solve, railways on, from one release build of `road-analysis` on `5ca9add7`
(`NAVES_RAIL=on`, `NAVES_RAIL_ONLY=1`, `NAVES_THREADS=4`). `NAVES_VEGETATION`, `NAVES_POWER` and `NAVES_FINDINGS=1` are
new switches of the example. One switch that leaves out the moving of streams off spurs, and a dump of the built
geometry, were added for these runs only and are not committed. Nothing was looked at in the game.

| run | water | corridor step | what else |
|---|---|---|---|
| `a0` | off | off | the road baseline of this code |
| `a` | off | on | |
| `b` | on | on | the run that is judged |
| `c` | on | off | |
| `d` | on | on | streams stay where they are drawn |
| `e` | on | on | vegetation and power lines on |

`b` and `e` were each run twice. The second run gave the same findings, sums and built geometry, byte for byte.

### The "before" figures

Task 7's "before" (`c07c-joints`) is from an older `main`, and it counted only the water under bridges and dips, on the
drawn lines. It is not comparable figure for figure.

| metres of line short of its room | Task 7 before | `a` (water off) | `b` before the step | `b` after the step |
|---|---:|---:|---:|---:|
| road and water | 19 046 | 18 856 → 14 170 | 17 267 | 9 788 |
| track and water | 2 666 | 1 431 → 1 431 | 1 325 | 1 235 |
| road and track | 4 273 | 1 777 → 1 588 | 1 777 | 1 543 |

The `a` column shows before and after the step. This run still had the drawn waterways in the step's solve with the
water stage off, which is why the step changes its figures there; since then water off only measures them.

### After the step, by class of water (`b`)

Metres are the length of the runs, or of the parts of runs. "Outside" means no `corridor_exception` names a cause; these
are the `road_water_conflict` and `rail_water_conflict` findings.

| line and water | with a cause, m | outside, m | outside, runs |
|---|---:|---:|---:|
| road, river | 6 063 | **816** | 64 |
| road, stream | 1 834 | **732** | 80 |
| road, creek | 310 | **71** | 10 |
| track, river | 1 018 | **129** | 6 |
| track, stream | 91 | 0 | 0 |
| track, creek | 0 | 0 | 0 |

The causes of the road runs, in metres: a bridge 3 883, a lake or river area 985, between two lines 1 297, a level
crossing 756, a detour 394, the longest move 216, a knot 198, a structure in the water 198, a tunnel 90, other water
177, a lot 15. The causes of the track runs: a level crossing 280, a bridge 234, between two lines 160, a lake or river
area 137, the longest move 246, a knot 26, a line across itself 21, a rail fit that would break 6.

Whether each cause is the right one was not checked site by site. A river drawn as an area is the largest thing that
never moves. The longest runs with a cause are road 46911144 beside river 157901085 (231 m, 10.9 m short, between two
lines), road 46911147 beside stream 157901073 (185 m, river area) and road 236042176 beside river 157901086 (178 m,
detour).

### Water moved and earth moved (`b`)

The step moved 103 waterway members over 12 800 m: 22 rivers (7 080 m, furthest 6.9 m), 64 streams (5 008 m, furthest
10.0 m) and 17 creeks (712 m, furthest 10.0 m). The furthest river is 6.2 m sideways, a little over the 6 m the manual
gives.

The cut of a moved channel is not measured alone. The beds of all water cut 10.55 million m³ in `b` and 10.47 million m³
in `c`, so the moves add about 81 000 m³. 14 moved reaches are cut more than 6 m deep (`corridor_earthwork_large`), the
deepest 19.2 m (stream 157874804, at (3600, 5867)).

Moving streams off spurs (`d` against `b`) saves 1.47 million m³ of cut. It changes little else: `road_water_conflict`
152 → 154, `road_in_water` 339 → 348, `rail_in_water` 19 → 21, `road_not_drivable` 228 → 227.

### Acceptance rows

| row | state |
|---|---|
| no metre of road or track short of a channel's room without a named cause | **not met**: 1 619 m of road, 129 m of track |
| `road_water_conflict` 0 / `rail_water_conflict` 0 outside exceptions | **not met**: 154 / 6 |
| road × water and track × water crossings equal to the run without the step | met: road 30 bridges, 99 culverts, 3 fords and track 1 bridge, 3 without a deck, 4 culverts in `b` and `c` |
| road × track crossings equal | **not met**: 5 level crossings (3 with a block) in `b`, 3 (3 with a block) in `c`, 3 (2) in `a` |
| `road_in_water`, `road_over_water` not above the run without the step | met: 348 against 533, 1 against 1 |
| rail and road rows of Task 16 | **not met**, see below |

The two added level crossings are road 46911144 across track 1343869452, at (5837, 6978) with a block and at
(5885, 6958) 0.37 m off its height with none. With water off the road crosses the widened track there too, but the build
reports it as a `road_rail_conflict` and makes no crossing.

### The rows of Task 16, again

The limit of a road rule is `a0` + max(2, 2 %), as in Task 16 it was `c00c`. `road_not_drivable` may not be above `a0`.

| row | Task 16 (`c00c` → step) | `a0` | `a` | `b` | `c` |
|---|---|---:|---:|---:|---:|
| `road_not_drivable` | 169 → 173 | 125 | **137** | **227** | 271 |
| metres of road not drivable | | 2 902 | 3 007 | 5 398 | 8 766 |
| `join_without_junction` (limit 57) | 55 → 62 | 55 | **62** | **61** | 55 |
| `road_gap` (limit 67) | 61 → 63 | 65 | **68** | **69** | 65 |
| `road_grade` | 21 → 22 | 25 | 23 | **28** | 29 |
| `bridge_buried` | 7 → 5 | 8 | 8 | 6 | 4 |
| `earthworks_capped` | 81 → 78 | 81 | 71 | 79 | 80 |
| `road_in_water` | 6 → 6 | 7 | 7 | 348 | 533 |
| `road_misses_terrain` | 3 926 → 3 886 | 3 408 | 3 465 | **4 310** | 4 577 |
| `road_conflict` (limit 1 375) | 1 449 → 1 410 | 1 348 | 1 374 | 1 371 | 1 372 |
| `overlay_end_shows` | 236 → 236 | 26 | 24 | 24 | 26 |
| `road_kink` | 10 → 11 | 9 | 9 | 11 | 9 |
| `path_too_steep` | 171 → 169 | 173 | 166 | **213** | 222 |
| `road_rail_conflict` (target 0) | 54 → 24 | 54 | **24** | **19** | 55 |
| `corridor_exception` | 0 → 46 | 1 | 70 | 138 | 50 |
| `corridor_road_dropped` | 0 → 11 | 0 | 12 | 4 | 0 |
| track short, without exceptions (target 0) | 20 m | 1 688 m | **20 m** | **17 m** | 1 688 m |
| `rail_piece_on_road` findings (target 0) | 4 | 17 | **4** | **5** | 17 |
| pieces of track left out on a road (limit `a0`) | 12 (`c00` 11) | 14 | 12 | 10 | 14 |
| `rail_gap` / `rail_kink` (≤ 10 / ≤ 2) | 9 / 2 | 9 / 2 | 9 / 2 | 9 / 2 | 9 / 2 |
| track (≥ 2 938 m) | 2 937.50 | 2 937.46 | 2 937.50 | **2 935.70** | 2 937.46 |
| level crossings (with block) | 3 (2) | 3 (3) | 3 (2) | **5 (3)** | 3 (3) |
| furthest sideways road move (≤ 20 m) | 20.0 | – | 20.0 | 20.0 | – |

The road figures of `a0` differ a lot from `c00c` (for example `road_not_drivable` 169 → 125, `overlay_end_shows`
236 → 26). `main` has moved since; this was not traced change by change. With water off, the member crossings of the full
example are as Task 16 left them: road and track 26, road and water 78, track and water 6. The road network has 101
components in the clean-up, which runs before the step.

What water on changes for the rows: about 2.4 km more road is not drivable (227 findings against 137), `road_in_water`
goes from 7 to 348, and `path_too_steep` from 166 to 213. The step itself helps here: without it (`c`) the figures are
worse still.

With water on the build also reports `water_leak` 129, `water_clearance` 22, `rail_in_water` 21, `lake_too_shallow` 64,
`waterway_reversed` 7, `waterway_uphill` 3 and `waterway_tunnel_omitted` 15. `bridge_deck_far_from_ground` is gone
(2 in `a`, 0 in `b`).

### Vegetation and power lines on (`e`)

This had not been run on a map before. It finishes. The findings are those of `b`, plus one
`vegetation_followers_dropped`. It plants 1 144 063 trees and bushes and places 171 power objects and 462 wire pieces.
The example has no tree cover file, so the forest density is random.

| | `b` | `e` |
|---|---:|---:|
| whole run | 157 s | 202 s |
| peak memory of the run (cgroup, with page cache) | 1.0 GB | 2.4 GB |

The times are of the second runs, on a machine with other work (load 5 to 30).

No trunk and no pole stands on a road, a track or a water surface of the build (checked at the point, against the
outlines of the objects). None stands in a channel that the corridor step or the spur pass moved. 384 plants stand
inside the bank tops of 41 river and stream reaches that did not move, mostly near the edge (12 in the inner half of the
width), and 11 inside a lake's outline. Where this comes from was not looked into.

### Defects seen

- `corridor_road_dropped` says "in the bed of railway stretch" and then names a waterway (for example 233434383#0/0).
- A `bridge_buried` message ends "held by the road " with no id (known since Task 17).
- With water on the map has no culvert pipe: 34 culverts are built as fills (`bridge_culverted`), and the other road
  culverts have no model.

### For the maintainer

Before water goes on by default:

1. Drivable roads. 227 `road_not_drivable` against 137 with water off, and about 2.4 km more road that cannot be driven.
2. The roads and tracks short of a channel without a cause: 154 road runs (1.6 km) and 6 track runs. Each needs a cause
   or a fix.
3. `road_in_water` 348 and `water_leak` 129. These were not judged site by site.
4. The two new level crossings on road 46911144, one of them without a block.
5. The acceptance line "no metre short and no conflict without a named cause" cannot be met before 2.
6. A game check of the sites below.

Sites to look at in the game (run `b`):

| at (x, y) | what to look at |
|---|---|
| (6011, 7004) | Road 46911144 is squeezed between the main line and a river. |
| (5801, 7001) | The track stands on road 46911144 for about 110 m. |
| (5837, 6978) | A new level crossing on road 46911144. |
| (5885, 6958) | The road crosses the track 0.37 m off its height, with no block. |
| (5714, 7101) | Road 1343869457 crosses the track 0.16 m off its height, with no block. |
| (5146, 7452) | The level crossing with a block: flush and drivable. |
| (6194, 7112) | The station and its platforms. |
| (5728, 7084) | The ground stands above the underside of bridge 240795464. |
| (5702, 7078) | The same bridge misses its road by 2.8 m and is only 1.5 m over the water. |
| (6448, 7288) | The ground stands above the underside of bridge 172190184. |
| (5124, 7464) | The ground stands above the underside of bridge 788287708. |
| (8145, 7705) | A steep road at bridge 1008887764, deck low over the water. |
| (5136, 7476) | The track is 11 m short of room to a stream. |
| (5592, 7128) | The bank beside the track ends under the water surface. |
| (5319, 7159) | The track lies below the bank top of the water. |
| (5668, 5464) | The bank beside the track ends just under the water. |
| (2626, 6044) | A road is 16.5 m short of room to the river. |
| (1276, 6210) | A road is 15.5 m short of room to the river. |
| (6476, 7640) | A road runs 40 m too close to a stream. |
| (2334, 6296) | A road moved into a deep cut, steep and close to the stream. |
| (2248, 6122) | A road stands 4 m off the dug bed and is very steep. |
| (2496, 6048) | A road stands 2 m off the bed height. |
| (4192, 6600) | A road beside a creek cut 11 m deep. |
| (3619, 5741) | A road off the bed height near a ford place. |
| (6492, 7296) | A road hangs beside a deep cutting. |
| (6509, 7300) | A steep road beside the water. |
| (6972, 7276) | Water ends in the air at a culvert beside a road below the bank. |
| (3600, 5867) | The deepest cut of a moved stream. |
| (509, 8080) | A culvert built as a fill without a pipe. |
| (3925, 6230) | A road moved 20 m and cut 12.5 m deep. |
| (6467, 7912) | A dropped road: two clean ends, nothing left in the bed. |
| (2018, 6090) | The second long dropped road. |
| (5097, 8066) | Road 96036829 beside the track on the slope. |
| (4514, 6442) | The road that was shortest of room to water before the step. |
| (3904, 6174) | The second of those. |
| (5261, 5099) | A road crosses water far below it without a bridge. |
| (6885, 7745) | The narrow gauge track has a gap and stands near a road by the water. |
