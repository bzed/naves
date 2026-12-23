<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
SPDX-License-Identifier: AGPL-3.0-or-later
-->

# Power Lines Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** OpenStreetMap power lines stand on the map as poles and wires, clear of everything built, with a strip through the forest that
reads as a power line.

**Architecture:** `naves-core::power` turns the OSM ways into lines (`lines`), places poles on the finished terrain (`poles`), checks the
heights (`clearance`), takes the user's edits (`edits`) and makes the wires (`wires`). `naves-export` runs it after the terrain is final and
before the vegetation, hands the lines as built to the `Surroundings`, and writes the wires with transforms of their own.

**Tech Stack:** Rust 1.99, `naves-core`, `naves-export`, `naves`. No new dependency.

**Spec:** `docs/superpowers/specs/2026-12-22-power-lines-design.md`. "5.x" is one of its sections.

## Global Constraints

- **Start only after the railways and water are merged** (PR #60). Work from the `main` of that day. Names below are those of `main`
  at 03bf3ad4 and of `railways` at a46fe526; look them up again, they may have moved.
- `AGENTS.md` in full; test first; `make fastcheck` before every commit, its own return code checked (no pipe); never `make check`; never a
  bare `git stash`.
- Every build or test command: `systemd-run --user --scope -q -p MemoryMax=24G -p CPUQuota=400% nice -n 19 ionice -c3 env
  CARGO_BUILD_JOBS=4 <cmd>`.
- `POWER_ENABLED` is `false` until the maintainer switches it on. Switched off, the build is byte for byte the one of before.
- The stage changes no terrain and moves no road, rail or water. It changes no fill density, spacing or closeness (5.9).
- Lengths are **map metres**. Poles are never scaled; wires evenly.
- Limits: `minor_line` span at most 90 m, 126 m after a user's deletion; `line` towers never added for length; a tower may be dropped up
  to a joined span of 300 m; crowded under 20 m on both sides; bend over 5°; moves of up to a third of the span along and 4 m sideways.
- Least heights under the lowest point of a wire: road, track, deck, lot 6 m; rail 7 m; else 5 m; other wires 1 m.
- Coordinates in transforms are (east, up, north). A yaw is clockwise from north, as in `piece_transform`.
- No game data in the repository. The table of Task 1 is our own measurement.

## Review Focus

1. A way that visits a node twice, is closed, has one node, or repeats a point: no panic, no span of length 0 (Task 2).
2. A line that runs **along** a road for kilometres, with OSM nodes on the road itself: poles beside it on one side, not a
   chain of interruptions (Task 3).
3. A pole edit in `edits/objects.toml` while the stage is off: kept in the file, not turned into an orphan pole in the world (Task 7).
4. A line half on the map, and one that only crosses a corner: poles and wires stay on the map, no end pole at the edge that looks
   like a real end (Tasks 2 and 5).
5. A map without any power line, or a project without OSM: no archive is unpacked, no addon is required, no report section but
   zeros (Task 7).

## Files

| File | Responsibility |
|---|---|
| `crates/naves-core/src/power.rs` (new) | `POWER_ENABLED`, `POWER_PRESET`, `PowerNet`, `PowerReport`, `build` |
| `crates/naves-core/src/power/models.rs` (new) | the table of poles, attachment points and the wire |
| `crates/naves-core/src/power/lines.rs` (new) | OSM ways to lines and sites |
| `crates/naves-core/src/power/poles.rs` (new) | where poles stand and what they face |
| `crates/naves-core/src/power/clearance.rs` (new) | heights under the wires and their fixes |
| `crates/naves-core/src/power/edits.rs` (new) | the user's edits of poles |
| `crates/naves-core/src/power/wires.rs` (new) | wire pieces and transforms |
| `crates/naves-core/src/surround.rs`, `surround/mask.rs`, `vegetation/fills.rs` | lines as built, crown rule |
| `crates/naves-core/src/validate.rs` | findings |
| `crates/naves-export/src/{generate,build,catalog_read,config}.rs`, `crates/naves/src/gui/edit/built.rs` | wiring |
| `crates/naves-core/tests/power.rs`, `crates/naves-export/tests/power.rs` (new) | tests |

---

### Task 1: Models and wires

**Files:** create `power.rs`, `power/models.rs`, `power/wires.rs`; modify `lib.rs`; test `tests/power.rs`.

**Interfaces, produces:**

```rust
// power.rs
pub const POWER_ENABLED: bool = false;
/// The preset of the ids of the poles.
pub const POWER_PRESET: &str = "power";
pub enum LineClass { Minor, High }
// models.rs
pub struct PoleModel { pub path: &'static str, pub half_height_m: f64, pub half_base_m: f64,
    /// Through or end line: conductors from -x to +x, relative to the model's centre (x, up, z).
    pub main: [[f64; 3]; 3],
    /// Joint only: the conductors of the through line on the +x side, from -z to +z; the -x side is mirrored in x.
    pub lower: Option<[[f64; 3]; 3]> }
pub const WOOD5: PoleModel; pub const WOOD5_END: PoleModel; pub const WOOD5_J: PoleModel; pub const WOOD4_A: PoleModel;
/// Case-insensitive, `/` or `\`; `None` for a model that is not in the table.
pub fn pole_model(path: &str) -> Option<&'static PoleModel>;
// wires.rs
pub struct WirePiece { pub model: &'static str, pub transform: [f32; 12] }
/// The piece between two attachment points; `None` if they are nearer than 0.5 m or not finite.
pub fn wire_piece(a: [f64; 3], b: [f64; 3], on_map: bool) -> Option<WirePiece>;
/// One conductor: one piece, or for `High` over 100 m a chain on a curve with a sag of 2.5 % of the span.
pub fn conductor(a: [f64; 3], b: [f64; 3], class: LineClass, on_map: bool) -> Vec<WirePiece>;
/// The height of the wire at the share `t` (0 to 1) of the way, all sag subtracted.
pub fn wire_height(a: [f64; 3], b: [f64; 3], class: LineClass, t: f64) -> f64;
```

Table, measured 2026-12-22 on Livonia and Chernarus (medians, spread about 1 cm). Folder of all:
`dz\structures_bliss\industrial\power\`.

| Model | half height | half base | conductors (x, up, z) |
|---|---|---|---|
| `power_pole_wood5.p3d` | 4.61 | 0.20 | (-1.38, 4.594, 0.09), (0.02, 4.594, 0.09), (1.42, 4.594, 0.09) |
| `power_pole_wood5_end.p3d` | 4.61 | 0.63 | (-1.38, 4.594, 0.45), (0.02, 4.594, 0.45), (1.42, 4.594, 0.45) |
| `power_pole_wood5_j.p3d` | 4.61 | 0.63 | main (-1.40, 4.594, 0.09), (0, 4.594, 0.09), (1.40, 4.594, 0.09); lower (0.38, 2.804, -1.10), (0.38, 2.804, 0), (0.38, 2.804, 1.10) |
| `power_pole_wood4_a.p3d` | 5.46 | 0.20 | (-0.40, 5.314, 0.144), (0.417, 5.427, 0.144), (1.238, 5.313, 0.144) |

Wires `power_wire_50.p3d` and, `on_map`, `power_wire_50_main.p3d`: conductor along z, ends at (0, 0.41, ±25), lowest point 0.82 below
the ends, all times the scale.

`wire_piece`: with `d = b - a`, `L = |d|`, `s = L / 50`, `z = d / L`, `y` the unit vector perpendicular to `z` in the vertical plane that
points up, `x = y × z`. Columns `x*s, y*s, z*s`, position `(a + b) / 2 - 0.41 * s * y`. For a vertical `d` return `None`.

- [ ] **Step 1: failing tests.** With a helper `ends(&WirePiece) -> [[f64;3];2]` that applies the transform to (0, 0.41, ±25):
  - `a_wire_ends_at_its_attachment_points`: spans of 25, 50, 90 m, level and at 15°, in 8 directions: both ends within 0.05 m, the three
    columns of equal length `L / 50` within 1e-4 and perpendicular, column y points up;
  - `one_wire_is_on_the_map`: `on_map` gives `_main`;
  - `a_long_minor_span_is_one_piece` (126 m), `a_long_high_span_is_a_chain`: 300 m level gives 3 pieces, consecutive ends within 0.05 m,
    no piece over 101 m, the joints on the curve: 6.67 m below the ends at one third (4 · 7.5 · 1/3 · 2/3);
  - `wire_height_subtracts_the_sag`: 50 m level at 9.2: 8.38 at `t` 0.5, 9.2 at 0 and 1; 90 m: 7.72 (each ±0.02);
  - `degenerate_wires_are_none`: equal points, a vertical pair, NaN;
  - `the_table_finds_models_in_any_case`: `DZ/Structures_Bliss/Industrial/Power/Power_Pole_Wood5.p3d` is found, `x.p3d` is not.
- [ ] **Step 2:** `cargo test -p naves-core --test power` fails to compile. **Step 3:** implement. **Step 4:** the tests pass.
- [ ] **Step 5:** commit `feat: poles and wires of the game's power lines`.

### Task 2: Lines from OpenStreetMap

**Files:** create `power/lines.rs`; test `tests/power.rs`.

**Interfaces, produces:**

```rust
/// Why a pole has to stand at a site.
pub enum SiteKind { Mapped, Bend, Added, End, Joint, MapEdge }
pub struct LineSite { pub id: ObjectId, pub at: (f64, f64), pub kind: SiteKind }
/// A chain of sites between two ends or joints; always at least two sites.
pub struct PowerLine { pub class: LineClass, pub way: i64, pub sites: Vec<LineSite> }
pub fn power_lines(data: &OsmData, frame: &MapGeo) -> Vec<PowerLine>;
```

- Reads the ways of `Kind::Power` with `power=line` or `minor_line`. Two ways of one class that share an end node, which nothing else
  uses, become one line; `way` is then the smaller id.
- A node used by three or more line ends or by both classes, and an end of one line inside another, is a `Joint` and cuts the lines there.
- A site: every node tagged `power=pole` or `tower` (`Mapped`), every end, joint, and untagged node with a bend over 5°. Other nodes vanish.
- **Ids** (preset `power`): `power/node/<node>/0`; at a joint one site per line, `power/node/<node>/way/<way>/0`, merged by Task 3; added
  sites `power/way/<way>/after/<node before>/<k>` with `k` from 1; map edge `power/way/<way>/edge/<node inside>/0`.
- **Long spans of `Minor`** over 90 m get `ceil(L / 90) - 1` sites evenly between. `High` gets none.
- **Crowded `Minor` sites**: from the start of the line, a `Mapped` site without a bend goes if both its spans are under 20 m.
- A line is cut 1 m inside the map edge. Coordinates that cannot be projected cut the way there; repeated points within 0.5 m are one.
- The result is sorted by class, way and first site; the order of the ways in `data` does not matter.

- [ ] **Step 1: failing tests** on synthetic `OsmData`: `mapped_poles_are_sites`; `an_untagged_straight_node_is_none` and
  `an_untagged_bend_is_one` (4° and 6°); `a_297_m_span_of_a_small_line_gets_three_poles` at 74.25 m each; `a_300_m_span_of_a_large_line_gets_none`;
  `crowded_poles_are_thinned` (poles every 12 m: every remaining span is at least 20 m, or an end, bend or joint is at one side);
  `two_ways_make_one_line`; `three_ends_make_a_joint`; `a_branch_in_the_middle_of_a_way_makes_a_joint`; `a_small_line_at_a_tower_is_a_joint`;
  `a_line_over_the_edge_is_cut` (kind `MapEdge`, all sites on the map); `odd_ways_make_no_empty_span` (closed way, a node twice, one node,
  repeated point); `ids_do_not_depend_on_other_ways` (adding an unrelated way changes no id); `cables_are_ignored` (`power=cable`).
- [ ] **Step 2:** RED. **Step 3:** implement. **Step 4:** GREEN. **Step 5:** commit `feat: power lines of OpenStreetMap as lines and sites`.

### Task 3: Where the poles stand

**Files:** create `power/poles.rs`; test `tests/power.rs`.

**Interfaces, consumes:** Tasks 1 and 2; `Surroundings`, `ExclusionMask`, `Followers`, `follow_point`. **Produces:**

```rust
pub struct Pole { pub id: ObjectId, pub at: (f64, f64), pub yaw: f64, pub model: String, pub class: LineClass,
    /// The terrain height the foot stands on.
    pub foot_m: f64, pub added: bool, pub moved: bool }
/// Which arm of a pole a span hangs on.
pub enum Arm { Main, LowerPlus, LowerMinus }
pub struct Span { pub from: (usize, Arm), pub to: (usize, Arm), pub class: LineClass, pub way: i64, pub wired: bool }
pub struct Interruption { pub way: i64, pub at: (f64, f64) }
#[derive(Default)]
pub struct PowerNet { pub poles: Vec<Pole>, pub spans: Vec<Span>, pub interruptions: Vec<Interruption>, pub dropped: usize }
pub struct PoleGround<'a> { pub surroundings: &'a Surroundings, pub heightmap: &'a Heightmap, pub map_size_m: f64, pub scale_h: f64 }
pub fn place_poles(lines: &[PowerLine], ground: &PoleGround<'_>) -> PowerNet;
impl Pole { /// The conductors of `arm`, in the world; `None` for a model that is not in the table.
    pub fn conductors(&self, arm: Arm) -> Option<[[f64; 3]; 3]>; }
```

- **The mask of the poles** is an `ExclusionMask` of its own, made from the kept shapes of these kinds with `trees_m` replaced: `Road`, `Path`,
  `Lot`, `Deck`, `Building`, `PlacedModel`, `Aeroway` 1 m; `RailBed` 3 m; `WaterBank` 0.1 m; each plus the pole's `half_base_m`. Other kinds
  (power lines, pistes, cutlines) are left out. Ask it with `Form::Tree`.
- **For each site**, the first that gives a free place: `follow_point` where it answers `Moved`; the site itself; along the
  line, 1 m steps, alternately back and forth, up to a third of the shorter neighbouring span; sideways, 0.5 m steps, both sides, up to 4 m; both
  together. Then drop, if the site is not an end, joint or map edge and the joined span is at most 90 m (`High` 300 m). Else an
  interruption: the neighbours become ends.
- The same side: a sideways place is tried first on the side of the previous pole relative to the road (`follow_point` does it for roads that
  moved; for a line drawn **on** a road take the side that is free for more of its sites).
- `foot_m` is the least height of the terrain under the four corners of the base and the centre.
- **Models:** `Minor` through and at the map edge `WOOD5`, end `WOOD5_END`, joint of three `Minor` ends `WOOD5_J`. `High` is not
  placed before Task 9: its lines are skipped and counted.
- **Joints:** three `Minor` ends become one `WOOD5_J`: the pair of lines with the least bend hangs on `LowerPlus` and `LowerMinus`, the third on
  `Main`. With four or more, that pair runs through one `WOOD5` and every other line ends on a `WOOD5_END` 3 m from it on its own line. At a
  joint with a `High` line every `Minor` line ends on a `WOOD5_END` 6 m from the tower.
- **Yaw:** the model's z axis along the line; in a bend along the mean of the two directions; at an end towards the line; at a joint z towards
  the third line, but turned by up to 45° so that x lies along the mean of the pair.

- [ ] **Step 1: failing tests:** `free_poles_stay_at_their_nodes`; `a_pole_on_a_road_moves_along_the_line` (a road across the line);
  `a_line_on_a_road_moves_beside_it` (300 m along the road's middle: every pole free, all on one side, no interruption); `a_line_beside_a_moved_road_stays_on_its_side`;
  `a_pole_in_a_lake_is_dropped_or_ends_the_line` (lake of 50 m: dropped; of 200 m: interruption, end poles on both shores);
  `a_pole_keeps_3_m_from_a_rail_bed`; `a_pole_avoids_a_placed_model`; `the_foot_is_the_lowest_corner` on a 30° slope; `a_bend_faces_the_middle`;
  `three_lines_share_a_joint_pole` (one pole, the straight pair on the lower arm); `four_lines_end_beside_each_other`; `a_large_line_is_skipped_for_now`;
  `the_result_does_not_depend_on_the_order_of_the_ways`.
- [ ] **Step 2:** RED. **Step 3:** implement. **Step 4:** GREEN. **Step 5:** commit `feat: poles stand clear of what is built`.

### Task 4: Heights under the wires

**Files:** create `power/clearance.rs`; test `tests/power.rs`.

**Interfaces, produces:**

```rust
pub struct DeckSurface { pub outline: Vec<(f64, f64)>, pub height_m: f64 }
pub struct Under<'a> { /* terrain, road and rail masks, decks */ }
impl Under<'_> {
    pub fn new<'a>(ground: &PoleGround<'a>, decks: &'a [DeckSurface]) -> Under<'a>;
    /// The surface at the place and the height the wire needs over it.
    pub fn need(&self, at: (f64, f64)) -> (f64, f64);
}
/// The lowest margin of a span (wire height minus surface minus need) over all its conductors, sampled every metre.
pub fn margin(net: &PowerNet, span: usize, under: &Under<'_>) -> Option<f64>;
/// Fixes every span with a margin below 0; what cannot be fixed gets `wired = false`.
pub fn fix_heights(net: &mut PowerNet, ground: &PoleGround<'_>, under: &Under<'_>);
/// Two spans that cross: the margin to 1 m between them, `None` if they do not cross.
pub fn crossing_margin(net: &PowerNet, a: usize, b: usize) -> Option<f64>;
```

- `need`: 6 m inside `Road`, `Path` strips wider than 2 m (tracks), `Lot` and decks (over the deck's height, if it is above the terrain); 7 m
  inside `RailBed`; else 5 m. A shape counts 0.5 m beyond its edge.
- **Fixes, each tried alone on the original poles, the first that brings the span and its neighbours to 0 or more is kept:** (1) one of the two
  poles moves along the line, 1 m steps, up to a third of the span, to a free place; a joint or end does not move; (2) one pole is added at the
  free place that gives the best margin, id `power/way/<way>/raised/<last part of the feature of the span's first pole>/1`; (3) both poles become `WOOD4_A`
  (only through poles). Then (1) and (3) together, then (2) and (3) together. Else `wired = false`.
- Spans are fixed in their order, once. Afterwards `crossing_margin`: of two crossing spans under 1 m the one with the shorter span loses its wires.

- [ ] **Step 1: failing tests:** `flat_ground_needs_no_fix` (span 90 m, margin 2.7 ± 0.05); `a_crest_moves_or_adds_a_pole` (a 6 m bump in the
  middle of 80 m: margin ≥ 0 after it, at most one pole more); `an_embankment_gets_its_6_m` (road 3 m above the ground); `rail_needs_7_m`; `a_deck_counts_from_its_top`;
  `a_hopeless_span_has_no_wires` (a cliff of 30 m that is not free for a pole); `a_fix_never_puts_a_pole_on_a_road`; `crossing_lines_keep_1_m`.
- [ ] **Step 2:** RED. **Step 3:** implement. **Step 4:** GREEN. **Step 5:** commit `feat: power lines keep their height over roads and rails`.

### Task 5: The user's edits and the wires of a net

**Files:** create `power/edits.rs`; modify `power.rs`, `power/wires.rs`; test `tests/power.rs`.

**Interfaces, produces:**

```rust
// edits.rs: by id only, never by model or place
pub struct EditedPower { pub orphans: Vec<OrphanedEdit>, pub applied: Vec<ObjectId> }
pub fn apply_power_edits(net: &mut PowerNet, edits: &[PinnedEdit], heightmap: &Heightmap) -> EditedPower;
// wires.rs: pieces in the order of the spans, three conductors each, the middle one on the map
pub fn net_wires(net: &PowerNet) -> Vec<WirePiece>;
// power.rs
pub struct PowerInput<'a> { pub osm: &'a OsmData, pub frame: &'a MapGeo, pub ground: PoleGround<'a>, pub decks: &'a [DeckSurface], pub edits: &'a [PinnedEdit] }
pub struct PowerReport { pub length_m: f64, pub poles: usize, pub added: usize, pub moved: usize, pub dropped: usize, pub wires: usize,
    pub spans_without_wires: usize, pub interruptions: usize, pub high_lines_skipped: usize }
pub struct PowerBuilt { pub net: PowerNet, pub wires: Vec<WirePiece>, pub edited: EditedPower, pub violations: Vec<Violation>, pub report: PowerReport }
pub fn build(input: &PowerInput<'_>) -> PowerBuilt;
```

- `build` is one pass: lines, `place_poles`, `fix_heights`, `apply_power_edits`, `net_wires`, findings.
- An edit moves, turns, replaces or deletes its pole and nothing else. The foot of a moved pole is taken anew. A deleted through pole joins its
  spans (`Minor` up to 126 m, else the line is interrupted); an end takes its span with it. A model that is not in the table leaves the pole
  and unwires its spans. A deletion that finds no pole is dropped silently, any other becomes an orphan of the report and **no** object.
- A pole that was edited has no limit of height: its spans stay wired and get the finding `power_wire_low`.
- `net_wires` pairs conductors by the order across the line, left to right as seen from the span's start, so that none cross.
- **Findings** in `validate.rs`, at the place: `PowerLineInterrupted` (`power_line_interrupted`), `PowerSpanWithoutWires`
  (`power_span_without_wires`), `PowerWireLow` (`power_wire_low`: "The wires hang {h:.1} m over {what}, {need} m are needed; an edited pole is why").
  All three are warnings; a wire over the outline of a placed model gets `PowerWireLow` with `what` "a placed model", only as a report.

- [ ] **Step 1: failing tests:** `every_span_has_three_wires_and_one_on_the_map`; `conductors_do_not_cross` (straight, bend of 60°, joint, two lines drawn
  towards each other; the three segments of a span do not cross in plan view); `a_moved_pole_takes_its_wires_along`; `a_deleted_pole_joins_its_neighbours` (60 + 60 m) and
  `a_deleted_pole_leaves_a_gap_when_too_far` (80 + 80 m); `an_edit_follows_a_change_of_the_model` (made on `wood5`, the pole is now `_end`);
  `an_unknown_model_interrupts_the_line`; `a_low_wire_after_an_edit_is_built_and_reported`; `an_edit_moves_no_other_pole`; `an_orphaned_edit_makes_no_pole`;
  `the_edge_of_the_map_is_no_end` (model `wood5`); `no_lines_give_an_empty_result`; `the_report_counts` for one small net.
- [ ] **Step 2:** RED. **Step 3:** implement. **Step 4:** GREEN; add `power_line_*` to the table of findings in `docs/manual/src/troubleshooting.md` in the
  style of the others. **Step 5:** commit `feat: wires, edits and findings of power lines`.

### Task 6: The strip through the forest

**Files:** modify `surround.rs`, `surround/mask.rs`, `vegetation/fills.rs`; tests `tests/surround.rs`, `tests/vegetation.rs`.

**Interfaces, produces:**

```rust
// surround.rs; KeptShape gets a field, `None` everywhere today
pub crown_air_m: Option<f64>,
/// Replaces the strips of the lines that were built by the poles as they stand (`half_m` 0, `trees_m` 4, `crown_air_m` Some(2.5) for
/// `Minor`; 15 and `None` for `High`). A stretch without wires keeps the strip of the OSM line between its two neighbours.
pub fn power_surroundings(around: &mut Surroundings, net: &PowerNet);
// mask.rs
/// Whether a crown of `radius_m` at `at` comes nearer than its `crown_air_m` to a line that has one.
pub fn crown_blocked(&self, at: (f64, f64), radius_m: f64) -> bool;
```

- The strip keeps its `way`, so that the id of its scrub fill does not change.
- The buckets of a shape with `crown_air_m` reach 12 m; radii are clamped to 9.5 m, a radius that is not finite counts as 0.
- `place_fills`: after the existing `retain` for trees of bush presets, drop every tree (by its tag) with `crown_blocked(at, radius(model) *
  scale)`. It runs after the fill, so no other tree moves.

- [ ] **Step 1: failing tests:** `the_strip_follows_the_poles`; `a_stretch_without_wires_keeps_its_strip`; `a_crown_keeps_its_air` (radius 6.8: blocked at 9.2, free at 9.4;
  radius 1: `crown_blocked` false at 4); in `tests/vegetation.rs` `no_crown_hangs_over_a_power_line` (a forest with a line: for every tree within 15 m distance ≥
  radius + 2.5), `the_crown_rule_moves_no_other_tree` (the trees with the rule are exactly those without it minus the blocked ones), `bushes_stay_under_the_line`,
  and the existing tests unchanged.
- [ ] **Step 2:** RED. **Step 3:** implement. **Step 4:** GREEN. **Step 5:** commit `feat: no crown hangs over a power line`.

### Task 7: The stage in the build

**Files:** modify `generate.rs`, `build.rs`, `catalog_read.rs`, `config.rs`, `crates/naves/src/gui/edit/built.rs`; test `crates/naves-export/tests/power.rs`,
`tests/catalog_read.rs`, `tests/config.rs`, `crates/naves/src/gui/tests/objects.rs`.

**Interfaces:** `Stages` gets `power: bool` (default `POWER_ENABLED`); `Generated` gets `wires: Vec<WirePiece>` and `power_report: Option<PowerReport>`.

- **Order in `generate`:** after all objects and pipes are in `objects`, before `placed_outlines`. The surroundings (roads, lots, decks, placed models,
  rails, water, OSM) are built once if `vegetation` or `power` is on, given to `build`, then changed by `power_surroundings` and given
  to the vegetation. The outlines of the objects go in **without** the poles; the poles are added afterwards as `PlacedModel` rings (1 m free for bushes).
- **Edits:** those with the preset `power` are taken out of the overrides before `apply_overrides`, as the ones of trees are, in every build. With the
  stage off they are dropped there with the warning `{n} edit(s) of power poles wait until power lines are built`.
- **Poles** are `PlacedObject`s with id, scale 1 and the height `foot_m + half_height_m`, appended to `objects` and `heights`. **Wires** go into the world file
  after the plants, with their own transform.
- **Decks:** `DeckSurface` from the `BuiltSpan`s (outline as in `footprints`, the higher of the two port heights), rail and water bridges included.
- **Archive:** `EXTRA_ARCHIVES` gets `dz\structures_bliss\industrial\` → `addons/structures_industrial_bliss.pbo` → `dz/structures_bliss/industrial`; the
  wires' models are passed to `unpack_used` too. **Addon:** `DZ_Structures_Bliss_Industrial` in `requiredAddons` when a pole or wire is placed.
- **Size check** (5.2): `check_power_models(server: &Path, used: &BTreeSet<String>) -> Result<(), CatalogReadError>` reads each used table model with
  `read_odol`; half height and half base off the table by over 0.05 m is the error `the installed model {path} is {found} m tall, Náves knows it with {known} m;
  its attachment points have to be measured again`.
- **Report:** `report.json` gets `power` only if the stage ran, like `vegetation`.
- **GUI:** `origin_of` says `Pole of the power line {way or node}` for the preset; moving, replacing, deleting and resetting use the existing paths.
  This is one text in an existing panel: invoke the `frontend-design:frontend-design` skill first, as `AGENTS.md` asks.

- [ ] **Step 1: failing tests** with the fakes of `tests/vegetation.rs`: `switched_off_the_world_is_unchanged` (compare the 8WVR of a project with a power line with the
  one built from the same OSM without it, stage off); `poles_and_wires_reach_the_world` (three poles: 3 pole records, 6 wires, 2 of them `_main`);
  `an_edit_waits_while_the_stage_is_off`; `a_map_without_lines_needs_no_archive`; `the_addon_is_required_with_poles_only`; `a_changed_model_stops_the_build`;
  `the_archive_is_found_in_any_case`; `two_builds_are_equal`; GUI `a_pole_can_be_moved_and_reset`.
- [ ] **Step 2:** RED. **Step 3:** implement. **Step 4:** GREEN. **Step 5:** commit `feat: the power line stage (switched off)`.

### Task 8: Berchtesgaden and the game check

**Files:** create `docs/research/<date>-power-lines-results.md`; modify what the check finds.

- [ ] **Step 1:** Build the example at `terrain_size` 2048 with the switch on in the working tree only (never committed), vegetation on as well.
  Note the report, the added time (at most 5 s), and on the object list: poles in any forbidden shape (must be 0), wires under
  their height (0), crowns within 2.5 m of a line (0; 143 before).
- [ ] **Step 2:** `tools/ingame-check` with sites from the report: **8109/7631 (the old site 33) from the same spot**, a road crossing, the steepest
  span, a joint, a line end, a line beside a road, and the in-game map at two scales. A truck (`Truck_01_Covered`) parked under the lowest road crossing.
- [ ] **Step 3:** Look at every picture: wires meet the insulators, poles stand on the ground, the strip is visible, the map shows the line. Fix what is wrong,
  test first. Write the results note with the sheets' findings.
- [ ] **Step 4:** Show the maintainer the pictures and the list. Commit `docs: power lines in the game`.

### Task 9: High-voltage lines (gate first)

**Files:** modify `power/models.rs`, `power/poles.rs`, `docs/research/<date>-power-lines-results.md`; tests `tests/power.rs`.

- [ ] **Step 1: the test in the game.** A small map elsewhere with a real `power=line` (the example has none), towers forced on in the
  working tree. Attachment points: candidates from the Geometry LOD of `dz\structures\industrial\power\power_hv_tower.p3d` (`read_odol`; the outer ends of its arms), corrected by eye.
  Pictures of: single wires on flat ground and on a slope, a 300 m chain, and one `power_hv_line.p3d` between two towers 100 m apart as comparison.
- [ ] **Step 2: the maintainer decides** from the pictures. On a no: high-voltage lines stay skipped, the build warns `{n} high-voltage line(s) are not built yet`, their
  strip stays; go to Task 10.
- [ ] **Step 3: failing tests:** `a_large_line_gets_towers_at_its_nodes`; `a_300_m_span_has_no_added_tower_and_a_chain`; `a_tower_is_dropped_up_to_300_m`;
  `a_low_large_span_may_add_one_tower`; `a_small_line_ends_beside_a_tower`; `the_strip_of_a_large_line_is_15_m`. `a_large_line_is_skipped_for_now` goes.
- [ ] **Step 4:** Add `HV_TOWER` to the table (`main` becomes a slice, as many conductors as the tower has arms), implement, GREEN.
- [ ] **Step 5:** Commit `feat: high-voltage lines`.

### Task 10: Manual, review, switch

- [ ] **Step 1:** New page `docs/manual/src/power-lines.md`, linked in `SUMMARY.md` after Vegetation: what is built from which tag, where poles go, added poles, heights,
  editing a pole, the findings, the report section, what is not built. `vegetation.md`: the crown rule. `CHANGELOG.md`: one line under Added.
- [ ] **Step 2:** `make fastcheck`; push; pull request; CI green; whole-branch review; merge with the switch **off**.
- [ ] **Step 3:** Ask the maintainer for the switch-on, with the pictures of Task 8. On a yes: `POWER_ENABLED = true`, the tests that name the default,
  a commit of its own.
