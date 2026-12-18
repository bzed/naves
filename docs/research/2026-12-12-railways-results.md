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
