<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
SPDX-License-Identifier: AGPL-3.0-or-later
-->

# Bridge choice revision Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** An OpenStreetMap bridge becomes one unscaled model grown into its banks, else an embankment, else an
embankment with straight models (or a curve chain) over what passes underneath, else unscaled panels.

**Architecture:** The table lives in `bridgekind::choose`. Two new inputs feed it: water crossings and deep gaps.
`fit_bridges_with_water` gets the water and splits bridges that are built on an embankment into road, bridge and
road stretches. A new `BridgeLine` reaches the height solve through `Junctions::bridge_lines`, so the embankment
roads and the decks of rule 3 are held to the straight line between the bridge's end heights. The dips stage then
fills under the embankment roads as it does for any road.

**Tech Stack:** Rust 1.99, workspace crates `naves-core` (bridgekind, roadplace, features, profile, junctions) and
`naves-export` (generate, build report).

**Spec:** `docs/superpowers/specs/2026-12-05-bridge-choice-design.md` (approved 2026-12-05). Read it before your task;
rule numbers (0–4) below are the spec's.

## Global Constraints

- AGENTS.md applies in full: test first, `make check` green per commit, no `unwrap`/`expect`/indexing on untrusted
  data in library code, `#[expect(..., reason)]` not `#[allow]`, no `as` truncating casts, deterministic output.
- Bridges are never scaled. Panels and models are laid at scale 1.
- New constants and their values, in `crates/naves-core/src/bridgekind.rs`:
  - `CHAIN_JOINT_MAX_DEG = 7.5`;
  - `MAX_CURVE_CHAIN = 4`;
  - `WATER_MARGIN_M = 1.0`;
  - `BRIDGE_LINE_REACH_M = 2.0`, the reach of a bridge line from its polyline in the height solve.
- Default water widths: stream, ditch and drain 2 m; canal 6 m; river 10 m. OSM `width=*` wins where it parses as
  metres: a plain number, or a number followed by ` m` or `m`.
- `FILL_MAX_M` (3 m) and rule 0 do not change.
- `features::water_lines` and road planning do not change.
- Every commit that changes the build's behaviour updates the bridge section of the manual
  (`docs/manual/src/getting-started.md`, about lines 595–640) and adds or extends a `### Changed` line under
  `## [Unreleased]` in `CHANGELOG.md`.
- Each task's tests go in the named test file. Run them with
  `env -u LD_LIBRARY_PATH CARGO_BUILD_JOBS=12 nice -n 19 cargo test -p <crate> --test <file> --locked`.
- Build and temp files go under /var/tmp only.

## Review Focus

1. **A bridge whose two ends have no ground data** (the bridge line is NaN): it must not panic or emit a NaN hold.
   The bridge line is then not made, and the bridge is treated as having nothing underneath except what water and
   roads say. Test in Task 4.
2. **A water line that touches the bridge at an end, or runs along it**: the crossing interval must be clamped to
   `[0, length]` and must not be empty or inverted. Test in Task 6.
3. **A road below that is close to an embankment bridge line in plan but is not on it**: the road must keep its
   ground hold. Only roads of the bridge's own stretches are held to the line. Test in Task 2.
4. **A bridge replacement in `objects.toml` on a bridge that is now an embankment or split**: it must still find
   the bridge by its original stretch id. The bridge part of a split keeps `<id>`. Test in Task 6.
5. **A curve chain whose last chord runs past the bridge's end** (the line is too short for one more model): no
   chain and no panic, then panels. Test in Task 5.

---

### Task 1: Water lines for bridges

**Files:**
- Modify: `crates/naves-core/src/features.rs` (next to `water_lines`, ~line 395)
- Modify: `crates/naves-export/src/generate.rs:230,349,758` (read the new lines and pass their points to `find_dips`)
- Test: `crates/naves-core/tests/features.rs`

**Interfaces:**
- Produces, in `naves_core::features`:
  - `pub enum WaterKind { Stream, River, Canal, Ditch, Drain }` (Debug, Clone, Copy, PartialEq, Eq);
  - `pub struct WaterLine { pub points: Vec<(f64, f64)>, pub kind: WaterKind, pub width_m: Option<f64> }` (Debug,
    Clone, PartialEq);
  - `impl WaterLine { pub fn width(&self) -> f64 }`: `width_m` if finite and > 0, else the kind's default width;
  - `pub fn bridge_water_lines(ways: &OsmWays, frame: &MapGeo, map_size_m: f64) -> Vec<WaterLine>`: the same filters,
    clipping and order as `water_lines`, but the five kinds.
- Produces in generate.rs: a field `bridge_water: Vec<WaterLine>` next to `water` in the struct at ~line 230.

- [ ] **Step 1: Write the failing tests** in `tests/features.rs`, with the file's existing way and frame helpers:
  - `bridge_water_lines_take_ditches_and_drains`: ways tagged `waterway=ditch` and `waterway=drain` come back with
    `WaterKind::Ditch` and `WaterKind::Drain`, and `water_lines` on the same ways is still empty.
  - `a_water_line_reads_its_width`: `width=4.5` gives `width()` 4.5; `width=3 m` gives 3.0; `width=wide` on a river
    gives 10.0; no width on a canal gives 6.0; no width on a stream gives 2.0.
  - `a_culvert_is_no_bridge_water_line`: a ditch tagged `tunnel=culvert` is left out.
- [ ] **Step 2: Run** `cargo test -p naves-core --test features`. Expected: FAIL (the functions do not exist).
- [ ] **Step 3: Implement** `WaterKind`, `WaterLine`, `width()` and `bridge_water_lines`. Share the filter and
  clipping with `water_lines` through a private helper. `water_lines` keeps its exact output.
- [ ] **Step 4: Wire generate.rs.** Fill `bridge_water` from `bridge_water_lines(&source.ways, frame, map_size)`. The
  dips closure (~line 758) passes the points of `bridge_water`, collected once into a `Vec<Vec<(f64, f64)>>`, in
  place of `water`. Road planning keeps `water`.
- [ ] **Step 5: Run** `cargo test -p naves-core --test features` and `cargo test -p naves-export --locked`.
  Expected: PASS.
- [ ] **Step 6: Docs.** Add one sentence to the manual's bridge section: ditches and drains now count as water under
  a dip. Add a CHANGELOG line.
- [ ] **Step 7: Commit** `feat: ditches and drains are water under dips and bridges`.

### Task 2: Bridge lines in the height solve

**Files:**
- Modify: `crates/naves-core/src/bridgekind.rs` (the new type and constant)
- Modify: `crates/naves-core/src/junctions.rs:254` (the new field), `:1225` (literal)
- Modify: `crates/naves-core/src/profile/model.rs:331,523` (`ground_targets`)
- Modify: the test literals of `Junctions` in `crates/naves-core/tests/{junctions,surface,validate,heightsolve}.rs`
  (`bridge_lines: Vec::new()`)
- Test: `crates/naves-core/tests/heightsolve.rs`

**Interfaces:**
- Produces, in `naves_core::bridgekind`:
  ```rust
  pub const BRIDGE_LINE_REACH_M: f64 = 2.0;
  #[derive(Debug, Clone, PartialEq)]
  pub struct BridgeLine {
      /// The OpenStreetMap bridge's own line before any growth, in map metres.
      pub points: Vec<(f64, f64)>,
      /// The original ground at its first and last point.
      pub heights: (f64, f64),
      /// The stretches whose roads and decks are held to it.
      pub stretches: std::collections::BTreeSet<String>,
  }
  impl BridgeLine {
      /// The line's height at the projection of `p`, if `p` is within BRIDGE_LINE_REACH_M of the polyline and
      /// projects inside it (stations 0..=length, 1e-6 slack); linear in the station between `heights`.
      /// None for NaN input or a line shorter than 1e-6.
      pub fn height_at(&self, p: (f64, f64)) -> Option<f64>;
  }
  ```
- Produces: `Junctions::bridge_lines: Vec<BridgeLine>` (documented like `lots`).
- `ground_targets(chain, net, hm, lots, lines)`. A variable is held to a line when all roads of the segments that
  touch its joints (`chain.legs`, `net.roads[..].slot.stretch`) are in `line.stretches` and `height_at` gives a
  value. A deck's two ends use `height_at` of a line that holds the deck's road, else the ground, as today. Lines
  come before lots.

- [ ] **Step 1: Write the failing tests** in `tests/heightsolve.rs`, built like the file's existing valley or
  bridge tests:
  - `an_embankment_road_is_held_to_its_bridge_line`: one straight road stretch `"e"` across a 6 m deep valley, 40 m
    wide. With a `BridgeLine` over the valley (`stretches = {"e"}`, heights = ground at the valley's rims), the
    solved height at the valley's middle is within 0.5 m of the line. Without the line it is more than 2 m below.
  - `a_road_beside_a_bridge_line_keeps_its_ground`: a second stretch `"x"` crosses the valley 1 m from the line in
    plan. Its solved middle stays within 0.5 m of the result without any line.
  - `a_bridge_line_without_ground_holds_nothing`: `heights = (NaN, 3.0)` gives `height_at` None everywhere, and the
    solve succeeds.
- [ ] **Step 2: Run** `cargo test -p naves-core --test heightsolve`. Expected: FAIL (`bridge_lines` unknown).
- [ ] **Step 3: Implement** `BridgeLine`, `height_at`, the field, and `ground_targets` as given in Interfaces.
- [ ] **Step 4: Run** `cargo test -p naves-core --locked`. Expected: PASS.
- [ ] **Step 5: Commit** `feat: the height solve holds roads to a bridge line` (nothing user-visible yet, so no docs).

### Task 3: Panels at their own size

**Files:**
- Modify: `crates/naves-core/src/bridgekind.rs` (`panel_grid`, `abreast`, `lengthened_grid`; remove
  `PANEL_SCALE_MIN` and `PANEL_SCALE_MAX`)
- Modify: `crates/naves-core/src/roadplace.rs:1673` (`place_panels`)
- Test: `crates/naves-core/tests/bridgekind.rs`, `crates/naves-core/tests/bridge_laying.rs`

**Interfaces:**
- `panel_grid(length, road_width, slab) -> (usize, usize, f64)` keeps its signature. It now returns:
  - along: `ceil(length / slab.along)`, at least 1 and at most `MAX_PARTS`;
  - abreast: the fewest whose `abreast * slab.across >= road_width`, at least 1;
  - scale: always `1.0`.
- `BridgeKind::Panels.scale` stays, so the report format does not change, and is always 1.
- `place_panels`:
  - steps are `slab.along` long, and the grid is `count * slab.along` long;
  - the grid is centred on the bridge link, so it reaches `over = (count * slab.along - (s1 - s0)) / 2` past each
    end;
  - where the approach leaves less than `over` before the link (`s0 - over < *s_cur`), the grid starts at `*s_cur`
    and the whole overhang goes past the end;
  - `*s_cur` becomes the grid's end.

- [ ] **Step 1: Write the failing tests:**
  - in `bridgekind.rs`, `panels_are_unscaled_and_never_narrower_than_the_road`: for lengths 4.0, 10.6 and 35.0 and
    road widths 5.0, 7.6 and 12.5, `panel_grid` gives scale 1.0, `count * along >= length`,
    `(count - 1) * along < length`, `abreast * across >= width` and `(abreast - 1) * across < width`;
  - in `bridge_laying.rs`, `a_panel_grid_reaches_into_both_banks`: a straight 10 m panel bridge is laid as 4 steps
    3 m long, the first step starting 1.0 m before the bridge and the last ending 1.0 m after it, every `scale ==
    1.0`.
- [ ] **Step 2: Run both test files.** Expected: FAIL.
- [ ] **Step 3: Implement** as given in Interfaces. `lengthened_grid` keeps its loop and calls the new
  `panel_grid`.
- [ ] **Step 4: Update the existing tests** that assert a panel scale other than 1 to the new grid. Name them in
  the commit message.
- [ ] **Step 5: Run** `cargo test -p naves-core --locked`. Expected: PASS.
- [ ] **Step 6: Docs.** In the manual, panels are unscaled, 3 m steps, never narrower than the road, and reach up
  to 1.5 m into the banks. Add a CHANGELOG line.
- [ ] **Step 7: Commit** `feat!: bridge panels keep their own size`.

### Task 4: The new table: models grown into the banks, embankment, models over the crossing

**Files:**
- Modify: `crates/naves-core/src/bridgekind.rs`:
  - `BridgeKind`, `Fallback`, `Choice`, `BridgeSite` (and its `Debug`);
  - `pick`, `choose_part`, `posts_reach`, `over_roads`, `choose`;
  - the `BridgeSite` literal in `fit_bridges`, filled with `points: &s.points` and `crossings: Vec::new()` until
    Task 6;
  - remove `MODEL_FILL`.
- Modify: `crates/naves-core/src/roadnet.rs:1188` (`built_as_bridge`)
- Modify: `crates/naves-export/src/build.rs:731` (the report JSON of the new kind)
- Test: `crates/naves-core/tests/bridgekind.rs` (the `site_on` helper gets the new fields)

**Interfaces:**
- `BridgeKind::Embankment` (Display: `embankment`): plain road held to the bridge line. `built_as_bridge` is true
  only for `Panels`, `Model` and (Task 5) `Curve`.
- `Fallback::NoModelFits` (Display: `no bridge model fits the whole bridge`).
- `Choice.on_embankment: bool`: true for rule 2, and for rule 3 parts, whose road around them is embankment.
- `BridgeSite` gains:
  - `points: &'a [(f64, f64)]`: the bridge's own line, stored direction;
  - `crossings: Vec<(f64, f64)>`: the water intervals in metres from the start, already joined and clamped
    (filled in Task 6).
- `pub fn deep_gaps(site: &BridgeSite) -> Vec<(f64, f64)>`:
  - samples `site.ground(along, 0.0)` every `GROUND_STEP_M` over `[0, length]`;
  - the bridge line runs from `ground(0, 0)` to `ground(length, 0)`;
  - returns the runs where the line stands more than `crate::dips::BRIDGE_DIP_M` above the ground, each widened by
    `GROUND_STEP_M / 2` and clamped to `[0, length]`;
  - empty if either end is not finite.
- `pub fn underneath(site: &BridgeSite) -> Option<(f64, f64)>`: the joined interval of `below` (each road's
  `station ± width/2 + WATER_MARGIN_M`, used only to place the part; `over_roads` still checks the real opening),
  `crossings` and `deep_gaps`. `None` when all are empty.
- The table in `choose_part`, after rule 0:
  - **Rule 1.** `pick` no longer uses `MODEL_FILL`. It returns the shortest model at least as long as the bridge,
    else a chain of the longest chainable model. A model of `UNCHAINED_MODELS` is offered only if it covers the
    whole bridge. A model that fails room, turn or posts is excluded, its reason is pushed to `fallback`, and the
    next model is tried.
  - **Rule 2.** When no model is left and `underneath` is `None`: `Choice { kind: Embankment, on_embankment: true,
    fallback: [..., NoModelFits], length: 0, grown: (0, 0) }`.
  - **Rule 3a.** When `underneath` is `Some((a, b))`:
    - take the shortest model at least `b - a` long, else a chain of the longest chainable model;
    - its start is centred on the interval, `start = (a + b) / 2 - part / 2`, and may move within
      `[-room.0, length + room.1 - part]` as long as it still covers `[a, b]`;
    - the turn of `points` over the part's span plus `turn_over` of the grown ends must stay within
      `GROW_TURN_MAX_DEG`;
    - the posts are measured against the bridge line (`posts_reach` gets the deck heights at the part's ends as a
      parameter: the ground at the ends for rule 1, the bridge line for rule 3);
    - result: `Model`, `grown = (-start, start + part - length)`, `on_embankment: true`, `fallback` with
      `NoModelFits`.
  - Otherwise **rule 4**: `panel_row`. Where `underneath` is `Some`, its fallback ends with
    `Fallback::PanelsOverCrossing` (Display: `no model fits over what passes underneath`).
- `over_roads` for an `on_embankment` model:
  - it keeps its `fit_over` slide, with the range of rule 3a;
  - `valid(start)` also requires `[start, start + part]` to cover `crossings` and `deep_gaps`;
  - when blocked, the panel row is the fallback, as today.
- `posts_reach` gains a `deck: (f64, f64)` parameter, the deck height at the part's start and end. The callers
  pass the ground at the part's ends (rule 1) or the bridge line there (rule 3).

- [ ] **Step 1: Write the failing tests** in `tests/bridgekind.rs`, with the synthetic catalog:
  - `a_short_straight_bridge_gets_a_model_grown_into_its_banks`: length 6.0, Grav, room (20, 20) → `Model`
    `bridge_wood2 x 1`, `grown.0 + grown.1 ≈ 19.7 - 6.0`, `on_embankment == false`;
  - `the_next_model_is_tried_when_one_has_no_room`: a site where the shortest model lacks room but a model a
    family offers next fits, or no other model fits, gives that model or rule 2, never panels with nothing
    underneath;
  - `no_room_and_nothing_underneath_is_an_embankment`: length 6.0, room (0, 0) → `Embankment`, `on_embankment`,
    `fallback` ends with `NoModelFits`;
  - `water_underneath_gets_a_model_over_the_crossing`: length 30.0, `turn_deg` 20 spread over the first 10 m of
    `points`, crossing (18, 22) → `Model`, part start ≤ 18, part end ≥ 22, `on_embankment`;
  - `a_deep_dry_gap_is_not_an_embankment`: length 20, room (0, 0), ground 12 m below the end heights between 8 m and
    12 m → not `Embankment` (a `Model` over the gap or `Panels`);
  - `no_ground_at_the_ends_means_no_deep_gap`: `ground(0, 0) = NaN` → `deep_gaps` is empty and nothing panics;
  - `a_bridge_of_three_metres_is_still_plain_road`: rule 0 unchanged, `Fill`.
- [ ] **Step 2: Run** `cargo test -p naves-core --test bridgekind`. Expected: FAIL.
- [ ] **Step 3: Implement** as given in Interfaces. Update `fit_bridges`:
  - `s.bridge = matches!(kind, Panels | Model | Curve)`;
  - an `Embankment` gets `(Lead::Unbuilt, Lead::Unbuilt)`, like `Fill`.
- [ ] **Step 4: Update the existing tests** that asserted panels for short straight bridges or relied on
  `MODEL_FILL`, in `tests/bridgekind.rs`, `bridge_over_road.rs` and the export tests. Name them in the commit
  message, each with one line on why its kind changed.
- [ ] **Step 5: Run** `cargo test --workspace --locked`. Expected: PASS.
- [ ] **Step 6: Docs.** Rewrite the manual's bridge table for rules 0–4: the curve chain is marked as coming in the
  next change, and the split as coming in Task 6. Add a CHANGELOG line.
- [ ] **Step 7: Commit** `feat!: bridges take a model grown into the banks, else an embankment`.

### Task 5: Curve chains

**Files:**
- Modify: `crates/naves-core/src/bridgekind.rs` (`BridgeKind::Curve`, `chord_stations`, rule 3b in `choose_part`)
- Modify: `crates/naves-core/src/roadplace.rs:1506` (`place_bridge` lays `Curve`)
- Modify: `crates/naves-export/src/build.rs:731` (report JSON)
- Test: `crates/naves-core/tests/bridgekind.rs`, `crates/naves-core/tests/bridge_laying.rs`

**Interfaces:**
- `BridgeKind::Curve { model: String, count: usize }` (Display: `<name> x <count> on a curve`).
- ```rust
  /// Stations along `points` (arclength, from `from_m`) where `count` straight chords of length `chord` start
  /// and end: each next station is the first point further along whose straight distance from the last is
  /// `chord` (found on the polyline segment that crosses that distance). None if the line ends first, a joint
  /// between two chords turns by more than CHAIN_JOINT_MAX_DEG, a point of the line between a chord's ends lies
  /// more than crate::dips::BRIDGE_STRAIGHT_M from it, or the input is not finite. Returns count + 1 stations.
  pub fn chord_stations(points: &[(f64, f64)], from_m: f64, chord: f64, count: usize) -> Option<Vec<f64>>;
  ```
- Rule 3b in `choose_part`, tried when 3a fails and `site.below` is empty:
  - only models not in `UNCHAINED_MODELS`, shortest first;
  - for `count` from 1 to `MAX_CURVE_CHAIN`, try starts that centre the chain's stations on the interval, clamped
    to `[0, length - span]`;
  - the first `chord_stations` result whose last station minus its first covers `[a, b]` wins;
  - result: `Curve { model, count }`, `length` = the arclength the stations span, `grown = (-first, last - length)`
    (both ≤ 0), `on_embankment: true`.
- `place_bridge` for a `Curve` (its stretch spans exactly the chain after Task 6):
  - lay `count` models at the link's stations from `chord_stations(&line.slice(s0, s1), 0.0, model.length,
    count)`;
  - each model's entry port at the pose of its start station, headed along its chord;
  - `kind = PlacedKind::Bridge`, `scale = 1.0`;
  - if `chord_stations` gives `None` at placement (it should not), fall back to the straight `lay_models` and
    report a kink.

- [ ] **Step 1: Write the failing tests:**
  - `bridgekind.rs` `chord_stations_follow_a_gentle_curve`: an arc of radius 150 m, `chord` 21.1, `count` 3 →
    4 stations, each chord 21.1 ± 1e-6, every joint turn ≤ 7.5°;
  - `chord_stations_refuse_a_tight_curve`: radius 40 m → `None`;
  - `a_chain_past_the_end_of_the_line_is_none`: a 30 m line, `chord` 21.1, `count` 2 → `None`;
  - `a_curve_over_a_stream_gets_a_curve_chain`: a 60 m bridge on a 150 m radius (Asf3), crossing (25, 35), room
    (0, 0) → `Curve`, `on_embankment`;
  - `a_curve_over_a_road_gets_panels`: the same with a road in `below` → `Panels`;
  - `bridge_laying.rs` `a_curve_chain_is_laid_chord_by_chord`: the placed models' start and end ports lie on the
    line within 1e-3, and consecutive models share a port.
- [ ] **Step 2: Run both files.** Expected: FAIL.
- [ ] **Step 3: Implement** as given in Interfaces.
- [ ] **Step 4: Run** `cargo test --workspace --locked`. Expected: PASS.
- [ ] **Step 5: Docs.** In the manual, curve chains: up to 4 models, joints ≤ 7.5°, not over a road. Add a
  CHANGELOG line.
- [ ] **Step 6: Commit** `feat: a curved bridge over water gets a chain of straight models`.

### Task 6: Water into the fit, split the embankment bridges, bridge lines into the build

**Files:**
- Modify: `crates/naves-core/src/bridgekind.rs` (`fit_bridges_with_water`, `BridgeFit`, the split)
- Modify: `crates/naves-export/src/generate.rs:620` (call with water), `:415-440` (`place_once_with` gets the lines)
  and its 6 callers
- Modify: `crates/naves-export/src/build.rs` (report: `on_embankment`)
- Test: `crates/naves-core/tests/bridge_over_road.rs` (fit level) and
  `crates/naves-export/tests/bridge_objects.rs` (build level)

**Interfaces:**
- ```rust
  pub struct BridgeWater<'a> {
      pub lines: &'a [crate::features::WaterLine],
      pub in_water: &'a dyn Fn((f64, f64)) -> bool,
  }
  pub fn fit_bridges_with_water(graph: &RoadGraph, choose: &dyn Fn(&BridgeSite) -> Choice,
      ground: &dyn Fn((f64, f64)) -> f64, water: &BridgeWater) -> (RoadGraph, Vec<BridgeFit>);
  ```
  `fit_bridges` stays and calls it with no lines and `|_| false`.
- Crossings per bridge, in metres from its start along `points`:
  - each water line that crosses the polyline gives `station ± (line.width() / 2 + WATER_MARGIN_M)`;
  - the water area gives `[first, last] ± WATER_MARGIN_M` of the samples every `GROUND_STEP_M` where `in_water`;
  - all are clamped to `[0, length]`, empty ones are dropped, and the rest are joined into one interval.
- `BridgeFit` gains:
  - `on_embankment: bool`;
  - `line: Option<BridgeLine>`: for `on_embankment` fits whose end heights are finite, the original points and the
    ground at both ends, with `stretches` = every stretch it ends up as.
- **The split**, after the loop, for every `on_embankment` fit of kind `Model` or `Curve`:
  - cut the stretch at `bridge_offset` and at `bridge_offset + part_length`, at the stretch's own stored direction;
  - the parts are `<id>/before` (road, `bridge = false`, `bridge_kind = Some(Embankment)`), `<id>` (the bridge,
    `bridge_offset = 0`) and `<id>/after` (like before);
  - a part shorter than 1e-6 is dropped;
  - new nodes come from `roadnet::first_free_node`;
  - `g.crossings = crossings_of(&g.stretches)` is computed again.
- generate.rs:
  - `fit_bridges_with_water(&built, &|site| choose(catalog, site), &ground, &BridgeWater { lines:
    &read.bridge_water, in_water })`;
  - `place_once_with(graph, catalog, base, lots, entries, lines: &[BridgeLine])` sets `junctions.bridge_lines`;
  - the build passes the lines collected from `fitted.bridges`, and `place_once` passes `&[]`.
- Report: each `bridges[]` entry gets `"on_embankment": bool`.

- [ ] **Step 1: Write the failing tests:**
  - `bridge_over_road.rs` `a_stream_under_a_long_bridge_splits_it`: a 40 m bridge `"b"` with no straight room, a
    stream crossing at 20 m → the graph has `b/before`, `b`, `b/after`. `b` is a bridge with `Model`, the others
    are `Embankment` and not bridges, and the fit's `line.stretches` = those three;
  - `a_stream_at_the_end_is_clamped`: a stream crossing at 0.2 m from the start → the crossing is
    `[0, 0.2 + 1 + 1]`, not negative;
  - `no_water_means_one_embankment_stretch`: the same bridge with no stream → one stretch `"b"`, `Embankment`;
  - `bridge_objects.rs` `a_replacement_finds_the_bridge_part_of_a_split`: a split bridge with an `objects.toml`
    replacement keyed by its stretch id places the replacement model on `b`;
  - `bridge_objects.rs` `an_embankment_is_held_to_its_bridge_line`: a built synthetic project with a 30 m
    embankment over a 5 m valley → the road's height at the middle is within 0.5 m of the bridge line.
- [ ] **Step 2: Run both files.** Expected: FAIL.
- [ ] **Step 3: Implement** as given in Interfaces.
- [ ] **Step 4: Run** `make check` with the wrapper from AGENTS.md / memory. Expected: all steps green, coverage
  ≥ 85 %.
- [ ] **Step 5: Docs.** In the manual: the split, the embankment held to the line between the bridge's end
  heights, and the new report field. Add a CHANGELOG line.
- [ ] **Step 6: Commit** `feat: bridges over water keep an embankment around their models`.

### Task 7: Check a real build (reviewer, not the implementer)

- [ ] **Step 1:** Rebuild the Berchtesgaden example at 2048 into /var/tmp. Count `report.json` `bridges[].kind.type`
  and compare with 76 panels, 5 fill, 3 models.
- [ ] **Step 2:** Pick one site of each kind (a model grown into its banks, an embankment, a model over a stream, a
  curve chain if any, panels). Run `tools/ingame-check` on them and check that each is drivable from road to bridge
  to road.
- [ ] **Step 3:** Put the counts and the contact sheet in the PR description. Update the memory notes
  `bridges-not-scaled` and `bridges-and-terrain-plan`.
