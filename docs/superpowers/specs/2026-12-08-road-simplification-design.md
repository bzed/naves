<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
SPDX-License-Identifier: AGPL-3.0-or-later
-->

# Simplifying road splits: islands, carriageways, joins

Status: design, 2026-12-08. Written by the assistant from the maintainer's task ("find an algorithm to simplify roads
so they keep their intended usage but road splits - like at large crossings or other parts - are simplified") and two
game screenshots. The maintainer could not be asked while this was written: decisions the maintainer made earlier
are marked **(maintainer)**, everything else is the assistant's call. The ten questions this design left open were
answered by the maintainer on 2026-12-08; they are in *Decisions*.

This design extends the network clean-up (`2026-11-18-network-cleanup-design.md`, module `netclean`). It adds steps to
that stage; it does not add a second stage or a second graph.

## Why

OpenStreetMap draws what a driver sees: a traffic island is two one-way ways around it, a turn at a large crossing
is a slip way of its own, a road with a median is two carriageways. On a map that is right. Náves builds every way
from full-width road pieces on a map scaled 0.5, so the two ways around an island of 3 m lie 3 m apart and are 9 m
wide each. The pieces lie on top of each other, each wants its own height, and the junction pieces (11 T, 4 X, all at
90 degrees, 12.5 m long) fit none of it.

### What the two screenshots show

Positions are map metres of the Berchtesgaden example (scale 0.5, terrain size 2048, build
`/var/tmp/naves-bc-game/branch/build`, report `build/report.json`). The way ids are OpenStreetMap's.

**Site A, (6802, 7685)**, shot `run8/shots/05-culvert-top.png`. The B 305 (primary, ways 39782359, 39782358,
233434379) with the service way 23632067 beside it for 99 m, the bridge 39674984 of Bergwerkstraße and, at the top,
a small one-way loop at a car park entrance (ways 164365023 and 1554735734 of 9 m each, continued by parking aisles).

- The sidepath step dropped 49 m of 23632067 (`road_sidepath_dropped` at (6823, 7714)) and joined the rest to the
  B 305 in a shallow merge, as designed. In the game that is the wide fork in the middle of the picture: two roads
  of 12 m and 10 m width that meet at a few degrees and overlap for tens of metres. `road_gap` of 5.6 m at
  (6815, 7697), `road_conflict` of 1.5 m at (6803, 7699) and 1.9 m at (6809, 7711).
- The loop at the top is the same kind of thing as site B: a split a few metres long that only exists in the
  drawing.

**Site B, (6810.5, 7806.3)**, shot `/var/tmp/naves-gridsolve/game/look/grid/shots/21-junction-top.png` (site 21,
"a junction piece"), 120 m north of site A on the same road. The St 2100 (secondary, way 484580369) meets the B 305
in a T. OpenStreetMap draws the T as a triangle around a traffic island: the St 2100 splits at node (6797, 7799) into
two one-way ways of 15 m (261779251, 261779254) that reach the B 305 at two nodes 9 m apart (way 137639789 between
them, tagged `turn:lanes:forward=left|none`). The island has 63 m². A second triangle of 83 m² sits beside it
(23631313, 169968512, 484580369). Eight junction nodes lie within 45 m. In the game: two arms leave the main road a
few metres apart, a patch of a third road lies across them, and nothing meets at a piece's port. `road_gap` at
(6810, 7812), five `road_conflict` within 40 m.

### How often it happens

Counted on the road ways of the project's OSM copy (2486 ways, 1520 junction nodes), before any step of Náves, with a
script outside the repository. They are upper bounds: the lot step, the sidepath step and the stub step already
remove some of it.

| What | Count | Examples (map metres, ways) |
|---|---|---|
| Faces of the road graph whose roads leave no free ground inside (see step 2), roundabouts not counted | 70 | (6807, 7800) 137639789, 261779251, 261779254; (6293, 7202) 294719582, 1547333670, 1547333671; (6233, 8064) 4088762, 284138594, 287419228. Three of the 70 touch a bridge or tunnel and would be left |
| ... of these with a one-way way on the boundary | 34 | |
| Lens: one road drawn as two one-way ways around an island, both ends shared | at least 5 | St 2097 at (5474, 7388): 275847447, 275847468, 45 m long, 3.3 m apart; B 319 at (7733, 7242): 288715315, 288715330 |
| One-way ways (not roundabout) | 137, 3.84 km | 100 of them shorter than 25 m |
| ... running against another one-way way within 20 m | 1.85 km | B 305 at (2807, 6014): 715025602, 715025603, 73 m, up to 11 m apart |
| `highway=*_link` | 3, 70 m | primary_link 894383481 at (6176, 7055), in a face of 9 ways |
| Junction to junction in less than 6 m / 6 to 12.5 m / 12.5 to 25 m | 108 / 200 / 291 | |
| Junction nodes in a group linked by pieces under 25 m | 755 of 1508 | 20 nodes at (6218, 6638), 10 at (6280, 7194), 9 at the station (6195, 7330) |
| Junction arms less than 30 degrees apart | 127 | |
| Ways with `turn:lanes` | 37 | no geometry of their own |

Of the build's 345 `road_gap` findings, 219 lie within 20 m of a junction of such a group (half of all junctions
are in one), and 27 of the 62 `join_without_junction` findings. Of the 8 `road_junctions_not_merged`
findings, 7 have the reason "a longer stretch joins junctions of the cluster": that is an island, which the junction
merge rightly refuses.

Berchtesgaden has no long dual carriageway. Anywhere with a motorway or a town bypass has one, and Náves has to work
anywhere **(maintainer)**.

## Goal

Road splits that exist only because of how OpenStreetMap draws become what the piece set can build: one road, one
junction. Roads stay drivable and usable; that is the only goal for roads **(maintainer)**.

### What "keeps its intended usage" means

These are the invariants. Each is a test (see *Tests*).

1. **Reach.** Every node that had a road leading out of a simplified place is still in the graph, in the same
   connected component as before. The number of components never grows.
2. **Directions do not count.** DayZ roads have no direction. Two one-way carriageways become one two-way road;
   every movement that was allowed stays possible, some forbidden ones become possible.
3. **No detour.** Between any two surviving nodes the way along the roads grows by at most the move limit of the step
   (20 m) for each simplified place on it. Mostly it gets shorter.
4. **The main road does not move.** At a junction the road of the highest rank (Asf1 > Asf2 > City > Asf3 > Grav > Mud,
   then the longer through road: `overlay_rank`) keeps its line. The exception is a pair of carriageways: both move
   to the line between them.
5. **Nothing moves far.** No node moves by more than the step's limit; the finding says by how much.
6. **Fixed things stay fixed.** A bridge or tunnel end, a roundabout that was kept, a held road (`naves:keep=yes`)
   and a lot are never moved or dropped by these steps. One exception (2026-12-18): the bypass step drops a tunnel
   that is not built anyway (underpasses were opened before the clean-up and a tunnel left in the graph gets no
   pieces), together with the loop that led to it.
7. **Nothing is silent.** Every dropped, merged or moved piece is a finding in the report **(maintainer)**, and
   every place that was looked at and left is one too, with the reason.

### Non-goals

- Thinning the network, with one exception: a loop back to the same road within the limits of step 2b is not a road
  of its own at this scale. Otherwise a short service road or a spur that does no harm stays ("if it doesn't disturb us and is
  rendered without issues - leave it" **(maintainer)**; "a service road of 20 m stays").
- Turn lanes. `turn:lanes` and `lanes` are tags on one way; they draw no extra line and the piece set has one width
  per surface. They are not read.
- Grade-separated interchanges. Ramps between roads at different heights carry a connection and stay; the ramp of a
  levelled crossing is already dropped (`drop_levelled_ramps`).
- New junction pieces, a change to how pieces are chosen, the height solve.
- Parallel roads of the same rank that are not carriageways of one road (a frontage road) **(maintainer)**.

### Anti-goals

- A lost connection (invariant 1).
- A junction with more arms than before that still gets no piece and looks worse than the island did.
- A main road that swerves to meet a side road.
- Output that depends on the order of the input or of a map's iteration.
- Removing what did no harm.

## What exists and what is missing

| Pattern | Today | Missing |
|---|---|---|
| Road drawn twice, lesser road on a higher one | `drop_duplicates` (within the road's width, 25 m, 15 degrees) | nothing |
| Lesser road beside a higher road | `netclean::drop_sidepaths` (15 m, 30 m run), joined by a shallow merge | the shallow merge is the fork of site A (step 5) |
| Roads inside a car park or camp site | lot step: removed, the lot is a surface **(maintainer)** | nothing |
| Small roundabout | `collapse_small_rings` (radius under 10 m) | the splitter islands of a kept roundabout (step 2) |
| Dead ends under 6 m | `drop_stubs` | nothing |
| Junctions under 6 m apart | `merge_junctions`; refuses a cluster that a longer stretch joins | islands (step 2); junctions 6 to 12.5 m apart, an open point of the clean-up design (step 3) |
| Loop from a road back to the same road | nothing | step 2b |
| Junction on a bridge end | `make_approaches` | nothing |
| Ramp of a levelled crossing | `drop_levelled_ramps` (`link` flag) | slip ways at a level junction (step 2) |
| Two carriageways of the same rank | nothing: the sidepath step needs a higher road | step 1 |
| No junction piece fits | overlay: the higher road lies over the lower **(maintainer)** | fewer such places (steps 2, 3, 5) |
| Curves too tight | `smooth`, `reroute` (both off by default) | not part of this design |

Tags: `osm::WAY_TAGS` keeps `highway`, `junction`, `bridge`, `tunnel`, `layer`, `foot` and the surface tags. `oneway`
is not kept, and a stretch has no direction.

## Approaches

**1. Merge every junction within a radius** (OSMnx `consolidate_intersections`, graphways' 5 m rule; our
`merge_junctions` with a larger `JUNCTION_MERGE_M`). One number, little code. It merges by distance alone: a
staggered pair of real side roads 20 m apart goes the same way as an island of 20 m, a long island is missed, and a
merged node sits at the mean of its cluster, so the main road gets a kink. Our own step already refuses the island
case for a good reason (a loop). Rejected as the main tool; kept, bounded, as step 3.

**2. Buffer the roads and take the centre line of the area** (parenx: raster skeleton or Voronoi; neatnet uses a
Voronoi skeleton for clusters). Handles any shape with no cases. The result has no road identity: which line is the
B 305, which stretch id an edit hangs on, what is a bridge. It moves every road a little, the main road too, the lines
are wobbly, and a skeleton library plus polygon buffering is a large dependency (`geo`, a Voronoi crate). Rejected.

**3. Tags only** (cityseer's way, OSRM and Valhalla for guidance: `junction=*`, `highway=*_link`, `oneway`, same
`name`). Cheap where the tags are good. Berchtesgaden's 70 faces carry a one-way tag in 34 cases and a link in 2;
the rest are untagged triangles. Global data is not tagged evenly. Rejected as the test, kept as evidence.

**4. Stroke-based selection** (Thomson and Richardson's strokes, Mackaness: build through roads, keep the long and
important ones, drop the rest). It answers "which roads to show at a smaller scale", which is thinning, a non-goal.
The stroke itself is useful: Náves has it already as `roadnet::chains`.

**5. Faces that cannot be built, resolved by through roads (chosen).** The idea is neatnet's (Fleischmann,
Vybornova and others, 2024 and 2025): look at the faces of the road graph; a face that is no block but a drawing
artifact is replaced, and which of its edges stay is decided by whether a through road continues over them. Two
changes make it fit Náves:

- neatnet finds artifacts by a statistical index of shape and size over the whole network. Náves knows exactly when
  a face is an artifact: when the pieces of the roads around it leave no free ground inside. That is one geometric
  test with the piece widths, the same idea as "disturbs" in the sidepath step, and it needs no tuning per region.
- neatnet replaces hard cases by a skeleton. Here the highest road through the face stays where it is (the spine)
  and the other corners move onto it. Stretch ids, bridges and edits survive.

Faces cannot see a carriageway pair that never closes (cut at the map's edge, or crossing other roads on bridges),
so pairs get a step of their own with the sidepath step's sampling (step 1). What a collapse leaves close together
is the junction merge's work (step 3), and what still meets at a bad angle is squared (step 5).

**Crates looked at** (AGENTS.md, reuse before you write; crates.io on 2026-12-08):

| Crate | What it is | Verdict |
|---|---|---|
| `osm2streets` (A/B Street, Apache-2.0) | merges dual carriageways, sausage links, short roads | not on crates.io (git dependency, own `geom` types, own OSM reader, API "not stable yet"); git dependencies are not allowed. Its list of transformations confirmed the cases |
| `graphways`, `osm_graph`, `osmnxr-core` | routing graphs with a `simplify` module | degree-2 chains and node merge by distance (approach 1), no geometry kept for our use |
| `polylabel` 3.3 | pole of inaccessibility of a polygon | the test here is weighted by the road width per edge, which it cannot do; it needs `geo` types |
| `geo` 0.34 | geometry algorithms | large tree for segment distance and line crossing, which `roadnet` and `netclean::sidepath` already have |
| `petgraph` 0.8 | graphs | components and nearest paths are 30 lines on the existing sorted maps; its maps would need care for a stable order |
| `dcel` | doubly connected edge list | faces of a graph with given node order are one loop over sorted arms; not worth a dependency |

No new dependency. The plan's first task per step repeats this check for what it writes.

## Design

### Where it runs

`generate::fitted_graph_from` stays as it is up to the clean-up. In `netclean::clean_with`:

lot step (0) → **carriageways (1)** → sidepaths → stubs and specks → **islands (2)** → **bypasses (2b)** → junction merge, **with the
staggered pass (3)** → bridge approaches → **square joins (5)**, called from `fitted_graph_from` right after
`clean_with` because it needs the catalogue's arc radius.

- Carriageways come before the sidepaths, so that a track beside a dual carriageway is judged against the one road
  that is built.
- Islands come after the lot step (car park loops are gone), after the sidepath step (its connectors make and remove
  faces) and before the junction merge (a collapse leaves close junctions; and the merge no longer meets clusters it
  must refuse).
- Bypasses come after the islands (a collapse can make a loop of what was a face) and before the junction merge, so
  that the merge no longer meets the extra arm of the loop's end (site 7's `arms` refusal).
- Squaring comes last in the clean-up: it needs the final nodes and the bridge approaches.

Each step is `fn(&RoadGraph, …) -> (RoadGraph, reports…)`, deterministic, without panics, on sorted ids, with one
`…_ENABLED` constant, as the clean-up design says. `CleanReport` gets the new lists;
`CleanReport::components_by_step` gets one entry per new step.

### Step 0: the `oneway` tag

`osm::WAY_TAGS` also keeps `oneway`. A road feature and a stretch get `oneway: Oneway` (`No`, `Forward`, `Backward`,
relative to the order of the points).

- `yes`, `true`, `1`: `Forward`. `-1`, `reverse`: `Backward`. `no`, `false`, `0`, `reversible`, `alternating`: `No`.
- Without the tag: `Forward` for `junction=roundabout` or `circular` and for `highway=motorway` and `motorway_link`,
  else `No`.
- It is one of the attributes that cut a stretch. Where a stretch is stored against the way's direction, the value
  is turned.
- A project's OSM copy made before this change has no `oneway`. Nothing fails: step 1 finds no pairs and says so
  once in the log (`no one-way roads in the OSM copy: refresh the import`); step 2 does not need the tag.

`name`, `ref`, `lanes`, `turn:lanes`, `placement` and `dual_carriageway` are not read: the tests below are
geometric, and each tag kept makes every project's copy larger.

### Step 1: two carriageways become one road

**A pair** is two stretches (or chains of stretches, `roadnet::chains`) that

- are both one-way, of the same surface family and the same `layer`, neither a roundabout, a link or held,
- run against each other: at each sample of one (every `DUPLICATE_STEP_M`, 1 m) the nearest point of the other is
  within `CARRIAGEWAY_MAX_M` (20 m), the headings are opposite within `CARRIAGEWAY_HEADING_DEG` (25 degrees), and
  each lies on the same side of the other throughout,
- for a run of at least `CARRIAGEWAY_MIN_RUN_M` (30 m), the sidepath step's number. Shorter splits are islands.

**Merged only if it disturbs** (the sidepath step's test): somewhere on the run the two roads' pieces overlap or
leave less than one terrain cell between them, that is, the lines are closer than the road width plus `cell_m`
(16 m for Asf1 at a 4 m cell). A pair that keeps its distance stays two roads and is not reported.

**The merge.**

- The new line is the middle between the two, sampled at 1 m and thinned as `without_specks` does. It is two-way,
  of the pair's family, a bridge where the two sides are twin bridges, a tunnel where they are twin tunnels.
- Every node on either carriageway within the run gets its place on the middle line (the nearest point). Two nodes,
  one from each side, that land within `JUNCTION_MERGE_M` (6 m) of each other become one (the lower id stays): a side
  road from the left and one from the right become one crossing.
- Every other stretch that ended at such a node ends at its new place, its end re-aimed over twice the distance the
  node moved (at least `JUNCTION_MERGE_M`). A stretch whose two ends are now one node and that is shorter than
  `CARRIAGEWAY_MAX_M` (the piece of a cross road between the carriageways) is dropped.
- **The ends of the run.** Where the two carriageways meet in a node (the tip of an island), the middle line starts
  there. Where they are cut at the map's edge, it ends at the middle of the two cuts, as a cut stretch does. Where
  they part (the median widens beyond `CARRIAGEWAY_MAX_M`) or end on a third road at two nodes (the two legs of a
  roundabout's splitter island), the middle line ends in one node: on the third road, the nearer of the two existing
  nodes; otherwise a new node, and each remaining carriageway is re-aimed to it over twice its offset.
- The new stretches are named `<lowest way id of the pair>/pair<n>`; the carriageways' own stretches go.

**Twin bridges** **(maintainer, 2026-12-08: a road part on the other side of a mountain must never be merged into
one bridge; only two bridges that are really the pair of one divided road)**. Two bridge stretches of a pair become
one bridge only if all of this holds, measured deck against deck, not carriageway against carriageway:

- every sample (1 m) of each deck that has the other deck beside it is within `TWIN_BRIDGE_MAX_M` (16 m, centre line
  to centre line) of the other deck's line. 16 m is the widest road (Asf1, 12 m) plus one terrain cell of 4 m: two
  decks further apart than that can stand side by side as two bridges, so nothing is gained by merging them. It is
  stricter than the 20 m of the pair itself;
- the headings there are opposite in driving direction, the lines parallel, within `TWIN_BRIDGE_HEADING_DEG`
  (15 degrees, the duplicate drop's number);
- at least `TWIN_BRIDGE_OVERLAP` (0.8) of the length of each deck has the other deck beside it, so the two start
  and end at about the same place;
- the two have the same `layer`.

The merged bridge runs over the part that both decks cover; what one deck is longer by is ordinary road of the merged
line. Twin tunnels follow the same rule. Two bridges of a pair that fail the test keep the whole pair as two roads
(`bridges_apart`). No other step merges a bridge with anything: bridges are on no face (step 2), and a bridge end is
never moved (steps 3 and 5).

**Kept and reported** (`road_carriageways_kept`, with the reason): one side is a bridge or tunnel where the other is
not (`mixed_bridge`); both are bridges or tunnels that are no twins (`bridges_apart`); a re-aimed road would cross a road it did not cross before (`would_cross`); a held stretch
would have to move (`held`); a component would split (`would_split`, which cannot happen by construction and is
checked all the same).

Finding: `road_carriageways_merged` (the stretches of both sides, the length, the largest move, at the middle of the
run).

### Step 2: islands

**Faces.** The faces of the graph are traced once per round: at every node the arms are sorted by heading (ties by
stretch id and end), and a walk that always takes the next arm clockwise closes a face. Bridge and tunnel stretches
are left out of the walk: what crosses on a bridge shares no ground, so the faces beside it join into one large face
that is never an island. The outer face (negative area) is skipped. A stretch that the walk passes in both directions
lies inside the face (a spur); it is not part of the boundary.

**An island** is a face with

- a perimeter of at most `ISLAND_MAX_PERIMETER_M` (400 m; only so that the test is cheap),
- no kept roundabout as the face itself (the inside of a ring is the roundabout),
- and a **free radius** below `ISLAND_FREE_M` (0 m). The free radius is the largest distance any point inside the
  face keeps from the roads around it, each road taken at its real width: the maximum over the points inside of
  `min over the boundary (distance to the line - half the road's width)`. Below zero, the pieces of the roads touch
  or overlap everywhere inside: there is no ground left that is not road. It is computed on a grid over the face's
  box (at most 64 by 64 points, not finer than 0.25 m).

On the input this holds for 70 faces; with `ISLAND_FREE_M` at 2 m (half a cell) for 95, at 4 m for 119, and from
there on real small blocks appear (a block of 517 m² at (6811, 6731) has 3.5 m).

**The spine.** What stays is one path along the boundary:

1. Every part of the boundary that belongs to one through road (a chain) is a candidate. The best one is the
   spine: first a chain that goes on beyond the island at both ends, then the higher family, then not a link and
   not one-way, then the longer chain (`overlay_rank`), then the lower stretch id. A roundabout's arc goes on at
   both ends, so beside a kept roundabout the ring is the spine.
2. Roundabout and held stretches on the boundary are fixed: they are never dropped or moved. If one of them is not
   on the spine, the island is kept (`fixed_roads`). (Bridges and tunnels are never on a boundary, see *Faces*.)
3. **Twins.** If the boundary is two paths between the same two nodes, of the same family, with lengths within
   `TWIN_LENGTH_RATIO` (1.25) of each other, and the two leave both end nodes in nearly one direction, within
   `TWIN_END_ANGLE_DEG` (8) of each other, so that neither goes straight on as a through road while the other turns
   away (the lens: one road drawn around an island; a flat slip triangle is no lens), the spine is the line in the middle of the two, named
   `<lowest id>/island<n>`, and both paths go.

**The collapse.** Every boundary stretch that is not on the spine is dropped. A boundary node that is not on the
spine and has a road leading away (a gate) moves onto the spine:

- to the point where its highest road leading away, continued straight along its heading at the node, meets the
  spine, if that point is within `ISLAND_MOVE_MAX_M` (20 m) of the node; otherwise to
  the nearest point of the spine, if that is within the limit; otherwise the island is kept (`too_far`);
- if a node of the spine that still has three or more arms lies within `JUNCTION_SPACING_M` (12.5 m) of that point,
  the gate becomes that node. Otherwise the spine is cut there and the gate keeps its id at the new place. A new node
  keeps `APPROACH_M` (8 m) from a bridge or tunnel end, as in the sidepath step;
- the roads leading away from the gate end at its new place, re-aimed over twice the distance moved (at least
  `JUNCTION_MERGE_M`). Their stretch ids stay, so edits on them survive.

At site B: the spine is the B 305, the two one-way ways of 15 m go, the node at (6797, 7799) moves about 14 m along
the St 2100's own line onto the B 305, and the St 2100 meets it in one T at about 90 degrees.

**Kept and reported** (`road_island_kept`): `fixed_roads`, `too_far`, `spur_inside` (a road ends inside the
island), `would_cross` (a moved road would cross a road it did not cross before), `deck_end` (a gate is a bridge or
tunnel end and is not on the spine), `would_split`, `no_spine` (the whole boundary is one road: nothing to drop).

**Rounds.** Islands are collapsed in the order of their free radius, smallest first (ties: lowest stretch id on the
boundary); an island that shares a stretch with one already collapsed in this round waits. Then the faces are traced
again, at most `ISLAND_ROUNDS` (3) times. A large crossing drawn as several islands side by side goes in two rounds.
What is left after the last round is reported as kept (`rounds`).

Finding: `road_island_collapsed` (the dropped stretches, the spine, each moved node with its distance, the island's
area, the number of arms of the junction that results; at the island's middle).

### Step 2b: bypasses (2026-12-18, issue #63)

Three crossings of issue #63 (Berchtesgaden, map metres (6719, 7789), (5265, 6961), (2439, 6432)) survived steps 0
to 2. Each is a short way from a road back to the same road with nothing else on it. It has ground inside (free
radius 0.33 m and 5.47 m, so no island, which needs less than `ISLAND_FREE_M`), it turns away from the road (so no
sidepath), and at the third site it passes under its own road in a tunnel and is no face at all (tunnels are left
out of the face walk). Site 7's loop also made the junction pair that the merge refuses (`arms`) and so the 7.9 m
`road_gap`. Of 30 faces between exactly two junctions on Berchtesgaden, 18 have a longer side of at most 80 m that
stays within 30 m of the shorter side.

**A bypass** is a chain of stretches `C` from node `A` to node `B` (`A` is not `B`), where

- every node inside the chain has exactly two stretch ends, and `A` and `B` have three or more;
- `C` is at most `BYPASS_MAX_M` (80 m) long;
- `A` and `B` lie on one through road (a chain of `roadnet::chains_with`) that does not use `C`, and the part `D` of
  that road between them is not longer than `C` (the shortest such part if there are several). A way from `A` to
  `B` that turns from one road into another does not count: then `C` is a side of a block, not a loop;
- every point of `C`, sampled each metre, is within `BYPASS_REACH_M` (30 m) of the line of `D`;
- if `C` is shorter than `TWIN_LENGTH_RATIO` (1.25, as for the twin sides of a lens) times `D`, the two are twin ways,
  the sides of a block rather than a loop and its road: `C` is then dropped only if every point of it is within
  `BYPASS_TWIN_REACH_M` (15 m) of `D` (found on the real map: a chain of 76 m against a way of 74 m with a reach of
  23 m was one side of a small block);
- no stretch of `D` is of a lower family than the highest family on `C` (`family_rank`): the better road is never
  the one dropped.

`C` is dropped whole. Nothing moves, no node is made. A tunnel stretch on `C` goes with it.

**Kept and reported** (`road_bypass_kept`, with the reason), for a chain that passes the length, way and reach
tests: `fixed_roads` (a bridge, roundabout or held stretch on `C`), `lot_entry` (a node inside `C` is a protected lot
entry), `higher_road` (the rank test), `twin_way` (the twin rule above), `would_split` (checked with `components`, cannot happen by construction).
A chain that fails the length, way or reach test is no bypass and gets no finding: there are thousands.

**Order.** Candidates are tried longest first (ties: lowest first stretch id). After each drop the degrees change, so
the chains are found again; the step ends when a pass drops nothing or after `BYPASS_ROUNDS` (3) passes. Two equal
ways between `A` and `B`: the first tried goes, then the other has no `D` and stays.

**Invariants.** Reach (the nodes inside `C` had no road leading out), no detour (`D` is not longer), the main road
does not move, nothing silent. Invariant 6 is amended above for the tunnel.

| name | value | meaning |
|---|---|---|
| `BYPASS_MAX_M` | 80.0 | longest chain that is a bypass (site 7: 73 m; site 5: 61 m; site 3: 34 m) |
| `BYPASS_REACH_M` | 30.0 | furthest a point of the bypass lies from the way that stays (site 7: 28 m) |
| `BYPASS_TWIN_REACH_M` | 15.0 | furthest a chain shorter than 1.25 times its way may lie from it |
| `BYPASS_ROUNDS` | 3 | passes |
| `BYPASSES_ENABLED` | true | the switch; on since 2026-12-18 after the measurement (maintainer: no game check) |

Findings (information, at the middle of the chain): `road_bypass_dropped`: "Road {ids} ({len} m) leaves {road} and
comes back to it {d} m further on with nothing else on it: it is not placed". `road_bypass_kept`: "The loop {ids}
beside {road} was left as it is: {reason}".

### Step 3: staggered junctions

The junction merge today joins junctions under `JUNCTION_MERGE_M` (6 m) apart. Two junctions 6 to 12.5 m apart cannot
both get a junction piece (`JUNCTION_SPACING_M`), which the clean-up design left open. A second pass after the
first, with its own switch:

- two junction nodes joined by a stretch shorter than `STAGGER_MAX_M` (12.5 m), pairs only, no clusters;
- the merged node has at most 4 arms;
- the node sits on the node whose roads rank highest and that road does not move (as today);
- no moved arm turns by more than `STAGGER_BEND_MAX_DEG` (30 degrees) where it is re-aimed (over twice the move);
- all refusals of the first pass apply (deck ends, loops, new crossings, held roads).

Findings: the existing `road_junctions_merged` and `road_junctions_not_merged`.

### Step 4: nothing

Bridge approaches stay as they are.

### Step 5: square joins

A side road that meets a road at a flat angle gets no T piece: the T rule that was just decided puts a T only where
the side arm meets at 70 to 110 degrees and the through road is nearly straight **(maintainer; not built yet)**.
Everything else is an overlay, which at a flat angle is the fork of site A. This step bends the end of the side road
so that it arrives square.

- **Where:** a node with three arms, two of which continue each other (the chain rule) and are straight within
  `SQUARE_THROUGH_MAX_DEG` (15 degrees) over the length needed, and a third arm of the same or a lower rank that meets
  them at an angle outside `T_ARM_MIN_DEG` to `T_ARM_MAX_DEG` (70 to 110).
- **The new end** is a fillet: the side road keeps its line, then one arc of radius `R` (the tightest arc piece of
  its family) that reaches the through road at 90 degrees. With `θ` the angle between the two lines at their
  crossing point `X`: the arc's centre lies on the through road `R / sin θ` from `X`, the new node `R / sin θ - R`
  from `X` on the side the road comes from, and the arc leaves the side road's line `R / tan θ` before `X`. At 30
  degrees and `R` = 10 m the node moves 10 m along the through road and the bend starts 17 m out. The arc lies
  between the two roads; it takes the side road away from the main road earlier, which is what removes the overlap.
  *(The assistant's ruling, 2026-12-09:)* the arc ends not on the through road but on a straight lead-in at a right
  angle to it, the shortest in half metres for which the side arm reads at least `T_ARM_MIN_DEG` plus 5 degrees at the
  distance the T rule measures it (12.5 m), because an arc that starts at the node is already turning there and
  reads about 55 degrees at 30 degrees and `R` = 10 m; the node's shift includes the lead-in (about 17.8 m in that
  example), and the 30 m limit and the length of the side road apply to it.
- **Not done, and reported** (`road_join_not_squared`): the node would move more than `SQUARE_SHIFT_MAX_M` (30 m:
  angles under about 14 degrees at `R` = 10 m), the side road is shorter than the bend needs, the new node would be
  within `JUNCTION_SPACING_M` of another junction or `APPROACH_M` of a deck end, the arc would cross a third road,
  or a held, bridge, tunnel or roundabout stretch would have to change.
- The clean-up has no water test. The arc lies in the wedge between two existing roads; it is not checked against
  water.

Finding: `road_join_squared` (the stretch, the angle before, the distance the node moved).

This step depends on the T rule's numbers and is built last, after the T rule is in **(maintainer)**.

### What a failed step does

As in the clean-up: a place the step cannot handle (a degenerate line, NaN, a refusal) stays as it was and is
reported. Nothing panics. A step never leaves a half-made change: each place is decided on a copy and taken over
whole.

### Effects on other stages

- **Edits** are keyed by stretch id. Dropped stretches orphan their edits (`orphaned_edit`, as today). Moved
  stretches keep their ids. A merged carriageway is a new stretch; edits on the two old ones are orphaned.
- **Height solve, placement:** fewer overlays and fewer junction patches that overlap. No code change there.
- **Lots:** untouched; the lot step runs first.
- **Sidepath step:** unchanged. Its shallow merge is squared by step 5.
- **The report:** `roads` gets `simplify: { carriageways_merged, islands_collapsed, islands_kept, joins_squared }`.

### Constants

| name | value | step | meaning |
|---|---|---|---|
| `CARRIAGEWAY_MAX_M` | 20.0 | 1 | furthest apart two carriageways of one road run (map metres) |
| `CARRIAGEWAY_MIN_RUN_M` | 30.0 | 1 | shortest run that is a pair; shorter splits are islands |
| `CARRIAGEWAY_HEADING_DEG` | 25.0 | 1 | how far from opposite the two headings may be |
| `TWIN_BRIDGE_MAX_M` | 16.0 | 1 | furthest apart, centre to centre, two decks that become one bridge **(maintainer: a limit; the number is the assistant's)** |
| `TWIN_BRIDGE_HEADING_DEG` | 15.0 | 1 | how far from parallel two twin decks may be |
| `TWIN_BRIDGE_OVERLAP` | 0.8 | 1 | share of each deck's length that has the other deck beside it |
| `ISLAND_FREE_M` | 0.0 | 2 | an island has less free radius than this |
| `ISLAND_MAX_PERIMETER_M` | 400.0 | 2 | faces longer than this are not tested |
| `ISLAND_MOVE_MAX_M` | 20.0 | 2 | furthest a node moves onto the spine (site B needs 14 m) |
| `ISLAND_ROUNDS` | 3 | 2 | times the faces are traced |
| `TWIN_LENGTH_RATIO` | 1.25 | 2 | two sides of a lens are twins up to this ratio of lengths |
| `TWIN_END_ANGLE_DEG` | 8.0 | 2 | the two sides of a lens leave their end nodes within this angle of each other (a flat slip triangle does not) |
| `STAGGER_MAX_M` | 12.5 | 3 | junction pairs closer than this may merge (`JUNCTION_SPACING_M`) |
| `STAGGER_BEND_MAX_DEG` | 30.0 | 3 | sharpest bend a merge may give a moved arm |
| `T_ARM_MIN_DEG`, `T_ARM_MAX_DEG` | 70.0, 110.0 | 5 | the T rule's angles **(maintainer)** |
| `SQUARE_THROUGH_MAX_DEG` | 15.0 | 5 | how straight the through road has to be |
| `SQUARE_SHIFT_MAX_M` | 30.0 | 5 | furthest a join moves along the through road |

All in map metres, so at scale 0.5 they are twice that in reality. As in the clean-up they are constants, no user
option. The four switches (`CARRIAGEWAYS_ENABLED`, `ISLANDS_ENABLED`, `STAGGER_ENABLED`, `SQUARE_ENABLED`) are off
until their step was measured and checked in the game, then on.

### Findings

All of severity "information", at the place of the change.

| rule | says |
|---|---|
| `road_carriageways_merged` | Roads A and B are the two carriageways of one road for N m: built as one road between them, moved by up to X m |
| `road_carriageways_kept` | ... were left as two roads: reason |
| `road_island_collapsed` | The roads around an island of N m² are one junction with K arms: stretches ... are not placed, node ... moved by X m |
| `road_island_kept` | ... were left as they are: reason |
| `road_junctions_merged`, `road_junctions_not_merged` | as today, also for the staggered pass |
| `road_join_squared` | Road A met B at N degrees: its end is bent to meet it square, the join moved by X m |
| `road_join_not_squared` | ... meets B at N degrees and stays so: reason |

## Tests

Synthetic graphs only, built from `Feature`s as `crates/naves-core/tests/netclean.rs` does. No game data, no OSM
extract.

- **Step 0:** each `oneway` value; the default for a roundabout and a motorway; a stretch stored against its way.
- **Faces:** a square block (one inner face of the right area), a T with a triangle (three faces), a spur inside a
  block (not on the boundary), a bridge across a block (faces joined), the same graph with the features in another
  order (same faces).
- **Free radius:** a 30 m square of 10 m roads (10 m), a strip 3 m wide (-3 m for 9 m roads), a triangle of site
  B's size (below 0), each within 0.5 m.
- **Islands:** the T with a triangle (two stretches dropped, the gate on the main road, the main road's points
  unchanged, a T at 90 degrees); the lens (one stretch on the middle line); a splitter island on a kept roundabout
  (the ring unchanged); two islands side by side (two rounds); each refusal with its reason; a held stretch.
- **Carriageways:** two one-way roads 6 m apart for 200 m with a side road on each side and a cross road (one road,
  one crossing with four arms, the cross road's middle piece gone); the same 30 m apart (untouched, no finding);
  cut at the map's edge; ending on a third road at two nodes; a bridge on one side only (kept, `mixed_bridge`); twin bridges 8 m
  apart (one bridge); two bridges 18 m apart, two bridges at 20 degrees to each other, and two bridges of which one
  starts where the other ends (each kept, `bridges_apart`); without one-way tags (untouched).
- **Staggered:** two side roads 10 m apart on opposite sides (one crossing); 10 m apart with a bend above 30 degrees
  (kept); three junctions in a row (kept: pairs only).
- **Square joins:** the fillet's numbers at 30 degrees and `R` = 10 m (node 10 m from `X`, arc from (15.0, 8.66) to
  (10, 0) for a through road along x); a side road at 30 degrees in a graph (meets at 90 degrees afterwards, the
  through road's points unchanged); 10 degrees (too far); 80 degrees (untouched, no finding).
- **Invariants as property tests** (`proptest`, fixed seed, regression file in the repository) on small random
  planar graphs with islands planted in them: components do not grow; every gate is still a node; every dropped
  stretch id is in the report; the way between two surviving nodes grows by at most 20 m per collapsed island; a
  second run changes nothing; shuffled input gives the same graph and report; no NaN.
- **The build:** `crates/naves-export/tests/` gets one test through `fitted_graph` with a triangle T: the report has
  the finding and the placement puts a T piece there.
- No new parser, so no new fuzz target; the `oneway` values go through the existing OSM way tests.

## How it is judged

As the clean-up was: Berchtesgaden at terrain size 2048, one baseline run on `main`, then one run after each step
is switched on (`road-analysis`), each showing

- what the step did, with the full list;
- components before and after (must not grow), drivable length (may fall by the dropped island sides and by half
  the merged carriageways);
- junction pieces placed, overlays, and the findings `join_without_junction`, `road_gap`, `road_conflict`,
  `road_kink`, `road_not_drivable`, `road_misses_terrain`, `road_junctions_not_merged`;
- the named sites: A (6802, 7685), B (6810.5, 7806.3), Bahnhofstraße (6293, 7202), the station (6165, 7056), the
  St 2097 lens (5474, 7388), the B 305 pair (2807, 6014), the kept roundabout (5308, 6768);
- run time.

A step that makes a finding count worse without a reason that can be named stays off and goes to the maintainer.

**In the game** (`tools/ingame-check`): `road-sites` gets the categories `island`, `carriageway` and `squared-join`
(the two largest changes of each rule) and the seven named sites as fixed sites of the Berchtesgaden example. One
run before the first step and one after each step that is switched on, with the same `sites.json`, so that every
shot has its "before". A step stays on only if its sites look better and can be driven through.

## Decisions (maintainer, 2026-12-08)

The maintainer answered the ten questions this design had left open: the assistant's recommendation holds for each,
with one addition for twin bridges (8).

1. **How much free ground makes an island.** `ISLAND_FREE_M` starts at 0 m (the pieces touch: 70 faces on the
   input). The 25 further places that 2 m (half a cell) would add are looked at in the measurement before the value
   is raised.
2. **A crossing with five or six arms.** Collapsed all the same: one overlay is better than three overlapping
   junctions. The finding says how many arms the junction has.
3. **Carriageways need the `oneway` tag.** Required. A project refreshes its OSM copy once to get it; without it
   nothing is merged and the build still works.
4. **Same-rank parallel roads that are not carriageways** (frontage roads) are left out. The sidepath step can be
   widened to equal ranks later if a site shows up.
5. **Staggered junctions (step 3)** are built, measured on their own and kept only if `road_gap` and
   `join_without_junction` fall.
6. **Square joins (step 5)** are built after the T rule is in, with 15 degrees for "nearly straight" and a shift of
   at most 30 m. If the T rule does not come in that form, step 5 is dropped and the sidepath step's shallow merge
   is changed to end at a right angle instead.
7. **Splitter islands of a kept roundabout** are collapsed onto the ring; the ring does not change.
8. **Twin bridges** become one bridge, a bridge on one side only keeps the pair, and the distance between two
   bridges that merge is limited: a road part on the other side of a mountain must never be merged into one bridge,
   only two bridges that are really the pair of one divided road. The limit the assistant chose is in step 1,
   *Twin bridges*: 16 m centre to centre, parallel within 15 degrees, each deck beside the other for at least 80 %
   of its length, the same layer. Berchtesgaden has no case, so it is tested on synthetic ones only.
9. **When to switch on.** Each step on its own, after its measurement and its game check, in the order 2, 1, 3, 5.
10. **A user option.** None now; `naves:keep=yes` on a way keeps a place as drawn.

## Open (2026-12-18)

1. **The limits.** 80 m and 30 m are chosen from the three sites. The measurement lists every bypass the step drops
   on Berchtesgaden (23, and 4 kept; research note 11.7) with a drawing. Switched on 2026-12-18 with these limits
   (maintainer, without a game check); two drops at the station roundabout (6188, 7064) are not judged yet.
2. **Site 5's gravel loop** (92 m, 28 m reach) stays at 80 m. With `BYPASS_MAX_M` = 100 it goes too, and so does a
   94 m loop of a street at (4899, 6962) around 1253 m².
3. **Dropping an unbuilt tunnel** with its loop (the amendment to invariant 6).

## Sources

- M. Fleischmann, A. Vybornova, J. Gaboardi, A. Brázdová, D. Dancejová: *Adaptive continuity-preserving
  simplification of street networks*, Computers, Environment and Urban Systems 123 (2026), arXiv:2504.16198 (the
  `neatnet` package); M. Fleischmann, A. Vybornova: *A shape-based heuristic for the detection of urban block
  artifacts in street networks*, Journal of Spatial Information Science (2024), arXiv:2309.00438.
- G. Boeing: *OSMnx*, `consolidate_intersections`, and *Graph simplification solutions to the street intersection
  miscount problem*.
- R. Thomson, D. Richardson: *The "good continuation" principle of perceptual organization applied to the
  generalization of road networks* (strokes); P. Tripathy and others (2021), continuity in street networks (COINS).
- `osm2streets` (A/B Street), https://github.com/a-b-street/osm2streets, for its list of cases: sausage links, dual
  carriageways, dog-leg junctions, short roads. No code was taken.
- `parenx` (skeleton and Voronoi simplification), `cityseer` (tag-based consolidation): looked at as alternatives.
