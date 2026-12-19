<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
SPDX-License-Identifier: AGPL-3.0-or-later
-->

# Junction pieces only where they fit, and a deck that is pinned to a port

Date: 2026-12-08. Status: design, waiting for the maintainer's approval. Written by the assistant from the
maintainer's decisions of 2026-12-08; the maintainer could not be asked while it was written. Decisions marked
**(maintainer)** are the maintainer's, everything else is the assistant's call. The open questions are at the end,
each with a recommendation.

It builds on the overlay rule of `2026-11-15-road-look-design.md` (section 2.1) and on the bridge table of
`2026-12-05-bridge-choice-design.md`. `2026-12-08-road-simplification-design.md` (branch `road-simplify-design`,
step 5 "square joins") depends on the numbers of part A; see *Shared with the road simplification*.

## Why

The game's junction pieces (11 T, 4 X) are all 90 degrees: a straight through road 12.5 m long and one or two side
ports at right angles. `roadplace::plan_junction` takes a piece wherever the two surfaces have one. It does not look
at the angle of the side road, nor at whether the through road is straight there. A piece at a 30 degree fork, or
in the middle of a bend, lies across the roads it should join: the road before and after it has to swing back, the
side road starts square to the piece and has to turn at once, and where it cannot, the build reports a `road_gap`.

The maintainer's two decisions:

1. **(maintainer)** A T piece only where it fits: the side arm leaves the through road at 70 to 110 degrees (20
   degrees either side of the piece's port) and the through road bends by less than about 10 degrees over the
   piece's length. Everything else takes the overlay rule that exists for pairs without a piece: the road that runs
   on lies on top and the road that ends on it ends under its edge, whatever their ranks **(the ranking counts only
   where both roads run on, a crossing; changed by the maintainer on 2026-12-18)**. The heights follow it: the road
   that runs on is held on the junction's plane where it passes the crossing and the road that ends on it is held 5 cm
   under that plane at the edge of the top road's band, whatever earthwork that costs, so its last metres follow the
   plane instead of rising through the road above; an end that the height solve cannot hold there (a levelled crossing
   whose plane is given, no plain piece at the band's edge) is reported as `overlay_end_above`. The end itself is the
   family's end cap **(added 2026-12-19)**, its faded edge on the road that runs on and its opaque edge off it, as the
   official maps do; `overlay_end_above` and `overlay_end_shows` then judge that opaque edge. Every piece that is
   refused is a finding in the report.
2. **(maintainer)** The bridge of site 5 of the Berchtesgaden check (stretch `39674984:475604412-475604413`, at
   (6832, 7682), `bridge_metal_25 x 1`) is not *in* a junction, it stands between two. Its right end fits, its left
   end misses its junction: "if you'd rotate it a bit it might even fit the junction on the left side".

The goal is unchanged: roads that can be driven and used, judged in the game **(maintainer)**.

## Goals, non-goals, anti-goals

- **Goals.** A junction piece is used only where the roads meet the way the piece is built. A refused piece is
  reported with its angles. A bridge model that starts or ends at a junction port lies on its own line and not on
  the port's heading.
- **Non-goals.** New pieces, scaled or turned ports, bending roads so that they fit (that is step 5 of the road
  simplification), changing which arms are the through road (`roadnet::through_pairs` already takes the pair of
  one surface that turns least, up to 45 degrees), the lead of a bridge (`bridgekind::lead_in`), which bridge a
  site gets.
- **Anti-goals.** A rule count that falls while the crossings look worse. A deck that leaves the gap it spans in
  order to meet a port.

## Part A: the T rule

### What is measured

All of it on the road graph, at the crossing, before anything is placed. One function, used by the placement and
later by the clean-up (step 5 of the road simplification), in `crates/naves-core/src/roadnet.rs`:

```rust
/// The angles a junction piece has to fit at a crossing, in degrees.
pub struct JunctionAngles {
    /// How far the through road turns at the crossing: 0 for a straight road.
    pub bend_deg: f64,
    /// For each side arm, the angle between the through road's axis and the arm, 0 to 180: 90 for an arm
    /// that leaves square.
    pub arm_deg: Vec<f64>,
}

/// `before` and `after` are the through road from the crossing outwards (first point: the crossing), `arms`
/// the side arms from the crossing outwards. `None` where a line has no direction (fewer than two distinct
/// finite points).
pub fn junction_angles(
    before: &[(f64, f64)],
    after: &[(f64, f64)],
    arms: &[&[(f64, f64)]],
) -> Option<JunctionAngles>;

impl JunctionAngles {
    /// Whether a 90 degree junction piece fits: see the constants.
    pub fn fits(&self) -> bool;
}
```

- `B` is the point `T_BEND_REACH_M` (6.25 m, half a junction piece) along `before`, `A` the same along `after`;
  a line that is shorter gives its end. These are the places where the piece's two through ports come to lie.
- `bend_deg` is the turn between `B → crossing` and `crossing → A`.
- The axis is the heading of `B → A`: the way the piece will lie.
- `arm_deg` of an arm is the unsigned angle between the axis and the line from the crossing to the point
  `T_ARM_REACH_M` (12.5 m) along the arm, or to the arm's end where it is shorter. 12.5 m, not the 4 m that
  `Placer::leaving_heading` uses to tell left from right, so that a kink of a metre or two that OpenStreetMap has
  at the node does not decide it: the side port lies about 6 m out and the first piece behind it is at least
  6.25 m long, so 12.5 m is where the side road has to be.
- `fits()` is `bend_deg < T_THROUGH_BEND_MAX_DEG` and every arm within `T_ARM_MIN_DEG..=T_ARM_MAX_DEG`.

The bend is measured over the piece's own length (6.25 m each way) because that is what the maintainer's sentence
says and because it is what the piece replaces: a road that bends by `b` there meets each through port `b / 2` off
its heading. A gentle curve of radius `R` reads as `6.25 / R` (40 m: 9 degrees), a single kink at the node as
itself.

### Constants

All `pub` in `roadnet.rs`, map metres and degrees, no user option (as for the clean-up):

| name | value | meaning |
|---|---|---|
| `T_ARM_MIN_DEG`, `T_ARM_MAX_DEG` | 70.0, 110.0 | the angles of a side arm a piece is used for **(maintainer)** |
| `T_THROUGH_BEND_MAX_DEG` | 10.0 | the through road bends by less than this at the piece **(maintainer: "about 10")** |
| `T_BEND_REACH_M` | 6.25 | how far each way the bend is measured: half a junction piece (`JUNCTION_SPACING_M / 2`) |
| `T_ARM_REACH_M` | 12.5 | how far out an arm's direction is taken (`JUNCTION_SPACING_M`) |

### X junctions

**The same tolerance for each of the two arms, and the same bend limit.** An X piece is a T with a second port
opposite the first; each port has the same 20 degrees of room for the road that starts at it, and the two side
roads are fitted independently of each other. So nothing has to be said about the crossing road as a whole: two
arms at 72 and 108 degrees are a straight road that crosses 18 degrees off square, two arms at 72 and 72 a road
that bends 36 degrees at the crossing, and both are two side roads that each start within their port's tolerance.
The swapped piece (`swapped`, a City road through an Asf1 crossing) is measured the same way, on the chain that is
the through road. An X where one arm fits and the other does not gets no piece at all (no T for the arm that fits,
see open question 3).

### Where the check goes, and what a refused piece becomes

In `Placer::plan_junction`, after the piece is chosen and before the `Plan` is made: it gets the chain's line and
the arclength of the crossing from `analyse` (which has both), measures with `junction_angles`
(`before` = `line.slice(s_cross - T_BEND_REACH_M, s_cross)` reversed, `after` =
`line.slice(s_cross, s_cross + T_BEND_REACH_M)`, the arms from their stretches' points) and returns no plan where
`fits()` is false. `analyse` then does what it does today for a pair without a piece: `overlay_at(c, i, at, &sides,
true)`. Nothing new is built for the overlay:

- a lower side road ends under the through road's edge (`end_under`, `SIDE_OVERLAP_M`, `OVERLAY_DROP_M`), without
  an end cap;
- two higher roads that leave on opposite sides interrupt the chain (`cuts`), which ends under their edge on both
  sides;
- every side road that ends on the chain lies under it, whatever its rank: a road that ends on a road that runs on
  never lies on top of it **(maintainer, 2026-12-18)**;
- two roads of one surface: the longer through road is the higher (`overlay_rank`), which now decides only a crossing,
  where both roads run on.

What changes with the piece:

- The side road no longer starts at a port (`fixed`), so it does not wait for the through chain (`needs`) and has
  no junction to be repaired by a shift (`repair_port`, `JUNCTION_SHIFT_*`). Its end is free and has to land in
  the window under the edge (`end_violation`, `CUT_TRIES`), as for every overlay today.
- `junctions::find_junctions` sees an `Overlay` instead of a placed junction piece; the level patch and the height
  hold follow from that as today.
- An object edit on a junction piece that is no longer placed is an `orphaned_edit`, as for any object that goes.
- A line that cannot be measured (`None`) keeps today's behaviour: the piece is planned. Nothing panics.

The crossings that get no plan for other reasons (closer than `JUNCTION_SPACING_M` to the last junction, beside a
bridge or tunnel, on a ring) are not looked at by the rule and are not findings: they are overlays today.

### The finding

`PlacedNetwork` gets `junctions_refused: Vec<JunctionRefused>`:

```rust
pub struct JunctionRefused {
    /// The crossing, in map metres.
    pub at: (f64, f64),
    /// The piece that was not used, by its file name without the folder (`kr_t_city_city.p3d`).
    pub model: String,
    /// The stretch of the through road before the crossing.
    pub through: String,
    /// The stretches of the side arms, in the order of `angles.arm_deg`.
    pub sides: Vec<String>,
    /// What was measured.
    pub angles: JunctionAngles,
}
```

sorted by position like `overlays`. `validate.rs` gets `Rule::JunctionAngleOverlaid`, id
`junction_angle_overlaid`, severity information, after `JoinWithoutJunction` in `Rule::ALL` (49 rules), at the
crossing. The message, for a T and for an X:

> No junction piece (kr_t_asf1_city.p3d) where 23632067:… meets 233434379:…: it leaves at 47.0 degrees (a piece
> fits 70 to 110) and the through road bends by 3.1 degrees (a piece fits less than 10). The roads are overlaid.

> No junction piece (kr_x_city_city.p3d) where 69324552:… and 714408836:… cross 69324552:…: they leave at 20.8 and
> 55.6 degrees (…) and the through road bends by 10.1 degrees (…). The roads are overlaid.

Both numbers are always in the message. The rule is listed in the MCP tool description of `validation_list`
(`crates/naves/src/mcp/mod.rs`), in `docs/manual/src/mcp.md` and `docs/manual/src/troubleshooting.md`, and the
paragraph about junctions in `docs/manual/src/getting-started.md` says when a piece is used. `CHANGELOG.md` gets
its line.

### What the rule does to the Berchtesgaden build

Counted on 2026-12-08 at terrain size 2048 on the project `/var/tmp/naves-bc-game/branch` (scale 1:2), on `main`
(2689a80). How: a temporary `eprintln!` in `Placer::analyse` for every plan that `plan_junction` returns (the
measure above, with both reaches for comparison) and a temporary early exit in the `road-analysis` example that
runs `fitted_graph_with` and `place_network` and stops; counted over the first placement pass with a throwaway
Python script. Neither is committed; the patch is `/var/tmp/naves-tj-work/tjdebug.patch`, the output
`/var/tmp/naves-tj-work/run2.err`, the script `/var/tmp/naves-tj-work/ana.py`. The example's graph is the one of
its measurement, which differs from the build's in the water under bridges; the counts are within a few of the
build's.

**588 junction pieces are planned (561 T, 27 X); the rule refuses 408 of them (387 T, 21 X), 69 %.** 558 pieces
are placed today (the rest are dropped by `JUNCTION_TOLERANCE_M`), beside 638 overlays and 62
`join_without_junction`.

| | T (561) | X (27) |
|---|---|---|
| refused | 387 | 21 |
| the arm angle only | 161 | 13 |
| the bend only | 93 | 0 |
| both | 133 | 8 |

How the numbers move with the limits (refused T + X):

| arm tolerance | bend limit | refused |
|---|---|---|
| ±20 | 10 | 387 + 21 **(the rule)** |
| ±15 | 10 | 405 + 22 |
| ±25 | 10 | 366 + 17 |
| ±30 | 10 | 359 + 16 |
| ±20 | 5 | 436 + 21 |
| ±20 | 15 | 363 + 21 |
| ±20 | none | 294 + 21 |
| none | 10 | 226 + 8 |

With the arm taken 4 m out instead of 12.5 m the rule refuses 365 + 18; with the bend measured 12.5 m each way
405 + 20. The measure is not what decides it: the roads are.

- The 615 side arms, by how far they are from square: 184 within 10 degrees, 107 at 10 to 20, 76 at 20 to 30, 56
  at 30 to 40, 59 at 40 to 50, 56 at 50 to 60, 52 at 60 to 70, 25 beyond.
- The through road's bend at the 588 crossings: 245 under 5 degrees, 109 at 5 to 10, 78 at 10 to 15, 42 at 15 to
  20, 114 beyond.
- By piece: `kr_t_city_city` 220 of 340 refused, `kr_t_mud_mud` 62 of 70, `kr_t_asf3_asf3` 28 of 30,
  `kr_t_asf1_city` 20 of 40, `kr_t_city_asf3` 18 of 22, `kr_t_asf3_mud` 18 of 23, `kr_x_city_city` 18 of 24.

This is a large change: two of three junction pieces go and the overlays grow from about 640 to about 1050. It is
what the rule says, at a scale of 1:2 where every curve is twice as tight as in reality. Expected side effects, to
be measured (plan, task 6): fewer `road_gap` (the research found 54 % of them at side roads that cannot close
against a port), fewer junction shifts, more ends under an edge. Step 5 of the road simplification exists to give
the flat joins a square end again.

**Sites for the game check** (map metres, from the list of refused pieces):

| site | piece | arm | bend | what it shows |
|---|---|---|---|---|
| (5828, 5791) | `kr_t_city_city` | 5.2 | 1.5 | a fork: the side road runs along the through road |
| (2721, 5810) | `kr_t_mud_mud` | 0.7 | 2.4 | the same for tracks |
| (6811, 7806) | `kr_t_asf1_asf2` | 68.6 | 1.5 | just outside the window; site B of the simplification design |
| (4741, 7143) | `kr_t_asf1_city` | 69.8 | 0.9 | 0.2 degrees outside: the hard edge of the rule |
| (4978, 6874) | `kr_t_city_city` | 71.3 | 50.4 | a square arm in a sharp bend |
| (6266, 7361) | `kr_t_city_city` | 89.3 | 47.2 | the same, arm exactly square |
| (5967, 7214) | `kr_t_city_city` | 99.8 | 10.8 | the bend just over the limit |
| (5235, 6984) | `kr_x_city_city` | 157.7, 69.5 | 0.2 | an X with one arm along the road |
| (4166, 6700) | `kr_x_city_city` | 142.1, 139.0 | 5.3 | an X crossed at 40 degrees |
| (6809, 7699), (6844, 7672) | `kr_t_asf1_city`, `kr_t_city_city` | 79.6, 100.5 | 3.7, 0.5 | kept: the two junctions of site 5 |

### Approaches considered

1. **Measure on the graph in `plan_junction` (chosen).** The decision is made before anything is placed, so the
   overlay can still interrupt the chain where a higher road crosses, the order of the chains follows, and the
   answer depends on the data alone: the same crossing gives the same answer whatever was placed before it.
2. **Check the piece after it is placed** (beside the `JUNCTION_TOLERANCE_M` test in `place_junction`), on the
   real poses. It sees what the fit did, but the through chain is placed by then and can no longer be interrupted
   (`overlay_at(.., false)`), and whether a piece is used would depend on how a fit happened to end. Not chosen.
3. **Keep the piece and turn the roads to it** (bend the side road's end, straighten the through road). That is
   the road simplification's step 5 and the road planning; it changes where roads are. Not part of this rule: the
   rule decides with the roads as they are, and step 5 then makes more of them fit.

## Part B: a deck that is pinned to a port

### What happens at site 5

From the same run (`S5` lines of `run2.err`). The street 235908542/331358138 runs south-west to north-east; the
bridge road leaves it at node 254039741, (6844.4, 7672.2), with a 6.7 m stub, then the bridge (18.5 m, grown by
6.5 m at its far end into the next road, so the 25 m model lies on a 25 m stretch), then 12.9 m of street to the
main road (Asf1, way 233434379) at (6808.9, 7699.0). Both crossings get a T piece and keep it under the rule
(arms 100.5 and 79.6 degrees).

- The T on the street lies at heading 48.7 degrees. Its side port is at (6840.26, 7676.92) and points at −41.3
  degrees. The bridge's own line starts at (6839.2, 7676.4) and runs at −51.0 degrees to (6819.8, 7692.1).
- `place_unit` starts the side road at the port, 6.25 m along its line. The deck's line starts at 6.7 m: there is
  no room for an approach (`s0 - s_cur` is 0.45 m, `place_bridge` fits one from 1 m), and the port is 1.18 m from
  the line's start, so the branch that takes the deck's own heading where the road already stands at its start
  (under 1.0 m) is not taken either.
- So the deck is laid from the port **on the port's heading**: −41.3 degrees, 9.7 degrees off its own line. Its
  far end lands at (6823.8, 7695.7), 5.4 m beside the node it should reach. The 7 m of street that are left
  cannot get from there to the port of the main road's junction: `road_gap` 5.6 m, 28.7 degrees.

The right end "fits perfectly" because the deck is glued to the port there; the left end misses because the deck
points the wrong way. The lead note of the report ("no room for a lead (6.5 m) for a turn of 6.8 degrees") is
about something else: the 6.8 degrees between the deck's line and the street behind its left end. It is true and
it stays, but it is not what throws the deck 5 m off. Turned about the port by 12.1 degrees the deck lies on the
line from the port to its far node; that is the maintainer's "rotate it a bit".

### The rule

A bridge model (`BridgeKind::Model`, and the unfitted default) lies on the straight line of its bridge. Where one
of its ends is fixed by something the road cannot be fitted to, the model is turned about that end towards its
line, by at most `BRIDGE_PIVOT_MAX_DEG`. Two cases, because a chain is placed in one direction and the fixed end
can be either:

**B1, pinned at its entry** (site 5 as the chain runs today). In `place_bridge`, where there is no room for an
approach (`s0 - *s_cur <= 1.0`) and the pose is between 1.0 m and `BRIDGE_PIN_MAX_M` from the start of the deck's
line: the deck's heading is the heading from the pose to the far end of the deck on its line
(`p0 + count * length` along the chord), limited to `BRIDGE_PIVOT_MAX_DEG` either side of the pose's heading. The
difference between the pose's heading and the deck's is reported as today's `road_kink` where it is more than
`HEADING_MISS_DEG` (5 degrees). The two existing branches stay as they are: an approach where there is room, and
the chord's heading where the pose is within 1.0 m of the line's start.

**B2, pinned at its exit** (site 5 if the chain ran the other way). Where the run ends at a port (`fixed_end`),
the deck is the last forced element of the run and the line behind the deck is shorter than half a junction piece
plus 1 m (no room to fit a road between deck and port): the deck's heading is the heading from the start of its
line (`p0`, where the approach closes on it) to the port's position, limited to `BRIDGE_PIVOT_MAX_DEG` either side
of the chord. The approach is fitted to the turned deck (`fit_approach` takes the heading it is given).

| name | value | meaning |
|---|---|---|
| `BRIDGE_PIVOT_MAX_DEG` | 10.0 | the furthest a model is turned about a fixed end **(proposed; the maintainer said "a bit")** |
| `BRIDGE_PIN_MAX_M` | 3.0 | a pose further than this from the start of the deck's line is not a port the deck is pinned to (`JUNCTION_TOLERANCE_M`: how far a junction piece may lie from its crossing) |

Both in `roadplace.rs`. Why 10 degrees and a limit at all: the turn is towards the deck's own line, so it puts
the deck back over the gap it spans; but it opens a wedge between the port and the deck, 0.8 m at the edge of a
9 m road at 10 degrees. Under part A a side arm within 20 degrees of square keeps its piece, so a deck right
behind a port can be up to 20 degrees and a metre off; beyond 10 the deck is turned 10 and the rest stays a miss
that the build reports (`road_gap`, `road_kink`), as today.

Not touched: panel grids (`place_panels` runs chord to chord on its line already), chains on a curve
(`place_curve`), the growth and the lead in `bridgekind` (`lay_along`, `grown`, `lead_in`), the choice of the
model.

### What it does at site 5

Computed by hand from the dumped poses, not built:

- The line from the port to the deck's far node is at −53.4 degrees: 12.1 degrees from the port's heading. The
  limit turns the deck by 10, to −51.3 degrees. Its far end is then at (6820.8, 7692.6), 1.05 m from the node
  (5.4 m today), and the wedge at the port is 10 degrees (`road_kink`).
- The street behind it has 7.4 m to the port of the main road's junction, at (6814.8, 7696.9), where it has to arrive
  at −70 degrees: a turn of 19 degrees. Two 10 degree arcs of the street (`city_10 25`, 4.4 m each) end about
  1.6 m from the port on its heading; a straight ends 1.2 m from it, 19 degrees off. The gap falls from 5.6 m to
  between 1 and 2 m; whether the fit or the junction shift closes it is for the measurement (plan, task 6) and
  the game.

### The other bridges with "no room for a lead"

In `/var/tmp/naves-bc-game/branch/build/report.json`, 17 of the 90 bridges have the note at one or both ends (21
ends). They are the short links of the map: every one of the nine ends that could be looked at in the graph has
a junction of three or four arms at the far end of the short road. With the `road_gap` and `road_kink` findings
within 35 m:

| bridge (way) | at | built from | ends without room (turn) | findings near it |
|---|---|---|---|---|
| 39674984 | (6832, 7682) | `bridge_metal_25` | start 6.8 | gap 5.6 m: site 5 |
| 174770474 | (3079, 5927) | `bridge_metal_25` | start 12.5 | gap 4.0 m |
| 48450231 | (3326, 5847) | `bridge_concrete3` | start 6.3 | gap 1.7 m |
| 130657211 | (1543, 6246) | `bridge_stone_25` | end 7.6 | gap 1.0 m, kink 7.4 |
| 240795464 | (5718, 7074) | `bridge_metal_25` | start 12.7 | gap 0.9 m, 2.4 m (next bridge) |
| 172190184 | (6440, 7292) | `bridge_stone_25` | start 5.0, end 8.6 | none |
| 130657216 | (1299, 6236) | `bridge_wood2` | start 9.1 | none |
| 240795460 | (5706, 7097) | panels 3 x 2 | start 8.1, end 6.8 | gap 2.4 m, kink 6.8 |
| 296178597 | (2248, 6118) | panels 3 x 2 | end 6.2 | gap 1.3 m |
| 40883071 | (4395, 6437) | panels 5 x 2 | end 8.7 | gap 1.7 m |
| 48450084 | (6057, 6492) | panels 6 x 2 | start 14.6, end 9.3 | kink 13.4 |
| 1008887764 | (8143, 7700) | panels 4 x 1 | end 83.2 | none |
| 136213585, 39537999, 150368334, 48391150, 48391149 | (6170..6198, 7022..7057) | panels | 5.8 to 13.2 | the bridge node at the station: gaps 1.1 to 12.5 m, kinks 7.9 to 17.0 |

The first five are models with a gap at the deck: the candidates for B1 and B2 (174770474, a 25 m model on a
10.8 m bridge with a 4.0 m gap, is the next to look at after site 5). The panel bridges are not changed by this
design; their kinks are what the lead would have removed, and stay.

### Approaches considered

1. **Turn the deck about its fixed end at placement (chosen).** The port exists only once the junction piece is
   placed, so the place to decide is `place_bridge`, which already has both of the neighbouring branches. Small,
   and it changes nothing where a deck has an approach.
2. **Turn the bridge's line in the graph** (`bridgekind`, where the lead is laid): where a lead has no room,
   redraw deck and short road as one straight line from the deck's other end to the far junction. For site 5 that
   is a turn of 2.3 degrees and removes the 6.8 degrees, but it does not know the port and leaves the 9.7 degrees
   that cause the miss; it also moves the deck's posts and its opening, which `choose` has just checked. Not
   chosen.
3. **Refuse the junction piece where a deck would be pinned to its port.** The crossing becomes an overlay and
   the deck lies on its line with an approach. It costs a piece that fits (100.5 degrees) at a place where the
   maintainer said the junction is not the problem. Not chosen.
4. **Try several headings and keep the one whose road closes best** (as the deck slides along its line today,
   `BRIDGE_SLIDE_STEP_M`). The best answer for a link fixed at both ends, and more code in the middle of
   `place_unit`. Not now: see open question 5.

## Shared with the road simplification

`2026-12-08-road-simplification-design.md`, step 5 ("square joins"), bends the end of a side road so that it
arrives square, at nodes where the T rule refuses a piece. To keep the two consistent:

- `T_ARM_MIN_DEG` and `T_ARM_MAX_DEG` (70, 110) are defined once, in `roadnet.rs` by this design; `netclean` uses
  them and does not define its own.
- Step 5 measures with `roadnet::junction_angles`, the same function as the placement, so that "outside the T
  window" means the same node in both.
- Step 5 calls the through road straight "within `SQUARE_THROUGH_MAX_DEG` (15 degrees) over the length needed".
  A join squared at a bend of 10 to 15 degrees would still get no piece under `T_THROUGH_BEND_MAX_DEG` (10). That
  is not wrong (a square overlay is better than a flat one) but the two numbers answer one question; see open
  question 2.
- A squared join moves its node by up to `SQUARE_SHIFT_MAX_M` along the through road; the T rule is applied to the
  graph after the clean-up, so it sees the squared arm and needs nothing else.

## Tests

Synthetic graphs and the synthetic catalog only (`synthetic_catalog`), as `crates/naves-core/tests/roadplace.rs`
does. No game data.

- `junction_angles`: a square T (0, 90); arms at 70 and 110 fit, 69 and 111 do not; a through road with a 9
  degree kink fits, 10 does not; a curve of radius 40 m reads about 9; a 2 m kink at the node of an arm that then
  runs square reads within the window; a through road or an arm shorter than its reach is measured to its end; a
  line of one point gives `None`; NaN gives `None`.
- Placement: a square T keeps its piece; an arm at 45 degrees gets no piece, an overlay with the side road's end
  under the edge, and one `junctions_refused` with 45 and 0; a square arm on a 20 degree kink the same with 90 and
  20; an X with one arm at 45 is refused whole; a square X and the swapped X keep their piece; a higher road
  crossing at 45 degrees interrupts the lower chain as a pair without a piece does; a crossing that got no plan
  for another reason is not in `junctions_refused`; the same input gives the same list.
- Validation: one `junction_angle_overlaid` per refused piece with both numbers in the message; the rule is in
  `Rule::ALL`, in the MCP description and in the manual (`crates/naves/tests/mcp.rs` checks the last two).
- Deck: the geometry of site 5 rebuilt from round numbers (a street, a T, a 7.2 m stub at 98 degrees, a bridge
  of one model, 300 m of road): pinned at its entry the deck's far end is within 1.5 m of its node, pinned at its
  exit the port lies on the deck's axis, and both directions of the chain put it in the same place within 1.5 m;
  a stub at 105 degrees (which needs more) is turned by exactly 10; a deck with room for an approach and a deck
  whose road stands at its start are placed as before.

## Checking the result

1. The counts of every finding before and after at terrain size 2048, in a short section of
   `docs/research/2026-11-10-road-alignment.md`: junction pieces placed, overlays, `junction_angle_overlaid`,
   `road_gap`, `road_kink`, `road_conflict`, `join_without_junction`, `road_not_drivable`. A count that gets worse
   without a reason that can be named goes to the maintainer before the merge.
2. The game, with `tools/ingame-check`, on the sites of the table above and site 5, before and after with one
   `sites.json`. **Ask the maintainer before starting the game.**

## Open questions

1. **Two of three junction pieces go (408 of 588).** The rule as decided does that at 1:2. *Recommendation:* build
   it as decided, look at the ten sites in the game, and only then move a limit; the table above says what each
   limit costs (±30 degrees keeps 33 more pieces, no bend limit keeps 93 more).
2. **One number for "the through road is straight".** The T rule has 10 degrees, step 5 of the simplification 15.
   *Recommendation:* step 5 uses `T_THROUGH_BEND_MAX_DEG` and drops `SQUARE_THROUGH_MAX_DEG`, so that every join
   it squares gets a piece.
3. **An X where one arm fits.** A T piece for that arm and an overlay for the other would keep a piece.
   *Recommendation:* no; the other arm would end on the closed side of a T piece. 21 crossings; look at them in
   the game first.
4. **The limit of the deck's turn.** Site 5 needs 12.1 degrees to lie exactly on its line and gets 10, which
   leaves 1 m. *Recommendation:* 10 degrees as proposed; raise it to 12.5 only if the game shows the metre.
5. **A link fixed at both ends.** Trying several headings (approach 4) could close the last 1 to 2 m at site 5.
   *Recommendation:* not now; measure B1 and B2 first, and look at 174770474 with them.
6. **Where the junction is shifted** (`JUNCTION_SHIFT_*`), the rule is still decided at the crossing.
   *Recommendation:* leave it; a shift is 25 m at most and a road that fits at its crossing but not 12 m on is
   rare enough to wait for a site.
7. **A way to keep a piece by hand** (a tag like `naves:keep`). *Recommendation:* none now.
