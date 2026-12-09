<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
SPDX-License-Identifier: AGPL-3.0-or-later
-->

# T Junction Angle Rule Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A junction piece is placed only where the side arms leave at 70 to 110 degrees and the through road bends
by less than 10 degrees; every refused piece is an overlay and a finding; a bridge model pinned to a junction port
is turned onto its own line.

**Architecture:** One measuring function in `roadnet` (`junction_angles`), used by `Placer::plan_junction`; a
refused plan falls into the existing `overlay_at` path and is recorded in `PlacedNetwork::junctions_refused`, which
`validate` turns into `junction_angle_overlaid`. The deck change is two small branches in `place_bridge` /
`place_unit`. No new stage, no new dependency.

**Tech Stack:** Rust 1.99, crates `naves-core`, `naves`, the manual (mdBook). No new crates.

**Spec:** `docs/superpowers/specs/2026-12-08-t-junction-rule-design.md`

## Global Constraints

- Read `AGENTS.md` first and follow the `linux-basics` skill. Test first: every test below is run red before the
  code is written.
- No game data in tests: `synthetic_catalog()` and hand-made `Feature`s only. Tests are deterministic, no sleeps,
  no network, files only under a `TempDir`.
- Library code never panics on input: no `unwrap`, `expect`, indexing; non-finite numbers give `None` or keep
  today's behaviour.
- Same input, same output: lists in the network are sorted (`total_cmp`), no `HashMap` order in output.
- The constants, exactly: `T_ARM_MIN_DEG = 70.0`, `T_ARM_MAX_DEG = 110.0`, `T_THROUGH_BEND_MAX_DEG = 10.0`,
  `T_BEND_REACH_M = 6.25`, `T_ARM_REACH_M = 12.5` (`pub`, in `roadnet.rs`); `BRIDGE_PIVOT_MAX_DEG = 10.0`,
  `BRIDGE_PIN_MAX_M = 3.0` (in `roadplace.rs`). The rule id is `junction_angle_overlaid`.
- A commit that changes behaviour carries its manual text and its `CHANGELOG.md` line (under `## [Unreleased]`).
- Builds: `CARGO_TARGET_DIR` under `/var/tmp`, `CARGO_BUILD_JOBS=12`, and
  `systemd-run --user --scope -p CPUQuota=1200% -p MemoryMax=24G` around cargo. `make check` passes before each
  commit; coverage stays at or above 85 %.
- Never start DayZ or any game. Task 7 is the only one that would, and it starts with a question to the
  maintainer.

## Review Focus

1. A through road that ends less than 6.25 m from the crossing (a chain that starts at the junction's neighbour):
   the bend is measured to the road's end, the piece is neither refused nor kept by accident. Test in task 1
   (`a_short_line_is_measured_to_its_end`).
2. Points that are not numbers, or a stretch of one point: no panic, the piece is planned as today and nothing is
   reported. Test in task 1 (`lines_without_a_direction_give_none`) and task 2
   (`a_crossing_that_cannot_be_measured_keeps_its_piece`).
3. A crossing whose junction is shifted (`JUNCTION_SHIFT_*`, several placement passes): one entry in
   `junctions_refused` per crossing, not one per pass. Test in task 2
   (`a_refused_piece_is_listed_once_whatever_the_shifts`).
4. A side arm that is a loop (the stretch starts and ends at the crossing): two arms of one stretch, both
   measured, no index mix-up. Test in task 2 (`a_loop_at_a_crossing_is_measured_at_both_ends`).
5. A chain of several bridge models, and a model walked against its stored direction, pinned to a port: every
   model of the chain lies on the turned heading and they still abut. Test in task 4
   (`a_chain_of_models_turns_as_one`).

---

### Task 1: `junction_angles`

**Files:**
- Modify: `crates/naves-core/src/roadnet.rs` (constants and the function, next to `through_pairs`)
- Test: `crates/naves-core/tests/roadnet.rs`

**Interfaces:**
- Produces: the five `T_*` constants;
  `pub struct JunctionAngles { pub bend_deg: f64, pub arm_deg: Vec<f64> }` (`Debug, Clone, PartialEq`);
  `pub fn junction_angles(before: &[(f64, f64)], after: &[(f64, f64)], arms: &[&[(f64, f64)]]) -> Option<JunctionAngles>`;
  `impl JunctionAngles { pub fn fits(&self) -> bool }`.
  Every line runs from the crossing outwards (first point: the crossing).

- [ ] **Step 1: Write the failing tests**

```rust
/// A line from (0, 0) at `deg` from the +x axis, `len` m long.
fn ray(deg: f64, len: f64) -> Vec<(f64, f64)> {
    let (s, c) = deg.to_radians().sin_cos();
    vec![(0.0, 0.0), (len * c, len * s)]
}

fn angles(before: f64, after: f64, arms: &[f64]) -> JunctionAngles {
    let lines: Vec<Vec<(f64, f64)>> = arms.iter().map(|a| ray(*a, 100.0)).collect();
    let refs: Vec<&[(f64, f64)]> = lines.iter().map(Vec::as_slice).collect();
    junction_angles(&ray(before, 100.0), &ray(after, 100.0), &refs).unwrap()
}

#[test]
fn a_square_t_reads_zero_and_ninety() {
    let a = angles(180.0, 0.0, &[90.0]);
    assert!(a.bend_deg.abs() < 1e-9 && (a.arm_deg[0] - 90.0).abs() < 1e-9, "{a:?}");
    assert!(a.fits());
}

#[test]
fn the_window_is_seventy_to_a_hundred_and_ten_inclusive() {
    for (arm, fits) in [(70.0, true), (110.0, true), (69.5, false), (110.5, false), (270.0, true), (30.0, false)] {
        assert_eq!(angles(180.0, 0.0, &[arm]).fits(), fits, "{arm}");
    }
    // an X: both arms have to fit
    assert!(angles(180.0, 0.0, &[72.0, 252.0]).fits());
    assert!(!angles(180.0, 0.0, &[72.0, 225.0]).fits());
}

#[test]
fn a_bend_of_ten_degrees_does_not_fit() {
    assert!((angles(180.0, 9.0, &[94.5]).bend_deg - 9.0).abs() < 1e-9);
    assert!(angles(180.0, 9.0, &[94.5]).fits());
    assert!(!angles(180.0, 10.0, &[95.0]).fits());
    assert!(!angles(180.0, -25.0, &[77.5]).fits());
}

#[test]
fn the_arm_is_measured_against_the_axis_of_the_piece() {
    // through road kinked by 8 degrees: the axis is 4 degrees, an arm at 94 leaves square to it
    assert!((angles(180.0, 8.0, &[94.0]).arm_deg[0] - 90.0).abs() < 1e-6);
}

#[test]
fn a_kink_at_the_node_does_not_decide_the_arm() {
    // 2 m at 40 degrees, then square: the point 12.5 m out is what counts
    let arm = vec![(0.0, 0.0), (1.53, 1.29), (1.53, 60.0)];
    let a = junction_angles(&ray(180.0, 50.0), &ray(0.0, 50.0), &[&arm]).unwrap();
    assert!((70.0..=110.0).contains(&a.arm_deg[0]), "{a:?}");
}

#[test]
fn a_curve_of_forty_metres_reads_about_nine_degrees() {
    // points every degree on a circle of radius 40 through the origin, tangent to the x axis
    let arc = |sign: f64| -> Vec<(f64, f64)> {
        (0..=30).map(|i| {
            let t = f64::from(i).to_radians();
            (sign * 40.0 * t.sin(), 40.0 * (1.0 - t.cos()))
        }).collect()
    };
    let a = junction_angles(&arc(-1.0), &arc(1.0), &[&ray(270.0, 50.0)]).unwrap();
    assert!((a.bend_deg - 8.95).abs() < 0.3, "{a:?}");
}

#[test]
fn a_short_line_is_measured_to_its_end() {
    let a = junction_angles(&ray(180.0, 3.0), &ray(10.0, 100.0), &[&ray(90.0, 4.0)]).unwrap();
    assert!((a.bend_deg - 10.0).abs() < 1e-9 && a.arm_deg[0].is_finite(), "{a:?}");
}

#[test]
fn lines_without_a_direction_give_none() {
    let dot = vec![(0.0, 0.0)];
    let twice = vec![(0.0, 0.0), (0.0, 0.0)];
    let nan = vec![(0.0, 0.0), (f64::NAN, 1.0)];
    for bad in [&dot, &twice, &nan, &Vec::new()] {
        assert!(junction_angles(bad, &ray(0.0, 50.0), &[&ray(90.0, 50.0)]).is_none());
        assert!(junction_angles(&ray(180.0, 50.0), &ray(0.0, 50.0), &[bad]).is_none());
    }
}
```

- [ ] **Step 2: Run them, expect a compile error** (`junction_angles` not found):
  `cargo test -p naves-core --test roadnet junction -- --nocapture`

- [ ] **Step 3: Implement** the constants, the struct and the function in `roadnet.rs`, with rustdoc on each.
  `B` and `A` are the points `T_BEND_REACH_M` along `before` and `after` (the end of a shorter line), the bend is
  the turn between `B → crossing` and `crossing → A`, the axis the heading of `B → A`, each arm the unsigned angle
  (0 to 180) between the axis and the line from the crossing to the point `T_ARM_REACH_M` along the arm. Walk the
  polylines with `get` and `windows`, skip segments shorter than 1e-9, return `None` when a line has no finite
  point other than its first. `fits()` is `bend_deg < T_THROUGH_BEND_MAX_DEG` and all arms in
  `T_ARM_MIN_DEG..=T_ARM_MAX_DEG`.

- [ ] **Step 4: Run the tests, expect PASS.**

- [ ] **Step 5: Commit** — `feat: the angles a junction piece has to fit (roadnet::junction_angles)`. No changelog
  line: nothing uses it yet.

### Task 2: no piece where it does not fit

**Files:**
- Modify: `crates/naves-core/src/roadplace.rs` (`PlacedNetwork`, `Placer::analyse`, `Placer::plan_junction`)
- Modify: `docs/manual/src/getting-started.md` (the paragraph "Where the game has no junction piece ..."),
  `CHANGELOG.md`
- Test: `crates/naves-core/tests/roadplace.rs`

**Interfaces:**
- Consumes: `roadnet::{junction_angles, JunctionAngles}` (task 1).
- Produces: `pub struct JunctionRefused { pub at: (f64, f64), pub model: String, pub through: String, pub sides: Vec<String>, pub angles: JunctionAngles }`
  (`Debug, Clone, PartialEq`) and `PlacedNetwork::junctions_refused: Vec<JunctionRefused>`, sorted by `at` like
  `overlays`. `model` is the file name (`model_name`), `through` the id of the stretch before the crossing, `sides`
  the ids of the arms in the order of `angles.arm_deg`.

- [ ] **Step 1: Write the failing tests**

```rust
/// A through road along y = 500 that turns by `kink` degrees at (500, 500), and a side road that leaves there
/// at `arm` degrees from the +x axis.
fn angled_t(arm: f64, kink: f64) -> Vec<Feature> {
    let end = |deg: f64, len: f64| {
        (500.0 + len * deg.to_radians().cos(), 500.0 + len * deg.to_radians().sin())
    };
    vec![
        feature(1, Family::Asf3, &[1, 2, 3], &[(100.0, 500.0), (500.0, 500.0), end(kink, 400.0)]),
        feature(2, Family::Asf3, &[2, 4], &[(500.0, 500.0), end(arm, 400.0)]),
    ]
}

#[test]
fn an_arm_inside_the_window_keeps_its_piece() {
    for arm in [90.0, 72.0, 108.0] {
        let net = place(&angled_t(arm, 0.0));
        assert_eq!(of_kind(&net, PlacedKind::Junction).len(), 1, "{arm}");
        assert!(net.junctions_refused.is_empty(), "{arm}");
    }
}

#[test]
fn an_arm_at_forty_five_degrees_is_overlaid_and_reported() {
    let net = place(&angled_t(45.0, 0.0));
    assert!(of_kind(&net, PlacedKind::Junction).is_empty());
    assert_eq!(net.overlays.len(), 1);
    assert!(net.joins_without_junction.is_empty());
    let [r] = net.junctions_refused.as_slice() else { panic!("{:?}", net.junctions_refused) };
    assert!(dist(r.at, (500.0, 500.0)) < 1e-6);
    assert_eq!(r.model, "kr_t_asf3_asf3.p3d");
    assert!(r.through.starts_with("1:") && r.sides.len() == 1 && r.sides[0].starts_with("2:"));
    assert!((r.angles.arm_deg[0] - 45.0).abs() < 0.5 && r.angles.bend_deg < 0.5, "{r:?}");
    // the side road ends under the through road's edge, without an end cap there, as at any overlay
    assert!(of_kind(&net, PlacedKind::EndCap).iter().all(|c| dist(centre(c), (500.0, 500.0)) > 50.0));
}

#[test]
fn a_square_arm_in_a_bend_is_overlaid_and_reported() {
    let net = place(&angled_t(100.0, 20.0));
    assert!(of_kind(&net, PlacedKind::Junction).is_empty());
    let r = &net.junctions_refused[0];
    assert!((r.angles.bend_deg - 20.0).abs() < 0.5 && (r.angles.arm_deg[0] - 90.0).abs() < 0.5, "{r:?}");
}

#[test]
fn an_x_with_one_arm_outside_the_window_gets_no_piece() {
    let mut features = angled_t(90.0, 0.0);
    let far = |deg: f64| (500.0 + 400.0 * deg.to_radians().cos(), 500.0 + 400.0 * deg.to_radians().sin());
    features.push(feature(3, Family::Asf3, &[2, 5], &[(500.0, 500.0), far(315.0)]));
    let net = place(&features);
    assert!(of_kind(&net, PlacedKind::Junction).is_empty());
    assert_eq!(net.junctions_refused.len(), 1);
    assert_eq!(net.junctions_refused[0].angles.arm_deg.len(), 2);
    // square, it is an X as before
    *features.last_mut().unwrap() = feature(3, Family::Asf3, &[2, 5], &[(500.0, 500.0), far(270.0)]);
    let net = place(&features);
    assert_eq!(of_kind(&net, PlacedKind::Junction).len(), 1);
    assert!(net.junctions_refused.is_empty());
}

#[test]
fn a_higher_road_crossing_at_an_angle_interrupts_the_lower_one() {
    // an Asf3 chain along y = 500 crossed at 45 degrees by a City road (kr_x_asf3_city does not exist, so use
    // the pair the synthetic catalog has an X for and keep the angle): the chain ends under the street on both
    // sides, as `a_crossing_without_piece_interrupts_the_lower_road` asserts for a pair without a piece
}

#[test]
fn a_pair_without_a_piece_is_not_a_refused_piece() {
    let net = place(&t_network_of(Family::Grav, Family::Mud));
    assert!(net.junctions_refused.is_empty() && net.overlays.len() == 1);
}

#[test]
fn a_crossing_that_cannot_be_measured_keeps_its_piece() {
    // the side road has two points less than 1e-9 apart after its node and nothing else
}

#[test]
fn a_refused_piece_is_listed_once_whatever_the_shifts() {
    // `offset_ladder` (a network whose junctions are shifted) with one more side road at 45 degrees:
    // exactly one entry for that crossing, and `place` twice gives equal `junctions_refused`
}

#[test]
fn a_loop_at_a_crossing_is_measured_at_both_ends() {
    // a side way 2 -> a -> b -> 2 that leaves at 90 and comes back at 270 degrees: an X is planned or refused,
    // `angles.arm_deg.len() == 2`, no panic
}
```

The four tests given as a comment are written out by the implementer with the fixtures named in them; each
asserts what its comment says. For the crossing test, take the two surfaces from
`an_x_crossing_uses_the_swapped_piece_when_only_that_exists` and turn the crossing road to 45 degrees.

- [ ] **Step 2: Run them, expect a compile error** (`junctions_refused`), then, with the field added and empty,
  FAIL on the 45 degree tests (a junction is placed):
  `cargo test -p naves-core --test roadplace -- angle arm refused crossing`

- [ ] **Step 3: Implement.**
  `plan_junction` gets two more arguments, the chain's `&Polyline` and `s_cross`, and returns
  `Result<Plan<'a>, Option<JunctionRefused>>` (`Err(None)`: no piece for the pair, as today;
  `Err(Some(..))`: a piece exists and does not fit). After the piece is chosen it measures:
  `before` = `line.slice(s_cross - T_BEND_REACH_M, s_cross)` reversed, `after` =
  `line.slice(s_cross, s_cross + T_BEND_REACH_M)`, each arm its stretch's points from the node. `None` from
  `junction_angles` keeps the plan. In `analyse` an `Err(Some(r))` is pushed to `self.out.junctions_refused` and
  then takes the same `overlay_at(c, i, at, &sides, true)` as `Err(None)`. Sort `junctions_refused` by `at` where
  `overlays` is sorted. On a ring's closing crossing `s_cross + T_BEND_REACH_M` is past the line: no plan is made
  there today (`closed`), leave that.

- [ ] **Step 4: Run the whole placement suite**, not only the new tests:
  `cargo test -p naves-core -p naves-export`. A fixture of another test whose side road leaves outside 70 to 110
  degrees or whose through road bends at the crossing now gets an overlay. For each such failure decide which it
  is: a test about something else (junction shifts, heights, slots) gets its fixture made square and keeps its
  assertions; a test that asserted a piece at an angle is the old behaviour and is rewritten to assert the
  overlay. List every changed fixture in the commit message.

- [ ] **Step 5: Manual and changelog.** In `getting-started.md`, before "Where the game has no junction piece for
  a pair of road types", say: a junction piece is used where the side road leaves at 70 to 110 degrees and the
  road it joins turns by less than 10 degrees within the piece (6.25 m either side of the crossing); anywhere else
  the roads are overlaid as described below and the build reports `junction_angle_overlaid`. `CHANGELOG.md`,
  `### Changed`: one line with the two limits and the finding's name.

- [ ] **Step 6: Commit** — `feat: a junction piece only where the roads meet square`.

### Task 3: the finding `junction_angle_overlaid`

**Files:**
- Modify: `crates/naves-core/src/validate.rs` (`Rule`, `Rule::ALL` (49), `Rule::id`, `check_roads`)
- Modify: `crates/naves/src/mcp/mod.rs` (the description of `validation_list`, after `join_without_junction`)
- Modify: `docs/manual/src/mcp.md`, `docs/manual/src/troubleshooting.md`, `CHANGELOG.md`
- Test: `crates/naves-core/tests/validate.rs`, `crates/naves/tests/mcp.rs` (it already checks every rule of
  `Rule::ALL` against the description and the manual)

**Interfaces:**
- Consumes: `PlacedNetwork::junctions_refused` (task 2).
- Produces: `Rule::JunctionAngleOverlaid`, id `junction_angle_overlaid`, after `Rule::JoinWithoutJunction` in
  `Rule::ALL`.

- [ ] **Step 1: Write the failing tests** in `tests/validate.rs`: add `Rule::JunctionAngleOverlaid` to the list of
  `the rule list` test (the one that ends in `assert_eq!(rules, Rule::ALL)`), and

```rust
#[test]
fn a_refused_junction_piece_is_reported_with_both_angles() {
    let mut net = PlacedNetwork::default();
    net.junctions_refused.push(JunctionRefused {
        at: (500.0, 400.0),
        model: "kr_t_city_city.p3d".to_string(),
        through: "1:1-2".to_string(),
        sides: vec!["2:2-4".to_string()],
        angles: JunctionAngles { bend_deg: 3.14, arm_deg: vec![47.04] },
    });
    net.junctions_refused.push(JunctionRefused {
        at: (600.0, 400.0),
        model: "kr_x_city_city.p3d".to_string(),
        through: "1:2-3".to_string(),
        sides: vec!["5:3-6".to_string(), "5:3-7".to_string()],
        angles: JunctionAngles { bend_deg: 10.1, arm_deg: vec![20.8, 55.6] },
    });
    let found: Vec<Violation> = /* the violations of `net`, as the neighbouring tests get them */;
    let ours: Vec<&Violation> = found.iter().filter(|v| v.rule == Rule::JunctionAngleOverlaid).collect();
    assert_eq!(ours.len(), 2);
    assert_eq!(ours[0].at, (500.0, 400.0));
    assert_eq!(
        ours[0].message,
        "No junction piece (kr_t_city_city.p3d) where 2:2-4 meets 1:1-2: it leaves at 47.0 degrees (a piece fits 70 to 110) and the through road bends by 3.1 degrees (a piece fits less than 10). The roads are overlaid."
    );
    assert_eq!(
        ours[1].message,
        "No junction piece (kr_x_city_city.p3d) where 5:3-6 and 5:3-7 cross 1:2-3: they leave at 20.8 and 55.6 degrees (a piece fits 70 to 110) and the through road bends by 10.1 degrees (a piece fits less than 10). The roads are overlaid."
    );
}
```

- [ ] **Step 2: Run, expect a compile error** (`Rule::JunctionAngleOverlaid`):
  `cargo test -p naves-core --test validate junction`

- [ ] **Step 3: Implement** the rule, its id, its place in `ALL`, and
  `fn refused_violations(refused: &[JunctionRefused]) -> Vec<Violation>` called from `check_roads` beside the
  `joins_without_junction` block. The limits in the message come from the constants (`{T_ARM_MIN_DEG:.0}`), not
  from literals.

- [ ] **Step 4: Run** `cargo test -p naves-core --test validate` (PASS) and `cargo test -p naves --test mcp`
  (FAIL: the rule is missing from the description and the manual).

- [ ] **Step 5: Description and manual.** Add `junction_angle_overlaid` after `join_without_junction` in the
  `validation_list` description and in the list of `mcp.md`. In `troubleshooting.md` add an entry of its own
  after the "Other road findings" block:

  > **`junction_angle_overlaid` (information)**
  > The game's junction pieces are all square: a straight road 12.5 m long with one or two side roads at right
  > angles. Where a side road leaves at less than 70 or more than 110 degrees, or the road it joins turns by 10
  > degrees or more within the piece, no piece is placed. The road of the better surface (of two alike, the
  > longer one) runs on and the other ends under its edge, as where the game has no piece for the two surfaces.
  > The message names the piece, the roads and both angles. Nothing to do; if the crossing should have a piece,
  > change the data (OpenStreetMap) so that the side road arrives square and the main road is straight for 6 m
  > either side.

  `CHANGELOG.md`, `### Added`: the finding, one line.

- [ ] **Step 6: Run** `cargo test -p naves --test mcp` and `make docs`, expect PASS.

- [ ] **Step 7: Commit** — `feat: junction_angle_overlaid, a finding for every junction piece that does not fit`.

### Task 4: a deck pinned at its entry is turned onto its line (B1)

**Files:**
- Modify: `crates/naves-core/src/roadplace.rs` (`place_bridge`, the constants)
- Modify: `docs/manual/src/getting-started.md` (the bridge paragraph that mentions `road_kink`, near "meets its
  bridge"), `CHANGELOG.md`
- Test: `crates/naves-core/tests/roadplace.rs`

**Interfaces:**
- Produces: `pub const BRIDGE_PIVOT_MAX_DEG: f64 = 10.0;` and `const BRIDGE_PIN_MAX_M: f64 = 3.0;`.

- [ ] **Step 1: Write the failing tests.** The fixture, with `l` the length of
  `longest_bridge(&catalog(), Family::Asf3)` (read it from the catalog, do not write the number down):

```rust
/// A street along y = 500, a side road that leaves (500, 500) at `deg` from the +x axis: a stub 7.2 m long
/// (6.25 m to the junction's side port and 0.95 m, so that no approach fits), a bridge `count * l` m long on
/// the same heading, then 300 m of road. `from_port` lists the ways from the junction outwards, else from the
/// far end inwards (the chain then runs the other way). Returns the features, the bridge's node nearer the
/// street and its far node. For `deg` other than 90 it asserts that the side port of `kr_t_asf3_asf3`, placed
/// square at (500, 500), is 1.0 to 3.0 m from the nearer node: the case this is about.
fn pinned_deck(deg: f64, count: f64, from_port: bool) -> (Vec<Feature>, (f64, f64), (f64, f64));

/// The bridge models of the network, nearest to the street first, with the heading of each turned so that
/// it points away from the street.
fn deck_away(net: &PlacedNetwork) -> Vec<(Pose, Pose)>;

#[test]
fn a_deck_behind_a_port_lies_on_its_line() {
    let (features, near, far) = pinned_deck(98.0, 1.0, true);
    let net = place(&features);
    let [(start, end)] = deck_away(&net).as_slice() else { panic!() };
    assert_eq!(of_kind(&net, PlacedKind::Junction).len(), 1);
    assert!(dist((start.x, start.y), near) < 1.5, "{start:?}");
    assert!(dist((end.x, end.y), far) < 1.5, "{end:?}");   // 3.5 m and more before the change
}

#[test]
fn a_deck_is_turned_by_ten_degrees_at_most() {
    let (features, _, _) = pinned_deck(105.0, 1.0, true);
    let net = place(&features);
    let (start, _) = deck_away(&net)[0];
    // the port points at 90 degrees (heading 0); the line needs more than 15
    let turned = start.heading.to_degrees().abs();
    assert!((turned - BRIDGE_PIVOT_MAX_DEG).abs() < 1e-6, "{turned}");
    assert!(net.kinks.iter().any(|k| (k.heading_error_deg - 10.0).abs() < 1e-6), "{:?}", net.kinks);
}

#[test]
fn a_chain_of_models_turns_as_one() {
    let (features, _, far) = pinned_deck(98.0, 3.0, true);
    let net = place(&features);
    let decks = deck_away(&net);
    assert_eq!(decks.len(), 3);
    for pair in decks.windows(2) {
        assert!(dist((pair[0].1.x, pair[0].1.y), (pair[1].0.x, pair[1].0.y)) < 1e-6);
        assert!((pair[0].0.heading - pair[1].0.heading).abs() < 1e-9);
    }
    assert!(dist((decks[2].1.x, decks[2].1.y), far) < 1.5);
}

#[test]
fn a_square_deck_behind_a_port_is_not_turned() {
    let (features, _, far) = pinned_deck(90.0, 1.0, true);
    let net = place(&features);
    let (start, end) = deck_away(&net)[0];
    assert!(start.heading.abs() < 1e-6 && dist((end.x, end.y), far) < 1.0);
    assert!(net.kinks.is_empty());
}
```

- [ ] **Step 2: Run them**: `cargo test -p naves-core --test roadplace deck`. Expected: the first and third FAIL
  on the far end (the deck is laid on the port's heading), the second FAILs on the turn (0, not 10); the fourth
  passes already.

- [ ] **Step 3: Implement** in `place_bridge`, as a third branch after the two that exist
  (`s0 - *s_cur > 1.0`: approach; pose within 1.0 m of `p0`: the chord's heading). Where there is no room for an
  approach and the pose is at least 1.0 m and at most `BRIDGE_PIN_MAX_M` from `p0`:

```rust
let end = (p0.x + count * length * heading.sin(), p0.y + count * length * heading.cos());
let aim = (end.0 - pose.x).atan2(end.1 - pose.y);
let limit = BRIDGE_PIVOT_MAX_DEG.to_radians();
let turn = wrap(aim - pose.heading).clamp(-limit, limit);
let turned = Pose { heading: wrap(pose.heading + turn), ..*pose };
self.report_kink(&id, turned, *pose);
*pose = turned;
```

  A turn that is not finite leaves the pose as it is. Nothing else changes: `lay_models` lays every model from
  the pose.

- [ ] **Step 4: Run** `cargo test -p naves-core -p naves-export`, expect PASS; look at every bridge test that
  changed its numbers and say why in the commit message.

- [ ] **Step 5: Manual and changelog.** `getting-started.md`, where the bridge text speaks of `road_kink`: a
  bridge model that starts right behind a junction (no room for a road between the junction's port and the
  bridge) is turned about the port towards its own line, by 10 degrees at most; what is left of the turn is a
  `road_kink` at the port. `CHANGELOG.md`, `### Fixed`: one line, naming the symptom (a bridge next to a junction
  pointed along the junction's side port and missed the road behind it by metres).

- [ ] **Step 6: Commit** — `fix: a bridge model behind a junction port lies on its own line`.

### Task 5: a deck pinned at its exit is turned onto the port (B2)

**Files:**
- Modify: `crates/naves-core/src/roadplace.rs` (`place_unit`, `place_bridge`)
- Modify: `CHANGELOG.md` (extend the line of task 4)
- Test: `crates/naves-core/tests/roadplace.rs`

**Interfaces:**
- Consumes: `pinned_deck`, `deck_away`, `BRIDGE_PIVOT_MAX_DEG` (task 4).
- Produces: `place_bridge` takes one more argument, `exit_port: Option<Pose>`: the port the run ends at, given by
  `place_unit` only when `fixed_end` is set, the bridge is the last forced element of the run, and
  `line.total() - (s0 + count * length) <= JUNCTION_SPACING_M / 2.0 + 1.0` (`place_unit` cannot know `count`
  before the call: pass `fixed_end` and the run's end, and let `place_bridge` decide with its own `s0`, `count`
  and `length`).

- [ ] **Step 1: Write the failing tests**

```rust
#[test]
fn a_deck_that_ends_at_a_port_points_at_it() {
    let (features, _, far) = pinned_deck(98.0, 1.0, false);
    let net = place(&features);
    // which way the chain runs is the fixture's business: make sure this is the other case
    let side = net.chains.iter().find(|c| c.iter().any(|i| net.roads[*i].kind == PlacedKind::Bridge)).unwrap();
    assert!(dist((net.roads[side[0]].start.x, net.roads[side[0]].start.y), (500.0, 500.0)) > 100.0);
    let (start, end) = deck_away(&net)[0];
    assert!(dist((end.x, end.y), far) < 0.5, "{end:?}");       // the approach closes on the deck's line
    let port = /* the side port of the placed junction, with `world_port` */;
    // the port lies on the deck's axis: its distance from the line through `start` and `end`
    let (ux, uy) = ((end.x - start.x) / dist((start.x, start.y), (end.x, end.y)), (end.y - start.y) / dist((start.x, start.y), (end.x, end.y)));
    let beside = ((port.0 - start.x) * uy - (port.1 - start.y) * ux).abs();
    assert!(beside < 0.05, "{beside}");                        // about 1 m before the change
}

#[test]
fn both_directions_put_the_deck_in_the_same_place() {
    let a = deck_away(&place(&pinned_deck(98.0, 1.0, true).0))[0];
    let b = deck_away(&place(&pinned_deck(98.0, 1.0, false).0))[0];
    assert!(dist((a.0.x, a.0.y), (b.0.x, b.0.y)) < 1.5 && dist((a.1.x, a.1.y), (b.1.x, b.1.y)) < 1.5);
}
```

- [ ] **Step 2: Run**: `cargo test -p naves-core --test roadplace port`. Expected: FAIL on the port's distance
  from the deck's axis. If the chain of the fixture does not run from the far end (the first assertion), fix the fixture's way
  order, not the test.

- [ ] **Step 3: Implement.** In `place_bridge`, before the approach is fitted: with `exit_port` set and the room
  behind the deck short (the condition above), the deck's `heading` becomes the heading from `p0` to the port's
  position, limited to `BRIDGE_PIVOT_MAX_DEG` either side of the chord's heading; `p0.heading` and the heading
  given to `fit_approach` follow. A deck without an approach (pinned at both ends, the branch of task 4) keeps
  task 4's heading.

- [ ] **Step 4: Run** `cargo test -p naves-core -p naves-export`, expect PASS.

- [ ] **Step 5: Commit** — `fix: a bridge model that ends at a junction port points at it`.

### Task 6: measure on the Berchtesgaden example

Needs the example's data and the DayZ tools on disk (read only), not the game. No code in the repo changes
except the research note.

**Files:**
- Modify: `docs/research/2026-11-10-road-alignment.md` (a new last section, "The T rule, 2026-12")

- [ ] **Step 1:** Build `main` and the branch (`cargo build --release -p naves`, each into its own
  `CARGO_TARGET_DIR` under `/var/tmp`) and run `naves build` on a **copy** of the project
  (`cp -a --reflink=auto /var/tmp/naves-bc-game/branch /var/tmp/naves-tj-measure/{before,after}`; the project in
  `/var/tmp/naves-bc-game` belongs to another task and is not written to), under the caps of *Global
  Constraints*.
- [ ] **Step 2:** From the two `build/report.json`: the count of every rule, before and after, and for the
  placed objects the junction pieces and the bridges. Expected from the design: about 400
  `junction_angle_overlaid`, junction pieces from about 560 to about 170, `road_gap` lower than 345. Check that
  `junction_angle_overlaid` plus placed junction pieces is within a few of the pieces placed before.
- [ ] **Step 3:** Site 5 (bridge `39674984:475604412-475604413`): the `road_gap` at (6815, 7697) before (5.6 m)
  and after, the deck's heading and where its ends lie. Then the same for bridge 174770474 at (3079, 5927).
- [ ] **Step 4:** Write the section: the table of counts, the two bridges, and every count that got worse with
  the reason. A count that got worse without a reason that can be named stops the plan here: report to the
  maintainer.
- [ ] **Step 5: Commit** — `docs: the T rule on the Berchtesgaden example`.

### Task 7: in the game — ask the maintainer before starting the game

- [ ] **Step 1: Ask.** Do not start the game, a server or `tools/ingame-check/run.sh` before the maintainer says
  so in this session. Say what will run (one headless client, one local server, about ten minutes per run, two
  runs) and wait.
- [ ] **Step 2:** Make one `sites.json` with the `road-sites` example from the *before* build of task 6 and add,
  by hand, the ten rows of the design's table of sites (category `t-rule`) and site 5 (category `pinned-deck`,
  (6832, 7682), with the overhead shot) and bridge 174770474 at (3079, 5927). Positions are map metres.
- [ ] **Step 3:** `tools/ingame-check/run.sh` on the *before* build and on the *after* build with that one
  `sites.json`, following the tool's README and the memory notes it names (one game at a time, the client only
  in its own headless sway, hard memory limits, the symlinks removed at the end, the player's settings never
  changed).
- [ ] **Step 4:** Put the pairs of shots side by side for the maintainer with one line per site: what the
  crossing was, what it is, whether a car gets through. The maintainer decides whether the limits stay
  (open questions 1 and 4 of the design).
