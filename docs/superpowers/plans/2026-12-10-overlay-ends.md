<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>

SPDX-License-Identifier: AGPL-3.0-or-later
-->

# Overlay Ends Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Where two roads meet without a junction piece, the road that ends lies with its whole end under the other road, at least 1 m inside its edge, so that no cut end or notch shows; where that is geometrically impossible the build says so.

**Architecture:** A new pure module `naves_core::overlay_end` measures how far the square end of a road reaches out of the band of the road it ends under, given the two widths and the other road's centre line (straight or bent). `roadplace` records that centre line for every end it puts under another road, picks the start depth and the arriving end's cut by that measure instead of the old "between 0.1 m and the half width, along the line" window, and reports ends that still show as the new finding `overlay_end_shows`.

**Tech Stack:** Rust 1.99, edition 2024, `naves-core` only (plus manual, changelog, research note). No new dependency: point-to-segment distance is `lot::segment_distance`, polyline slicing is `roadnet::slice_points` / `roadnet::polyline_length` (all `pub(crate)` already).

**Spec:** No separate design doc. The rule is the overlay rule of `docs/research/2026-11-10-road-alignment.md` §9.2 (maintainer decision 2026-11-14, "the lower road ends just under the higher road's edge"), tightened by the maintainer's in-game comments of 2026-12-09 on the road-simplification check (sites 66 and 68: "junctions need overlapping pieces"; the side road's end must reach far enough into the other road that no cut end or notch shows). The decisions this plan makes are in **The rule** below; Task 4 writes them into the research note.

## The rule

- Every end without an end cap that lies under another road at an overlay (`roadplace::Roadplace::end_under`: the lower road that ends or is interrupted, and the higher road that ends on a lower one) is a **square cut** across its own heading. Its two corners lie `lower_half` either side of the end point, perpendicular to the end's heading.
- The end is **covered** when both corners lie within `limit = max(top_half − END_REACH_M, top_half / 2)` of the other road's centre line (distance to the polyline, so a bending road counts as it bends). `END_REACH_M = 1.0`: the edges of the road models slope down to the ground; an end at the nominal edge shows its cut face (site 68).
- The old rule "never past the centre line" goes: an end that reaches past the centre line stays hidden as long as its corners are covered (needed for roads that meet at a flat angle, site 66).
- **Exposure** = the larger of the two corners' distance beyond `limit`, 0 when covered.
- The depth (distance of the end from the crossing, along the end's own line) is tried in this order: the old default `max(top_half − 2.0, top_half / 2)` first (nothing changes where it was fine), then from `top_half − END_REACH_M` down to `MIN_UNDER_M = 0.1` in steps of `DEPTH_STEP_M = 0.25`. The first covered depth wins; if none is covered, the depth with the smallest exposure wins (ties: the earlier one).
- A start is placed exactly at its depth (pose on the line). An arriving end is fitted per depth, and the exposure is measured on the fitted end pose (the fit cannot be steered to a metre).
- An end whose best exposure is over `SHOWS_TOLERATED_M = 0.1` is reported: finding `overlay_end_shows`, a warning like `road_kink`, with the stretch, the exposure and the meeting angle. Typical case: two roads of nearly the same width meeting at a flat angle (two dirt tracks at 20°: `2.5 · cos 20° = 2.35 m` of corner spread against a limit of 1.5 m).
- The top road's centre line for an end is taken from the arms of the top road at the node, each cut to `TOP_REACH_M = 20.0` m from the node: of two or more arms the pair that continue each other best (leaving headings closest to opposite), joined through the node; of one arm, that arm alone.

## Global Constraints

- Toolchain Rust **1.99**, edition 2024; `cargo` with `--locked`; `make check` green before every commit.
- Library code: no `unwrap`/`expect`/`panic!`/unchecked indexing; no truncating `as` casts; no `==` on floats; sort with `total_cmp`.
- Same input, same output: no `HashMap` iteration in output; new `Vec`s in `PlacedNetwork` sorted by position like `overlays`.
- Builds and tests: `nice -n 19 ionice -c3`, `CARGO_BUILD_JOBS=12`, inside `systemd-run --user --scope -p CPUQuota=1200% -p MemoryMax=24G`. Temp dirs under `/tmp` or `/var/tmp`; large data under `/var/tmp`.
- Coverage stays at or above 85 % (`make coverage-check`).
- Every behaviour change updates `docs/manual/` and `CHANGELOG.md` (`## [Unreleased]`) in the same commit. Conventional commit prefixes.
- Public items get rustdoc; `make doc` warns as errors.
- The game check (Task 5) starts only after the maintainer says go.

## Review Focus

1. **Flat meeting angles where no depth covers the end** (two dirt tracks at 20°): the build must not fail or drop the road; it keeps the least exposed depth and reports `overlay_end_shows`. Pinned in Task 3 (`a_track_meeting_a_track_at_twenty_degrees_reports_its_end`).
2. **A top road that bends at the crossing** (seams of §11.5): the exposure is measured against the bent centre line, not a tangent. Pinned in Task 1 (`the_band_of_a_bent_road_follows_the_bend`) and Task 2 (`a_track_ends_covered_under_a_bending_street`).
3. **The higher road ending on a lower one** that runs on: its end obeys the same rule (it lies on top, its cut must not overhang into the verge). Pinned in Task 2 (`a_higher_road_ending_on_a_lower_one_ends_wholly_on_it`).
4. **Heights under the top road:** an end that now reaches further in must stay below the top road's surface everywhere under it, not only at the end. Pinned in Task 2 (`a_deeper_end_stays_below_the_top_road`).
5. **Wall time:** the arriving end now tries up to ~20 depths instead of 6; the `road-analysis` run at 2048 must not get slower by more than 10 %. Checked in Task 4 (measured, written into the research note).

---

### Task 1: `overlay_end` — exposure of a square end under a road

**Files:**
- Create: `crates/naves-core/src/overlay_end.rs`
- Modify: `crates/naves-core/src/lib.rs` (add `pub mod overlay_end;` in alphabetical order)
- Test: `crates/naves-core/tests/overlay_end.rs`

**Interfaces:**
- Consumes: `roadfit::Pose` (`x` east, `y` north, `heading` radians clockwise from north; direction `(sin h, cos h)`, right-hand normal `(cos h, −sin h)`); `lot::segment_distance(p, a, b) -> f64` (`pub(crate)`).
- Produces:
  - `pub const END_REACH_M: f64 = 1.0;`
  - `pub const SIDE_OVERLAP_M: f64 = 2.0;` and `pub const MIN_UNDER_M: f64 = 0.1;` (moved here from `roadplace.rs`, which then imports them)
  - `pub const DEPTH_STEP_M: f64 = 0.25;`
  - `pub const SHOWS_TOLERATED_M: f64 = 0.1;`
  - `pub struct EndUnder { pub top: Vec<(f64, f64)>, pub top_half: f64 }` (`Debug, Clone, PartialEq`)
  - `pub fn exposure(end: Pose, lower_half: f64, under: &EndUnder) -> f64`
  - `pub fn meeting_angle_deg(end: Pose, under: &EndUnder) -> f64` — angle between the end's heading and the direction of the top line's segment nearest the end point, folded into `[0, 90]`.
  - `pub fn candidate_depths(top_half: f64) -> Vec<f64>` — the order of **The rule**; first is `default_depth(top_half)`.
  - `pub fn default_depth(top_half: f64) -> f64` = `(top_half − SIDE_OVERLAP_M).max(top_half / 2.0)` (the old `cut_depth`).

- [ ] **Step 1: Write the failing tests** in `crates/naves-core/tests/overlay_end.rs` (SPDX header as in the other test files). Top line along y = 0 from (−50, 0) to (50, 0) unless stated:

```rust
fn straight(top_half: f64) -> EndUnder { EndUnder { top: vec![(-50.0, 0.0), (50.0, 0.0)], top_half } }
fn north_end(x: f64, y: f64, deg: f64) -> Pose { Pose { x, y, heading: deg.to_radians() } }

#[test]
fn a_square_end_a_metre_and_a_half_in_is_covered() {
    // dirt track (half 2.5) on a dirt track, at right angles, end 1.5 m from the centre line
    assert!(exposure(north_end(0.0, 1.5, 180.0), 2.5, &straight(2.5)).abs() < 1e-9);
}
#[test]
fn an_end_at_the_edge_shows_by_the_reach() {
    // site 68: the end at the nominal edge shows by END_REACH_M
    assert!((exposure(north_end(0.0, 2.5, 180.0), 2.5, &straight(2.5)) - END_REACH_M).abs() < 1e-9);
}
#[test]
fn an_oblique_end_shows_by_its_far_corner() {
    // track (half 2.5) at 45° on asphalt 3 (half 3.5), end 1.24 m from the centre line:
    // corners at 1.24 ± 2.5·cos 45° = 3.008 / −0.528; limit 2.5 → exposure 0.508
    let e = exposure(north_end(0.0, 1.24, 225.0), 2.5, &straight(3.5));
    assert!((e - (1.24 + 2.5 * 45f64.to_radians().cos() - 2.5)).abs() < 1e-6, "{e}");
}
#[test]
fn an_end_past_the_centre_line_is_covered_while_its_corners_are() {
    assert!(exposure(north_end(0.0, -0.5, 180.0), 2.5, &straight(3.5)).abs() < 1e-9);
}
#[test]
fn the_band_of_a_bent_road_follows_the_bend() {
    // top road bends by 30° at the origin; an end beside the second leg, 1.0 m off it, is covered,
    // though it lies 3.0 m and more off the tangent of the first leg
    let a = 30f64.to_radians();
    let under = EndUnder { top: vec![(-50.0, 0.0), (0.0, 0.0), (50.0 * a.cos(), 50.0 * a.sin())], top_half: 3.5 };
    let (px, py) = (20.0 * a.cos() - 1.0 * a.sin(), 20.0 * a.sin() + 1.0 * a.cos());
    let heading = (180.0 - 30.0_f64).to_radians(); // square to the second leg, pointing into it
    assert!(exposure(Pose { x: px, y: py, heading }, 2.5, &under).abs() < 1e-9);
}
#[test]
fn bad_input_is_never_covered() {
    assert_eq!(exposure(north_end(f64::NAN, 0.0, 180.0), 2.5, &straight(2.5)), f64::INFINITY);
    assert_eq!(exposure(north_end(0.0, 0.0, 180.0), 2.5, &EndUnder { top: vec![(0.0, 0.0)], top_half: 2.5 }), f64::INFINITY);
    assert_eq!(exposure(north_end(0.0, 0.0, 180.0), f64::NAN, &straight(2.5)), f64::INFINITY);
}
#[test]
fn the_meeting_angle_is_folded() {
    for (deg, want) in [(180.0, 90.0), (225.0, 45.0), (315.0, 45.0), (90.0, 0.0), (20.0, 70.0)] {
        assert!((meeting_angle_deg(north_end(0.0, 1.0, deg), &straight(2.5)) - want).abs() < 1e-9, "{deg}");
    }
}
#[test]
fn depths_start_with_the_old_default_and_end_at_the_minimum() {
    let d = candidate_depths(5.0);
    assert!((d[0] - 3.0).abs() < 1e-9);
    assert!((d[1] - 4.0).abs() < 1e-9);
    assert!((d.last().unwrap() - MIN_UNDER_M).abs() < 1e-9);
    assert!(d[1..].windows(2).all(|w| w[0] > w[1]));
    assert!(d.iter().all(|x| (MIN_UNDER_M..=4.0).contains(x)));
    // no depth twice (2.5: default 1.25 is also on the 0.25 grid from 1.5)
    let d = candidate_depths(2.5);
    let mut s = d.clone(); s.sort_by(f64::total_cmp); s.dedup_by(|a, b| (*a - *b).abs() < 1e-9);
    assert_eq!(s.len(), d.len());
}
```

- [ ] **Step 2: Run them to see them fail**

Run: `cargo test -p naves-core --test overlay_end --locked`
Expected: compile error, `overlay_end` not found.

- [ ] **Step 3: Implement `crates/naves-core/src/overlay_end.rs`** with the interfaces above. `exposure`: `f64::INFINITY` for a non-finite pose, `lower_half` or `top_half`, or `top.len() < 2`; else the corners `end ± lower_half · (cos h, −sin h)`, each corner's distance to the polyline (minimum of `segment_distance` over its segments), `limit` as in **The rule**, result `max(d − limit, 0)` over both corners. `candidate_depths`: `default_depth` first, then `(top_half − END_REACH_M).max(MIN_UNDER_M)` stepping down by `DEPTH_STEP_M`, then `MIN_UNDER_M` last; skip any value within 1e-9 of one already listed; non-finite `top_half` gives `vec![MIN_UNDER_M]`. Module rustdoc states the rule in two sentences and points to research §9.2.

- [ ] **Step 4: Run them to see them pass**

Run: `cargo test -p naves-core --test overlay_end --locked`
Expected: 8 passed.

- [ ] **Step 5: `make check`, then commit**

```bash
git add crates/naves-core/src/overlay_end.rs crates/naves-core/src/lib.rs crates/naves-core/src/roadplace.rs crates/naves-core/tests/overlay_end.rs
git commit -m "feat: measure how far the end of a road shows beyond the road it ends under"
```

(No changelog line: nothing uses it yet.)

---

### Task 2: `roadplace` places overlay ends covered

**Files:**
- Modify: `crates/naves-core/src/roadplace.rs` (`end_under` ~l.927, `cut_depth` ~l.921, `split_where_refused` ~l.942, `overlay_at` ~l.978, `place_unit` start ~l.1371/1397 and arriving end ~l.1620–1665, `end_violation` ~l.521, field `edge` ~l.605/682)
- Modify: `docs/manual/src/getting-started.md` (~l.306–310, the overlay paragraph: "reaches under the edge by up to 2 m, but never past the centre line")
- Modify: `CHANGELOG.md` (`### Changed` under `## [Unreleased]`)
- Test: `crates/naves-core/tests/roadplace.rs` (next to `a_mud_track_ends_under_the_edge_of_a_street`, ~l.1185); `crates/naves-core/tests/profile.rs` for the heights test

**Interfaces:**
- Consumes: everything Task 1 produces.
- Produces (private to `roadplace`, named here so Task 3 finds them):
  - field `under: BTreeMap<Arm, EndUnder>` replaces `edge: BTreeMap<Arm, f64>`; `trim` stays (it is the default depth, used by the "shorter than half its width" check).
  - `fn end_under(&mut self, arm: Arm, half: f64, top: &[Arm])` — `half` is the top road's half width; stores `trim[arm] = default_depth(half)` and `under[arm] = EndUnder { top: self.top_line(top), top_half: half }`. Callers: `overlay_at` crossing case `top = sides`; `overlay_at` runs-on case `top = [exit, entry]`; `split_where_refused` `top` = all arms in `self.arms_at[node_of(end)]` except `end`.
  - `const TOP_REACH_M: f64 = 20.0;` and `fn top_line(&self, arms: &[Arm]) -> Vec<(f64, f64)>` as in **The rule** (`leaving_heading` for the headings, `slice_points(.., 0.0, TOP_REACH_M)` on each arm's leaving points).
  - `fn best_depth(&self, ...)`-style search is inline in `place_unit`; it yields `(depth, exposure, end_pose)` for each end, which Task 3 reports.
  - `end_violation` and the `CUT_TRIES` constant are removed.

- [ ] **Step 1: Write the failing tests** in `crates/naves-core/tests/roadplace.rs`. Add a helper:

```rust
/// The exposure (see `overlay_end::exposure`) of the end of the `family` pieces nearest `crossing`,
/// under a road along `top` of half width `top_half`.
fn end_exposure(net: &PlacedNetwork, family: Family, crossing: (f64, f64), top: &[(f64, f64)], top_half: f64) -> f64
```

It takes the `start` or `end` pose of all `PlacedKind::Piece` of `family`, the one nearest `crossing`, and returns `exposure(pose, half(family), &EndUnder { top: top.to_vec(), top_half })`.

Tests (each for both directions of the lower road, as `a_mud_track_ends_under_the_edge_of_a_street` does with `[[2, 4], [4, 2]]`):

```rust
#[test]
fn a_track_at_forty_five_degrees_ends_wholly_under_the_road() {
    // Asf3 along y = 500 (nodes 1,2,3), Mud from (500,500) to (500+300, 500+300) (nodes 2,4)
    // old rule: end at 1.75 m along the track → near corner 3.0 m off the centre line, past 2.5
    ... assert!(end_exposure(&net, Family::Mud, (500.0, 500.0), &[(100.0, 500.0), (900.0, 500.0)], half(Family::Asf3)) < 1e-6);
    assert_eq!(net.overlays.len(), 1);
}
#[test]
fn both_ends_of_an_interrupted_road_are_covered_at_forty_five_degrees() {
    // Grav crossed by Asf3 at 45° (Asf3 ranks higher, Grav is cut). Old default 1.75 m along the Grav line:
    // near corner 1.24 + 3·cos 45° = 3.36 > limit 2.5. Coverable: 3·cos 45° = 2.12 ≤ 2.5.
    // `end_exposure` once with the Grav pieces north of the Asf3 line, once with those south of it
}
#[test]
fn a_higher_road_ending_on_a_lower_one_ends_wholly_on_it() {
    // Asf3 (half 3.5, ranks above Grav) ends at 65° on a Grav road (half 3) that runs on: the Asf3 end lies on top.
    // Old default 1.5 m along the Asf3 line: near corner 1.36 + 3.5·cos 65° = 2.84 > limit 2.0. Coverable: 1.48 ≤ 2.0.
    ... assert!(end_exposure(.., Family::Asf3, (500.0, 500.0), &grav_line, half(Family::Grav)) < 1e-6);
}
// regression guards (may already pass before the change; they pin Review Focus 2 and site 68):
#[test]
fn a_track_ends_covered_under_a_bending_street() {
    // City along (100,500)–(500,500)–(900, 500 + 400·tan 20°), Mud square to the first leg from the north
    ... assert!(end_exposure(.., Family::Mud, (500.0, 500.0), &city_line, half(Family::City)) < 1e-6);
}
#[test]
fn a_dirt_track_ends_a_metre_inside_another_at_right_angles() {
    // site 68: Mud ending at 90° on a longer Mud (equal family: the longer runs on)
    ... assert!(end_exposure(.., Family::Mud, (500.0, 500.0), &top, half(Family::Mud)) < 1e-6);
}
```

Ranking reminder (`roadnet::overlay_rank`): Asf1 > Asf2 > City > Asf3 > Grav > Mud, then the longer chain. The red tests are the first three; the two guards and the heights test below may be green before the change.

In `crates/naves-core/tests/profile.rs`, next to `the_lower_road_sits_five_centimetres_below_at_the_cut` (find it with `rg -n the_lower_road_sits crates/naves-core/tests`), add `a_deeper_end_stays_below_the_top_road`: the 45° Asf3/Mud network of the first test through the same profile solve that test uses; every joint of the Mud strip within `half(Asf3)` of the Asf3 centre line is at least `OVERLAY_DROP_M − 1e-3` below the Asf3 surface at the nearest point of the Asf3 strip.

- [ ] **Step 2: Run them to see them fail**

Run: `cargo test -p naves-core --test roadplace --locked -- forty_five interrupted_road_are_covered wholly_on_it bending_street a_metre_inside`
Expected: `a_track_at_forty_five_degrees_ends_wholly_under_the_road`, `both_ends_of_an_interrupted_road_are_covered_at_forty_five_degrees` and `a_higher_road_ending_on_a_lower_one_ends_wholly_on_it` FAIL with an exposure > 0 (the guards may pass). If one of the three passes, the fixture does not reach the overlay rule (a junction piece was used, or the ranking is not the one assumed): fix the fixture until it fails for the exposure.

- [ ] **Step 3: Implement in `roadplace.rs`**
  - `end_under` / `top_line` / the three callers as in Interfaces.
  - Start (`place_unit`, `start_pose`): when `under` has `entry_arm` and there is no `fixed_start`, choose the depth from `candidate_depths(under.top_half)` by `exposure(line.pose_at(depth), width / 2.0, under)` (first covered, else least exposed, ties earlier); `trim_start` and `s_cur` become that depth.
  - Arriving end (the `trim_end > 0.0 && edge` block): iterate `candidate_depths(under.top_half)` instead of `cut_depth` + `CUT_TRIES`, score each fitted end with `exposure(end, width / 2.0, under)` instead of `end_violation`, stop at the first exposure ≤ 0, else keep the least exposed (ties earlier). Keep the existing `pieces.is_empty()` → `report_unplaced` path.
  - Remove `end_violation`, `CUT_TRIES`, `SIDE_OVERLAP_M`/`MIN_UNDER_M` here (now in `overlay_end`), `cut_depth` (now `overlay_end::default_depth`).
  - If the heights test fails: the holds of `profile::holds` (rule `Patch`/`Inward`) must cover every joint of the lower road inside the top road's band; extend the patch reach there rather than raising `OVERLAY_DROP_M`.

- [ ] **Step 4: Run the tests**

Run: `cargo test -p naves-core --locked`
Expected: all pass, including the existing overlay tests (`a_mud_track_ends_under_the_edge_of_a_street`, `a_crossing_without_piece_interrupts_the_lower_road`, `the_higher_road_ending_on_a_lower_one_lies_on_top`, `equal_families_put_the_longer_road_on_top`, `the_lower_road_sits_five_centimetres_below_at_the_cut`, `a_stub_shorter_than_half_the_width_is_dropped_and_reported`).

- [ ] **Step 5: Manual and changelog.** In `getting-started.md` replace "it reaches under the edge by up to 2 m, but never past the centre line" with the rule in user words: the end lies wholly under the other road, at least 1 m inside its edge, also where the roads meet at an angle; it may reach past the centre line. `CHANGELOG.md`, `### Changed`: "Where roads meet without a junction piece, the end of the road that stops lies wholly under the other road, at least 1 m inside its edge, also where the two meet at an angle or the other road bends; before, an end could stop at the edge (its cut face showed) or stick out past the far edge at a flat angle."

- [ ] **Step 6: `make check`, then commit**

```bash
git add crates/naves-core/src/roadplace.rs crates/naves-core/tests/roadplace.rs crates/naves-core/tests/profile.rs docs/manual/src/getting-started.md CHANGELOG.md
git commit -m "feat: the end of an overlaid road lies wholly under the other road"
```

---

### Task 3: finding `overlay_end_shows`

**Files:**
- Modify: `crates/naves-core/src/roadplace.rs` (`PlacedNetwork`, new `EndShowing`; push in `place_unit`; sort at the end of `analyse`/placement next to `overlays`)
- Modify: `crates/naves-core/src/validate.rs` (`Rule::OverlayEndShows` in the enum after `JunctionAngleOverlaid`, in the `ALL`-style list ~l.196, the name map ~l.265 → `"overlay_end_shows"`, emitted in `meeting_violations` ~l.465 beside `road_kink`)
- Modify: every list of rule names: `rg -l junction_angle_overlaid crates docs/manual` (today `crates/naves/src/mcp/mod.rs`, `docs/manual/src/mcp.md`, `docs/manual/src/troubleshooting.md`, `docs/manual/src/getting-started.md`)
- Modify: `CHANGELOG.md` (`### Added`)
- Test: `crates/naves-core/tests/roadplace.rs`, `crates/naves-core/tests/validate.rs`

**Interfaces:**
- Consumes: Task 2's per-end `(depth, exposure, end_pose)`, `overlay_end::{meeting_angle_deg, SHOWS_TOLERATED_M}`.
- Produces:
  - `pub struct EndShowing { pub stretch: String, pub at: (f64, f64), pub shows_m: f64, pub angle_deg: f64 }` (`Debug, Clone, PartialEq`; serde derives if `PlacedNetwork` has them, with `#[serde(default)]` on the new field)
  - `PlacedNetwork::ends_showing: Vec<EndShowing>`, sorted by `at` (x then y, `total_cmp`), one entry per `(stretch, at)` (dedup like `overlay_points` in case a unit is placed again).
  - `Rule::OverlayEndShows`, name `overlay_end_shows`, message `"The end of road {stretch} shows {shows_m:.1} m beyond the edge of the road it ends under: they meet at {angle_deg:.0} degrees"`.

- [ ] **Step 1: Write the failing tests**

```rust
// tests/roadplace.rs
#[test]
fn a_track_meeting_a_track_at_twenty_degrees_reports_its_end() {
    // Mud along y = 500 (long), Mud ending on it at 20° (shorter): 2.5·cos 20° = 2.35 > 1.5, no depth covers it
    let net = place(&[/* ... */]);
    assert_eq!(net.overlays.len(), 1);
    let [e] = net.ends_showing.as_slice() else { panic!("{:?}", net.ends_showing) };
    // best case: end centre on the centre line, corners ±2.35 against a limit of 1.5 → about 0.85–0.9
    assert!(e.shows_m > SHOWS_TOLERATED_M && e.shows_m < 1.5, "{e:?}");
    assert!((e.angle_deg - 20.0).abs() < 3.0, "{e:?}");
    assert!(!south_north(&net, Family::Mud).is_empty()); // the road is still placed
}
#[test]
fn a_covered_end_is_not_reported() {
    // the 45° Asf3/Mud network of Task 2
    assert!(net.ends_showing.is_empty());
}
// tests/validate.rs, beside a_refused_junction_piece_is_reported_with_both_angles
#[test]
fn an_end_that_shows_is_reported() {
    let mut net = PlacedNetwork::default();
    net.ends_showing.push(EndShowing { stretch: "2:2-4".into(), at: (500.0, 400.0), shows_m: 0.84, angle_deg: 20.4 });
    let found = run(&net, &Profiles::default(), &conformed(), &[], &[], &[], &[]);
    let ours = only(Rule::OverlayEndShows, &found);
    assert_eq!(ours.len(), 1);
    assert_eq!(ours[0].at, (500.0, 400.0));
    assert_eq!(ours[0].message, "The end of road 2:2-4 shows 0.8 m beyond the edge of the road it ends under: they meet at 20 degrees");
}
```

- [ ] **Step 2: Run them to see them fail**

Run: `cargo test -p naves-core --locked -- twenty_degrees_reports a_covered_end_is_not an_end_that_shows`
Expected: compile errors (`ends_showing`, `EndShowing`, `Rule::OverlayEndShows` unknown).

- [ ] **Step 3: Implement** the interfaces; push an `EndShowing` in `place_unit` for a start or an arriving end whose chosen exposure is over `SHOWS_TOLERATED_M` (`at` = the end pose's position, `angle_deg` = `meeting_angle_deg`).

- [ ] **Step 4: Run all tests**

Run: `cargo test --workspace --all-targets --locked`
Expected: all pass (the MCP rule list test in `crates/naves/tests/mcp.rs`, if it lists rules, passes with the new name).

- [ ] **Step 5: Docs.** `troubleshooting.md`: an entry after `junction_angle_overlaid`, same form as `road_kink`: what it means (the roads meet at too flat an angle for the end of the narrower road to hide under the other; its corner shows beside the road), what to do (square the join — the clean-up's square-join step does it where the through road is straight —, move the node in the data, or accept it). Add the name to every rule list found in Files. `CHANGELOG.md` `### Added`: "The finding `overlay_end_shows` names an end of a road under another one that cannot lie wholly under it, with how far it shows and the angle the roads meet at."

- [ ] **Step 6: `make check`, then commit**

```bash
git add -A crates/naves-core crates/naves docs/manual CHANGELOG.md
git commit -m "feat: report overlay ends that show beside the road (overlay_end_shows)"
```

---

### Task 4: measure on Berchtesgaden 2048 and write it down

**Files:**
- Modify: `docs/research/2026-11-10-road-alignment.md` (new `### 11.6 Overlay ends (2026-12)` after §11.5; one line in §9.2 pointing to it)

**Interfaces:**
- Consumes: the branch after Task 3 and `main` at the branch point.

- [ ] **Step 1: Build `road-analysis` and `road-sites` for both** (release, `CARGO_TARGET_DIR=/var/tmp/naves-oe-target`, under the caps of Global Constraints) into `/var/tmp/naves-oe/bin/{before,after}/`. Use a separate worktree of the branch point for `before` (`/var/tmp/naves-oe-base`).

- [ ] **Step 2: Run both** on the Berchtesgaden example at `terrain_size 2048` the way `/var/tmp/naves-sc/analyse.sh` does (a run dir with `examples/berchtesgaden` linked to a copy of `/var/tmp/naves-sc/proj5`), timing each.
Expected: both exit 0; outputs in `/var/tmp/naves-oe/analysis-{before,after}.txt`.

- [ ] **Step 3: Compare.** Table in §11.6: overlays, `overlay_end_shows` (after only), `road_gap`, `road_conflict`, `road_misses_terrain`, `road_not_drivable`, `join_without_junction`, wall time. Acceptance: no `road_gap` increase over 2 %, wall time within +10 % (Review Focus 5); otherwise stop and report before Task 5. List the five largest `overlay_end_shows` with position and angle.

- [ ] **Step 4: Commit**

```bash
git add docs/research/2026-11-10-road-alignment.md
git commit -m "docs: overlay ends measured on the Berchtesgaden example"
```

---

### Task 5: game check (only after the maintainer's go-ahead)

**Files:** none in the repo (shots and logs under `/var/tmp/naves-oe/game`); §11.6 gets the outcome.

- [ ] **Step 1: Ask the maintainer** whether to start the game. Do nothing in this task before the answer.

- [ ] **Step 2: Sites file** `/var/tmp/naves-oe/sites.json` in the format of `/var/tmp/naves-sc/game/sites.json`: site 66 (6308.1, 3107.9, yaw 100.7), site 68 (621.1, 7747.3, yaw 289.8), the five largest `overlay_end_shows` from Task 4, and three ordinary overlays at 45–70° picked from `report.json` (category `overlay-end`).

- [ ] **Step 3: Run `tools/ingame-check/run.sh`** for before and after builds, following its README and AGENTS.md *Testing a built map in the game* (headless sway of its own, null audio sink, `RES=3840x2160`, memory caps server 8G / client 14G, symlink in the DayZ install removed afterwards, never change client settings).
Expected: eye-level and overhead shots of every site for both builds; side-by-side pairs in `/var/tmp/naves-oe/game/pairs/`.

- [ ] **Step 4: Report** the pairs to the maintainer (sites 66 and 68 first). Write the outcome into §11.6 and commit (`docs: game check of overlay ends`). If `END_REACH_M = 1.0` still shows a cut face, the maintainer decides the new value; change the constant, its tests and the manual line together.

---

## Follow-up after the failed acceptance (maintainer 2026-12-10: "option 1, implement using sonnet subagents")

Task 4 measured `road_gap` 56 → 72, `road_grade` 13 → 33, joints more than 5 m off the ground 268 → 447 and wall
time 880 → 2245 s (placement 838 s / 1 round → 2214 s / 2 rounds). Tasks 6–10 find the causes, fix what is ours, and
measure again. Task 5 still waits for the maintainer.

Measurement files (read-only inputs): `/var/tmp/naves-oe/analysis-before.txt` (main 6754860) and
`/var/tmp/naves-oe/analysis-fixed.txt` (branch 32762fb); the script `/var/tmp/naves-oe/analyse.sh` (env `VERSIONS`,
binaries in `/var/tmp/naves-oe/bin/<version>/road-analysis`); the project `/var/tmp/naves-oe/proj`. One run takes
15–40 minutes; run it in the background under the caps the script already sets, one run at a time.

### Task 6: diagnose (no product code changes)

Write `/var/tmp/naves-oe/diagnosis.md`, answering with evidence (file lines, site ids, coordinates):

1. **Second placement round.** Why does the branch place twice ("Placing the roads again with bridges over the dips")?
   Find the code that decides on a second round (`grep -rn "again with bridges" crates/`), and which dips are new on
   the branch (compare the two analysis files). Say which branch change makes the new dip(s): the depth search in
   `roadplace.rs` `place_unit`, or the holds in `profile/holds.rs` `overlay_joints`.
2. **New `road_gap` findings.** List every `road_gap` site present in `analysis-fixed.txt` but not in
   `analysis-before.txt` (match by position within 5 m). For each: is there an overlay junction (an end placed under
   another road) within 30 m? What kind of gap (between which stretches, how wide)?
3. **New `road_grade` findings and joints > 5 m off the ground.** Same matching; for each new site, is it within 30 m of
   an overlay end or an `overlay_joints` hold? If the analysis output lacks what you need, you may add temporary
   `tracing`/print lines in a scratch copy, but commit nothing.
4. **Placement time.** How many `fit_part` calls the arriving-end depth search makes in total, against main (count with a
   temporary counter in a scratch build if needed; do not commit it).

End with a ranked list of causes and, for each, the smallest fix you would propose. No product code changes in this
task; `/var/tmp/naves-oe/diagnosis.md` is the deliverable.

Task 6 result (`/var/tmp/naves-oe/diagnosis.md`): (1) the `overlay_joints` holds make 90 more dips, one of them a
152 m bridge dip at (4978, 7850) that forces the second placement round, all 20 new `road_grade` sites and the extra
joints off the ground; (2) the start-depth search alone makes all new `road_gap` sites (with it off: the same 56 as
main); (3) the arriving-end search fits 5x as often as main (49 % of the searches never hide the end and try every
depth).

### Task 7: hold the band exit only where it is cheap

`profile/holds.rs` `overlay_joints`: add a band-exit joint (a chain ending at an Overlay junction) and the
patch-circle joints of a passing chain only where the held height (the junction plane there, less `OVERLAY_DROP_M`
for the lower road) lies within `HOLD_COST_M = 1.0` of the ground at that point; and never at a junction that is a
levelled crossing (the `LEVELLED` cases of the analysis output: find how the profile code knows them). Where a joint is
left out, the chain keeps only the end-joint hold, as on main. Tests:
- red first: a profile test in `tests/profile.rs` where a lower road comes down a bank onto an overlay with the plane
  more than 1 m above the ground at the band exit, and asserts that no joint is held there (or, equivalently, that the
  road follows the ground there within the grade limit and gets no grade break). It must fail on the current branch.
- `a_track_coming_down_onto_a_road_stays_below_it_under_the_road` stays green unchanged; if it cannot, stop and report
  (that test is why the holds exist).
- `a_deck_too_thick_for_a_junction_the_roads_share_is_a_finding`: if its clearance changes, move the bounds back toward
  main's (0.5 / 3.3 / 3.7 m) and say so in the report.
Docs: the getting-started overlay paragraph says the road lies 5 cm below "across the whole width"; add that on a
steep bank it is held only where that costs at most a metre. `CHANGELOG.md`: adjust the existing Changed line.

### Task 8: the start of a part is searched only when its far end is free

`roadplace.rs` `place_unit`, start-depth search (the `trim_start` match): search only when the part ends free
(`fixed_end.is_none()`); a part fitted to a fixed junction port starts at `default_depth` as on main (its end may then
be reported as `overlay_end_shows`). Test first: a `tests/roadplace.rs` case where a road starts under another road and
ends at a junction piece port, and is placed without a `road_gap` finding (it must fail with the search on; if you
cannot build a failing case in under an hour of trying, write the test anyway as a guard, say so in the report, and
continue). Docs/CHANGELOG only if the manual's wording becomes untrue.

### Task 9: a cheaper arriving-end search

`overlay_end.rs`: `DEPTH_STEP_M` 0.25 → 0.5. `roadplace.rs` arriving-end loop: stop also when the exposure has not
improved for `STALL_TRIES = 3` candidates in a row (keep the best so far). Update the depth-order test in
`tests/overlay_end.rs` and the manual only where they name the step. Existing roadplace tests stay green.

### Task 10: measure again and update research §11.6

Same as Task 4 with a new binary version `fix2` (build it fresh into `/var/tmp/naves-oe/bin/fix2/`, check its
hash differs from `fixed`). Acceptance: `road_gap` at most +2 % over main (57), wall time at most +10 % (968 s), one
placement round; joints more than 5 m off the ground at most 273; `road_not_drivable` not above the branch's 68 + 10 %.
Write the table into research §11.6 (a new sub-table "after the follow-up"). If the acceptance fails, write the numbers
anyway and stop.

## Before the merge (maintainer 2026-12-10: "go, fix them with sonnet subagents")

From the whole-branch review (`.superpowers/sdd/2026-12-10-overlay-ends/fable-review.md`, items I1, I2, I4 and the
`trim` doc line). I3 (candidate order vs. `STALL_TRIES`) is the first follow-up after the merge, not here.

### Task 11: no `overlay_end_shows` for an end that does not reach the road

In the first branch's site list (`/var/tmp/naves-oe/rules-fixed.tsv`) ten `overlay_end_shows` findings report 9.2 to
202.3 m (202.3 m at (6663, 6375), 26.1 m at (5863, 5113), …), more than any square end under a road can show (at most
about `top_half + lower_half`). Find out why with two of them (read the code path in `roadplace.rs` `end_shows` and
the arriving-end search; reproduce in a synthetic test where you can — a loop way, or the rest of a road after a
dropped duplicate, at 12–19°). Then:
- an exposure above `top_half + lower_half` is not reported as `overlay_end_shows`;
- if such an end really stops short of the road it should end under (a driver meets the end of the road before the
  other road), report it as `road_gap` with the message "The end of road {} does not reach the road it ends under: {:.1} m short"
  — a test with that case must fail first; if it is something else (a wrong top line, a far arm), fix the cause or leave
  it out of the finding, and say which in the report.
Also, while in this code: the start's `overlay_end_shows` must not be reported when the run then gets no pieces
(ledger minor). Manual (`troubleshooting.md`) and `CHANGELOG.md` updated if a finding's meaning changes.

### Task 12: tests that fail without the follow-up fixes

- Replace the 24-case guard `a_part_that_starts_under_a_road_and_ends_at_a_junction_port_is_placed_without_a_gap`
  (`tests/roadplace.rs`) by one placement that fails with the start search on: e.g. a Mud track meeting a City road at
  50° that ends at a junction-piece port; assert the first Mud piece starts `default_depth(top_half)` from the
  crossing (the search would pick another depth there). Prove red by temporarily removing the `fixed_end` condition
  (`roadplace.rs` ~1466), then restore.
- Extend `the_links_follow_the_junctions_a_levelled_crossing_fixes` (`tests/junctions.rs`): no joint of the track at the
  band exit of the fixed junction. Prove red by temporarily removing `|| junction.fixed` (`profile/holds.rs` ~785).
Test-only commit (`test:`).

### Task 13: the docs say the exceptions

- `docs/manual/src/getting-started.md` overlay paragraph (~305): a part whose far end is fitted to a junction piece
  starts at the old default depth; arriving ends are moved in steps of `DEPTH_STEP_M` (0.5 m) and the search stops
  early, so some ends that a finer search could hide are reported instead.
- `docs/manual/src/troubleshooting.md` `overlay_end_shows`: the causes are a flat angle and these exceptions, not only
  a flat angle (a third of the findings were at 50° or more).
- `CHANGELOG.md` lines for the overlay ends match.
- `roadplace.rs` doc of the `trim` field (~607): it is the default depth, used for the length check; the placed depth
  is searched.
