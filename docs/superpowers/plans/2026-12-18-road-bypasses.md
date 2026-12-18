<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
SPDX-License-Identifier: AGPL-3.0-or-later
-->

# Road bypasses (issue #63) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** The three crossings of issue #63 (and the places like them) are built as one road with plain joins: a short
loop that leaves a road and comes back to it, with nothing else on it, is not placed.

**Architecture:** One new step of the network clean-up, `netclean::bypass`, between the island step and the junction
merge. It works on the graph, not on faces, so it also sees a loop that passes under its own road through a tunnel.
It only drops stretches; nothing moves. It has its own switch, off until measured and seen in the game, like every
simplification step.

**Tech Stack:** Rust 1.99, `naves-core` (`netclean`, `roadnet`, `validate`), `naves-export` (report, `road-analysis`,
`road-sites`), `tools/ingame-check`. No new dependency.

**Spec:** `docs/superpowers/specs/2026-12-08-road-simplification-design.md` (the simplification design this extends:
invariants, findings, how a step is judged) and the sections *Analysis* and *Design* of this plan. Task 1 adds the
design to the spec.

## Analysis: why the simplification did not catch the three sites

Measured on the project of the game check of 2026-12-15 (`/var/tmp/naves-gamecheck-1215.mwE3tY/proj-oed`,
Berchtesgaden, scale 0.5, terrain size 2048, main at 997612ef), with a throwaway tool that draws the graph before
and after the clean-up and lists the faces with their free radius. All positions are map metres, ids are
OpenStreetMap's.

| Site | What OpenStreetMap draws | What each step did | Why it stayed |
|---|---|---|---|
| 3, (6719, 7789) | Slip way 164365027 (town street, one-way, 79 m) beside the Asf2 road 39782539 | Duplicate drop: 39 m of it. Island step: the eastern triangle (54 m²). Junction merge: 467146122 into 254075297 | The 34 m left of the slip way and 21 m of the Asf2 road enclose 155 m² with a free radius of **+0.33 m**. An island needs a free radius below `ISLAND_FREE_M` = 0, so the face was never a candidate and got no finding. The sidepath step reported nothing for it either. The loop and its road lie on top of each other at a 4-arm node |
| 7, (5265, 6961) | Loop 1555328240 (73 m) that leaves street 199343771 at node 2093457019 and comes back at 14152375602, 33 m further on | Nothing on the loop. `road_junctions_not_merged` for 2093457021 and 14152375602 (8 m apart), reason `arms`: the merged node would have 5 arms | Face of 702 m², free radius **5.47 m**: no island. No step looks at a loop between two nodes (`road_loop_collapsed` is only for a loop on one node). The loop's end makes the second junction, the refused merge leaves a 7.9 m stretch between two junctions: the `road_gap` of 7.9 m and the cut end in the picture |
| 5, (2439, 6432) | A narrow road 98335903 beside the B road 258392508 that goes under it in a tunnel of 6.6 m (98335912) and loops back up to it on the other side (98335908, 35 m) | Sidepath step: 56 m of 98335903 dropped, its rest (19 m) joined to the B road by a new node. `tunnel_omitted` for the tunnel | The tunnel gets no pieces, so 19 m on one side and a half ring of 35 m on the other lead to nothing. Tunnels are left out of the face walk, so the island step never sees the loop; the stub step only takes dead ends under 6 m, and these are no dead ends in the graph (the tunnel stretch is still there) |

The common cause: the simplification has two tests for "this only exists in the drawing": no free ground inside a
face (islands), and a lesser road running along a higher one for 30 m (sidepaths). All three sites are a third
pattern, **a short way from a road back to the same road with nothing else on it**. It has ground inside (so it is
no island), it turns away from the road (so it is no sidepath), and at site 5 it is not even a face.

How often (same project, graph after the clean-up): 208 faces with a perimeter up to 1000 m, 30 of them between
exactly two junctions. 18 of those 30 have a longer side of at most 80 m that stays within 30 m of the shorter side;
two of the 18 are refused by the rank rule below (5489, 5785) and (5644, 5230), one is a kept island (4687, 7334).
The count is by the sides of the faces; the through-road test of the design can only make it smaller.
Loops under their own road through a tunnel: one (site 5).

What this plan does not fix, seen at the same sites:

- Site 5: the gravel track 90243676 (92 m) leaves the B road and comes back to it 60 m further on. It is longer than
  the limit chosen here and stays, joined at both ends. See *Open decisions*.
- Raising `ISLAND_FREE_M` instead was rejected: the design measured that real blocks appear from 3.5 m (site 7 needs
  5.5 m), and an island collapse moves nodes, which no site here needs.

## Design

**A bypass** is a chain of stretches `C` from node `A` to node `B` (`A` ≠ `B`), where

- every node inside the chain has exactly two stretch ends (nothing else leaves it), and `A` and `B` have three or
  more;
- `C` is at most `BYPASS_MAX_M` (80 m) long;
- `A` and `B` lie on one through road (a chain of `roadnet::chains_with`) that does not use `C`, and the part `D` of
  that road between them is not longer than `C` (the shortest such part if there are several). A way from `A` to
  `B` that turns from one road into another does not count: then `C` is a side of a block, not a loop;
- every point of `C`, sampled each metre, is within `BYPASS_REACH_M` (30 m) of the line of `D`: what lay on the
  bypass is still next to the road that stays;
- no stretch of `D` is of a lower family than the highest family on `C` (`family_rank`): the better road is never the
  one dropped.

`C` is dropped whole. Nothing moves, no node is made. A tunnel stretch on `C` goes with it (a tunnel that is still in
the graph at this step gets no pieces: underpasses were opened before the clean-up).

**Kept and reported** (`road_bypass_kept`, with the reason), for a chain that passes the length, way and reach
tests: `fixed_roads` (a bridge, roundabout or held stretch on `C`), `lot_entry` (a node of `C` is a protected lot
entry), `higher_road` (the rank test), `would_split` (checked with `components`, cannot happen by construction).
A chain that fails the length, way or reach test is no bypass and gets no finding: there are thousands.

**Order.** Candidates are tried longest first (ties: lowest first stretch id). After each drop the degrees change, so
the chains are found again; the step ends when a pass drops nothing or after `BYPASS_ROUNDS` (3) passes. Two equal
ways between `A` and `B`: the first tried goes, then the other has no `D` and stays.

**Where:** in `clean_with_switches` after `collapse_islands`, before `merge_steps`, so that the junction merge no
longer meets the extra arm (site 7's `arms` refusal).

**Invariants of the simplification design:** reach (the nodes inside `C` had no road leading out), no detour (`D` is
not longer), the main road does not move, nothing silent. Invariant 6 says a tunnel is never dropped by these steps:
this step drops a tunnel that is not built anyway, together with the loop that led to it. The design's non-goal
"thinning" gets the sentence: a loop back to the same road within these limits is not a road of its own at this scale.

| name | value | meaning |
|---|---|---|
| `BYPASS_MAX_M` | 80.0 | longest chain that is a bypass (site 7: 73 m; site 5: 61 m; site 3: 34 m) |
| `BYPASS_REACH_M` | 30.0 | furthest a point of the bypass lies from the way that stays (site 7: 28 m) |
| `BYPASS_ROUNDS` | 3 | passes |
| `BYPASSES_ENABLED` | false | the switch, on after Task 5 |

Findings, severity information: `road_bypass_dropped` at the middle of the chain: "Road {ids} ({len} m) leaves
{road} and comes back to it {d} m further on with nothing else on it: it is not placed". `road_bypass_kept`: "The
loop {ids} beside {road} was left as it is: {reason}".

## Open decisions (maintainer)

1. **The limits.** 80 m and 30 m are chosen from the three sites. Task 4 lists every bypass the step drops on
   Berchtesgaden (about 16) with a drawing; the maintainer sees the list before the switch goes on.
2. **Site 5's gravel loop** (92 m, 28 m reach). With `BYPASS_MAX_M` = 100 it goes too, and so does a 94 m loop of a
   street at (4899, 6962) around 1253 m². Left at 80 m unless the maintainer says otherwise.
3. **Dropping an unbuilt tunnel** with its loop (the amendment to invariant 6).

## Global Constraints

- Test first; integration tests in `crates/naves-core/tests/`, synthetic graphs only, no game data, no OSM extract.
- No `unwrap`, `expect`, `panic!`, indexing or `as` casts in library code; `total_cmp` for float order; output never
  depends on `HashMap` order (use `BTreeMap`, sorted ids). Same input, same output.
- Public items get rustdoc; a lint is silenced only with `#[expect(..., reason = "...")]`.
- Each commit passes `make fastcheck`, run as
  `CARGO_BUILD_JOBS=4 systemd-run --user --scope -q -p CPUQuota=400% -p MemoryMax=24G nice -n 19 ionice -c3 make fastcheck`.
  Never `make check`.
- A commit that changes behaviour updates `docs/manual/` and `CHANGELOG.md` (`## [Unreleased]`) in the same commit.
- Figures are quoted at terrain size 2048. New files carry the SPDX header.
- The game is started only after asking the maintainer; follow `tools/ingame-check/README.md`, the memory notes on
  Wine in its own headless sway and on never killing the player's game.

## Review Focus

- A loop whose two ends are the same node (`A` = `B`): no bypass, untouched (the turning-loop rule owns it). Test in
  Task 2.
- A dead-end chain (one end with one stretch end): no bypass. Test in Task 2.
- A long road with a short direct cut-off (the chain is the *shorter* way): the chain stays, and the long way is
  only judged as its own chain. Test in Task 2.
- Two parallel ways of equal length and family: exactly one goes, the same one for shuffled input. Test in Task 2.
- A chain with a NaN point or of zero length: untouched, no panic. Test in Task 2.

---

### Task 1: The design in the spec

**Files:**
- Modify: `docs/superpowers/specs/2026-12-08-road-simplification-design.md`

- [ ] **Step 1:** Add a section `### Step 2b: bypasses (2026-12-18, issue #63)` after *Step 2: islands* with the
  text of *Design* above (definition, kept reasons, order, constants, findings), add the row "Loop from a road back
  to the same road | nothing | step 2b" to the table in *What exists and what is missing*, add the step to the list
  in *Where it runs*, amend invariant 6 and the non-goal on thinning as *Design* says, and add the three open
  decisions under a heading `## Open (2026-12-18)`.
- [ ] **Step 2:** `make fastcheck`, then commit: `docs: design of the bypass step (issue #63)`.

### Task 2: The bypass step

**Files:**
- Create: `crates/naves-core/src/netclean/bypass.rs`
- Modify: `crates/naves-core/src/netclean.rs` (`pub mod bypass;`)
- Modify: `crates/naves-core/tests/common/mod.rs` (fixtures)
- Test: `crates/naves-core/tests/netclean_bypass.rs`

**Interfaces:**
- Consumes: `RoadGraph`, `Stretch` (`id`, `family`, `points`, `start`, `end`, `bridge`, `tunnel`, `roundabout`,
  `held`), `roadnet::{family_rank, chains_with, rings}`, `netclean::{components, degrees, rebuilt, middle}`,
  `netclean::island::{every_metre, nearest}`.
- Produces:

```rust
pub const BYPASS_MAX_M: f64 = 80.0;
pub const BYPASS_REACH_M: f64 = 30.0;
pub const BYPASS_ROUNDS: usize = 3;

pub struct DroppedBypass {
    pub dropped: Vec<String>, // the chain's stretch ids, sorted
    pub road: String,         // the first stretch id of the way that stays
    pub length_m: f64,        // of the chain
    pub way_m: f64,           // of the way that stays
    pub reach_m: f64,         // furthest point of the chain from that way
    pub at: (f64, f64),       // the middle of the chain
}
pub struct KeptBypass {
    pub stretches: Vec<String>,
    pub road: String,
    pub reason: &'static str, // fixed_roads, lot_entry, higher_road, would_split
    pub at: (f64, f64),
}
/// `protected` are the lot entry nodes (`LotStep::entries`).
pub fn drop_bypasses(graph: &RoadGraph, protected: &BTreeSet<i64>)
    -> (RoadGraph, Vec<DroppedBypass>, Vec<KeptBypass>);
```

Fixtures in `common/mod.rs` (roads are `Family::City` unless said; node ids in brackets):

- `bypass_loop()`: way 1 along x from (-50, 0) [1] over (0, 0) [2] and (30, 0) [3] to (80, 0) [4]; way 2 from [2]
  over (0, 20) [5] and (30, 20) [6] to [3] (70 m against 30 m, reach 20 m).
- `bypass_under_road()`: way 1 as above; way 2 `Asf3` from [2] to (15, -8) [5]; way 3 `Asf3`, **tunnel**, from [5]
  to (15, 8) [6]; way 4 `Asf3` from [6] over (25, 15) [7] to [3]. Add `pub fn tunnel_road(...)` beside `deck_road`
  if no fixture makes a tunnel yet.

- [ ] **Step 1: Write the failing tests** in `netclean_bypass.rs` (helpers `widths`, `near` as in
  `netclean_islands.rs`). One test per line:

| test | graph | asserts |
|---|---|---|
| `a_loop_back_to_its_road_is_dropped` | `bypass_loop()` | one `DroppedBypass`, `dropped` all start with `"2:"`, `length_m` 70, `way_m` 30, `reach_m` 20 (each within 0.5); no stretch of way 2 in the output; the points of way 1's stretches unchanged; `components` 1 |
| `a_loop_under_its_road_goes_with_its_tunnel` | `bypass_under_road()` | ways 2, 3 and 4 gone, one finding, way 1 unchanged |
| `the_shorter_way_is_no_bypass` | `bypass_loop()` with way 1 bent between [2] and [3] over (15, 60) | way 2 is now the shorter: nothing dropped *for way 2*; the bent part of way 1 is 124 m, over the limit: nothing dropped at all, no finding |
| `a_long_loop_stays` | `bypass_loop()` with [5], [6] at y = 28 (86 m) | nothing dropped, no finding |
| `a_loop_far_from_its_road_stays` | way 2 from [2] over (15, 35) to [3] (76 m, reach 35 m) | nothing dropped, no finding |
| `a_side_road_on_the_loop_keeps_it` | `bypass_loop()` plus way 3 from [5] to (0, 60) [7] | nothing dropped, no finding: the way back from [5] to [3] over [2] is as long as the chain (50 m) but turns from way 2 into way 1 |
| `a_side_of_a_block_stays` | a block: way 1 as above, way 2 from [2] over (0, 20) [5] to (0, 60) [7], way 3 from [3] over (30, 20) [6] to (30, 60) [8], way 4 from [5] to [6] | nothing dropped, no finding |
| `the_better_road_is_never_dropped` | `bypass_loop()` with way 2 `Asf1` | nothing dropped, one `KeptBypass` with `higher_road` |
| `a_bridge_keeps_the_loop` | way 2 a bridge | `fixed_roads` |
| `a_held_road_keeps_the_loop` | way 2 held | `fixed_roads` |
| `a_lot_entry_keeps_the_loop` | `protected` = {5} | `lot_entry` |
| `of_two_equal_ways_one_goes` | [2] to [3] by way 2 over (15, 10) and way 3 over (15, -10), way 1 not between them | exactly one of the two dropped; the same one with the features in reverse order |
| `a_loop_on_one_node_is_left_alone` | a way from [2] round to [2] | nothing dropped, no finding |
| `a_dead_end_is_left_alone` | `bypass_loop()` without the part from [6] to [3] | nothing dropped |
| `a_second_run_changes_nothing` | the output of the first test | equal graph, no finding |
| `a_broken_line_is_left_alone` | way 2 with a NaN point | no panic, way 2 still there |

- [ ] **Step 2:** Run `cargo test --locked -p naves-core --test netclean_bypass` (4 jobs, as in *Global
  Constraints*). Expected: does not compile (`bypass` missing).
- [ ] **Step 3: Implement `drop_bypasses`.** Per pass: degrees of all nodes; chains by walking from every node of
  degree three or more along each arm through nodes of degree two (a chain is found from both ends: keep the one
  whose first stretch id is lower); sort longest first, then by first id; for each chain still intact in the working
  graph apply the tests of *Design* in the order length, way, reach, `fixed_roads`, `lot_entry`, `higher_road`,
  `would_split`. For the way `D`: the chains of the working graph (`chains_with(graph, &rings(graph))`, as the island
  step does), each chain that has both `A` and `B` among its nodes and no stretch of `C` among its links gives the
  part between them; the shortest is `D`, its line the stretches' points in walking order. A non-finite length or point ends the test for
  that chain without a finding. The report lists are sorted by `dropped` / `stretches`.
- [ ] **Step 4:** Run the tests. Expected: all pass.
- [ ] **Step 5:** `make fastcheck`, commit: `feat: a clean-up step that finds loops back to the same road`. The
  message says that the step needs no algorithm beyond what `roadnet` has (chains), so no crate was looked for.

### Task 3: The step in the clean-up, the report and the findings

**Files:**
- Modify: `crates/naves-core/src/netclean.rs` (`BYPASSES_ENABLED`, `Switches`, `CleanReport`, `clean_with_switches`)
- Modify: `crates/naves-core/src/validate.rs` (`Rule::RoadBypassDropped`, `Rule::RoadBypassKept`)
- Modify: `crates/naves-export/src/build.rs` (`simplify_json`), `crates/naves-export/src/sites.rs`
  (`finding_category`: `road_bypass_dropped` is `bypass`), `crates/naves/src/mcp/mod.rs` (the rule list)
- Modify: `docs/manual/src/troubleshooting.md`, `docs/manual/src/mcp.md`, `CHANGELOG.md`
- Test: `crates/naves-core/tests/netclean.rs`, `crates/naves-core/tests/validate.rs`,
  `crates/naves-core/tests/netclean_simplify_props.rs`, the unit test beside `simplify_json`

**Interfaces:**
- Consumes: Task 2's `drop_bypasses`, `DroppedBypass`, `KeptBypass`.
- Produces: `pub const BYPASSES_ENABLED: bool = false;`, `Switches::bypasses: bool` (in `DEFAULT` from the
  constant), `CleanReport::bypasses: Vec<DroppedBypass>`, `CleanReport::bypasses_kept: Vec<KeptBypass>`, one more
  entry in `components_by_step`, `roads.simplify.bypasses_dropped` and `bypasses_kept` in `build/report.json`, the
  rule ids `road_bypass_dropped` and `road_bypass_kept` with the messages of *Design*.

- [ ] **Step 1: Failing tests.**
  - `netclean.rs`: `clean_with_switches` on `bypass_loop()` with `Switches { bypasses: true, ..Switches::DEFAULT }`
    reports one bypass and has no stretch of way 2; with `bypasses: false` the graph has way 2 and the list is empty.
  - `netclean.rs`, site 7 in small: `bypass_loop()` plus a cross road through (38, 0) [8] (8 m from [3]) with
    stagger on: with bypasses off `not_merged` holds a cluster with [3] and [8]; with bypasses on [3] is no junction
    any more and `not_merged` is empty.
  - `validate.rs`: both rules in the list of all rules, their ids, and one finding each from a `CleanReport` with one
    entry, at the entry's `at`, the message containing the stretch ids.
  - `netclean_simplify_props.rs`: plant a `bypass_loop()`-shaped loop into the random graphs and run the existing
    invariants with `bypasses: true` (components do not grow, dropped ids are in the report, second run changes
    nothing, shuffled input gives the same result).
  - `build.rs`: `simplify_json` counts both lists.
- [ ] **Step 2:** Run them; expected: do not compile (`bypasses` missing).
- [ ] **Step 3:** Implement: the call after `collapse_islands` with `protected` (`step.entries`), the graph pushed to
  `steps` when the switch is on, the findings beside the island findings in `validate.rs`.
- [ ] **Step 4:** Manual: add both rules to the list and a paragraph after the island paragraph in
  `troubleshooting.md` (what a bypass is, the two limits, that `naves:keep=yes` on the way keeps it, that the step is
  not on yet), the ids in `mcp.md` and the MCP description. `CHANGELOG.md`, *Added*: "A clean-up step for short loops
  that leave a road and come back to it (`road_bypass_dropped`, `road_bypass_kept`); not switched on yet".
- [ ] **Step 5:** Tests pass, `make fastcheck`, commit: `feat: bypass step in the clean-up, off by default`.

### Task 4: Measurement on Berchtesgaden

**Files:**
- Modify: `crates/naves-export/examples/road-analysis.rs` (lines `CLEAN bypass ...` / `CLEAN bypass_kept ...` beside
  the island lines, the two rules in the count table near line 615, and `BYPASSES=on|off` read like `STAGES`, passed
  as `Switches` through `fitted_graph_switched`)
- Modify: `docs/research/2026-11-10-road-alignment.md` (new section `### 11.7 Bypasses (2026-12)`)

- [ ] **Step 1:** Add the output and the switch; `make fastcheck`.
- [ ] **Step 2:** Run `road-analysis 2048` twice (release, 4 jobs, `MemoryMax=24G`, under `nice`/`ionice`), with
  `BYPASSES=off` and `BYPASSES=on`. Keep both logs outside the repository.
- [ ] **Step 3:** Compare, as the simplification design's *How it is judged* says: components (must not grow),
  drivable length, junction pieces, overlays, and the counts of `join_without_junction`, `road_gap`,
  `road_conflict`, `road_kink`, `road_not_drivable`, `overlay_end_shows`, `junction_angle_overlaid`,
  `road_junctions_not_merged`, run time. Expected at the sites: no stretch of 164365027 at (6731, 7782), none of
  1555328240 at (5274, 6973) and no `road_gap` at (5265, 6961), none of 98335903's rest, 98335912 and 98335908 at
  (2458, 6436) and no `tunnel_omitted` there.
- [ ] **Step 4:** For every dropped bypass a top-down drawing of the graph before and after (60 m around it, roads
  at their width), in a folder outside the repository; look at each. A bypass that should have stayed is a failed
  measurement: stop and report, do not tune the limits without the maintainer.
- [ ] **Step 5:** Write section 11.7: the full list (position, ids, length, way, reach), the counts before and
  after, what got worse and why. Commit: `docs: the bypass step measured on Berchtesgaden`.
- [ ] **Step 6:** Report to the maintainer with the list and the drawings, and the three open decisions. **Stop here
  until the maintainer answers.**

### Task 5: Game check and switch-on

**Files:**
- Modify: `crates/naves-export/src/sites.rs` (`BERCHTESGADEN_MAP_SITES`: `("fixed-issue63-3", 6718.8, 7788.8, ...)`,
  `("fixed-issue63-5", 2439.0, 6432.0, ...)`, `("fixed-issue63-7", 5265.4, 6960.6, ...)`; the array length and its
  test)
- Modify: `crates/naves-core/src/netclean.rs` (`BYPASSES_ENABLED = true`), `docs/manual/src/troubleshooting.md`
  (drop "not on yet"), `CHANGELOG.md`, the spec's status line, tests that assert the default switches

- [ ] **Step 1:** Ask the maintainer before starting the game.
- [ ] **Step 2:** Two builds of the example at 2048 (main, and this branch with the switch on), one `sites.json` with
  the three sites and the two largest `bypass` sites, `tools/ingame-check/run.sh` for each (`RES=3840x2160`), pairs
  side by side as for issue #63's pictures.
- [ ] **Step 3:** Show the pairs to the maintainer. On a yes: the switch on, the docs, the changelog line changed to
  "Short loops that leave a road and come back to it are not placed", `make fastcheck`, commit
  `feat: switch the bypass step on`, pull request with `Fixes #63`. On a no: the switch stays off and the verdict
  goes into section 11.7.
- [ ] **Step 4:** Remove the symlinks and folders the game check made; rebuild `target/debug/naves` in the main
  checkout after the merge.
